//! Single-owner settings store for one local workstation administrator.
pub mod bridge;
mod connection;
mod replies;
pub use replies::{ReplyReport, ReplyTarget};
pub use tasks::cards::{CardCheck, CardWrite};
mod defaults;
pub use connection::ConnectionView;
pub use defaults::Defaults;
mod tasks;
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, DirBuilder, File, OpenOptions},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    thread,
    time::Duration,
};
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

const CURRENT_VERSION: i64 = 25;
const SCHEMA: &str = include_str!("../migrations/001.sql");

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Task(#[from] lumo_domain::Fault),
    #[error("项目目录无效或无法访问")]
    InvalidPath,
    #[error("项目列表已更新，请刷新后重试")]
    Conflict,
    #[error("此目录已登记")]
    Duplicate,
    #[error("请求编号已用于其他操作")]
    Reused,
    #[error("存储服务暂时不可用")]
    Unavailable,
    #[error("存储操作失败")]
    Database(#[from] rusqlite::Error),
}

#[derive(Debug)]
pub struct ProjectReceipt {
    pub version: i64,
    pub path: String,
}
#[derive(Debug)]
pub struct Snapshot {
    pub version: i64,
    pub projects: Vec<String>,
}

type Job = Box<dyn FnOnce(&mut Connection) + Send>;
pub struct Store {
    pub server_id: String,
    pub epoch: String,
    pub boot: String,
    ready_connection: tokio::sync::watch::Sender<Option<String>>,
    link_secret: Uuid,
    started: std::time::Instant,
    changes: tokio::sync::watch::Sender<i64>,
    tx: mpsc::Sender<Option<Job>>,
    writer: std::sync::Mutex<Option<thread::JoinHandle<()>>>,
}

fn acquire(root: &Path) -> Result<File> {
    DirBuilder::new().recursive(true).mode(0o700).create(root)?;
    let meta = fs::symlink_metadata(root)?;
    ensure!(
        meta.is_dir()
            && meta.mode() & 0o077 == 0
            && meta.uid() == rustix::process::geteuid().as_raw(),
        "数据根须为当前用户的独立私有目录（权限 0700）"
    );
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .mode(0o600)
        .open(root.join("server.lock"))?;
    lock.try_lock()
        .context("无法取得数据目录独占锁，请检查已有的 Lumo Server")?;
    Ok(lock)
}
fn migrate(db: &mut Connection) -> Result<(String, String)> {
    db.busy_timeout(Duration::from_secs(2))?;
    let mode: String = db.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))?;
    ensure!(mode == "wal", "WAL mode unavailable");
    db.execute_batch("PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON; PRAGMA fullfsync=ON;")?;
    for (key, value) in [("synchronous", 2), ("foreign_keys", 1)] {
        ensure!(
            db.pragma_query_value(None, key, |r| r.get::<_, i64>(0))? == value,
            "unsupported SQLite setting {key}"
        );
    }
    let hash = format!("{:x}", Sha256::digest(SCHEMA.as_bytes()));
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    match tx.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? {
        0 => {
            tx.execute_batch(SCHEMA)?;
            tx.execute(
                "INSERT INTO host(singleton,server_id,epoch,schema_hash) VALUES(1,?,?,?)",
                params![Uuid::new_v4().to_string(), Uuid::new_v4().to_string(), hash],
            )?;
        }
        1..=CURRENT_VERSION => {}
        n => anyhow::bail!("不支持的数据库版本 {n}"),
    }
    let (server_id, epoch, saved): (String, String, String) = tx.query_row(
        "SELECT server_id,epoch,schema_hash FROM host WHERE singleton=1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    ensure!(saved == hash, "数据库迁移校验失败");
    tasks::migrate_and_recover(&tx)?;
    tx.commit()?;
    Ok((server_id, epoch))
}

impl Store {
    pub fn open(root: &Path) -> Result<Self> {
        Self::start(root, true)
    }
    /// Unattended desktop startup can initialize a fresh root or recover the
    /// current schema. Only a foreground administrator can initiate an upgrade.
    pub fn open_current(root: &Path) -> Result<Self> {
        Self::start(root, false)
    }
    fn start(root: &Path, allow_upgrade: bool) -> Result<Self> {
        let lock = acquire(root)?;
        let path = root.join("lumo.sqlite3");
        let existing = path.try_exists()?;
        let mut db = Connection::open(path)?;
        if !allow_upgrade && existing {
            let version = db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?;
            ensure!(
                version == CURRENT_VERSION,
                "试用主机不能自动升级数据库，请先停机备份并核对版本"
            );
        }
        let (server_id, epoch) = migrate(&mut db)?;
        let changes = tokio::sync::watch::channel(tasks::cursor(&db)?).0;
        let (tx, mut rx) = mpsc::channel::<Option<Job>>(32);
        let writer = thread::Builder::new()
            .name("lumo-db".into())
            .spawn(move || {
                while let Some(job) = rx.blocking_recv() {
                    match job {
                        Some(job) => job(&mut db),
                        None => rx.close(),
                    }
                }
                drop(db);
                drop(lock);
            })?;
        Ok(Self {
            server_id,
            epoch,
            boot: Uuid::new_v4().to_string(),
            ready_connection: tokio::sync::watch::channel(None).0,
            link_secret: Uuid::new_v4(),
            started: std::time::Instant::now(),
            changes,
            tx,
            writer: std::sync::Mutex::new(Some(writer)),
        })
    }
    /// Close admission, drain queued jobs and wait for SQLite and the lock to close.
    /// Called on a blocking thread after stopping the application workers.
    pub fn close(&self) -> Result<()> {
        let mut writer = self.writer.lock().map_err(|_| Error::Unavailable)?;
        if let Some(handle) = writer.take() {
            let _ = self.tx.blocking_send(None);
            handle.join().map_err(|_| Error::Unavailable)?;
        }
        Ok(())
    }
    async fn call<T: Send + 'static>(
        &self,
        job: impl FnOnce(&mut Connection) -> Result<T, Error> + Send + 'static,
    ) -> Result<T, Error> {
        let (send, recv) = oneshot::channel();
        self.tx
            .send(Some(Box::new(move |db| {
                let _ = send.send(job(db));
            })))
            .await
            .map_err(|_| Error::Unavailable)?;
        recv.await.map_err(|_| Error::Unavailable)?
    }
    pub async fn settings(&self) -> Result<Snapshot, Error> {
        self.call(|db| {
            let version = db.query_row("SELECT version FROM host", [], |r| r.get(0))?;
            let mut stmt = db.prepare("SELECT path FROM projects ORDER BY version DESC")?;
            let projects = stmt
                .query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            Ok(Snapshot { version, projects })
        })
        .await
    }
    pub async fn receipt(&self, id: String) -> Result<Option<ProjectReceipt>, Error> {
        self.call(move |db| {
            tasks::require_open(db, &id)?;
            Ok(lookup(db, &id)?.map(|(_, _, r)| r))
        })
        .await
    }
    pub async fn add(
        &self,
        id: String,
        expected: i64,
        path: String,
    ) -> Result<ProjectReceipt, Error> {
        self.call(move |db| add(db, &id, expected, &path)).await
    }
}

fn lookup(db: &Connection, id: &str) -> rusqlite::Result<Option<(String, i64, ProjectReceipt)>> {
    db.query_row(
        "SELECT original_path, expected_version, version, path
         FROM receipts JOIN projects USING(version) WHERE request_id = ?",
        [id],
        |row| {
            let receipt = ProjectReceipt {
                version: row.get(2)?,
                path: row.get(3)?,
            };
            Ok((row.get(0)?, row.get(1)?, receipt))
        },
    )
    .optional()
}
fn add(db: &mut Connection, id: &str, expected: i64, input: &str) -> Result<ProjectReceipt, Error> {
    // Replays must not depend on a directory still existing or pointing to the same location.
    if let Some((old, version, receipt)) = lookup(db, id)? {
        return if old == input && version == expected {
            Ok(receipt)
        } else {
            Err(Error::Reused)
        };
    }
    tasks::require_open(db, id)?;
    if tasks::has_receipt(db, id)? {
        return Err(Error::Reused);
    }
    let raw = PathBuf::from(input);
    if !raw.is_absolute() {
        return Err(Error::InvalidPath);
    }
    let canonical = raw.canonicalize().map_err(|_| Error::InvalidPath)?;
    fs::read_dir(&canonical).map_err(|_| Error::InvalidPath)?;
    let path = canonical
        .into_os_string()
        .into_string()
        .map_err(|_| Error::InvalidPath)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if tx.execute(
        "UPDATE host SET version=version+1 WHERE singleton=1 AND version=?",
        [expected],
    )? != 1
    {
        return Err(Error::Conflict);
    }
    let version = expected + 1;
    if tx.execute(
        "INSERT INTO projects(path,version) VALUES(?,?) ON CONFLICT(path) DO NOTHING",
        params![path, version],
    )? != 1
    {
        return Err(Error::Duplicate);
    }
    tx.execute(
        "INSERT INTO receipts VALUES(?,?,?,?)",
        params![id, input, expected, version],
    )?;
    tx.commit()?;
    Ok(ProjectReceipt { version, path })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exclusive_until_released() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("private");
        let file = acquire(&root).unwrap();
        assert!(acquire(&root).is_err());
        drop(file);
        assert!(acquire(&root).is_ok());
    }
    #[test]
    fn upgrade_preserves_v1_identity_settings_and_receipts() {
        let temp = tempfile::tempdir().unwrap();
        let mut db = Connection::open(temp.path().join("db")).unwrap();
        db.execute_batch(SCHEMA).unwrap();
        let hash = format!("{:x}", Sha256::digest(SCHEMA.as_bytes()));
        db.execute("INSERT INTO host VALUES(1,'server','epoch',1,?)", [hash])
            .unwrap();
        db.execute_batch("INSERT INTO projects VALUES('/legacy',1); INSERT INTO receipts VALUES('saved','/legacy',0,1);").unwrap();
        assert_eq!(migrate(&mut db).unwrap(), ("server".into(), "epoch".into()));
        assert_eq!(lookup(&db, "saved").unwrap().unwrap().2.path, "/legacy");
        assert_eq!(tasks::cursor(&db).unwrap(), 0);
        db.execute_batch("UPDATE task_meta SET schema_hash='modified'")
            .unwrap();
        assert!(migrate(&mut db).is_err());
    }
    #[test]
    fn migration_rejects_unrecognized_state() {
        let temp = tempfile::tempdir().unwrap();
        let mut db = Connection::open(temp.path().join("db")).unwrap();
        let host = migrate(&mut db).unwrap();
        assert_eq!(host, migrate(&mut db).unwrap());
        db.execute_batch("PRAGMA user_version=26;").unwrap();
        assert!(migrate(&mut db).is_err());
        db.execute_batch("PRAGMA user_version=25; UPDATE task_meta SET cards_hash='modified';")
            .unwrap();
        assert!(migrate(&mut db).is_err());
        db.execute_batch("UPDATE task_meta SET closures_hash='modified';")
            .unwrap();
        assert!(migrate(&mut db).is_err());
        db.execute_batch("UPDATE task_meta SET commits_hash='modified';")
            .unwrap();
        assert!(migrate(&mut db).is_err());
        db.execute_batch("UPDATE task_meta SET ranges_hash='modified';")
            .unwrap();
        assert!(migrate(&mut db).is_err());
        db.execute("UPDATE host SET schema_hash='modified'", [])
            .unwrap();
        assert!(migrate(&mut db).is_err());
    }
    #[test]
    fn commits_project_and_receipt_once() {
        let temp = tempfile::tempdir().unwrap();
        let mut db = Connection::open(temp.path().join("db")).unwrap();
        migrate(&mut db).unwrap();
        let dir = temp.path().join("测试");
        fs::create_dir(&dir).unwrap();
        let path = dir.to_str().unwrap();
        assert_eq!(add(&mut db, "a", 0, path).unwrap().version, 1);
        assert!(matches!(add(&mut db, "b", 0, path), Err(Error::Conflict)));
        assert!(matches!(add(&mut db, "c", 1, path), Err(Error::Duplicate)));
        assert!(lookup(&db, "c").unwrap().is_none());
        fs::remove_dir(&dir).unwrap();
        assert_eq!(add(&mut db, "a", 0, path).unwrap().version, 1);
        assert!(matches!(add(&mut db, "a", 1, path), Err(Error::Reused)));
        assert_eq!(
            add(&mut db, "b", 1, temp.path().to_str().unwrap())
                .unwrap()
                .version,
            2
        );
    }
}
