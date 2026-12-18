//! Replay and live channels share admission rules but have separate inboxes and bindings.
use super::*;
use uuid::Uuid;

pub(super) fn migrate(db: &Connection) -> anyhow::Result<()> {
    const SQL: &str = include_str!("../../migrations/020.sql");
    let hash = format!("{:x}", Sha256::digest(SQL));
    if db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? == 19 {
        db.execute_batch(SQL)?;
        db.execute("UPDATE task_meta SET inbox_hash=?", [&hash])?;
    }
    let saved: String = db.query_row("SELECT inbox_hash FROM task_meta", [], |r| r.get(0))?;
    anyhow::ensure!(saved == hash, "飞书收件迁移校验失败");
    Ok(())
}
pub(super) fn receive(
    db: &mut Connection,
    event: FeishuText,
    boot: &str,
    started: std::time::Instant,
) -> Db<Received> {
    let location = json(&(&event.app_id, &event.tenant, &event.chat, event.scope()?))?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let original: Option<String> = tx
        .query_row(
            "SELECT event FROM replay_inbox WHERE app=? AND tenant=? AND message_id=?",
            params![event.app_id, event.tenant, event.message_id],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(value) = original {
        return Ok(if decode::<FeishuText>(&value)? == event {
            Received::Duplicate
        } else {
            Received::Conflict
        });
    }
    let owner = (!event.group).then_some(event.actor.as_str());
    tx.execute("INSERT INTO replay_bindings(scope,location,owner) VALUES(?,?,?) ON CONFLICT(location) DO NOTHING",params![Uuid::new_v4().to_string(),location,owner])?;
    let id = Uuid::new_v4().to_string();
    let changed=tx.execute("INSERT INTO replay_inbox(id,app,tenant,message_id,scope,event,received_boot,received_boundary,work_target,link_version,binding,is_link)
        SELECT ?,?,?,?,b.scope,?,?,coalesce(t.boundary,0),b.selected,
        CASE WHEN b.selected IS NOT NULL THEN l.version END,b.binding,?
        FROM replay_bindings b CROSS JOIN replay_links l LEFT JOIN threads t ON t.id=coalesce(b.selected,b.thread_id)
        WHERE b.location=? AND b.owner IS ? AND (b.selected IS NULL OR l.active=b.scope)",
        params![id,event.app_id,event.tenant,event.message_id,json(&event)?,boot,event.link_request(),location,owner])?;
    if changed != 1 {
        return Ok(Received::Conflict);
    }
    if event.link_request() {
        let scope: String =
            tx.query_row("SELECT scope FROM replay_inbox WHERE id=?", [&id], |r| {
                r.get(0)
            })?;
        links::issue(&tx, &scope, &id, started)?;
    }
    tx.commit()?;
    Ok(Received::Stored)
}
// An unselected message follows only its original private creation intent.
// Workbench messages retain the exact target and grant even across replacement.
const SELECT:&str="SELECT i.id,i.scope,i.event,coalesce(i.work_target,b.thread_id),coalesce(t.boundary,0),coalesce(t.version,0),t.queue,
 EXISTS(SELECT 1 FROM replay_inbox prev WHERE prev.scope=i.scope AND prev.seq<i.seq AND prev.request_id IS NULL AND prev.is_link=0),
 i.frozen_history OR i.work_target IS NOT NULL AND (i.link_version IS NOT l.version OR l.active IS NOT i.scope OR
    NOT EXISTS(SELECT 1 FROM replay_workbench w WHERE w.id=i.work_target)),0,0
 FROM replay_inbox i JOIN replay_bindings b USING(scope) CROSS JOIN replay_links l
 LEFT JOIN threads t ON t.id=coalesce(i.work_target,b.thread_id) WHERE i.request_id IS NULL AND i.is_link=0";
fn entry(r: &rusqlite::Row<'_>) -> Db<InboxEntry> {
    let q: Queue = r
        .get::<_, Option<String>>(6)?
        .as_deref()
        .map(decode)
        .transpose()?
        .unwrap_or_default();
    Ok(InboxEntry {
        id: r.get(0)?,
        scope: r.get(1)?,
        message: decode(&r.get::<_, String>(2)?)?,
        target: InboxTarget {
            thread: r.get::<_, Option<String>>(3)?.map(ThreadId),
            boundary: r.get(4)?,
            version: r.get(5)?,
            queue: q.version,
        },
        paused: q.paused.is_some(),
        blocked: r.get::<_, bool>(7)? || r.get::<_, bool>(8)?,
        revoked: r.get(8)?,
        reply: r.get(9)?,
        card: r.get(10)?,
    })
}
fn selection(channel: InboxChannel) -> &'static str {
    match channel {
        InboxChannel::Replay => SELECT,
        InboxChannel::Live => admission::SELECT,
    }
}
pub(super) fn page(
    db: &Connection,
    channel: InboxChannel,
    ready: &watch::Sender<Option<String>>,
) -> Db<InboxPage> {
    let (connection, pending) = match channel {
        InboxChannel::Live => (
            Some(admission::connection(db, ready)?),
            admission::count(db)?,
        ),
        InboxChannel::Replay => (
            None,
            db.query_row(
                "SELECT count(*) FROM replay_inbox WHERE request_id IS NULL AND is_link=0",
                [],
                |r| r.get(0),
            )?,
        ),
    };
    let mut stmt = db.prepare(&format!("{} ORDER BY i.seq LIMIT 64", selection(channel)))?;
    let mut rows = stmt.query([])?;
    let mut items = vec![];
    while let Some(row) = rows.next()? {
        items.push(entry(row)?);
    }
    Ok(InboxPage {
        connection,
        pending,
        items,
    })
}
pub(super) fn receipt(
    db: &Connection,
    channel: InboxChannel,
    id: &str,
    hash: Option<&str>,
) -> Db<Option<Reviewed>> {
    let row: Option<(String, String)> = db
        .query_row(
            match channel {
                InboxChannel::Replay => {
                    "SELECT digest,receipt FROM replay_inbox WHERE request_id=?"
                }
                InboxChannel::Live => {
                    "SELECT digest,receipt FROM feishu_pending WHERE request_id=?"
                }
            },
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((digest, raw)) = row {
        if hash.is_some_and(|s| s != digest) {
            return Err(Fault::Reused.into());
        }
        return Ok(Some(decode(&raw)?));
    }
    require_open(db, id)?;
    if hash.is_some() && (has_receipt(db, id)? || crate::lookup(db, id)?.is_some()) {
        return Err(Fault::Reused.into());
    }
    Ok(None)
}
pub(super) fn review(
    db: &mut Connection,
    cmd: ReviewMessage,
    creation: Option<(ThreadId, Workspace)>,
    boot: &str,
    changes: &watch::Sender<i64>,
    ready: &watch::Sender<Option<String>>,
) -> Db<Reviewed> {
    let hash = format!("{:x}", Sha256::digest(json(&cmd)?));
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let channel = cmd.channel();
    if let Some(old) = receipt(&tx, channel, &cmd.request, Some(&hash))? {
        return Ok(old);
    }
    if cmd.boot != boot {
        return Err(Fault::Stale.into());
    }
    if let Some(expected) = cmd.connection_version {
        let (version, active) = admission::connection(&tx, ready)?;
        if expected != version || (cmd.enqueue && !active) {
            return Err(Fault::Stale.into());
        }
    }
    let row = {
        let mut stmt = tx.prepare(&format!("{} AND i.id=?", selection(channel)))?;
        let mut rows = stmt.query([&cmd.id])?;
        entry(rows.next()?.ok_or(Fault::Stale)?)?
    };
    // Cancellation consumes only this immutable inbox row. A previous turn
    // finishing must not prevent cancellation of the next message.
    if cmd.card != (cmd.enqueue && row.card)
        || cmd.reply != (cmd.enqueue && row.reply)
        || row.target.thread != cmd.target.thread
        || (cmd.enqueue && (row.blocked || row.target != cmd.target))
    {
        return Err(Fault::Stale.into());
    }
    let mut thread = row.target.thread;
    if cmd.enqueue {
        if thread.is_none() {
            let (id, ws) = creation.ok_or(Fault::Workspace)?;
            if ws.git.is_some() {
                return Err(Fault::Workspace.into());
            }
            setup::check_access(&tx, &ws)?;
            tx.execute(
                "INSERT INTO threads(id,workspace,version) VALUES(?,?,?)",
                params![id.0, json(&ws)?, bump(&tx)?],
            )?;
            if tx.execute(
                match channel {
                    InboxChannel::Replay => {
                        "UPDATE replay_bindings SET thread_id=? WHERE scope=? AND thread_id IS NULL"
                    }
                    InboxChannel::Live => {
                        "UPDATE feishu_scopes SET thread_id=? WHERE scope=? AND thread_id IS NULL"
                    }
                },
                params![id.0, row.scope],
            )? != 1
            {
                return Err(Fault::Stale.into());
            }
            thread = Some(id);
        }
        let id = thread.clone().ok_or(Fault::Stale)?;
        if current(&tx, &id)?.is_some_and(|r| matches!(r.phase, Phase::Stopping | Phase::Unknown)) {
            return Err(Fault::Busy.into());
        }
        control::apply(
            &tx,
            id,
            cmd.target.boundary,
            &cmd.request,
            boot,
            false,
            control::Intent::Control(Operation::Enqueue(row.message.text)),
        )?;
    }
    if cmd.reply {
        tx.execute(
            "UPDATE feishu_pending SET reply_admitted=1 WHERE id=?",
            [&cmd.id],
        )?;
    }
    let result = Reviewed {
        request: cmd.request,
        id: cmd.id,
        thread,
        enqueued: cmd.enqueue,
    };
    if tx.execute(
        match channel {
            InboxChannel::Replay => "UPDATE replay_inbox SET request_id=?,digest=?,receipt=? WHERE id=? AND request_id IS NULL",
            InboxChannel::Live => "UPDATE feishu_pending SET request_id=?,digest=?,receipt=? WHERE id=? AND request_id IS NULL",
        },
        params![result.request, hash, json(&result)?, result.id],
    )? != 1
    {
        return Err(Fault::Stale.into());
    }
    if cmd.card {
        let thread = result.thread.as_ref().ok_or(Fault::Stale)?;
        tx.execute("INSERT INTO feishu_cards(seq,id,thread_id,state) SELECT seq,?,?,'pending' FROM feishu_pending WHERE id=? AND card_allowed=1 AND reply_admitted=1",params![Uuid::new_v4().to_string(), thread.0,result.id])?;
    }
    let next = cursor(&tx)?;
    tx.commit()?;
    changes.send_if_modified(|v| {
        if *v >= next {
            return false;
        }
        *v = next;
        true
    });
    Ok(result)
}
