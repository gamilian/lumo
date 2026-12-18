//! One administrator-controlled, offline association per Server. A binding's
//! own conversation never changes ownership when another target is selected.
use super::*;
use std::time::Instant;
use uuid::Uuid;

pub(super) fn migrate(db: &Connection) -> anyhow::Result<()> {
    const SQL: &str = include_str!("../../migrations/021.sql");
    let hash = format!("{:x}", Sha256::digest(SQL));
    if db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? == 20 {
        db.execute_batch(SQL)?;
        db.execute("UPDATE task_meta SET links_hash=?", [&hash])?;
    }
    let saved: String = db.query_row("SELECT links_hash FROM task_meta", [], |r| r.get(0))?;
    anyhow::ensure!(saved == hash, "单聊关联迁移校验失败");
    // One-time confirmations belong to one boot. Keep the original dedup row.
    db.execute("DELETE FROM replay_tickets", [])?;
    Ok(())
}
fn elapsed(started: Instant) -> i64 {
    started.elapsed().as_millis() as i64
}
pub(super) fn issue(db: &Connection, scope: &str, id: &str, started: Instant) -> Db<()> {
    db.execute(
        "INSERT INTO replay_tickets(scope,id,version,issued,expires,deadline)
        SELECT ?1,?2,version,now,now+120000,?3 FROM replay_links,
        (SELECT CAST(unixepoch('subsec')*1000 AS INTEGER) AS now) WHERE active IS NOT ?1
        ON CONFLICT(scope) DO UPDATE SET id=excluded.id,version=excluded.version,
        issued=excluded.issued,expires=excluded.expires,deadline=excluded.deadline",
        params![scope, id, elapsed(started) + 120000],
    )?;
    Ok(())
}
fn active(db: &Connection) -> Db<(i64, Option<String>)> {
    Ok(db.query_row(
        "SELECT version,active FROM replay_links WHERE singleton=1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?)
}
const VALID:&str="SELECT t.scope,t.id,t.expires FROM replay_tickets t JOIN replay_links l ON t.version=l.version
 WHERE CAST(unixepoch('subsec')*1000 AS INTEGER) BETWEEN t.issued AND t.expires-1 AND t.deadline>?1";
pub(super) fn list(db: &Connection, started: Instant) -> Db<ReplayLinks> {
    let (version, active) = active(db)?;
    let mut q = db.prepare(&format!(
        "SELECT b.scope,b.location,b.owner,b.binding,b.thread_id,b.selected,t.id,t.expires
      FROM replay_bindings b LEFT JOIN ({VALID}) t ON t.scope=b.scope
      WHERE b.owner IS NOT NULL ORDER BY b.scope"
    ))?;
    let mut rows = q.query([elapsed(started)])?;
    let mut chats = Vec::new();
    while let Some(r) = rows.next()? {
        let scope: String = r.get(0)?;
        let (app, tenant, chat, _): (String, String, String, String) =
            decode(&r.get::<_, String>(1)?)?;
        let mut sessions: Vec<_> = r
            .get::<_, Option<String>>(4)?
            .map(ThreadId)
            .into_iter()
            .collect();
        if active.as_ref() == Some(&scope) {
            let mut stmt = db.prepare("SELECT id FROM replay_workbench ORDER BY id")?;
            sessions.extend(
                stmt.query_map([], |v| v.get(0).map(ThreadId))?
                    .collect::<rusqlite::Result<Vec<_>>>()?,
            );
        }
        chats.push(DirectChat {
            scope,
            app,
            tenant,
            chat,
            actor: r.get(2)?,
            binding: r.get(3)?,
            sessions,
            selected: r.get::<_, Option<String>>(5)?.map(ThreadId),
            ticket: r.get(6)?,
            expires: r.get(7)?,
        });
    }
    Ok(ReplayLinks {
        active,
        version,
        chats,
    })
}
// Only the explicit, local simulator console can display this value. Neither
// the web snapshot nor the database contains the code or the per-boot secret.
pub(super) fn code(db: &Connection, started: Instant, secret: Uuid, ticket: &str) -> Db<String> {
    let scope: String = db
        .query_row(
            &format!("{VALID} AND t.id=?2"),
            params![elapsed(started), ticket],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(Fault::Stale)?;
    let hash = Sha256::new()
        .chain_update(secret.as_bytes())
        .chain_update(scope)
        .chain_update(ticket)
        .finalize();
    Ok(format!("{hash:x}")[..16].to_owned())
}
pub(super) fn receipt(db: &Connection, id: &str, hash: Option<&str>) -> Db<Option<LinkReceipt>> {
    let row: Option<(String, String)> = db
        .query_row(
            "SELECT digest,receipt FROM replay_link_receipts WHERE request_id=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((saved, raw)) = row {
        if hash.is_some_and(|h| h != saved) {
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
fn consume(db: &Connection, scope: &str, ticket: &str) -> Db<()> {
    if db.execute(
        "DELETE FROM replay_tickets WHERE scope=? AND id=?",
        params![scope, ticket],
    )? != 1
    {
        return Err(Fault::Stale.into());
    }
    Ok(())
}
pub(super) fn apply(
    db: &mut Connection,
    cmd: LinkCommand,
    boot: &str,
    started: Instant,
    secret: Uuid,
) -> Db<LinkReceipt> {
    let hash = format!("{:x}", Sha256::digest(json(&cmd)?));
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if let Some(old) = receipt(&tx, &cmd.request, Some(&hash))? {
        return Ok(old);
    }
    let (version, previous) = active(&tx)?;
    let binding = tx
        .query_row(
            "SELECT binding FROM replay_bindings WHERE scope=? AND owner IS NOT NULL",
            [&cmd.scope],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(Fault::Stale)?;
    cmd.check(boot, version, previous.as_deref(), binding)?;
    let operation = match &cmd.action {
        LinkAction::Confirm {
            ticket,
            code: input,
        } => {
            if code(&tx, started, secret, ticket)? != *input {
                return Err(Fault::Stale.into());
            }
            consume(&tx, &cmd.scope, ticket)?;
            "confirm"
        }
        LinkAction::Cancel { ticket } => {
            consume(&tx, &cmd.scope, ticket)?;
            "cancel"
        }
        LinkAction::Revoke => "revoke",
        LinkAction::Select(target) => {
            let target = target.as_ref().map(|v| &v.0);
            if tx.execute("UPDATE replay_bindings SET selected=?1,binding=binding+1 WHERE scope=?2 AND selected IS NOT ?1
              AND (?1 IS NULL OR EXISTS(SELECT 1 FROM replay_workbench WHERE id=?1))",params![target,cmd.scope])?!=1{return Err(Fault::Stale.into())}
            "select"
        }
    };
    if matches!(cmd.action, LinkAction::Confirm { .. } | LinkAction::Revoke) {
        let target = matches!(cmd.action, LinkAction::Confirm { .. }).then_some(&cmd.scope);
        tx.execute("UPDATE replay_bindings SET selected=NULL,binding=binding+1 WHERE scope=? AND selected IS NOT NULL",[previous])?;
        tx.execute(
            "UPDATE replay_links SET active=?,version=version+1",
            [target],
        )?;
        tx.execute("DELETE FROM replay_tickets", [])?;
    }
    let result = LinkReceipt {
        request: cmd.request,
        scope: cmd.scope,
        version: active(&tx)?.0,
        operation: operation.into(),
    };
    tx.execute(
        "INSERT INTO replay_link_receipts VALUES(?,?,?)",
        params![result.request, hash, json(&result)?],
    )?;
    tx.commit()?;
    Ok(result)
}
