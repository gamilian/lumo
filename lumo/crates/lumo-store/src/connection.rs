//! Live observations are independent of replay, task admission and Agent availability.
use super::*;
use lumo_domain::{Fault, FeishuSource, FeishuText, Received};

pub(super) fn migrate(db: &Connection) -> Result<()> {
    const SQL: &str = include_str!("../migrations/022.sql");
    let hash = format!("{:x}", Sha256::digest(SQL));
    if db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? == 21 {
        db.execute_batch(SQL)?;
        db.execute("UPDATE task_meta SET connection_hash=?", [&hash])?;
    }
    let saved: String = db.query_row("SELECT connection_hash FROM task_meta", [], |r| r.get(0))?;
    ensure!(saved == hash, "飞书连接迁移校验失败");
    db.execute("UPDATE feishu_connection SET generation=NULL", [])?;
    Ok(())
}
pub struct ConnectionView {
    pub version: i64,
    pub source: FeishuSource,
    pub total: u32,
    pub recent: Vec<(FeishuText, i64)>,
}
fn receipt(db: &Connection, id: &str, hash: Option<&str>) -> Result<Option<i64>, Error> {
    tasks::require_open(db, id)?;
    let row: Option<(String, i64)> = db
        .query_row(
            "SELECT digest,version FROM feishu_controls WHERE request_id=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((saved, v)) = row {
        if hash.is_some_and(|h| h != saved) {
            return Err(Error::Reused);
        }
        return Ok(Some(v));
    }
    if hash.is_some() && (tasks::has_receipt(db, id)? || lookup(db, id)?.is_some()) {
        return Err(Error::Reused);
    }
    Ok(None)
}
fn read_config(db: &Connection) -> Result<(i64, FeishuSource), Error> {
    Ok(db.query_row(
        "SELECT version,app,tenant,bot FROM feishu_connection WHERE singleton=1",
        [],
        |r| {
            Ok((
                r.get(0)?,
                FeishuSource {
                    app_id: r.get(1)?,
                    tenant: r.get(2)?,
                    bot: r.get(3)?,
                },
            ))
        },
    )?)
}
fn view(db: &Connection) -> Result<ConnectionView, Error> {
    let (version, source) = read_config(db)?;
    let total = db.query_row(
        "SELECT count(*) FROM feishu_received WHERE app=? AND tenant=?",
        params![source.app_id, source.tenant],
        |r| r.get(0),
    )?;
    let mut stmt=db.prepare("SELECT event,received_ms FROM feishu_received WHERE app=? AND tenant=? ORDER BY seq DESC LIMIT 20")?;
    let mut rows = stmt.query(params![source.app_id, source.tenant])?;
    let mut recent = Vec::new();
    while let Some(r) = rows.next()? {
        recent.push((
            serde_json::from_str(&r.get::<_, String>(0)?).map_err(|_| Error::Unavailable)?,
            r.get(1)?,
        ));
    }
    Ok(ConnectionView {
        version,
        source,
        total,
        recent,
    })
}
fn observe(
    db: &mut Connection,
    generation: &str,
    event: &FeishuText,
    boot: &str,
) -> Result<Received, Error> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (source, review) = tx
        .query_row(
            "SELECT app,tenant,bot,review FROM feishu_connection WHERE generation=?",
            [generation],
            |r| {
                Ok((
                    FeishuSource {
                        app_id: r.get(0)?,
                        tenant: r.get(1)?,
                        bot: r.get(2)?,
                    },
                    r.get::<_, bool>(3)?,
                ))
            },
        )
        .optional()?
        .ok_or(Fault::Stale)?;
    if !source.admits(event) {
        return Err(Fault::Invalid.into());
    }
    let raw = serde_json::to_string(event).map_err(|_| Error::Unavailable)?;
    let n = tx.execute(
        "INSERT INTO feishu_received(app,tenant,message_id,generation,event,received_ms)
        VALUES(?,?,?,?,?,CAST(unixepoch('subsec')*1000 AS INTEGER))
        ON CONFLICT(app,tenant,message_id) DO NOTHING",
        params![
            event.app_id,
            event.tenant,
            event.message_id,
            generation,
            raw
        ],
    )?;
    let result = if n == 1 {
        if review
            && !tasks::admission::register(&tx, event, &source.bot, boot, tx.last_insert_rowid())?
        {
            return Ok(Received::Conflict);
        }
        Received::Stored
    } else {
        let old: String = tx.query_row(
            "SELECT event FROM feishu_received WHERE app=? AND tenant=? AND message_id=?",
            params![event.app_id, event.tenant, event.message_id],
            |r| r.get(0),
        )?;
        if raw == old {
            Received::Duplicate
        } else {
            Received::Conflict
        }
    };
    tx.commit()?;
    Ok(result)
}
impl Store {
    pub async fn connection_config(&self) -> Result<(i64, FeishuSource), Error> {
        self.call(|db| read_config(db)).await
    }

    /// Connection-only hosts have no task executor. Close via the same
    /// single-writer transaction used by hosts with a running executor.
    pub async fn close_connection_request(&self, id: String, boot: String) -> Result<bool, Fault> {
        if self.boot != boot {
            return Err(Fault::Stale);
        }
        lumo_ports::Journal::close_request(self, id).await
    }
    pub async fn connection_view(&self) -> Result<ConnectionView, Error> {
        self.call(|db| view(db)).await
    }
    pub async fn connection_receipt(
        &self,
        id: String,
        hash: Option<String>,
    ) -> Result<Option<i64>, Error> {
        self.call(move |db| receipt(db, &id, hash.as_deref())).await
    }
    pub async fn change_connection(
        &self,
        id: String,
        hash: String,
        version: i64,
        source: FeishuSource,
        generation: Option<String>,
        mode: (bool, bool, bool),
    ) -> Result<i64, Error> {
        self.call(move |db| {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if receipt(&tx, &id, Some(&hash))?.is_some() {
                return Err(Fault::Stale.into());
            }
            crate::replies::interrupt(&tx)?;
            let next = version.checked_add(1).ok_or(Fault::Invalid)?;
            let changed = tx.execute(
                "UPDATE feishu_connection SET version=?,app=?,tenant=?,bot=?,generation=?,review=?,replies=?,cards=?
                WHERE singleton=1 AND version=?",
                params![
                    next,
                    source.app_id,
                    source.tenant,
                    source.bot,
                    generation,
                    mode.0,mode.1,mode.2,
                    version
                ],
            )?;
            if changed != 1 {
                return Err(Fault::Stale.into());
            }
            tx.execute(
                "INSERT INTO feishu_controls VALUES(?,?,?)",
                params![id, hash, next],
            )?;
            tx.commit()?;
            Ok(next)
        })
        .await
    }
    // Never persist readiness. A worker that cannot write SQLite must still
    // be able to withdraw its signal, without touching a successor.
    pub fn connection_ready(&self, generation: &str, ready: bool) {
        self.ready_connection.send_if_modified(|slot| {
            if ready {
                *slot = Some(generation.to_owned())
            } else if slot.as_deref() == Some(generation) {
                *slot = None
            } else {
                return false;
            }
            true
        });
    }
    // A stop or replacement may already have invalidated this generation.
    pub async fn retire_connection(&self, generation: String) -> Result<(), Error> {
        self.call(move |db| {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if tx.execute(
                "UPDATE feishu_connection SET generation=NULL WHERE generation=?",
                [generation],
            )? == 1
            {
                crate::replies::interrupt(&tx)?;
            }
            tx.commit()?;
            Ok(())
        })
        .await
    }
    pub async fn observe_feishu(
        &self,
        generation: String,
        event: FeishuText,
    ) -> Result<Received, Error> {
        let boot = self.boot.clone();
        self.call(move |db| observe(db, &generation, &event, &boot))
            .await
    }
}
