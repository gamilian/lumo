use super::*;
const SQL: &str = include_str!("../../migrations/006.sql");
pub(super) fn migrate(db: &Connection) -> anyhow::Result<()> {
    let hash = format!("{:x}", Sha256::digest(SQL));
    if db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? == 5 {
        db.execute_batch(SQL)?;
        db.execute("UPDATE task_meta SET setup_hash=?", [&hash])?;
        // v5 had no leases. Preserve possible writers of existing checkouts on upgrade.
        let mut statement=db.prepare("SELECT threads.workspace,runs.state FROM threads JOIN runs ON threads.id=runs.thread_id WHERE runs.blocking=1")?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let run: Run = decode(&row.get::<_, String>(1)?)?;
            if run.owner > 0
                && matches!(
                    run.phase,
                    Phase::Marked | Phase::Running | Phase::Stopping | Phase::Unknown
                )
            {
                leases(db, &decode(&row.get::<_, String>(0)?)?, &run)?;
            }
        }
    }
    let saved: String = db.query_row("SELECT setup_hash FROM task_meta", [], |r| r.get(0))?;
    anyhow::ensure!(hash == saved, "初始化迁移校验失败");
    db.execute("UPDATE resource_leases SET uncertain=1", [])?;
    Ok(())
}
fn config(db: &Connection, project: &str, source: &str) -> Db<Option<SetupConfig>> {
    let raw: Option<String> = db
        .query_row(
            "SELECT config FROM project_setup WHERE project=? AND source=?",
            params![project, source],
            |r| r.get(0),
        )
        .optional()?;
    raw.as_deref().map(decode).transpose()
}
pub(super) fn get(db: &Connection, project: String, source: String) -> Db<Option<SetupConfig>> {
    config(db, &project, &source)
}
impl Store {
    pub(super) async fn lookup_setup(&self, id: String, hash: Option<String>) -> Db<Option<i64>> {
        self.call(move |db| receipt(db, &id, hash.as_deref())).await
    }
    pub(super) async fn write_setup(
        &self,
        id: String,
        hash: String,
        project: String,
        mut cfg: SetupConfig,
    ) -> Db<i64> {
        self.call(move |db| {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if let Some(v) = receipt(&tx,&id,Some(&hash))? { return Ok(v); }
            cfg.validate()?;
            let source = cfg.source.path.to_str().ok_or(Fault::Workspace)?;
            let previous = config(&tx,&project,source)?;
            if previous.map_or(0,|p|p.version)!=cfg.version { return Err(Error::Conflict); }
            cfg.version+=1;
            tx.execute(
                "INSERT INTO project_setup(project,source,version,config) VALUES(?,?,?,?)
                 ON CONFLICT(project,source) DO UPDATE SET version=excluded.version,config=excluded.config",
                params![project,source,cfg.version,json(&cfg)?],
            )?;
            tx.execute("INSERT INTO setup_receipts VALUES(?,?,?)",params![id,hash,cfg.version])?;
            tx.commit()?;
            Ok(cfg.version)
        }).await
    }
}
fn receipt(db: &Connection, id: &str, hash: Option<&str>) -> Db<Option<i64>> {
    let row: Option<(String, i64)> = db
        .query_row(
            "SELECT digest,version FROM setup_receipts WHERE request_id=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((stored, v)) = row {
        if hash.is_some_and(|h| h != stored) {
            return Err(Error::Reused);
        }
        return Ok(Some(v));
    }
    require_open(db, id)?;
    if hash.is_some() && (super::has_receipt(db, id)? || crate::lookup(db, id)?.is_some()) {
        return Err(Error::Reused);
    }
    Ok(None)
}
pub(super) fn leases(db: &Connection, ws: &Workspace, run: &Run) -> Db<()> {
    let register = |path: &std::path::Path, identity: String| -> Db<()> {
        let key = path.to_str().ok_or(Fault::Workspace)?;
        db.execute("INSERT INTO resource_leases(owner,resource,identity,boot) VALUES(?,?,?,?) ON CONFLICT(owner,resource) DO UPDATE SET identity=excluded.identity",params![run.owner,key,identity,run.boot])?;
        Ok(())
    };
    if let Some(g) = &ws.git {
        register(&g.source.path, json(&g.source)?)?;
        for r in &g.repositories {
            register(&r.path, json(&r.checkout)?)?;
        }
    } else {
        register(ws.project_path(), json(&(ws.device, ws.inode))?)?;
    }
    Ok(())
}
pub(super) fn settle(db: &Connection, id: &ThreadId, run: &mut Run, restart: bool) -> Db<()> {
    let raw: String = db.query_row("SELECT workspace FROM threads WHERE id=?", [&id.0], |r| {
        r.get(0)
    })?;
    let mut ws: Workspace = decode(&raw)?;
    let mut changed = false;
    let mut uncertain =
        run.writers_uncertain || run.phase == Phase::Unknown || (restart && run.delivered);
    if let Some(g) = &mut ws.git {
        for r in &mut g.repositories {
            if let Some(s) = &mut r.setup {
                // Only user input needs a recoverable copy. A standalone setup
                // decision has no prompt to deliver, even when interrupted.
                if !s.ready() && !run.repair_only && run.attempt.is_none() && !run.delivered {
                    run.preparation_input = true;
                }
                // Shared checkout metadata is visible to all peers. Only the attempt
                // executing setup can settle its command, including during recovery.
                if s.owner.is_some_and(|owner| owner != run.owner) {
                    continue;
                }
                if s.state == SetupState::Marked {
                    s.state = SetupState::Unknown;
                    s.message = "初始化命令可能已执行，请先核实现场".into();
                    changed = true;
                }
                if s.state == SetupState::Unknown {
                    uncertain = true;
                }
                if restart && matches!(s.state, SetupState::Copying | SetupState::Claimed) {
                    s.state = SetupState::Failed;
                    s.message = "准备中断，请检查已复制的文件".into();
                    changed = true;
                }
            }
        }
    }
    if changed {
        db.execute(
            "UPDATE threads SET workspace=? WHERE id=?",
            params![json(&ws)?, id.0],
        )?;
        cleanup::sync_shared(db, id, &ws)?;
    }
    if uncertain {
        db.execute(
            "UPDATE resource_leases SET uncertain=1 WHERE owner=?",
            [run.owner],
        )?;
    } else {
        db.execute("DELETE FROM resource_leases WHERE owner=?", [run.owner])?;
    }
    Ok(())
}
// The source is shared by independent checkouts. Restrict the writer's actual
// directories only. A checkout with a live, known owner can still be shared.
pub(super) fn restricted(db: &Connection, ws: &Workspace) -> Db<bool> {
    let pending = |path: &std::path::Path| -> Db<bool> {
        let key = path.to_str().ok_or(Fault::Workspace)?;
        Ok(db.query_row(
            "SELECT EXISTS(SELECT 1 FROM resource_leases WHERE resource=?1 AND uncertain=1 UNION ALL SELECT 1 FROM checkout_writers WHERE resource=?1)",
            [key],
            |r| r.get(0),
        )?)
    };
    if let Some(g) = &ws.git {
        for r in &g.repositories {
            if pending(&r.path)? {
                return Ok(true);
            }
        }
        Ok(false)
    } else {
        pending(&ws.path)
    }
}
pub(super) fn check_access(db: &Connection, ws: &Workspace) -> Db<()> {
    if restricted(db, ws)? {
        return Err(Fault::Restricted.into());
    }
    Ok(())
}
pub(super) fn require_ready(db: &Connection, id: &ThreadId) -> Db<()> {
    let raw: String = db.query_row("SELECT workspace FROM threads WHERE id=?", [&id.0], |r| {
        r.get(0)
    })?;
    let ws: Workspace = decode(&raw)?;
    check_access(db, &ws)?;
    if let Some(g) = ws.git
        && g.repositories
            .iter()
            .any(|r| r.setup.as_ref().is_some_and(|s| !s.ready()))
    {
        return Err(Fault::GitPreparation("请先处理未完成的初始化，等待项已保留".into()).into());
    }
    Ok(())
}
pub(super) fn decision(db: &Connection, id: &ThreadId, d: &SetupDecision) -> Db<()> {
    let raw: String = db.query_row("SELECT workspace FROM threads WHERE id=?", [&id.0], |r| {
        r.get(0)
    })?;
    let ws: Workspace = decode(&raw)?;
    check_access(db, &ws)?;
    let g = ws
        .git
        .as_ref()
        .filter(|g| g.shared.is_none() || g.repositories.iter().any(|r| r.generation.is_some()))
        .ok_or(Fault::Stale)?;
    let repo = g
        .repositories
        .iter()
        .find(|r| {
            r.setup
                .as_ref()
                .is_some_and(|s| s.token == d.token && s.actionable())
        })
        .ok_or(Fault::Stale)?;
    if db.query_row(
        "SELECT EXISTS(SELECT 1 FROM resource_leases WHERE resource=?)",
        [repo.path.to_str().ok_or(Fault::Workspace)?],
        |r| r.get::<_, bool>(0),
    )? {
        return Err(Fault::Unresolved.into());
    }
    Ok(())
}
