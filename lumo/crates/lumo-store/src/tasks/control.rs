//! All functions here run inside the caller's immediate transaction. No process I/O.
use super::*;

pub(super) fn load(db: &Connection, id: &ThreadId) -> Db<Queue> {
    let raw: Option<String> =
        db.query_row("SELECT queue FROM threads WHERE id=?", [&id.0], |r| {
            r.get(0)
        })?;
    Ok(raw.as_deref().map(decode).transpose()?.unwrap_or_default())
}
pub(super) fn save(db: &Connection, id: &ThreadId, q: &mut Queue) -> Db<()> {
    if q.paused.is_none()
        && !q.items.is_empty()
        && q.pending.is_none()
        && current(db, id)?.is_none()
        && !rewind::needs_session(db, id)?
    {
        if q.ready_since.is_none() {
            q.ready_since = Some(cursor(db)?);
        }
    } else {
        q.ready_since = None;
    }
    db.execute(
        "UPDATE threads SET queue=? WHERE id=?",
        params![json(q)?, id.0],
    )?;
    Ok(())
}
pub(super) fn eligible(db: &Connection, id: &ThreadId, run: &Run) -> Db<bool> {
    if run.context.manual
        || run.handoff.is_some()
        || run.phase != Phase::Interrupted
        || run.source.is_some()
        || run.delivered
        || run.writers_uncertain
        || run.owner == 0
        || run.baseline.is_none()
    {
        return Ok(false);
    }
    Ok(!later_dispatch(db, id, run.owner)?)
}
fn later_dispatch(db: &Connection, id: &ThreadId, owner: i64) -> Db<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM attempts WHERE thread_id=? AND owner>?
         AND maintenance=0 AND evidence IN ('started','marked'))",
        params![id.0, owner],
        |r| r.get(0),
    )?)
}
pub(super) fn launch(db: &Connection, id: &ThreadId, mut run: Run) -> Db<Work> {
    let (ws, cfg, prev): (String, Option<String>, Option<String>) = db.query_row(
        "SELECT workspace,codex,native FROM threads WHERE id=?",
        [&id.0],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let cursor = bump(db)?;
    run.owner = cursor;
    db.execute(
        "INSERT INTO attempts(owner,thread_id,run_id,prep,evidence,maintenance) VALUES(?,?,?,?,'preparing',?)",
        params![cursor, id.0, run.id.0, run.prep,run.context.manual],
    )?;
    db.execute(
        "INSERT INTO runs(id,thread_id,state,blocking) VALUES(?,?,?,1)",
        params![run.id.0, id.0, json(&run)?],
    )?;
    db.execute(
        "UPDATE threads SET version=? WHERE id=?",
        params![cursor, id.0],
    )?;
    let workspace: Workspace = decode(&ws)?;
    setup::check_access(db, &workspace)?;
    setup::leases(db, &workspace, &run)?;
    Ok(Work {
        history: if prev.is_none() {
            fork::initial(db, id)?
        } else {
            String::new()
        },
        thread: id.clone(),
        workspace,
        codex: cfg.as_deref().map(decode).transpose()?,
        previous: prev.as_deref().map(decode).transpose()?,
        run,
    })
}
pub(super) fn ready(db: &Connection, codex: bool) -> Db<Option<String>> {
    // Skip only known, live Git writers; an unknown writer instead needs
    // claim_next to persist a pause and its reason. Match shared checkout paths.
    let row: Option<String> = db
        .query_row(
            "SELECT id FROM threads WHERE (codex IS NOT NULL)=?1
      AND queue IS NOT NULL AND json_extract(queue,'$.ready_since') IS NOT NULL
      AND NOT EXISTS(SELECT 1 FROM runs WHERE thread_id=threads.id AND blocking=1)
      AND NOT EXISTS(
        SELECT 1 FROM json_each(threads.workspace,'$.git.repositories') AS repo
        JOIN checkout_writers AS c ON c.resource=json_extract(repo.value,'$.path')
        WHERE c.phase!='done' AND c.phase!='unknown')
      ORDER BY json_extract(queue,'$.ready_since'),id LIMIT 1",
            [codex],
            |r| r.get(0),
        )
        .optional()?;
    Ok(row)
}
// Read the latest queue and claim one head in the same writer transaction.
pub(super) fn claim_next(db: &Connection, boot: &str, codex: bool) -> Db<Option<Work>> {
    while let Some(key) = ready(db, codex)? {
        let id = ThreadId(key);
        let mut q = load(db, &id)?;
        match setup::require_ready(db, &id) {
            Ok(()) => {}
            Err(Error::Task(reason)) => {
                q.pause(&reason.to_string());
                save(db, &id, &mut q)?;
                bump(db)?;
                continue;
            }
            Err(err) => return Err(err),
        }
        let p = q.head()?.ok_or(Fault::Stale)?;
        let work = start(db, &id, boot, p)?;
        save(db, &id, &mut q)?;
        return Ok(Some(work));
    }
    Ok(None)
}
fn start(db: &Connection, id: &ThreadId, boot: &str, p: Pending) -> Db<Work> {
    let mut run = Run::new(boot.into(), p.item.prompt);
    run.files = p.item.files;
    run.objective = p.item.objective;
    run.source = p.queued.then_some(p.item.id);
    launch(db, id, run)
}
fn resume(db: &Connection, id: &ThreadId, boot: &str, run_id: RunId) -> Db<Work> {
    let state: String = db
        .query_row(
            "SELECT state FROM runs WHERE id=? AND thread_id=? AND removed_in IS NULL",
            params![run_id.0, id.0],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(Fault::Stale)?;
    let old: Run = decode(&state)?;
    if !eligible(db, id, &old)? {
        return Err(Fault::Stale.into());
    }
    db.execute(
        "UPDATE attempts SET archived=? WHERE owner=?",
        params![state, old.owner],
    )?;
    db.execute("DELETE FROM runs WHERE id=? AND blocking=0", [&run_id.0])?;
    let mut run = Run::new(boot.into(), old.prompt);
    run.id = run_id;
    run.files = old.files;
    run.objective = old.objective;
    run.resume_from = Some(old.owner);
    run.baseline = old.baseline;
    launch(db, id, run)
}
// Only the current failed plan can be retried. Reuse the Run and archive
// the failed generation, with no Agent attempt or automatic send on success.
fn repair(
    db: &Connection,
    id: &ThreadId,
    boot: &str,
    q: &mut Queue,
    run_id: RunId,
    local: Option<String>,
) -> Db<Work> {
    let state: String = db
        .query_row(
            "SELECT state FROM runs WHERE thread_id=? AND removed_in IS NULL ORDER BY seq DESC LIMIT 1",
            [&id.0],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(Fault::Stale)?;
    let old: Run = decode(&state)?;
    if old.id != run_id || !old.preparation_input || later_dispatch(db, id, old.owner)? {
        return Err(Fault::Stale.into());
    }
    q.reserve_retry(&old)?;
    let raw: String = db.query_row("SELECT workspace FROM threads WHERE id=?", [&id.0], |r| {
        r.get(0)
    })?;
    let ws: Workspace = decode(&raw)?;
    let git = ws
        .git
        .as_ref()
        .filter(|git| git.shared.is_none())
        .ok_or(Fault::Stale)?;
    let repo = git
        .repositories
        .iter()
        .find(|r| r.checkout.is_none())
        .filter(|r| r.failure.is_some() && r.base.is_none())
        .ok_or(Fault::Stale)?;
    if let Some(oid) = &local
        && repo.local_choice.as_ref().is_none_or(|b| &b.commit != oid)
    {
        return Err(Fault::Stale.into());
    }
    db.execute(
        "UPDATE attempts SET archived=? WHERE owner=?",
        params![state, old.owner],
    )?;
    db.execute("DELETE FROM runs WHERE id=? AND blocking=0", [&run_id.0])?;
    let mut run = Run::new(boot.into(), old.prompt);
    run.id = run_id;
    run.files = old.files;
    run.objective = old.objective;
    run.source = old.source;
    run.repair_only = true;
    run.local_commit = local;
    run.preparation_input = true;
    launch(db, id, run)
}
fn preparing(db: &Connection, id: &ThreadId, run: &Run) -> Db<bool> {
    Ok(db.query_row("SELECT EXISTS(SELECT 1 FROM attempts WHERE owner=? AND thread_id=? AND run_id=? AND prep=? AND evidence='preparing' AND effect IS NULL AND archived IS NULL)",params![run.owner,id.0,run.id.0,run.prep],|r|r.get(0))?)
}
pub(super) fn settle(
    db: &Connection,
    id: &ThreadId,
    run: &mut Run,
    q: &mut Queue,
    restart: bool,
    stop: bool,
) -> Db<Option<Work>> {
    if q.pending.is_some() {
        match setup::require_ready(db, id) {
            Ok(()) => {}
            Err(Error::Task(_)) => q.cancel()?,
            Err(err) => return Err(err),
        }
    }
    // A durable terminal alone says nothing about Pi's final on-disk cursor.
    if restart && run.opening.is_some() && (run.handoff.is_none() || run.delivered) {
        let raw: Option<String> =
            db.query_row("SELECT native FROM threads WHERE id=?", [&id.0], |row| {
                row.get(0)
            })?;
        if let Some(session) = raw
            .as_deref()
            .map(decode::<Session>)
            .transpose()?
            .filter(|s| s.file.is_some())
        {
            imports::finish(db, id, Some(&session), run, q, None)?;
            if run.phase == Phase::Interrupted
                && !run.delivered
                && !run.context.manual
                && preparing(db, id, run)?
            {
                run.preparation_input = true;
            }
        }
    }
    // A lost worker cannot prove that git worktree add (or a helper) exited.
    if restart && run.checkout_busy {
        run.writers_uncertain = true;
    }
    for steer in run
        .steers
        .iter()
        .filter(|s| matches!(s.state, SteerState::Waiting | SteerState::Claimed))
    {
        revision(db, id, &steer.item)?;
    }
    run.context.close(run.phase);
    let compact = run.context.scheduled.take().filter(|_| {
        !restart
            && !stop
            && run.phase == Phase::Completed
            && !run.writers_uncertain
            && run.native.as_ref().is_some_and(|s| s.can_compact)
    });
    let next = q.settle(run, restart)?;
    run.setup_busy = false;
    run.checkout_busy = false;
    setup::settle(db, id, run, restart)?;
    if run.handoff.is_some() && !run.delivered && run.phase != Phase::Unknown {
        run.preparation_input = true;
    }
    if !run.files.is_empty()
        && !run.delivered
        && (matches!(run.phase, Phase::Failed | Phase::Stopped)
            || (run.phase == Phase::Interrupted
                && run.opening.is_some()
                && preparing(db, id, run)?))
    {
        run.preparation_input = true;
    }
    if run.context.manual {
        run.preparation_input = false;
    }
    if run.preparation_input {
        if let Some(key) = &run.source {
            run.retry_item_version = q.items.iter().find(|i| &i.id == key).map(|i| i.version);
        } else {
            q.drafts.push(Item::with_files(
                run.id.0.clone(),
                run.prompt.clone(),
                run.files.clone(),
            )?);
            q.version += 1;
        }
    }
    if !run.delivered && !run.context.manual && run.phase != Phase::Unknown {
        db.execute(
            "UPDATE attempts SET evidence='unsent' WHERE owner=?",
            [run.owner],
        )?;
    }
    update(db, id, run, stop)?;
    save(db, id, q)?;
    if let Some(key) = compact
        && run.phase == Phase::Completed
    {
        return launch(db, id, Run::compact(&run.boot, key)).map(Some);
    }
    next.map(|p| start(db, id, &run.boot, p)).transpose()
}
pub(super) fn migrate(db: &Connection) -> anyhow::Result<()> {
    const SQL: &str = include_str!("../../migrations/004.sql");
    let hash = format!("{:x}", Sha256::digest(SQL));
    if db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? == 3 {
        db.execute_batch(SQL)?;
        db.execute("UPDATE task_meta SET queue_hash=?", [&hash])?;
    }
    let saved: String = db.query_row("SELECT queue_hash FROM task_meta", [], |r| r.get(0))?;
    anyhow::ensure!(saved == hash, "队列迁移校验失败");
    Ok(())
}
fn active_threads(db: &Connection) -> Db<Vec<ThreadId>> {
    Ok(db
        .prepare(
            "SELECT id FROM threads WHERE queue IS NOT NULL
        OR id IN (SELECT thread_id FROM runs WHERE blocking=1)",
        )?
        .query_map([], |r| r.get(0).map(ThreadId))?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}
pub(super) fn quiesce(db: &Connection) -> Db<()> {
    for id in active_threads(db)? {
        let mut q = load(db, &id)?;
        let active = current(db, &id)?.filter(|r| r.phase.active());
        if active.is_none() && q.items.is_empty() && q.pending.is_none() {
            continue;
        }
        q.cancel()?;
        q.pause("主机正在停止");
        if let Some(mut run) = active
            && run.phase != Phase::Stopping
            && run.terminal.is_none()
        {
            if matches!(run.phase, Phase::Preparing | Phase::Claimed)
                && run.opening.is_none()
                && !run.setup_busy
                && !run.checkout_busy
                && run.baseline.is_some()
                && run.source.is_none()
                && !run.repair_only
                && run.setup_decision.is_none()
            {
                run.advance(Step::Recover)?;
            } else {
                run.advance(Step::Stop)?;
            }
            if matches!(run.phase, Phase::Stopped | Phase::Interrupted) {
                settle(db, &id, &mut run, &mut q, false, true)?;
                continue;
            }
            update(db, &id, &run, true)?;
        }
        save(db, &id, &mut q)?;
        bump(db)?;
    }
    Ok(())
}
// Revisions are evidence only. The live queue remains the sole scheduling source.
fn revision(db: &Connection, id: &ThreadId, item: &Item) -> Db<()> {
    db.execute(
        "INSERT INTO input_revisions(thread_id,item_id,version,body) VALUES(?,?,?,?)",
        params![id.0, item.id, item.version, json(item)?],
    )?;
    Ok(())
}
pub(super) fn seed_revisions(db: &Connection) -> Db<()> {
    for id in active_threads(db)? {
        let mut q = load(db, &id)?;
        for item in &q.items {
            revision(db, &id, item)?;
        }
        // v15 could already have settled a stopping, never-dispatched input as unknown.
        if let Some(mut run) = current(db, &id)?
            && run.phase == Phase::Unknown
            && run.steers.is_empty()
            && !run.preparation_input
            && run.source.as_ref().is_none_or(|key| {
                q.items.iter().any(|i| {
                    i.frozen && i.id == *key && i.prompt == run.prompt && i.files == run.files
                })
            })
            && matches!(recovery(db, &id, &run)?, Step::RecoverUnsent)
        {
            run.advance(Step::RecoverUnsent)?;
            settle(db, &id, &mut run, &mut q, true, false)?;
        }
    }
    Ok(())
}
pub(super) fn recovery(db: &Connection, id: &ThreadId, run: &Run) -> Db<Step> {
    if matches!(run.phase, Phase::Stopping | Phase::Unknown)
        && run.opening.is_some()
        && !run.delivered
        && run.native.is_none()
        && run.terminal.is_none()
    {
        let unsent = preparing(db, id, run)?;
        return Ok(if unsent {
            Step::RecoverUnsent
        } else {
            Step::RecoverUncertain
        });
    }
    Ok(Step::Recover)
}
pub(super) fn recover(db: &Connection) -> anyhow::Result<()> {
    for id in active_threads(db)? {
        let mut q = load(db, &id)?;
        if let Some(mut run) = current(db, &id)?
            && run.phase.active()
        {
            run.advance(recovery(db, &id, &run)?)?;
            settle(db, &id, &mut run, &mut q, true, false)?;
        } else if !q.items.is_empty() || q.pending.is_some() {
            q.cancel()?;
            q.pause("主机已重启");
            save(db, &id, &mut q)?;
            bump(db)?;
        }
    }
    Ok(())
}
fn target(run: &mut Option<Run>, id: &RunId, expected: &str) -> Result<Run, Fault> {
    run.take()
        .filter(|r| &r.id == id && r.target() == expected && r.terminal.is_none())
        .ok_or(Fault::Stale)
}
pub(super) enum Intent {
    Send(i64, String, Vec<ProjectFile>),
    Stop(i64, RunId, String),
    Control(Operation),
}
pub(super) fn ordinary(intent: &Intent) -> bool {
    use Operation::*;
    matches!(
        intent,
        Intent::Send(..)
            | Intent::Control(
                Enqueue(..)
                    | EnqueueFiles(..)
                    | Steer(..)
                    | Handoff(..)
                    | Replace(_, _, _, Replacement::New(_) | Replacement::WithFiles(..))
            )
    )
}
pub(super) fn apply(
    db: &Connection,
    id: ThreadId,
    boundary: i64,
    cmd: &str,
    boot: &str,
    codex: bool,
    intent: Intent,
) -> Db<Accepted> {
    let (version, raw): (i64, Option<String>) = db
        .query_row(
            "SELECT version,codex FROM threads WHERE id=? AND boundary=?",
            params![id.0, boundary],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or(Fault::Stale)?;
    if raw.is_some() != codex {
        return Err(Fault::Instance.into());
    }
    let config = raw.as_deref().map(decode::<CodexConfig>).transpose()?;
    let intent = match intent {
        Intent::Send(v, p, refs) if p.trim() == "/compact" && refs.is_empty() => {
            Intent::Control(Operation::Compact(v))
        }
        other => other,
    };
    if matches!(
        &intent,
        Intent::Send(..)
            | Intent::Control(
                Operation::Enqueue(..)
                    | Operation::EnqueueFiles(..)
                    | Operation::Resume(..)
                    | Operation::Handoff(..)
            )
    ) {
        cleanup::follow_up(db, &id)?;
    }
    let dispatch = match &intent {
        Intent::Send(..) => true,
        Intent::Control(op) => op.requires_recipient(),
        Intent::Stop(..) => false,
    };
    if dispatch && rewind::needs_session(db, &id)? {
        return Err(Fault::Stale.into());
    }
    if dispatch
        && config
            .as_ref()
            .is_some_and(|c| !c.recipient.as_ref().is_some_and(|r| r.valid_for(boot)))
    {
        return Err(Fault::Instance.into());
    }
    let mut active = current(db, &id)?;
    if dispatch
        && active
            .as_ref()
            .is_some_and(|r| r.handoff.is_some() && !r.delivered)
    {
        return Err(Fault::Busy.into());
    }
    let mut q = load(db, &id)?;
    skills::claim(db, &id, cmd, &intent, &q)?;
    let mut work = None;
    let mut reference = None;
    let mut item = None;
    let mut draft = None;
    let mut draft_scope = None;
    let mut files = vec![];
    let idle = active.is_none();
    let unknown = active
        .as_ref()
        .is_some_and(|r| r.phase == Phase::Unknown || r.uncertain_steer());
    let check = |v| {
        if version == v {
            Ok(())
        } else {
            Err(Fault::Stale)
        }
    };
    let mut immediate = None;
    use Operation::*;
    let activity = matches!(
        &intent,
        Intent::Send(..)
            | Intent::Control(
                Enqueue(..)
                    | EnqueueFiles(..)
                    | Handoff(..)
                    | Change(..)
                    | Resume(..)
                    | Setup(..)
                    | RetryPreparation { .. }
                    | Replace(..)
                    | Steer(..)
            )
    );
    let metadata = matches!(&intent, Intent::Control(Organize { .. }));
    let message = ordinary(&intent);
    let objective: Option<String> = if message {
        db.query_row("SELECT objective FROM threads WHERE id=?", [&id.0], |r| {
            r.get(0)
        })?
    } else {
        None
    };
    let input_for = |prompt, refs| -> Result<Item, Fault> {
        let mut input = Item::with_files(cmd.into(), prompt, refs)?;
        input.objective = objective.clone();
        Ok(input)
    };
    match intent {
        Intent::Control(Goal {
            version: expected,
            objective,
        }) => {
            if config.is_none()
                || objective
                    .as_ref()
                    .is_some_and(|s| s.trim().is_empty() || s.len() > 4096 || s.contains('\0'))
            {
                return Err(Fault::Invalid.into());
            }
            if db.execute("UPDATE threads SET objective=?,goal_version=goal_version+1,version=? WHERE id=? AND goal_version=?",params![objective.as_deref().map(str::trim),bump(db)?,id.0,expected])?!=1{return Err(Fault::Stale.into())}
        }
        Intent::Control(Compact(v)) => {
            check(v)?;
            setup::require_ready(db, &id)?;
            let supported: bool = db.query_row(
                "SELECT coalesce(json_extract(native,'$.can_compact'),0) FROM threads WHERE id=?",
                [&id.0],
                |r| r.get(0),
            )?;
            if !supported {
                return Err(Fault::CompactUnsupported.into());
            }
            if let Some(mut run) = active.take() {
                if run.phase != Phase::Running
                    || run.uncertain_steer()
                    || run.terminal.is_some()
                    || run.context.manual
                    || !run.native.as_ref().is_some_and(|s| s.can_compact)
                {
                    return Err(Fault::Busy.into());
                }
                let key = run
                    .context
                    .scheduled
                    .get_or_insert_with(RunId::fresh)
                    .clone();
                reference = Some(key);
                update(db, &id, &run, false)?;
            } else {
                work = Some(launch(db, &id, Run::compact(boot, RunId::fresh()))?);
            }
        }
        Intent::Control(Rewind {
            version,
            queue,
            run,
        }) => {
            check(version)?;
            q.check(queue)?;
            let old = rewind::apply(db, &id, &run)?;
            // Capture the committed scope. HTTP and the board stream may arrive in either order.
            draft_scope = Some(db.query_row(
                "SELECT history_version,goal_version FROM threads WHERE id=?",
                [&id.0],
                |row| {
                    Ok(DraftScope {
                        instance: config.as_ref().and_then(|c| c.instance.clone()),
                        model: config.as_ref().map(|c| c.model.clone()),
                        history: row.get(0)?,
                        goal: row.get(1)?,
                    })
                },
            )?);
            draft = Some(old.prompt);
            files = old.files;
        }
        Intent::Control(Handoff(h)) => {
            work = Some(handoff::accept(db, &id, boot, cmd, *h)?);
        }
        Intent::Control(RevokeHandoff { instance, version }) => {
            check(version)?;
            if active
                .as_ref()
                .is_some_and(|r| r.handoff.is_some() && !r.delivered)
            {
                return Err(Fault::Busy.into());
            }
            handoff::revoke(db, &id, &instance)?;
        }
        Intent::Control(Organize {
            revision,
            field,
            value,
        }) => {
            activity::organize(db, &id, revision, &field, &value)?;
        }
        Intent::Control(Settle {
            version,
            queue,
            revision,
        }) => {
            check(version)?;
            q.check(queue)?;
            activity::settle(db, &id, revision)?;
        }
        Intent::Control(ChangeModel {
            version: v,
            queue,
            model,
            verified,
        }) => {
            check(v)?;
            q.check(queue)?;
            if !idle || !q.items.is_empty() || q.pending.is_some() {
                return Err(Fault::Busy.into());
            }
            let mut cfg = config.ok_or(Fault::Instance)?;
            if verified.as_ref() != Some(&cfg) || model == cfg.model {
                return Err(Fault::Stale.into());
            }
            let old = json(&cfg)?;
            cfg.model = model;
            let new = json(&cfg)?;
            db.execute(
                "UPDATE threads SET codex=?,version=?,boundary=boundary+1 WHERE id=?",
                params![new, bump(db)?, id.0],
            )?;
            db.execute(
                "UPDATE handoff_routes SET config=? WHERE thread_id=? AND instance=? AND config=?",
                params![new, id.0, cfg.name(), old],
            )?;
        }
        Intent::Control(ConfirmRecipient(recipient, v, qv)) => {
            check(v)?;
            q.check(qv)?;
            if !idle || q.pending.is_some() || (!q.items.is_empty() && q.paused.is_none()) {
                return Err(Fault::Stale.into());
            }
            let mut config = config.ok_or(Fault::Instance)?;
            config.confirm(recipient, boot)?;
            if db.execute(
                "UPDATE threads SET codex=?,version=? WHERE id=? AND version=?",
                params![json(&config)?, bump(db)?, id.0, v],
            )? != 1
            {
                return Err(Fault::Stale.into());
            }
        }
        Intent::Send(v, prompt, refs) => {
            check(v)?;
            setup::require_ready(db, &id)?;
            if unknown {
                return Err(Fault::Unresolved.into());
            }
            let compacting = active
                .as_ref()
                .is_some_and(|r| r.context.manual && r.phase.active());
            if !idle && !compacting {
                return Err(Fault::Busy.into());
            }
            let input = input_for(prompt, refs)?;
            if compacting || q.paused.is_none() && !q.items.is_empty() {
                q.push(input);
                item = Some(cmd.to_owned());
            } else {
                immediate = Some(Pending {
                    item: input,
                    queued: false,
                });
            }
        }
        Intent::Control(EnqueueFiles(prompt, refs)) => {
            q.push(input_for(prompt, refs)?);
            item = Some(cmd.to_owned())
        }
        Intent::Control(Enqueue(prompt)) => {
            q.push(input_for(prompt, vec![])?);
            item = Some(cmd.to_owned())
        }
        Intent::Control(Change(sel, action)) => {
            if matches!(action, lumo_domain::Change::Start) {
                setup::require_ready(db, &id)?;
            }
            let edit = matches!(
                action,
                lumo_domain::Change::Edit(..)
                    | lumo_domain::Change::EditFiles(..)
                    | lumo_domain::Change::EditReferences(..)
                    | lumo_domain::Change::EditAttachments(..)
            );
            immediate = q.change(&sel, action)?;
            if edit {
                revision(
                    db,
                    &id,
                    q.items
                        .iter()
                        .find(|i| i.id == sel.id)
                        .ok_or(Fault::Stale)?,
                )?;
            }
            if immediate.is_some() && !idle {
                return Err(Fault::Busy.into());
            }
        }
        Intent::Control(Pause(v)) => {
            q.check(v)?;
            if q.paused.is_some() {
                return Err(Fault::Stale.into());
            }
            q.pause("手动暂停")
        }
        Intent::Control(Release(v)) => {
            q.check(v)?;
            setup::require_ready(db, &id)?;
            if unknown {
                return Err(Fault::Unresolved.into());
            }
            if q.paused.is_none()
                || active
                    .as_ref()
                    .is_some_and(|r| r.phase == Phase::Stopping || r.repair_only || r.setup_busy)
                || q.pending.is_some()
            {
                return Err(Fault::Stale.into());
            }
            q.paused = None;
            q.version += 1;
        }
        Intent::Control(CancelPending(key, v)) => {
            q.check(v)?;
            if q.pending.as_ref().is_none_or(|p| p.item.id != key) {
                return Err(Fault::Stale.into());
            }
            q.cancel()?
        }
        Intent::Control(Take(key, v)) => {
            let restored = q.take(&key, v)?;
            if !restored.files.is_empty() {
                return Err(Fault::Stale.into());
            }
            draft = Some(restored.prompt);
        }
        Intent::Control(TakeFiles(key, v)) => {
            let restored = q.take(&key, v)?;
            if restored
                .files
                .iter()
                .any(|f| f.diff.is_some() || f.attachment.is_some())
            {
                return Err(Fault::Stale.into());
            }
            draft = Some(restored.prompt);
            files = restored.files;
        }
        Intent::Control(TakeReferences(key, v)) => {
            let restored = q.take(&key, v)?;
            if restored.files.iter().any(|f| f.attachment.is_some()) {
                return Err(Fault::Stale.into());
            }
            draft = Some(restored.prompt);
            files = restored.files;
        }
        Intent::Control(TakeAttachments(key, v)) => {
            let restored = q.take(&key, v)?;
            draft = Some(restored.prompt);
            files = restored.files;
        }
        Intent::Control(Setup(decision, v)) => {
            check(v)?;
            if !idle || q.paused.is_none() {
                return Err(Fault::Stale.into());
            }
            setup::decision(db, &id, &decision)?;
            let mut r = Run::new(
                boot.into(),
                if decision.skip {
                    "跳过初始化"
                } else {
                    "重试初始化"
                }
                .into(),
            );
            r.setup_decision = Some(decision);
            r.repair_only = true;
            work = Some(launch(db, &id, r)?);
        }
        Intent::Control(RetryPreparation {
            run,
            version,
            queue,
            local,
        }) => {
            check(version)?;
            q.check(queue)?;
            if !idle {
                return Err(Fault::Busy.into());
            }
            work = Some(repair(db, &id, boot, &mut q, run, local)?);
        }
        Intent::Control(Resume(r, v)) => {
            check(v)?;
            setup::require_ready(db, &id)?;
            if !idle {
                return Err(Fault::Busy.into());
            }
            work = Some(resume(db, &id, boot, r)?);
        }
        Intent::Control(Steer(r, t, prompt)) => {
            setup::require_ready(db, &id)?;
            let mut run = target(&mut active, &r, &t)?;
            if run.phase != Phase::Running {
                return Err(Fault::Stale.into());
            }
            let input = input_for(prompt, vec![])?;
            item = Some(cmd.into());
            if run.steerable() {
                if run.steers.len() >= 128 {
                    return Err(Fault::Busy.into());
                }
                run.steers.push(crate::tasks::Steer {
                    item: input,
                    state: SteerState::Waiting,
                });
                reference = Some(r);
                update(db, &id, &run, false)?;
            } else {
                q.push(input)
            }
        }
        action @ (Intent::Stop(..) | Intent::Control(Replace(..))) => {
            let (v, r, t, input) = match action {
                Intent::Stop(v, r, t) => (v, r, t, None),
                Intent::Control(Replace(r, t, v, p)) => (v, r, t, Some(p)),
                _ => unreachable!(),
            };
            check(v)?;
            let mut run = target(&mut active, &r, &t)?;
            if let Some(p) = input {
                setup::require_ready(db, &id)?;
                if run.context.manual || run.repair_only || run.setup_busy {
                    return Err(Fault::Stale.into());
                }
                if unknown {
                    return Err(Fault::Unresolved.into());
                }
                q.reserve(cmd.into(), p)?;
                if let Some(pending) = q.pending.as_mut().filter(|p| !p.queued) {
                    pending.item.objective = objective;
                }
                item = q.pending.as_ref().map(|p| p.item.id.clone());
            }
            q.pause("已请求停止");
            run.advance(Step::Stop)?;
            reference = Some(r);
            if run.phase == Phase::Stopped {
                work = settle(db, &id, &mut run, &mut q, false, true)?
            } else {
                update(db, &id, &run, true)?;
            }
        }
    }
    if draft.is_some() {
        skills::restore(db, &id, &mut files)?;
    }
    if message {
        db.execute(
            "UPDATE threads SET archived=0,library_version=library_version+1 WHERE id=?",
            [&id.0],
        )?;
    }
    if activity {
        activity::touch(db, &id)?;
    }
    if let Some(input) = q.items.iter().find(|i| i.id == cmd) {
        revision(db, &id, input)?;
    }
    if let Some(p) = immediate {
        work = Some(start(db, &id, boot, p)?);
    }
    if !metadata {
        save(db, &id, &mut q)?;
    }
    let cursor = bump(db)?;
    let run = reference.or_else(|| work.as_ref().map(|w| w.run.id.clone()));
    Ok(Accepted {
        fresh: true,
        receipt: Receipt {
            draft_scope,
            request: cmd.into(),
            thread: id,
            run,
            cursor,
            item,
            draft,
            files,
        },
        work,
    })
}

pub(super) fn advance(db: &Connection, work: &Work, run: &mut Run, step: Step) -> Db<i64> {
    let id = &work.thread;
    let progress = matches!(
        step,
        Step::Observe(_) | Step::Native(NativeEvent::Progress { .. })
    );
    let step_kind = if let Step::Native(NativeEvent::Terminal(phase)) = &step {
        Some(*phase)
    } else {
        None
    };
    let bind = matches!(step, Step::Native(NativeEvent::Started(_)));
    let started = bind || matches!(step, Step::Started);
    let steer = if let Step::Native(NativeEvent::Steer(key, state)) = &step {
        Some((key.clone(), *state))
    } else {
        None
    };
    if let Step::Native(NativeEvent::ClaimOpening(previous)) = &step
        && (work.codex.is_none() || previous.as_ref() != work.previous.as_ref().map(|s| &s.thread))
    {
        return Err(Fault::Stale.into());
    }
    if matches!(step, Step::Mark(_)) && work.codex.is_some() && run.opening.is_none() {
        return Err(Fault::Stale.into());
    }
    if matches!(
        step,
        Step::Claim
            | Step::Mark(_)
            | Step::Native(NativeEvent::ClaimOpening(_) | NativeEvent::MarkOpening(_))
    ) || matches!(steer, Some((_, SteerState::Claimed | SteerState::Sending)))
    {
        setup::check_access(db, &work.workspace)?;
    }
    if matches!(step, Step::Claim) {
        db.execute(
            "UPDATE attempts SET workspace=? WHERE owner=?",
            params![json(&work.workspace)?, run.owner],
        )?;
    }
    if matches!(step, Step::Mark(_)) {
        if let Some(old) = run.resume_from
            && later_dispatch(db, id, old)?
        {
            return Err(Fault::Stale.into());
        }
        db.execute(
            "UPDATE attempts SET effect=?,evidence='marked' WHERE owner=?",
            params![run.effect.as_ref().map(|e| &e.0), run.owner],
        )?;
    }
    let opening = matches!(
        step,
        Step::Native(NativeEvent::ClaimOpening(Some(_)) | NativeEvent::Opened(..))
    );
    run.advance(step)?;
    if opening {
        sessions::reserve(db, work, run)?;
    }
    if run.context.manual
        && matches!(
            step_kind,
            Some(Phase::Completed | Phase::Stopped | Phase::Failed)
        )
    {
        let session = run.native.as_ref().ok_or(Fault::Stale)?;
        let cfg = work.codex.as_ref().ok_or(Fault::Instance)?;
        if work
            .previous
            .as_ref()
            .is_none_or(|s| s.thread != session.thread)
        {
            return Err(Fault::Stale.into());
        }
        db.execute(
            "UPDATE threads SET native=? WHERE id=?",
            params![json(session)?, id.0],
        )?;
        db.execute(
            "UPDATE handoff_routes SET native=? WHERE thread_id=? AND instance=?",
            params![json(session)?, id.0, cfg.name()],
        )?;
    }
    if bind && !run.context.manual {
        handoff::bind(db, work, run)?;
    }
    if started && !run.context.manual {
        run.delivered = true;
        db.execute(
            "UPDATE attempts SET evidence='started' WHERE owner=?",
            [run.owner],
        )?;
        if let Some(source) = &run.source {
            let mut q = load(db, id)?;
            q.release_item(source, true)?;
            save(db, id, &mut q)?;
        }
    }
    if matches!(
        step_kind,
        Some(Phase::Completed | Phase::Failed | Phase::Unknown)
    ) {
        let mut q = load(db, id)?;
        if q.pending.is_some() {
            q.cancel()?;
            save(db, id, &mut q)?;
        }
    }
    if matches!(steer, Some((_, SteerState::Unknown))) {
        run.context.scheduled = None;
        let mut q = load(db, id)?;
        q.cancel()?;
        q.pause("追加结果待核实");
        save(db, id, &mut q)?;
    }
    if let Some((key, state)) = steer
        && matches!(state, SteerState::Queued | SteerState::Rejected)
    {
        let mut q = load(db, id)?;
        let input = run
            .steers
            .iter()
            .find(|s| s.item.id == key)
            .ok_or(Fault::Stale)?
            .item
            .clone();
        if state == SteerState::Queued {
            revision(db, id, &input)?;
            q.push(input)
        } else {
            q.drafts.push(input);
            q.version += 1
        }
        save(db, id, &mut q)?;
    }
    if progress {
        db.execute(
            "UPDATE runs SET state=? WHERE id=?",
            params![json(run)?, run.id.0],
        )?;
        bump(db)
    } else {
        update(db, id, run, false)
    }
}
