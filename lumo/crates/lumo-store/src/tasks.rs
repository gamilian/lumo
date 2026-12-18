mod activity;
pub(super) mod admission;
pub(super) mod cards;
mod cleanup;
mod commits;
mod control;
mod feishu;
mod fork;
mod handoff;
mod imports;
mod links;
mod rewind;
mod sessions;
mod setup;
mod skills;
mod stages;
mod terminals;
#[cfg(test)]
mod tests;
use crate::{Error, Store};
use lumo_domain::*;
use lumo_ports::Journal;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use sha2::{Digest, Sha256};
use tokio::sync::watch;

const SQL: &str = include_str!("../migrations/002.sql");
type Db<T> = Result<T, Error>;
fn json<T: serde::Serialize>(value: &T) -> Db<String> {
    serde_json::to_string(value).map_err(|_| Error::Unavailable)
}
fn decode<T: serde::de::DeserializeOwned>(s: &str) -> Db<T> {
    serde_json::from_str(s).map_err(|_| Error::Unavailable)
}
fn digest(cmd: &Command) -> Db<String> {
    Ok(format!("{:x}", Sha256::digest(json(cmd)?)))
}
fn fault(e: Error) -> Fault {
    match e {
        Error::Task(f) => f,
        Error::Reused => Fault::Reused,
        Error::Conflict => Fault::SetupVersion,
        _ => Fault::Storage,
    }
}

pub(super) fn migrate_and_recover(db: &Connection) -> anyhow::Result<()> {
    let hash = format!("{:x}", Sha256::digest(SQL));
    if db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? == 1 {
        db.execute_batch(SQL)?;
        db.execute(
            "INSERT INTO task_meta(singleton,schema_hash) VALUES(1,?)",
            [&hash],
        )?;
    }
    let existing: String = db.query_row(
        "SELECT schema_hash FROM task_meta WHERE singleton=1",
        [],
        |r| r.get(0),
    )?;
    anyhow::ensure!(existing == hash, "任务数据库迁移校验失败");
    const NATIVE: &str = include_str!("../migrations/003.sql");
    let hash = format!("{:x}", Sha256::digest(NATIVE));
    if db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? == 2 {
        db.execute_batch(NATIVE)?;
        db.execute("UPDATE task_meta SET native_hash=?", [&hash])?;
    }
    let saved: String = db.query_row("SELECT native_hash FROM task_meta", [], |r| r.get(0))?;
    anyhow::ensure!(hash == saved, "原生会话迁移校验失败");
    control::migrate(db)?;
    const CHECKOUT: &str = include_str!("../migrations/005.sql");
    let hash = format!("{:x}", Sha256::digest(CHECKOUT));
    if db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? == 4 {
        db.execute_batch(CHECKOUT)?;
        db.execute("UPDATE task_meta SET checkout_hash=?", [&hash])?;
    }
    let saved: String = db.query_row("SELECT checkout_hash FROM task_meta", [], |r| r.get(0))?;
    anyhow::ensure!(hash == saved, "工作树迁移校验失败");
    setup::migrate(db)?;
    const FILES: &str = include_str!("../migrations/007.sql");
    let hash = format!("{:x}", Sha256::digest(FILES));
    if db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? == 6 {
        db.execute_batch(FILES)?;
        db.execute("UPDATE task_meta SET files_hash=?", [&hash])?;
    }
    let saved: String = db.query_row("SELECT files_hash FROM task_meta", [], |r| r.get(0))?;
    anyhow::ensure!(saved == hash, "文件引用迁移校验失败");
    const RANGES: &str = include_str!("../migrations/008.sql");
    let hash = format!("{:x}", Sha256::digest(RANGES));
    if db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? == 7 {
        db.execute_batch(RANGES)?;
        db.execute("UPDATE task_meta SET ranges_hash=?", [&hash])?;
    }
    let saved: String = db.query_row("SELECT ranges_hash FROM task_meta", [], |r| r.get(0))?;
    anyhow::ensure!(saved == hash, "差异引用迁移校验失败");
    commits::migrate(db)?;
    const CLOSURES: &str = include_str!("../migrations/010.sql");
    let hash = format!("{:x}", Sha256::digest(CLOSURES));
    if db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? == 9 {
        db.execute_batch(CLOSURES)?;
        db.execute("UPDATE task_meta SET closures_hash=?", [&hash])?;
    }
    let saved: String = db.query_row("SELECT closures_hash FROM task_meta", [], |r| r.get(0))?;
    anyhow::ensure!(saved == hash, "请求关闭迁移校验失败");
    const GUARD: &str = include_str!("../migrations/011.sql");
    let hash = format!("{:x}", Sha256::digest(GUARD));
    if db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? == 10 {
        db.execute_batch(GUARD)?;
        db.execute("UPDATE task_meta SET native_guard_hash=?", [&hash])?;
    }
    let saved: String =
        db.query_row("SELECT native_guard_hash FROM task_meta", [], |r| r.get(0))?;
    anyhow::ensure!(saved == hash, "原生会话保护迁移校验失败");
    const PROVIDER: &str = include_str!("../migrations/012.sql");
    let hash = format!("{:x}", Sha256::digest(PROVIDER));
    if db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? == 11 {
        db.execute_batch(PROVIDER)?;
        db.execute("UPDATE task_meta SET provider_hash=?", [&hash])?;
    }
    let saved: String = db.query_row("SELECT provider_hash FROM task_meta", [], |r| r.get(0))?;
    anyhow::ensure!(saved == hash, "服务商保护迁移校验失败");
    stages::migrate(db)?;
    const ATTACHMENTS: &str = include_str!("../migrations/015.sql");
    let hash = format!("{:x}", Sha256::digest(ATTACHMENTS));
    if db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? == 14 {
        db.execute_batch(ATTACHMENTS)?;
        db.execute("UPDATE task_meta SET attachments_hash=?", [&hash])?;
    }
    let saved: String = db.query_row("SELECT attachments_hash FROM task_meta", [], |r| r.get(0))?;
    anyhow::ensure!(saved == hash, "附件迁移校验失败");
    const REVISIONS: &str = include_str!("../migrations/016.sql");
    let hash = format!("{:x}", Sha256::digest(REVISIONS));
    if db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? == 15 {
        db.execute_batch(REVISIONS)?;
        db.execute("UPDATE task_meta SET revisions_hash=?", [&hash])?;
        control::seed_revisions(db)?;
    }
    let saved: String = db.query_row("SELECT revisions_hash FROM task_meta", [], |r| r.get(0))?;
    anyhow::ensure!(saved == hash, "输入修订迁移校验失败");
    db.execute(
        "UPDATE terminals SET state='unknown' WHERE state='live'",
        [],
    )?;
    activity::migrate(db)?;
    cleanup::migrate(db)?;
    crate::defaults::migrate(db)?;
    feishu::migrate(db)?;
    links::migrate(db)?;
    crate::connection::migrate(db)?;
    admission::migrate(db)?;
    crate::replies::migrate(db)?;
    cards::migrate(db)?;
    control::recover(db)?;
    activity::sweep(db)?;
    Ok(())
}
pub(super) fn cursor(db: &Connection) -> rusqlite::Result<i64> {
    db.query_row("SELECT cursor FROM task_meta", [], |row| row.get(0))
}
fn bump(db: &Connection) -> Db<i64> {
    Ok(db.query_row(
        "UPDATE task_meta SET cursor=cursor+1 RETURNING cursor",
        [],
        |r| r.get(0),
    )?)
}
fn closed(db: &Connection, id: &str) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM closed_requests WHERE request_id=?)",
        [id],
        |row| row.get(0),
    )
}
pub(super) fn require_open(db: &Connection, id: &str) -> Db<()> {
    if closed(db, id)? {
        return Err(Fault::Closed.into());
    }
    Ok(())
}
pub(super) fn has_receipt(db: &Connection, id: &str) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM task_receipts WHERE request_id=?1 UNION ALL SELECT 1 FROM feishu_pending WHERE request_id=?1 UNION ALL SELECT 1 FROM feishu_controls WHERE request_id=?1 UNION ALL SELECT 1 FROM replay_link_receipts WHERE request_id=?1 UNION ALL SELECT 1 FROM replay_inbox WHERE request_id=?1 UNION ALL SELECT 1 FROM defaults_receipts WHERE request_id=?1 UNION ALL SELECT 1 FROM setup_receipts WHERE request_id=?1 UNION ALL SELECT 1 FROM checkout_edits WHERE request_id=?1 UNION ALL SELECT 1 FROM git_commits WHERE request_id=?1 UNION ALL SELECT 1 FROM cleanups WHERE request_id=?1 UNION ALL SELECT 1 FROM terminals WHERE id=?1 UNION ALL SELECT 1 FROM closed_requests WHERE request_id=?1)",
        [id],
        |row| row.get(0),
    )
}
fn lookup(db: &Connection, id: &str, cmd: Option<&Command>) -> Db<Option<Receipt>> {
    let row = db
        .query_row(
            "SELECT digest,receipt FROM task_receipts WHERE request_id=?",
            [id],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()?;
    if let Some((hash, receipt)) = row {
        if let Some(cmd) = cmd
            && digest(cmd)? != hash
        {
            return Err(Fault::Reused.into());
        }
        return Ok(Some(decode(&receipt)?));
    }
    require_open(db, id)?;
    if cmd.is_some() && (crate::lookup(db, id)?.is_some() || has_receipt(db, id)?) {
        return Err(Fault::Reused.into());
    }
    Ok(None)
}
fn current(db: &Connection, id: &ThreadId) -> Db<Option<Run>> {
    let row = db
        .query_row(
            "SELECT state FROM runs WHERE thread_id=? AND blocking=1",
            [&id.0],
            |r| r.get::<_, String>(0),
        )
        .optional()?;
    row.map(|s| decode(&s)).transpose()
}
fn update(db: &Connection, id: &ThreadId, run: &Run, stop: bool) -> Db<i64> {
    let cursor = bump(db)?;
    if db.execute(
        "UPDATE runs SET state=?,blocking=? WHERE id=? AND thread_id=? AND blocking=1",
        params![json(run)?, run.phase.blocks(), run.id.0, id.0],
    )? != 1
    {
        return Err(Fault::Stale.into());
    }
    db.execute(
        "UPDATE threads SET version=?,boundary=boundary+? WHERE id=?",
        params![cursor, stop, id.0],
    )?;
    Ok(cursor)
}
fn verify_owner(db: &Connection, work: &Work, boot: &str) -> Db<Run> {
    let run = current(db, &work.thread)?.ok_or(Fault::Stale)?;
    if run.boot != boot
        || run.id != work.run.id
        || run.prep != work.run.prep
        || run.attempt != work.run.attempt
        || run.effect != work.run.effect
    {
        return Err(Fault::Stale.into());
    }
    Ok(run)
}
fn accept(
    db: &mut Connection,
    cmd: Command,
    boot: &str,
    creation: Option<(ThreadId, Workspace)>,
    codex: bool,
) -> Db<Accepted> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if let Some(receipt) = lookup(&tx, &cmd.id, Some(&cmd))? {
        return Ok(Accepted {
            fresh: false,
            receipt,
            work: None,
        });
    }
    if cmd.boot != boot {
        return Err(Fault::Stale.into());
    }
    let hash = digest(&cmd)?;
    let mut work = None;
    let mut item = None;
    let mut draft = None;
    let mut draft_scope = None;
    let mut files = vec![];
    let config = match &cmd.action {
        Action::CreateCodex { config, .. }
        | Action::CreateGit {
            config: Some(config),
            ..
        } => Some(json(config)?),
        _ => None,
    };
    let (thread, run, cursor) = match cmd.action {
        Action::ImportHistory(req) => {
            if !codex {
                return Err(Fault::Instance.into());
            }
            let (id, ws) = creation.ok_or(Fault::Workspace)?;
            (imports::accept(&tx, id, ws, *req)?, None, cursor(&tx)?)
        }
        Action::Fork(request) => {
            let (child, ws) = creation.ok_or(Fault::Workspace)?;
            work = fork::accept(&tx, &child, ws, request, boot, codex)?;
            (child, work.as_ref().map(|w| w.run.id.clone()), cursor(&tx)?)
        }
        create
        @ (Action::Create { .. } | Action::CreateCodex { .. } | Action::CreateGit { .. }) => {
            let project = match create {
                Action::CreateGit { project, .. } => Some(project),
                Action::Create { project } | Action::CreateCodex { project, .. } => project,
                _ => unreachable!(),
            };
            if config.is_some() != codex {
                return Err(Fault::Instance.into());
            }
            let (thread, ws) = creation.ok_or(Fault::Workspace)?;
            setup::check_access(&tx, &ws)?;
            cleanup::verify_share(&tx, &ws)?;
            if let Some(path) = &project
                && (ws.project_path().to_str() != Some(path)
                    || !tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM projects WHERE path=?)",
                        [path],
                        |r| r.get::<_, bool>(0),
                    )?)
            {
                return Err(Fault::Workspace.into());
            }
            let c = bump(&tx)?;
            tx.execute(
                "INSERT INTO threads(id,project,workspace,version,codex) VALUES(?,?,?,?,?)",
                params![thread.0, project, json(&ws)?, c, config],
            )?;
            (thread, None, c)
        }
        action @ (Action::Send { .. } | Action::Stop { .. } | Action::Control { .. }) => {
            use control::Intent;
            let (id, boundary, intent) = match action {
                Action::Send {
                    thread,
                    version,
                    boundary,
                    prompt,
                    files,
                } => (thread, boundary, Intent::Send(version, prompt, files)),
                Action::Stop {
                    thread,
                    version,
                    boundary,
                    run,
                    target,
                } => (thread, boundary, Intent::Stop(version, run, target)),
                Action::Control {
                    thread,
                    boundary,
                    operation,
                } => (thread, boundary, Intent::Control(operation)),
                _ => unreachable!(),
            };
            if control::ordinary(&intent) {
                let goal_version: i64 = tx
                    .query_row(
                        "SELECT goal_version FROM threads WHERE id=?",
                        [&id.0],
                        |r| r.get(0),
                    )
                    .optional()?
                    .ok_or(Fault::Stale)?;
                if cmd.goal_version.unwrap_or(0) != goal_version {
                    return Err(Fault::Stale.into());
                }
            }
            let result = control::apply(&tx, id, boundary, &cmd.id, boot, codex, intent)?;
            work = result.work;
            let r = result.receipt;
            item = r.item;
            draft = r.draft;
            draft_scope = r.draft_scope;
            files = r.files;
            (r.thread, r.run, r.cursor)
        }
        Action::Decide {
            thread,
            run,
            target,
            key,
            decision,
        } => {
            let mut active = current(&tx, &thread)?.ok_or(Fault::Stale)?;
            if active.id != run || active.target() != target || active.boot != boot {
                return Err(Fault::Stale.into());
            }
            active.decide(&key, decision)?;
            let c = update(&tx, &thread, &active, false)?;
            (thread, Some(run), c)
        }
    };
    let receipt = Receipt {
        draft_scope,
        request: cmd.id,
        files,
        item,
        draft,
        thread,
        run,
        cursor,
    };
    tx.execute(
        "INSERT INTO task_receipts VALUES(?,?,?)",
        params![receipt.request, hash, json(&receipt)?],
    )?;
    tx.commit()?;
    Ok(Accepted {
        fresh: true,
        receipt,
        work,
    })
}
fn read_snapshot(db: &Connection) -> Db<Snapshot> {
    // The owner thread executes this entire read without interleaved writes.
    let mut threads = Vec::new();
    let mut stmt = db.prepare(
        "SELECT t.id,t.project,t.workspace,t.boundary,t.version,t.codex,a.revision,a.last_ms,a.settled_ms,a.blocked,(SELECT scope FROM replay_bindings WHERE thread_id=t.id),(SELECT scope FROM feishu_scopes WHERE thread_id=t.id),t.title,t.pinned,t.archived,t.library_version,t.history_version,t.needs_session,(SELECT origin FROM forks WHERE thread_id=t.id),coalesce(json_extract(t.native,'$.can_compact'),0),t.objective,t.goal_version FROM threads t JOIN thread_status a ON t.id=a.thread_id ORDER BY t.version DESC",
    )?;
    let mut recent =
        db.prepare("SELECT state FROM runs WHERE thread_id=? AND removed_in IS NULL ORDER BY seq DESC LIMIT 30")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let id = ThreadId(row.get(0)?);
        let mut runs = Vec::new();
        let mut history = recent.query([&id.0])?;
        while let Some(item) = history.next()? {
            let mut run: Run = decode(&item.get::<_, String>(0)?)?;
            run.resumable = control::eligible(db, &id, &run)?;
            runs.push(run)
        }
        runs.reverse();
        let queue = control::load(db, &id)?;
        let workspace: Workspace = decode(&row.get::<_, String>(2)?)?;
        if let Some(r) = runs.last_mut() {
            r.retryable = r.preparation_input
                && queue.retryable(r)
                && workspace.git.as_ref().is_some_and(|g| {
                    g.repositories
                        .iter()
                        .find(|r| r.checkout.is_none())
                        .is_some_and(|r| r.base.is_none() && r.failure.is_some())
                });
        }
        threads.push(Thread {
            imported: imports::history(db, &id)?,
            can_compact: row.get(19)?,
            objective: row.get(20)?,
            goal_version: row.get(21)?,
            fork: row
                .get::<_, Option<String>>(18)?
                .as_deref()
                .map(decode)
                .transpose()?,
            history_version: row.get(16)?,
            needs_session: row.get(17)?,
            grants: handoff::grants(db, &id)?,
            title: row.get(12)?,
            pinned: row.get(13)?,
            archived: row.get(14)?,
            library_version: row.get(15)?,
            replay_scope: row.get(10)?,
            live_scope: row.get(11)?,
            settlement: Settlement {
                revision: row.get(6)?,
                last_ms: row.get(7)?,
                settled_ms: row.get(8)?,
                blocked: row.get(9)?,
            },
            workspace_restricted: setup::restricted(db, &workspace)?,
            queue,
            id,
            project: row.get(1)?,
            workspace,
            boundary: row.get(3)?,
            version: row.get(4)?,
            codex: row
                .get::<_, Option<String>>(5)?
                .as_deref()
                .map(decode)
                .transpose()?,
            runs,
        });
    }
    Ok(Snapshot {
        cursor: cursor(db)?,
        threads,
    })
}
impl Journal for Store {
    async fn native_owners(
        &self,
        instance: String,
    ) -> Result<Vec<(String, Option<ThreadId>)>, Fault> {
        self.call(move |db| imports::owners(db, &instance))
            .await
            .map_err(fault)
    }
    async fn replay_links(&self) -> Result<ReplayLinks, Fault> {
        let started = self.started;
        self.call(move |db| links::list(db, started))
            .await
            .map_err(fault)
    }
    async fn replay_code(&self, ticket: String) -> Result<String, Fault> {
        let secret = self.link_secret;
        let started = self.started;
        self.call(move |db| links::code(db, started, secret, &ticket))
            .await
            .map_err(fault)
    }
    async fn link_receipt(&self, id: String) -> Result<LinkReceipt, Fault> {
        self.call(move |db| links::receipt(db, &id, None)?.ok_or(Fault::Missing.into()))
            .await
            .map_err(fault)
    }
    async fn update_link(&self, cmd: LinkCommand) -> Result<LinkReceipt, Fault> {
        let boot = self.boot.clone();
        let started = self.started;
        let secret = self.link_secret;
        self.call(move |db| links::apply(db, cmd, &boot, started, secret))
            .await
            .map_err(fault)
    }
    async fn receive_replay(&self, event: FeishuText) -> Result<Received, Fault> {
        let boot = self.boot.clone();
        let started = self.started;
        self.call(move |db| feishu::receive(db, event, &boot, started))
            .await
            .map_err(fault)
    }
    async fn click_card(
        &self,
        generation: String,
        click: CardClick,
    ) -> Result<Option<RunId>, Fault> {
        let boot = self.boot.clone();
        let changes = self.changes.clone();
        let ready = self.ready_connection.clone();
        self.call(move |db| cards::click(db, &generation, click, &boot, &changes, &ready))
            .await
            .map_err(fault)
    }
    async fn inbox(&self, channel: InboxChannel) -> Result<InboxPage, Fault> {
        let ready = self.ready_connection.clone();
        self.call(move |db| feishu::page(db, channel, &ready))
            .await
            .map_err(fault)
    }
    async fn inbox_receipt(&self, channel: InboxChannel, id: String) -> Result<Reviewed, Fault> {
        self.call(move |db| feishu::receipt(db, channel, &id, None)?.ok_or(Fault::Missing.into()))
            .await
            .map_err(fault)
    }
    async fn review_message(
        &self,
        cmd: ReviewMessage,
        creation: Option<(ThreadId, Workspace)>,
    ) -> Result<Reviewed, Fault> {
        let boot = self.boot.clone();
        let changes = self.changes.clone();
        let ready = self.ready_connection.clone();
        self.call(move |db| feishu::review(db, cmd, creation, &boot, &changes, &ready))
            .await
            .map_err(fault)
    }
    async fn trees(&self) -> Result<Vec<ManagedTree>, Fault> {
        self.call(|db| cleanup::trees(db)).await.map_err(fault)
    }
    async fn cleanup_receipt(
        &self,
        id: String,
        req: Option<CleanupRequest>,
    ) -> Result<CleanupRecord, Fault> {
        self.call(move |db| cleanup::lookup(db, &id, req.as_ref())?.ok_or(Fault::Missing.into()))
            .await
            .map_err(fault)
    }
    async fn reserve_cleanup(&self, work: CleanupWork) -> Result<(CleanupRecord, bool), Fault> {
        let boot = self.boot.clone();
        let changes = self.changes.clone();
        self.call(move |db| cleanup::reserve(db, work, &boot, &changes))
            .await
            .map_err(fault)
    }
    async fn change_cleanup(&self, id: String, step: CleanupStep) -> Result<(), Fault> {
        let boot = self.boot.clone();
        let changes = self.changes.clone();
        self.call(move |db| cleanup::transition(db, &id, step, &boot, &changes))
            .await
            .map_err(fault)
    }

    async fn close_request(&self, id: String) -> Result<bool, Fault> {
        self.call(move |db| {
            // Serialized against acceptance. A lost response can be resolved by a receipt lookup.
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if closed(&tx, &id)? {
                return Ok(true);
            }
            if has_receipt(&tx, &id)? || crate::lookup(&tx, &id)?.is_some() {
                return Ok(false);
            }
            tx.execute("INSERT INTO closed_requests(request_id) VALUES(?)", [id])?;
            tx.commit()?;
            Ok(true)
        })
        .await
        .map_err(fault)
    }
    async fn settle_idle(&self) -> Result<(), Fault> {
        let changes = self.changes.clone();
        self.call(move |db| {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let changed = activity::sweep(&tx)?;
            let position = cursor(&tx)?;
            tx.commit()?;
            if changed {
                changes.send_replace(position);
            }
            Ok(())
        })
        .await
        .map_err(fault)
    }
    async fn quiesce(&self) -> Result<(), Fault> {
        let changes = self.changes.clone();
        self.call(move |db| {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            control::quiesce(&tx)?;
            let position = cursor(&tx)?;
            tx.commit()?;
            changes.send_replace(position);
            Ok(())
        })
        .await
        .map_err(fault)
    }
    async fn worker_lost(&self, thread: ThreadId, id: RunId, owner: i64) -> Result<(), Fault> {
        let changes = self.changes.clone();
        let boot = self.boot.clone();
        self.call(move |db| {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let Some(mut run) = current(&tx, &thread)? else {
                return Ok(());
            };
            if run.boot != boot || run.id != id || run.owner != owner || !run.phase.active() {
                return Ok(());
            }
            let mut q = control::load(&tx, &thread)?;
            run.advance(control::recovery(&tx, &thread, &run)?)?;
            control::settle(&tx, &thread, &mut run, &mut q, true, false)?;
            q.pause("执行器中断，请核实任务和工作区状态");
            control::save(&tx, &thread, &mut q)?;
            let position = cursor(&tx)?;
            tx.commit()?;
            changes.send_replace(position);
            Ok(())
        })
        .await
        .map_err(fault)
    }
    async fn edit_receipt(
        &self,
        id: String,
        original: Option<EditRequest>,
    ) -> Result<EditRecord, Fault> {
        self.call(move |db| {
            stages::receipt(db, &id, original.as_ref())?.ok_or(Fault::Missing.into())
        })
        .await
        .map_err(fault)
    }
    async fn latest_edit(
        &self,
        kind: &'static str,
        thread: ThreadId,
        repository: String,
    ) -> Result<Option<EditRecord>, Fault> {
        self.call(move |db| stages::latest(db, kind, &thread, &repository))
            .await
            .map_err(fault)
    }
    async fn accept_edit(&self, work: EditWork, codex: bool) -> Result<(EditRecord, bool), Fault> {
        let changes = self.changes.clone();
        let boot = self.boot.clone();
        self.call(move |db| stages::accept(db, &boot, work, codex, &changes))
            .await
            .map_err(fault)
    }
    async fn transition_edit(&self, id: String, step: EditStep) -> Result<(), Fault> {
        let changes = self.changes.clone();
        let boot = self.boot.clone();
        self.call(move |db| stages::advance(db, &boot, &id, step, &changes))
            .await
            .map_err(fault)
    }
    async fn git_receipt(
        &self,
        id: String,
        original: Option<CommitRequest>,
    ) -> Result<CommitRecord, Fault> {
        self.call(move |db| {
            commits::receipt(db, &id, original.as_ref())?.ok_or(Fault::Missing.into())
        })
        .await
        .map_err(fault)
    }
    async fn latest_commit(
        &self,
        thread: ThreadId,
        repository: String,
    ) -> Result<Option<CommitRecord>, Fault> {
        self.call(move |db| commits::latest(db, &thread, &repository))
            .await
            .map_err(fault)
    }
    async fn accept_commit(
        &self,
        work: CommitWork,
        codex: bool,
    ) -> Result<(CommitRecord, bool), Fault> {
        let changes = self.changes.clone();
        let boot = self.boot.clone();
        self.call(move |db| commits::accept(db, &boot, work, codex, &changes))
            .await
            .map_err(fault)
    }
    async fn transition_commit(&self, id: String, step: CommitStep) -> Result<(), Fault> {
        let changes = self.changes.clone();
        let boot = self.boot.clone();
        self.call(move |db| commits::advance(db, &boot, &id, step, &changes))
            .await
            .map_err(fault)
    }
    async fn attachment_target(&self, thread: ThreadId) -> Result<Option<CodexConfig>, Fault> {
        self.call(move |db| {
            let raw: Option<String> = db
                .query_row("SELECT codex FROM threads WHERE id=?", [&thread.0], |r| {
                    r.get(0)
                })
                .optional()?
                .ok_or(Fault::Missing)?;
            raw.as_deref().map(decode).transpose()
        })
        .await
        .map_err(fault)
    }
    async fn selected_files(
        &self,
        thread: ThreadId,
        selection: Selection,
    ) -> Result<Vec<ProjectFile>, Fault> {
        self.call(move |db| {
            Ok(control::load(db, &thread)?
                .selected_files(&selection)?
                .to_vec())
        })
        .await
        .map_err(fault)
    }
    async fn commit_range(
        &self,
        thread: ThreadId,
        run: RunId,
        repository: String,
    ) -> Result<CommitRange, Fault> {
        self.call(move |db| {
            let state: String = db
                .query_row(
                    "SELECT state FROM runs WHERE id=? AND thread_id=? AND blocking=0",
                    params![run.0, thread.0],
                    |r| r.get(0),
                )
                .optional()?
                .ok_or(Fault::Missing)?;
            let record: Run = decode(&state)?;
            let report = record
                .rounds
                .into_iter()
                .find(|r| r.repository == repository)
                .filter(|r| r.commits.as_ref().is_some_and(|v| !v.is_empty()))
                .ok_or(Fault::Workspace)?;
            let raw: String = db
                .query_row(
                    "SELECT workspace FROM attempts WHERE owner=? AND thread_id=? AND run_id=?
                 AND evidence='started' AND workspace IS NOT NULL",
                    params![record.owner, thread.0, run.0],
                    |r| r.get(0),
                )
                .optional()?
                .ok_or(Fault::Workspace)?;
            let workspace: Workspace = decode(&raw)?;
            let repo = workspace
                .git
                .ok_or(Fault::Workspace)?
                .repositories
                .into_iter()
                .find(|r| r.source.path.to_str() == Some(&repository))
                .ok_or(Fault::Workspace)?;
            Ok(CommitRange {
                run,
                repo,
                before: report.before.ok_or(Fault::Workspace)?.head,
                after: report.after.ok_or(Fault::Workspace)?.head,
            })
        })
        .await
        .map_err(fault)
    }
    async fn workspace(&self, thread: ThreadId) -> Result<Option<Workspace>, Fault> {
        self.call(move |db| {
            let raw: Option<String> = db
                .query_row(
                    "SELECT workspace FROM threads WHERE id=?",
                    [&thread.0],
                    |r| r.get(0),
                )
                .optional()?;
            raw.map(|value| decode(&value)).transpose()
        })
        .await
        .map_err(fault)
    }
    async fn set_workspace(&self, work: Work, updated: Workspace) -> Result<(), Fault> {
        let changes = self.changes.clone();
        let boot = self.boot.clone();
        self.call(move |db| {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let active = verify_owner(&tx, &work, &boot)?;
            let finishing = active.phase == Phase::Stopping
                && (active.setup_busy || active.checkout_busy)
                && updated.git.as_ref().is_some_and(|g| {
                    g.repositories.iter().all(|r| {
                        r.setup.as_ref().is_none_or(|s| {
                            !matches!(s.state, SetupState::Marked | SetupState::Claimed)
                        })
                    })
                });
            if !(active.phase == Phase::Preparing || finishing) {
                return Err(Fault::Stale.into());
            }
            let thread = &work.thread;
            let raw: Option<String> = tx
                .query_row(
                    "SELECT workspace FROM threads WHERE id=?",
                    [&thread.0],
                    |r| r.get(0),
                )
                .optional()?;
            let current: Workspace = decode(raw.as_deref().ok_or(Error::Task(Fault::Stale))?)?;
            setup::leases(&tx, &updated, &active)?;
            if current != work.workspace {
                return Err(Error::Task(Fault::Stale));
            }
            tx.execute(
                "UPDATE threads SET workspace=? WHERE id=?",
                params![json(&updated)?, thread.0],
            )?;
            cleanup::sync_shared(&tx, thread, &updated)?;
            let cursor = bump(&tx)?;
            tx.commit()?;
            changes.send_replace(cursor);
            Ok(())
        })
        .await
        .map_err(fault)
    }
    async fn setup_receipt(&self, id: String, hash: Option<String>) -> Result<Option<i64>, Fault> {
        self.lookup_setup(id, hash).await.map_err(fault)
    }
    async fn configure(
        &self,
        id: String,
        hash: String,
        project: String,
        cfg: SetupConfig,
    ) -> Result<i64, Fault> {
        self.write_setup(id, hash, project, cfg)
            .await
            .map_err(fault)
    }
    async fn setup_for(
        &self,
        project: String,
        source: String,
    ) -> Result<Option<SetupConfig>, Fault> {
        self.call(move |db| setup::get(db, project, source))
            .await
            .map_err(fault)
    }
    async fn project_registered(&self, path: String) -> Result<bool, Fault> {
        self.call(move |db| {
            Ok(db.query_row(
                "SELECT EXISTS(SELECT 1 FROM projects WHERE path=?)",
                [path],
                |r| r.get(0),
            )?)
        })
        .await
        .map_err(fault)
    }
    async fn receipt(&self, id: String, original: Option<Command>) -> Result<Receipt, Fault> {
        self.call(move |db| lookup(db, &id, original.as_ref())?.ok_or(Fault::Missing.into()))
            .await
            .map_err(fault)
    }
    async fn accept(
        &self,
        command: Command,
        creation: Option<(ThreadId, Workspace)>,
        codex: bool,
    ) -> Result<Accepted, Fault> {
        let boot = self.boot.clone();
        let changes = self.changes.clone();
        self.call(move |db| {
            let result = accept(db, command, &boot, creation, codex)?;
            changes.send_if_modified(|v| {
                if *v >= result.receipt.cursor {
                    return false;
                }
                *v = result.receipt.cursor;
                true
            });
            Ok(result)
        })
        .await
        .map_err(fault)
    }
    async fn has_ready(&self, codex: bool) -> Result<bool, Fault> {
        self.call(move |db| Ok(control::ready(db, codex)?.is_some()))
            .await
            .map_err(fault)
    }
    async fn claim_next(&self, codex: bool) -> Result<Option<Work>, Fault> {
        let changes = self.changes.clone();
        let boot = self.boot.clone();
        self.call(move |db| {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let work = control::claim_next(&tx, &boot, codex)?;
            let latest = cursor(&tx)?;
            tx.commit()?;
            changes.send_if_modified(|c| {
                if *c >= latest {
                    return false;
                }
                *c = latest;
                true
            });
            Ok(work)
        })
        .await
        .map_err(fault)
    }
    async fn before_dispatch(&self, work: Work) -> Result<bool, Fault> {
        let boot = self.boot.clone();
        self.call(move |db| {
            let run = verify_owner(db, &work, &boot)?;
            match run.phase {
                Phase::Stopping => Ok(false),
                Phase::Marked => {
                    setup::require_ready(db, &work.thread)?;
                    Ok(true)
                }
                _ => Err(Fault::Stale.into()),
            }
        })
        .await
        .map_err(fault)
    }
    async fn finish(&self, work: Work, completion: Completion) -> Result<Option<Work>, Fault> {
        let changes = self.changes.clone();
        let boot = self.boot.clone();
        self.call(move |db| {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let mut run = verify_owner(&tx, &work, &boot)?;
            let Completion {
                checkpoint,
                outcome,
                writers_uncertain,
            } = completion;
            run.writers_uncertain = writers_uncertain;
            let mut q = control::load(&tx, &work.thread)?;
            if run.phase == Phase::Preparing
                && run.setup_decision.is_none()
                && matches!(outcome, Outcome::Failed(_))
                && work.workspace.git.as_ref().is_some_and(|g| {
                    g.repositories.iter().any(|r| r.removed_head.is_some())
                        || g.shared.is_none()
                            && g.repositories
                                .iter()
                                .find(|r| r.checkout.is_none())
                                .is_some_and(|r| r.base.is_none() && r.failure.is_some())
                })
            {
                run.preparation_input = true;
            }
            if work.previous.as_ref().is_some_and(|s| s.file.is_some())
                && !run.delivered
                && matches!(outcome, Outcome::Failed(_))
                && !run.context.manual
            {
                run.preparation_input = true;
            }
            // The authoritative Run also contains approvals, steers and native
            // progress received since dispatch. Merge only this attempt's report.
            if run.delivered {
                if run.rounds.len() != work.run.rounds.len()
                    || run
                        .rounds
                        .iter()
                        .zip(&work.run.rounds)
                        .any(|(a, b)| a.before != b.before || a.repository != b.repository)
                {
                    return Err(Fault::Stale.into());
                }
                run.rounds = work.run.rounds;
            } else if !matches!(outcome, Outcome::Unknown) {
                run.rounds.clear();
            }
            run.advance(Step::Finish(outcome))?;
            imports::finish(
                &tx,
                &work.thread,
                work.previous.as_ref(),
                &mut run,
                &mut q,
                checkpoint.as_deref(),
            )?;
            crate::replies::stage(&tx, &work.thread, &run)?;
            let next = control::settle(&tx, &work.thread, &mut run, &mut q, false, false)?;
            let position = cursor(&tx)?;
            tx.commit()?;
            changes.send_replace(position);
            Ok(next)
        })
        .await
        .map_err(fault)
    }
    async fn advance(&self, work: Work, step: Step) -> Result<Work, Fault> {
        let changes = self.changes.clone();
        let boot = self.boot.clone();
        self.call(move |db| {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let mut run = verify_owner(&tx, &work, &boot)?;
            let cursor = control::advance(&tx, &work, &mut run, step)?;
            tx.commit()?;
            changes.send_replace(cursor);
            Ok(Work { run, ..work })
        })
        .await
        .map_err(fault)
    }
    async fn fork(&self, point: ForkPoint) -> Result<ForkPlan, Fault> {
        let boot = self.boot.clone();
        self.call(move |db| fork::plan(db, point, &boot))
            .await
            .map_err(fault)
    }
    async fn handoff(
        &self,
        thread: ThreadId,
        target: CodexConfig,
        fresh: bool,
    ) -> Result<HandoffPlan, Fault> {
        let boot = self.boot.clone();
        self.call(move |db| handoff::plan(db, &thread, &target, fresh, &boot))
            .await
            .map_err(fault)
    }
    async fn snapshot(&self) -> Result<Snapshot, Fault> {
        self.call(|db| read_snapshot(db)).await.map_err(fault)
    }
    fn subscribe(&self) -> watch::Receiver<i64> {
        self.changes.subscribe()
    }
}
