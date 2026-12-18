//! Stage receipts are distinct from commit history. Both use checkout_writers.
use super::*;
const SQL: &str = include_str!("../../migrations/013.sql");
pub(super) fn migrate(db: &Connection) -> anyhow::Result<()> {
    let hash = format!("{:x}", Sha256::digest(SQL));
    if db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? == 12 {
        db.execute_batch(SQL)?;
        db.execute("UPDATE task_meta SET stages_hash=?", [&hash])?;
    }
    let saved: String = db.query_row("SELECT stages_hash FROM task_meta", [], |r| r.get(0))?;
    anyhow::ensure!(hash == saved, "暂存迁移校验失败");
    const WRITES: &str = include_str!("../../migrations/014.sql");
    let hash = format!("{:x}", Sha256::digest(WRITES));
    if db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? == 13 {
        db.execute_batch(WRITES)?;
        db.execute("UPDATE task_meta SET writes_hash=?", [&hash])?;
    }
    let saved: String = db.query_row("SELECT writes_hash FROM task_meta", [], |r| r.get(0))?;
    anyhow::ensure!(saved == hash, "Git 写入迁移校验失败");
    for (pending, phase, result) in [
        (
            true,
            "done",
            EditResult::Rejected("主机已重启，操作尚未发出，请刷新后重新选择".into()),
        ),
        (false, "unknown", EditResult::Unknown),
    ] {
        if db.execute(
            "UPDATE checkout_edits SET phase=?,result=?,cursor=(SELECT cursor+1 FROM task_meta)
            WHERE phase IN ('accepted','claimed','marked') AND (phase!='marked')=?",
            params![phase, json(&result)?, pending],
        )? > 0
        {
            bump(db)?;
        }
    }
    Ok(())
}
pub(super) fn receipt(
    db: &Connection,
    id: &str,
    original: Option<&EditRequest>,
) -> Db<Option<EditRecord>> {
    let row: Option<(String, String)> = db
        .query_row(
            "SELECT work,result FROM checkout_edits WHERE request_id=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((work, result)) = row {
        let w: EditWork = decode(&work)?;
        if original.is_some_and(|req| req != &w.request) {
            return Err(Fault::Reused.into());
        }
        return Ok(Some(EditRecord {
            request: w.request,
            path: w.path,
            result: decode(&result)?,
        }));
    }
    require_open(db, id)?;
    if original.is_some() && (has_receipt(db, id)? || crate::lookup(db, id)?.is_some()) {
        return Err(Fault::Reused.into());
    }
    Ok(None)
}
pub(super) fn latest(
    db: &Connection,
    kind: &str,
    thread: &ThreadId,
    source: &str,
) -> Db<Option<EditRecord>> {
    let repo = commits::repo(db, thread, source)?;
    let path = repo.path.to_str().ok_or(Fault::Workspace)?;
    let id:Option<String>=db.query_row("SELECT request_id FROM checkout_edits WHERE kind=? AND thread_id=? AND resource=? ORDER BY cursor DESC LIMIT 1",params![kind,thread.0,path],|r|r.get(0)).optional()?;
    match id {
        Some(id) => receipt(db, &id, None),
        None => Ok(None),
    }
}
fn available(db: &Connection, work: &EditWork) -> Db<()> {
    let p = &work.request;
    commits::available_checkout(db, &work.repo, &p.thread, &p.repository, &p.branch)
}
pub(super) fn accept(
    db: &mut Connection,
    boot: &str,
    work: EditWork,
    codex: bool,
    notify: &watch::Sender<i64>,
) -> Db<(EditRecord, bool)> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let p = &work.request;
    if let Some(old) = receipt(&tx, &p.id, Some(p))? {
        return Ok((old, false));
    }
    if p.boot != boot {
        return Err(Fault::Stale.into());
    }
    available(&tx, &work)?;
    let real: bool = tx.query_row(
        "SELECT codex IS NOT NULL FROM threads WHERE id=?",
        [&p.thread.0],
        |r| r.get(0),
    )?;
    if real != codex {
        return Err(Fault::Instance.into());
    }
    commits::require_idle(&tx, &work.repo)?;
    let destination = match &p.action {
        EditAction::Push(target) => Some(json(&(&target.endpoint, &p.branch))?),
        EditAction::Stage { .. } => None,
    };
    if tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM checkout_edits WHERE destination=? AND phase!='done')",
        [&destination],
        |r| r.get::<_, bool>(0),
    )? {
        return Err(Fault::Restricted.into());
    }
    let cursor = bump(&tx)?;
    let result = EditResult::Pending;
    tx.execute("INSERT INTO checkout_edits(request_id,thread_id,resource,boot,work,phase,result,cursor,kind,destination) VALUES(?,?,?,?,?,'accepted',?,?,?,?)",params![p.id,p.thread.0,work.repo.path.to_str(),boot,json(&work)?,json(&result)?,cursor,p.kind(),destination])?;
    tx.commit()?;
    notify.send_replace(cursor);
    Ok((
        EditRecord {
            request: work.request,
            path: work.path,
            result,
        },
        true,
    ))
}
pub(super) fn advance(
    db: &mut Connection,
    boot: &str,
    id: &str,
    step: EditStep,
    notify: &watch::Sender<i64>,
) -> Db<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (state, raw): (String, String) = tx
        .query_row(
            "SELECT phase,work FROM checkout_edits WHERE request_id=? AND boot=?",
            [id, boot],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or(Fault::Stale)?;
    use EditResult::*;
    let (next, result) = match (state.as_str(), step) {
        ("accepted", EditStep::Claim) => ("claimed", Pending),
        ("claimed", EditStep::Mark) => {
            available(&tx, &decode(&raw)?)?;
            ("marked", Pending)
        }
        ("marked", EditStep::Finish(Unknown)) => ("unknown", Unknown),
        ("marked", EditStep::Finish(Applied)) => ("done", Applied),
        ("accepted" | "claimed" | "marked", EditStep::Finish(r @ (Rejected(_) | Failed(_, _)))) => {
            ("done", r)
        }
        _ => return Err(Fault::Stale.into()),
    };
    let pos = bump(&tx)?;
    if tx.execute(
        "UPDATE checkout_edits SET phase=?,result=?,cursor=? WHERE request_id=? AND boot=? AND phase=?",
        params![next, json(&result)?, pos, id, boot, state],
    )? != 1
    {
        return Err(Fault::Stale.into());
    }
    tx.commit()?;
    notify.send_replace(pos);
    Ok(())
}
