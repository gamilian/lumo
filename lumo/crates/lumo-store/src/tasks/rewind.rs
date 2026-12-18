//! Rewind only changes effective history. Keep evidence and every platform binding.
use super::*;
pub(super) fn needs_session(db: &Connection, id: &ThreadId) -> Db<bool> {
    Ok(db.query_row(
        "SELECT needs_session FROM threads WHERE id=?",
        [&id.0],
        |r| r.get(0),
    )?)
}
pub(super) fn apply(db: &Connection, id: &ThreadId, run: &RunId) -> Db<Run> {
    let blocked: bool = db.query_row(
        "SELECT blocked FROM thread_status WHERE thread_id=?",
        [&id.0],
        |r| r.get(0),
    )?;
    if blocked {
        return Err(Fault::Busy.into());
    }
    let (seq,raw):(i64,String)=db.query_row("SELECT seq,state FROM runs WHERE thread_id=? AND id=? AND removed_in IS NULL AND blocking=0",params![id.0,run.0],|r|Ok((r.get(0)?,r.get(1)?))).optional()?.ok_or(Fault::Stale)?;
    let old: Run = decode(&raw)?;
    if !old.delivered || old.repair_only || old.phase.blocks() {
        return Err(Fault::Stale.into());
    }
    let version:i64=db.query_row("INSERT INTO rewinds SELECT id,history_version+1,?,native,codex FROM threads WHERE id=? RETURNING version",params![run.0,id.0],|r|r.get(0))?;
    db.execute("INSERT INTO retired_routes SELECT thread_id,?,instance,config,native,seen FROM handoff_routes WHERE thread_id=?",params![version,id.0])?;
    db.execute("DELETE FROM handoff_routes WHERE thread_id=?", [&id.0])?;
    db.execute(
        "UPDATE runs SET removed_in=? WHERE thread_id=? AND seq>=? AND removed_in IS NULL",
        params![version, id.0, seq],
    )?;
    db.execute("UPDATE replay_inbox SET frozen_history=1 WHERE request_id IS NULL AND is_link=0 AND coalesce(work_target,(SELECT thread_id FROM replay_bindings b WHERE b.scope=replay_inbox.scope))=?",[&id.0])?;
    db.execute("UPDATE feishu_pending SET frozen_history=1 WHERE request_id IS NULL AND scope IN (SELECT scope FROM feishu_scopes WHERE thread_id=?)",[&id.0])?;
    db.execute("UPDATE threads SET native=NULL,history_version=?,needs_session=(codex IS NOT NULL),version=?,boundary=boundary+1 WHERE id=?",params![version,bump(db)?,id.0])?;
    activity::touch(db, id)?;
    Ok(old)
}
