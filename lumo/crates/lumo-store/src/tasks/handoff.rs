//! Only a confirmed native start can advance the recipient's position.
use super::*;
const BUDGET: usize = 48 * 1024;
const SCOPE: &str = "visible-text-v1";
fn sensitive(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "bearer ",
        "private key",
        "sk-",
        "ghp_",
        "github_pat_",
        "xoxb-",
        "xoxp-",
        "access_token",
        "refresh_token",
        "authorization:",
        "api_key",
        "apikey",
        "api-key",
        "password",
        "secret",
        "cookie:",
        "密钥",
        "令牌",
        "密码",
    ]
    .iter()
    .any(|m| lower.contains(m))
        || text
            .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '_' | '-' | '+' | '/'))
            .any(|s| s.len() >= 40)
}
fn portable(run: &Run, live: bool) -> Db<Option<String>> {
    if run.context.manual
        || !run.delivered
        || run.repair_only
        || !run.files.is_empty()
        || sensitive(&run.prompt)
        || !(matches!(run.phase, Phase::Completed | Phase::Stopped)
            || live && run.phase == Phase::Running)
    {
        return Ok(None);
    }
    let steers: Vec<_> = run
        .steers
        .iter()
        .filter(|s| s.state == SteerState::Accepted)
        .map(|s| &s.item.prompt)
        .collect();
    if steers.iter().any(|s| sensitive(s)) || run.output.len() > BUDGET || sensitive(&run.output) {
        return Ok(None);
    }
    Ok(Some(json(
        &serde_json::json!({"user":run.prompt,"acceptedFollowups":steers,"assistant":run.output,"stopped":run.phase==Phase::Stopped,"inProgress":run.phase==Phase::Running}),
    )?))
}
pub(super) struct History {
    pub body: String,
    pub included: Vec<RunId>,
    pub omitted: usize,
    pub imports: Option<ImportCounts>,
}
// Reserve the original request and fill remaining space newest first.
pub(super) fn history(
    db: &Connection,
    id: &ThreadId,
    seen: i64,
    through: i64,
    live: bool,
) -> Db<History> {
    let total: i64 = db.query_row(
        "SELECT count(*) FROM runs WHERE removed_in IS NULL AND thread_id=? AND seq>? AND seq<=? AND NOT coalesce(json_extract(state,'$.context.manual'),0)",
        params![id.0, seen, through],
        |r| r.get(0),
    )?;
    let mut stmt=db.prepare("SELECT seq,state FROM runs WHERE removed_in IS NULL AND thread_id=?1 AND seq>?2 AND seq<=?3 AND (
        seq=(SELECT min(seq) FROM runs WHERE removed_in IS NULL AND thread_id=?1 AND seq>?2)
        OR seq IN (SELECT seq FROM runs WHERE removed_in IS NULL AND thread_id=?1 AND seq>?2 AND seq<=?3 ORDER BY seq DESC LIMIT 64)) ORDER BY seq")?;
    let mut rows = stmt.query(params![id.0, seen, through])?;
    let mut candidates = Vec::new();
    while let Some(row) = rows.next()? {
        let seq: i64 = row.get(0)?;
        let run: Run = decode(&row.get::<_, String>(1)?)?;
        if let Some(text) = portable(&run, live && seq == through)?
            && text.len() < BUDGET
        {
            candidates.push((seq, run.id, text))
        }
    }
    let mut space = BUDGET - 1;
    let mut imported = Vec::new();
    let mut imports = None;
    if seen == 0
        && let Some(h) = imports::history(db, id)?
    {
        let count = h.messages.len();
        let mut skip = true;
        for msg in h.messages {
            if msg.role == "user" {
                skip = sensitive(&msg.text)
            }
            if skip || sensitive(&msg.text) {
                continue;
            }
            let encoded = json(&msg)?;
            if encoded.len() >= space {
                break;
            }
            space -= encoded.len() + 1;
            imported.push(encoded);
        }
        imports = Some(ImportCounts {
            included: imported.len(),
            omitted: count - imported.len(),
        });
    }
    if candidates.len() > 1 {
        candidates[1..].reverse()
    }
    candidates.retain(|(_, _, text)| {
        if text.len() >= space {
            return false;
        }
        space -= text.len() + 1;
        true
    });
    candidates.sort_by_key(|(seq, _, _)| *seq);
    let (ids, texts): (Vec<_>, Vec<_>) = candidates
        .into_iter()
        .map(|(_, id, text)| (id, text))
        .unzip();
    let omitted = total as usize - ids.len();
    imported.extend(texts);
    let texts = imported;
    let body = if texts.is_empty() {
        String::new()
    } else {
        format!("[{}]", texts.join(","))
    };
    Ok(History {
        body,
        included: ids,
        omitted,
        imports,
    })
}

pub(super) fn grants(db: &Connection, id: &ThreadId) -> Db<Vec<CodexConfig>> {
    let mut stmt = db.prepare(
        "SELECT config FROM handoff_routes WHERE thread_id=? AND granted=1 ORDER BY instance",
    )?;
    stmt.query_map([&id.0], |r| r.get::<_, String>(0))?
        .map(|v| decode(&v?))
        .collect()
}
pub(super) fn revoke(db: &Connection, id: &ThreadId, instance: &str) -> Db<()> {
    if db.execute(
        "UPDATE handoff_routes SET granted=0 WHERE thread_id=? AND instance=? AND granted=1",
        params![id.0, instance],
    )? != 1
    {
        return Err(Fault::Stale.into());
    }
    db.execute(
        "UPDATE threads SET version=? WHERE id=?",
        params![bump(db)?, id.0],
    )?;
    Ok(())
}

pub(super) fn plan(
    db: &Connection,
    id: &ThreadId,
    target: &CodexConfig,
    fresh: bool,
    boot: &str,
) -> Db<HandoffPlan> {
    let (version, boundary, raw, workspace): (i64, i64, Option<String>, String) = db
        .query_row(
            "SELECT version,boundary,codex,workspace FROM threads WHERE id=?",
            [&id.0],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?
        .ok_or(Fault::Missing)?;
    let source: CodexConfig = decode(&raw.ok_or(Fault::Instance)?)?;
    if rewind::needs_session(db, id)? && !fresh {
        return Err(Fault::Stale.into());
    }
    if !target.recipient.as_ref().is_some_and(|r| r.valid_for(boot))
        || source.instance == target.instance && !fresh
    {
        return Err(Fault::Instance.into());
    }
    let q = control::load(db, id)?;
    if !q.items.is_empty() || q.pending.is_some() || current(db, id)?.is_some() {
        return Err(Fault::Busy.into());
    }
    setup::require_ready(db, id)?;
    let mut previous = None;
    let mut seen = 0;
    let mut authorized = false;
    if let Some((saved,native,pos,granted))=db.query_row("SELECT config,native,seen,granted FROM handoff_routes WHERE thread_id=? AND instance=?",params![id.0,target.name()],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,i64>(2)?,r.get::<_,bool>(3)?))).optional()? {
 let old:CodexConfig=decode(&saved)?;
 authorized=granted && &old==target;
 if !fresh {
 if &old!=target {return Err(Fault::Instance.into())}
 previous=Some(decode(&native)?);seen=pos;
 }
 }
    let objective: Option<String> =
        db.query_row("SELECT objective FROM threads WHERE id=?", [&id.0], |r| {
            r.get(0)
        })?;
    if objective.is_some() || (seen == 0 && imports::history(db, id)?.is_some()) {
        authorized = false;
    }
    let History {
        body: history,
        included,
        omitted,
        imports,
    } = history(db, id, seen, i64::MAX, false)?;
    let preview = format!(
        "{:x}",
        Sha256::digest(json(&(
            SCOPE, boot, id, version, boundary, q.version, workspace, &source, target, fresh,
            authorized, &previous, &history, &included, omitted, &objective
        ))?)
    );
    let record = HandoffRecord {
        imports,
        from: source.name().into(),
        to: target.name().into(),
        included,
        omitted,
        preview,
        resume: previous.is_some(),
    };
    Ok(HandoffPlan {
        objective,
        record,
        previous,
        history,
        authorized,
    })
}

pub(super) fn accept(
    db: &Connection,
    id: &ThreadId,
    boot: &str,
    cmd: &str,
    h: Handoff,
) -> Db<Work> {
    let plan = plan(db, id, &h.target, h.fresh, boot)?;
    if h.preview != plan.record.preview || (!plan.authorized && !h.authorize) {
        return Err(Fault::Stale.into());
    }
    if !h.files.is_empty() && !h.confirm_files {
        return Err(Fault::Attachment("请确认交接时发送的文件和技能".into()).into());
    }
    let item = Item::with_files(cmd.into(), h.prompt, h.files)?;
    let mut run = Run::new(boot.into(), item.prompt);
    run.files = item.files;
    run.objective = plan.objective;
    run.handoff = Some(plan.record);
    let mut work = control::launch(db, id, run)?;
    work.codex = Some(h.target);
    work.previous = plan.previous;
    work.history = plan.history;
    Ok(work)
}

pub(super) fn bind(db: &Connection, work: &Work, run: &Run) -> Db<()> {
    let cfg = work.codex.as_ref().ok_or(Fault::Instance)?;
    let session = run.native.as_ref().ok_or(Fault::Stale)?;
    let id = &work.thread;
    let switching = run.handoff.is_some();
    let seen: i64 = db.query_row("SELECT seq FROM runs WHERE id=?", [&run.id.0], |r| r.get(0))?;
    // Bootstrap the source of a thread created before the registry existed.
    if switching {
        db.execute(
            "DELETE FROM skill_choices WHERE thread_id=? AND instance<>? AND claimed_by IS NULL",
            params![id.0, cfg.name()],
        )?;
        db.execute("INSERT OR IGNORE INTO handoff_routes(thread_id,instance,config,native,seen,granted)
 SELECT id,coalesce(json_extract(codex,'$.instance'),'codex'),codex,native,?1-1,0 FROM threads WHERE id=?2 AND native IS NOT NULL",params![seen,id.0])?;
    }
    db.execute("INSERT INTO handoff_routes(thread_id,instance,config,native,seen,granted) VALUES(?,?,?,?,?,?)
 ON CONFLICT(thread_id,instance) DO UPDATE SET config=excluded.config,native=excluded.native,seen=excluded.seen,
 granted=excluded.granted OR (handoff_routes.granted AND handoff_routes.config=excluded.config)",params![id.0,cfg.name(),json(cfg)?,json(session)?,seen,switching])?;
    db.execute(
        "UPDATE threads SET native=?,codex=?,needs_session=0,boundary=boundary+? WHERE id=?",
        params![json(session)?, json(cfg)?, switching, id.0],
    )?;
    Ok(())
}
