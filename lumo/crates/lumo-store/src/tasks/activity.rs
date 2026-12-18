//! Conversation settlement only changes metadata. All operations run under the SQLite writer.
use super::*;

pub(super) fn migrate(db: &Connection) -> anyhow::Result<()> {
    const SQL: &str = include_str!("../../migrations/017.sql");
    let hash = format!("{:x}", Sha256::digest(SQL));
    if db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? == 16 {
        db.execute_batch(SQL)?;
        db.execute("UPDATE task_meta SET activity_hash=?", [&hash])?;
    }
    let saved: String = db.query_row("SELECT activity_hash FROM task_meta", [], |r| r.get(0))?;
    anyhow::ensure!(hash == saved, "对话结项迁移校验失败");
    Ok(())
}
pub(super) fn organize(
    db: &Connection,
    id: &ThreadId,
    revision: i64,
    field: &str,
    value: &str,
) -> Db<()> {
    let query = match field {
        "title" if value.trim().chars().count() <= 100 && !value.chars().any(char::is_control) => {
            "UPDATE threads SET title=?1,library_version=library_version+1 WHERE id=?2 AND library_version=?3"
        }
        "archive" if matches!(value, "yes" | "no") => {
            "UPDATE threads SET archived=(?1='yes'),library_version=library_version+1 WHERE id=?2 AND library_version=?3"
        }
        "pin" if matches!(value, "yes" | "no") => {
            "UPDATE threads SET pinned=(?1='yes'),library_version=library_version+1 WHERE id=?2 AND library_version=?3"
        }
        _ => return Err(Fault::Invalid.into()),
    };
    if db.execute(query, params![value.trim(), id.0, revision])? != 1 {
        return Err(Fault::Stale.into());
    }
    Ok(())
}
pub(super) fn touch(db: &Connection, id: &ThreadId) -> Db<()> {
    let changed = db.execute(
        "UPDATE thread_activity SET revision=revision+1,
         last_ms=CAST(unixepoch('subsec')*1000 AS INTEGER),settled_ms=NULL WHERE thread_id=?",
        [&id.0],
    )?;
    if changed != 1 {
        return Err(Fault::Stale.into());
    }
    Ok(())
}
pub(super) fn settle(db: &Connection, id: &ThreadId, revision: i64) -> Db<()> {
    let blocked: bool = db.query_row(
        "SELECT blocked FROM thread_status WHERE thread_id=? AND revision=? AND settled_ms IS NULL",
        params![id.0, revision], |r| r.get(0),
    ).optional()?.ok_or(Fault::Stale)?;
    if blocked {
        return Err(Fault::SettlementBlocked.into());
    }
    let changed = db.execute(
        "UPDATE thread_activity SET revision=revision+1,
         settled_ms=CAST(unixepoch('subsec')*1000 AS INTEGER)
         WHERE thread_id=? AND revision=? AND settled_ms IS NULL",
        params![id.0, revision],
    )?;
    if changed != 1 {
        return Err(Fault::Stale.into());
    }
    let position = bump(db)?;
    db.execute(
        "UPDATE threads SET version=? WHERE id=?",
        params![position, id.0],
    )?;
    Ok(())
}
pub(super) fn sweep(db: &Connection) -> Db<bool> {
    const WEEK_MS: i64 = 7 * 24 * 60 * 60 * 1000;
    let mut stmt = db.prepare(
        "SELECT thread_id,revision FROM thread_status WHERE settled_ms IS NULL
        AND last_ms<=CAST(unixepoch('subsec')*1000 AS INTEGER)-? AND NOT blocked ORDER BY last_ms LIMIT 128",
    )?;
    let due = stmt
        .query_map([WEEK_MS], |r| {
            Ok((ThreadId(r.get(0)?), r.get::<_, i64>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (id, rev) in &due {
        settle(db, id, *rev)?;
    }
    Ok(!due.is_empty())
}
