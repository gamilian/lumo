//! Reply eligibility belongs to the original live input and completed attempt.
//! Probing the platform is read-only. Only a committed sending mark releases text.
use super::*;
use lumo_domain::{Fault, FeishuText, Phase, Run, ThreadId};

pub(super) fn migrate(db: &Connection) -> Result<()> {
    const SQL: &str = include_str!("../migrations/024.sql");
    let hash = format!("{:x}", Sha256::digest(SQL));
    if db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? == 23 {
        db.execute_batch(SQL)?;
        db.execute("UPDATE task_meta SET replies_hash=?", [&hash])?;
    }
    let saved: String = db.query_row("SELECT replies_hash FROM task_meta", [], |r| r.get(0))?;
    ensure!(saved == hash, "飞书回信迁移校验失败");
    Ok(())
}
pub(super) fn interrupt(db: &Connection) -> Result<(), Error> {
    db.execute(
        "UPDATE feishu_cards SET state='unknown' WHERE state='sending'",
        [],
    )?;
    db.execute(
        "UPDATE feishu_replies SET state='unknown' WHERE state='sending'",
        [],
    )?;
    Ok(())
}

pub(super) fn stage(db: &Connection, thread: &ThreadId, run: &Run) -> Result<(), Error> {
    let Some(source) = run.source.as_deref() else {
        return Ok(());
    };
    if run.phase != Phase::Completed || !run.delivered || run.output.is_empty() {
        return Ok(());
    }
    // Do not forward a Web edit, attachment or steer, even after editing back.
    let eligible = run.files.is_empty() && run.steers.is_empty() && run.native.is_none();
    db.execute("INSERT INTO feishu_replies(id,inbound,thread_id,run_id,owner,body,state)
        SELECT ?1,p.seq,s.thread_id,?2,?3,CASE WHEN permitted THEN ?4 ELSE '' END,
               CASE WHEN permitted THEN 'pending' ELSE 'changed' END
        FROM (SELECT i.*, ?5 AND json_extract(r.event,'$.text')=?6 AND
             (SELECT max(version) FROM input_revisions WHERE thread_id=?7 AND item_id=?8)=1 AS permitted
             FROM feishu_pending i JOIN feishu_received r USING(seq)
             WHERE i.request_id=?8 AND i.reply_admitted=1 AND i.reply_allowed=1) p
        JOIN feishu_scopes s ON s.scope=p.scope AND s.thread_id=?7
        JOIN threads t ON t.id=s.thread_id AND t.codex IS NULL AND t.project IS NULL
        JOIN attempts a ON a.owner=?3 AND a.run_id=?2 AND a.thread_id=?7 AND a.evidence='started'",
        params![Uuid::new_v4().to_string(),run.id.0,run.owner,run.output,eligible,run.prompt,thread.0,source])?;
    Ok(())
}

pub struct ReplyTarget {
    pub id: String,
    pub event: FeishuText,
}
pub struct ReplyReport {
    pub id: String,
    pub message: String,
    pub chat: String,
    pub topic: Option<String>,
    pub thread: String,
    pub run: String,
    pub state: String,
    pub remote: Option<String>,
}
const SCOPE: &str = " FROM feishu_replies d JOIN feishu_pending i ON i.seq=d.inbound
    JOIN feishu_connection c ON c.app=i.app AND c.tenant=i.tenant AND c.bot=i.bot
    JOIN feishu_received r ON r.seq=i.seq AND r.app=i.app AND r.tenant=i.tenant
    JOIN feishu_scopes s ON s.scope=i.scope AND s.thread_id=d.thread_id";
const ACTIVE: &str = " WHERE c.generation=?1 AND c.replies=1 AND c.review=1 AND i.reply_admitted=1 AND i.reply_allowed=1";
impl Store {
    pub async fn reply_reports(&self) -> Result<Vec<ReplyReport>, Error> {
        self.call(|db| {
            let query = format!(
                "SELECT d.id,r.message_id,json_extract(r.event,'$.chat'),
                json_extract(r.event,'$.topic'),d.thread_id,d.run_id,d.state,d.remote
                {SCOPE} ORDER BY d.seq DESC LIMIT 64"
            );
            let mut stmt = db.prepare(&query)?;
            let rows = stmt.query_map([], |r| {
                Ok(ReplyReport {
                    id: r.get(0)?,
                    message: r.get(1)?,
                    chat: r.get(2)?,
                    topic: r.get(3)?,
                    thread: r.get(4)?,
                    run: r.get(5)?,
                    state: r.get(6)?,
                    remote: r.get(7)?,
                })
            })?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
        .await
    }
    pub async fn next_reply(&self, generation: String) -> Result<Option<ReplyTarget>, Error> {
        self.call(move |db| {
            let query = format!(
                "SELECT d.id,r.event{SCOPE}{ACTIVE} AND d.state='pending' ORDER BY d.seq LIMIT 1"
            );
            let row: Option<(String, String)> = db
                .query_row(&query, [generation], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?;
            row.map(|(id, raw)| {
                let event = serde_json::from_str(&raw).map_err(|_| Error::Unavailable)?;
                Ok(ReplyTarget { id, event })
            })
            .transpose()
        })
        .await
    }
    pub async fn mark_reply(
        &self,
        generation: String,
        id: String,
        verified: bool,
    ) -> Result<Option<String>, Error> {
        let ready = self.ready_connection.clone();
        self.call(move |db| {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if ready.borrow().as_ref() != Some(&generation) {
                return Err(Fault::Stale.into());
            }
            let body: String = tx.query_row(
                &format!("SELECT d.body{SCOPE}{ACTIVE} AND d.id=?2 AND d.state='pending'"),
                params![generation, id],
                |r| r.get(0),
            )?;
            let state = if verified { "sending" } else { "blocked" };
            tx.execute(
                "UPDATE feishu_replies SET state=?,generation=? WHERE id=?",
                params![state, generation, id],
            )?;
            tx.commit()?;
            Ok(verified.then_some(body))
        })
        .await
    }
    pub async fn finish_reply(
        &self,
        generation: String,
        id: String,
        state: String,
        remote: Option<String>,
    ) -> Result<(), Error> {
        if !matches!(state.as_str(), "sent" | "rejected" | "unknown")
            || (state == "sent") != remote.is_some()
            || remote.as_ref().is_some_and(|s| {
                s.is_empty()
                    || s.len() > 160
                    || !s
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            })
        {
            return Err(Fault::Invalid.into());
        }
        self.call(move |db| {
            let changed=db.execute(
                "UPDATE feishu_replies SET state=?1,remote=?2 WHERE id=?3 AND generation=?4 AND state='sending'
                AND EXISTS(SELECT 1 FROM feishu_connection WHERE generation=?4 AND replies=1)",
                params![state,remote,id,generation],
            )?;
            if changed!=1 {return Err(Fault::Stale.into())}
            Ok(())
        }).await
    }
}
