//! Only newly committed observations on an opted-in connection can be reviewed.
use super::*;
use uuid::Uuid;

pub(super) fn migrate(db: &Connection) -> anyhow::Result<()> {
    const SQL: &str = include_str!("../../migrations/023.sql");
    let hash = format!("{:x}", Sha256::digest(SQL));
    if db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? == 22 {
        db.execute_batch(SQL)?;
        db.execute("UPDATE task_meta SET admission_hash=?", [&hash])?;
    }
    let saved: String = db.query_row("SELECT admission_hash FROM task_meta", [], |r| r.get(0))?;
    anyhow::ensure!(saved == hash, "飞书受理迁移校验失败");
    Ok(())
}

// Called inside the observation transaction. A sender mismatch rolls back the
// observation too, so an invalid DM cannot consume a legitimate message ID.
pub(crate) fn register(
    db: &Connection,
    event: &FeishuText,
    bot: &str,
    boot: &str,
    seq: i64,
) -> Db<bool> {
    let location = json(&(
        &event.app_id,
        &event.tenant,
        bot,
        &event.chat,
        event.scope()?,
    ))?;
    let owner = (!event.group).then_some(event.actor.as_str());
    db.execute("INSERT INTO feishu_scopes(scope,location,owner) VALUES(?,?,?) ON CONFLICT(location) DO NOTHING",
        params![Uuid::new_v4().to_string(),location,owner])?;
    let inserted = db.execute(
        "INSERT INTO feishu_pending(seq,id,scope,app,tenant,bot,received_boot,received_boundary,reply_allowed,card_allowed)
        SELECT ?,?,s.scope,?,?,?,?,coalesce(t.boundary,0),(SELECT replies FROM feishu_connection WHERE singleton=1),(SELECT cards FROM feishu_connection WHERE singleton=1)
        FROM feishu_scopes s LEFT JOIN threads t ON t.id=s.thread_id
        WHERE s.location=? AND s.owner IS ?",
        params![
            seq,
            Uuid::new_v4().to_string(),
            event.app_id,
            event.tenant,
            bot,
            boot,
            location,
            owner
        ],
    )?;
    Ok(inserted == 1)
}

// The projection is shared with replay, but binding and receipt tables are separate.
pub(super) const SELECT:&str="SELECT i.id,i.scope,r.event,s.thread_id,coalesce(t.boundary,0),coalesce(t.version,0),t.queue,
    EXISTS(SELECT 1 FROM feishu_pending prev WHERE prev.scope=i.scope AND prev.seq<i.seq AND prev.request_id IS NULL),i.frozen_history,i.reply_allowed AND c.replies,i.card_allowed AND c.cards
    FROM feishu_connection c JOIN feishu_pending i USING(app,tenant,bot)
    JOIN feishu_received r ON r.seq=i.seq JOIN feishu_scopes s ON s.scope=i.scope
    LEFT JOIN threads t ON t.id=s.thread_id WHERE c.singleton=1 AND i.request_id IS NULL";

pub(super) fn connection(
    db: &Connection,
    ready: &watch::Sender<Option<String>>,
) -> Db<(i64, bool)> {
    Ok(db.query_row(
        "SELECT version,review AND coalesce(generation=?,0) FROM feishu_connection WHERE singleton=1",
        [ready.borrow().clone()],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?)
}
pub(super) fn count(db: &Connection) -> Db<u32> {
    Ok(db.query_row("SELECT count(*) FROM feishu_connection JOIN feishu_pending USING(app,tenant,bot) WHERE request_id IS NULL",[],|r|r.get(0))?)
}
