use super::*;
use lumo_domain::Fault;

pub(super) fn migrate(db: &Connection) -> Result<()> {
    const SQL: &str = include_str!("../migrations/019.sql");
    let hash = format!("{:x}", Sha256::digest(SQL));
    if db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? == 18 {
        db.execute_batch(SQL)?;
        db.execute("UPDATE task_meta SET defaults_hash=?", [&hash])?;
    }
    let saved: String = db.query_row("SELECT defaults_hash FROM task_meta", [], |r| r.get(0))?;
    ensure!(saved == hash, "实例设置迁移校验失败");
    Ok(())
}

pub struct Defaults {
    /// Empty for the host-wide fallback, otherwise an exact registered project path.
    pub project: String,
    pub version: i64,
    pub model: String,
    pub supervised: bool,
    pub prefer_queue: bool,
}
fn receipt(db: &Connection, id: &str, digest: Option<&str>) -> Result<Option<i64>, Error> {
    tasks::require_open(db, id)?;
    let found: Option<(String, i64)> = db
        .query_row(
            "SELECT digest,version FROM defaults_receipts WHERE request_id=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((hash, v)) = found {
        if digest.is_some_and(|d| d != hash) {
            return Err(Error::Reused);
        }
        return Ok(Some(v));
    }
    if digest.is_some() && (tasks::has_receipt(db, id)? || lookup(db, id)?.is_some()) {
        return Err(Error::Reused);
    }
    Ok(None)
}
impl Store {
    pub async fn defaults(&self) -> Result<Vec<Defaults>, Error> {
        self.call(|db|{
            let mut stmt=db.prepare("SELECT project,version,model,supervised,prefer_queue FROM codex_defaults ORDER BY project")?;
            let rows=stmt.query_map([],|r|Ok(Defaults{project:r.get(0)?,version:r.get(1)?,model:r.get(2)?,supervised:r.get(3)?,prefer_queue:r.get(4)?}))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        }).await
    }
    pub async fn defaults_receipt(
        &self,
        id: String,
        digest: Option<String>,
    ) -> Result<Option<i64>, Error> {
        self.call(move |db| receipt(db, &id, digest.as_deref()))
            .await
    }
    pub async fn save_defaults(
        &self,
        id: String,
        digest: String,
        config: Defaults,
    ) -> Result<i64, Error> {
        self.call(move |db|{
            let tx=db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if let Some(v)=receipt(&tx,&id,Some(&digest))? {return Ok(v)}
            let Defaults{project,version,model,supervised,prefer_queue}=config;
            if !project.is_empty() && !tx.query_row("SELECT EXISTS(SELECT 1 FROM projects WHERE path=?)",[&project],|r|r.get::<_,bool>(0))? {return Err(Fault::Invalid.into())}
            let current=tx.query_row("SELECT version FROM codex_defaults WHERE project=?",[&project],|r|r.get::<_,i64>(0)).optional()?.unwrap_or(0);
            if current!=version {return Err(Fault::Stale.into())}
            let next=version.checked_add(1).ok_or(Fault::Invalid)?;
            tx.execute("INSERT INTO codex_defaults(project,version,model,supervised,prefer_queue) VALUES(?,?,?,?,?)
                ON CONFLICT(project) DO UPDATE SET version=excluded.version,model=excluded.model,supervised=excluded.supervised,prefer_queue=excluded.prefer_queue",params![project,next,model,supervised,prefer_queue])?;
            tx.execute("INSERT INTO defaults_receipts VALUES(?,?,?)",params![id,digest,next])?;
            tx.commit()?;
            Ok(next)
        }).await
    }
}
