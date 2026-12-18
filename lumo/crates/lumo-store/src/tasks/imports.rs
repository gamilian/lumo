//! Import only copies the portable history. No attempt or dispatch is created.
use super::*;

pub(super) fn owners(db: &Connection, instance: &str) -> Db<Vec<(String, Option<ThreadId>)>> {
    let mut stmt = db.prepare("SELECT session,thread_id FROM native_sessions WHERE instance=?")?;
    Ok(stmt
        .query_map([instance], |r| {
            Ok((r.get(0)?, r.get::<_, Option<String>>(1)?.map(ThreadId)))
        })?
        .collect::<rusqlite::Result<_>>()?)
}
pub(super) fn accept(
    db: &Connection,
    id: ThreadId,
    ws: Workspace,
    req: ImportRequest,
) -> Db<ThreadId> {
    let source = req.verified.ok_or(Fault::Stale)?;
    let h = source.history;
    if req.preview != source.preview
        || h.instance != req.instance
        || h.session != req.session
        || h.directory != req.project
        || ws.project_path().to_str() != Some(req.project.as_str())
        || ws.git.is_some() && h.resumable
    {
        return Err(Fault::Stale.into());
    }
    if let Some(owner) = db
        .query_row(
            "SELECT thread_id FROM native_sessions WHERE instance=? AND session=?",
            params![req.instance, req.session],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()?
    {
        let owner = ThreadId(owner.ok_or(Fault::Stale)?);
        if let Some(expected) = req.fill_thread {
            if expected != owner || h.messages.is_empty() {
                return Err(Fault::Stale.into());
            }
            fill_history(db, &owner, &ws, h, &source.digest)?;
        }
        return Ok(owner);
    }
    if req.fill_thread.is_some() {
        return Err(Fault::Stale.into());
    }
    if !db.query_row(
        "SELECT EXISTS(SELECT 1 FROM projects WHERE path=?)",
        [&req.project],
        |r| r.get::<_, bool>(0),
    )? {
        return Err(Fault::Workspace.into());
    }
    setup::check_access(db, &ws)?;
    let cfg = CodexConfig {
        instance: (req.instance != "codex").then(|| req.instance.clone()),
        model: req.model,
        supervised: req.instance == "codex",
        recipient: None,
    };
    let digest = source.digest;
    if h.resumable && source.file.is_none() {
        return Err(Fault::Stale.into());
    }
    let native = h.resumable.then(|| Session {
        file: source.file.map(Box::new),
        thread: req.session.clone(),
        provider: format!("lumo-external:{}", req.instance),
        home: source.fingerprint,
        can_compact: false,
        turn: String::new(),
    });
    db.execute("INSERT INTO threads(id,project,workspace,version,codex,title,native,needs_session) VALUES(?,?,?,?,?,?,?,?)",params![id.0,req.project,json(&ws)?,bump(db)?,json(&cfg)?,h.title,native.as_ref().map(json).transpose()?,!h.resumable])?;
    db.execute(
        "INSERT INTO native_sessions(instance,session,thread_id) VALUES(?,?,?)",
        params![req.instance, req.session, id.0],
    )?;
    db.execute("INSERT INTO native_imports(thread_id,instance,session,history,source_digest) VALUES(?,?,?,?,?)",params![id.0,req.instance,req.session,json(&h)?,digest])?;
    Ok(id)
}
// A retry can populate an empty transcript only. Neither a new native route
// nor permission to share the new text is implied by this local operation.
fn fill_history(
    db: &Connection,
    id: &ThreadId,
    ws: &Workspace,
    mut h: ImportedHistory,
    digest: &str,
) -> Db<()> {
    let original = history(db, id)?.ok_or(Fault::Stale)?;
    if !original.messages.is_empty()
        || original.instance != h.instance
        || original.session != h.session
        || original.directory != h.directory
        || current(db, id)?.is_some()
    {
        return Err(Fault::Stale.into());
    }
    let raw: String = db.query_row("SELECT workspace FROM threads WHERE id=?", [&id.0], |r| {
        r.get(0)
    })?;
    let old: Workspace = decode(&raw)?;
    if !fork::same_sources(&old, ws, false) {
        return Err(Fault::Workspace.into());
    }
    h.resumable = false;
    h.missing
        .push("已补录可见历史，原会话及本地轮次保持不变".into());
    db.execute(
        "UPDATE native_imports SET history=?,source_digest=? WHERE thread_id=?",
        params![json(&h)?, digest, id.0],
    )?;
    db.execute(
        "UPDATE threads SET version=? WHERE id=?",
        params![bump(db)?, id.0],
    )?;
    Ok(())
}
// Publish a new resume point only with a matching, completed attempt.
pub(super) fn finish(
    db: &Connection,
    id: &ThreadId,
    previous: Option<&Session>,
    run: &mut Run,
    q: &mut Queue,
    checkpoint: Option<&SessionFile>,
) -> Db<()> {
    let Some(prev) = previous.filter(|s| s.file.is_some()) else {
        return Ok(());
    };
    if run.handoff.is_some() && !run.delivered {
        return Ok(());
    }
    if let (Some(file), Some(session)) = (checkpoint, run.native.as_mut())
        && run.phase == Phase::Completed
        && !run.writers_uncertain
        && session.thread == prev.thread
        && session.file == prev.file
        && prev.file.as_deref().is_some_and(|s| {
            s.device == file.device && s.inode == file.inode && s.path == file.path
        })
    {
        let old = json(session)?;
        session.file = Some(Box::new(file.clone()));
        let new = json(session)?;
        if db.execute(
            "UPDATE threads SET native=? WHERE id=? AND native=?",
            params![new, id.0, old],
        )? != 1
        {
            return Err(Fault::Stale.into());
        }
        db.execute(
            "UPDATE handoff_routes SET native=? WHERE thread_id=? AND native=?",
            params![new, id.0, old],
        )?;
    } else if run.opening.is_some() || run.phase == Phase::Failed {
        db.execute(
            "UPDATE threads SET needs_session=1,boundary=boundary+1 WHERE id=?",
            [&id.0],
        )?;
        run.context.scheduled = None;
        q.cancel()?;
        q.pause("无法核实导入记录的连续性，请核对新会话");
    }
    Ok(())
}
pub(super) fn history(db: &Connection, id: &ThreadId) -> Db<Option<ImportedHistory>> {
    db.query_row(
        "SELECT history FROM native_imports WHERE thread_id=?",
        [&id.0],
        |r| r.get::<_, String>(0),
    )
    .optional()?
    .as_deref()
    .map(decode)
    .transpose()
}
