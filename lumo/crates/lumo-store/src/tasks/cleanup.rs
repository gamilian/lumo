//! Serialized ownership changes. No filesystem calls during a transaction.
use super::*;
use std::collections::BTreeMap;

pub(super) fn migrate(db: &Connection) -> anyhow::Result<()> {
    const SQL: &str = include_str!("../../migrations/018.sql");
    let hash = format!("{:x}", Sha256::digest(SQL));
    if db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? == 17 {
        db.execute_batch(SQL)?;
        db.execute("UPDATE task_meta SET cleanup_hash=?", [&hash])?;
    }
    let saved: String = db.query_row("SELECT cleanup_hash FROM task_meta", [], |r| r.get(0))?;
    anyhow::ensure!(saved == hash, "工作树清理迁移校验失败");
    if db.execute(
        "UPDATE cleanups SET phase=CASE WHEN phase='marked' THEN 'unknown' ELSE 'rejected' END
         WHERE phase IN ('accepted','claimed','marked')",
        [],
    )? != 0
    {
        bump(db)?;
    }
    Ok(())
}
fn workspace(db: &Connection, id: &ThreadId) -> Db<Workspace> {
    let raw: String = db.query_row("SELECT workspace FROM threads WHERE id=?", [&id.0], |r| {
        r.get(0)
    })?;
    decode(&raw)
}
pub(super) fn verify_share(db: &Connection, ws: &Workspace) -> Db<()> {
    if let Some(id) = ws.git.as_ref().and_then(|g| g.shared.as_ref()) {
        let mut latest = workspace(db, id)?;
        latest.git.as_mut().ok_or(Fault::Workspace)?.shared = Some(id.clone());
        if &latest != ws {
            return Err(Fault::Stale.into());
        }
    }
    Ok(())
}
// The follow-up and this cancellation commit or roll back together. A marked
// removal may already be in Git, so it must retain its exclusive reservation.
pub(super) fn follow_up(db: &Connection, id: &ThreadId) -> Db<()> {
    db.execute(
        "UPDATE cleanups SET phase='rejected' WHERE phase IN ('accepted','claimed')
         AND resource IN (SELECT json_extract(r.value,'$.path') FROM threads t,
         json_each(t.workspace,'$.git.repositories') r WHERE t.id=?)",
        [&id.0],
    )?;
    let reserved: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM threads t,json_each(t.workspace,'$.git.repositories') r
         JOIN cleanups c ON c.resource=json_extract(r.value,'$.path')
         WHERE t.id=? AND c.phase NOT IN ('removed','rejected'))",
        [&id.0],
        |r| r.get(0),
    )?;
    if reserved {
        return Err(Fault::Restricted.into());
    }
    Ok(())
}
fn save(db: &Connection, id: &ThreadId, ws: &Workspace) -> Db<()> {
    if db.execute(
        "UPDATE threads SET workspace=? WHERE id=?",
        params![json(ws)?, id.0],
    )? != 1
    {
        return Err(Fault::Stale.into());
    }
    Ok(())
}
pub(super) fn sync_shared(db: &Connection, id: &ThreadId, ws: &Workspace) -> Db<()> {
    let Some(g) = &ws.git else { return Ok(()) };
    if !g.repositories.iter().any(|r| r.generation.is_some()) {
        return Ok(());
    }
    let mut stmt = db.prepare(
        "SELECT id,workspace FROM threads WHERE id!=? AND json_extract(workspace,'$.path')=?",
    )?;
    let peers = stmt
        .query_map(params![id.0, ws.path.to_str()], |r| {
            Ok((ThreadId(r.get(0)?), r.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (peer, raw) in peers {
        let mut other: Workspace = decode(&raw)?;
        let project = other.git.as_mut().ok_or(Fault::Workspace)?;
        for r in g.repositories.iter().filter(|r| r.generation.is_some()) {
            let old = project
                .repositories
                .iter_mut()
                .find(|p| {
                    p.path == r.path
                        && p.branch == r.branch
                        && p.source == r.source
                        && p.generation == r.generation
                })
                .ok_or(Fault::Stale)?;
            *old = r.clone();
        }
        other.inode = ws.inode;
        other.device = ws.device;
        save(db, &peer, &other)?;
    }
    Ok(())
}
fn inventory(db: &Connection, own: Option<&str>) -> Db<Vec<ManagedTree>> {
    let mut rows=db.prepare(
        "SELECT t.id,t.workspace,t.version,t.codex IS NOT NULL,a.revision,a.last_ms,a.settled_ms,a.blocked
         FROM threads t JOIN thread_status a ON t.id=a.thread_id ORDER BY t.id",
    )?;
    let mut rows = rows.query([])?;
    let mut trees = BTreeMap::new();
    while let Some(row) = rows.next()? {
        let ws: Workspace = decode(&row.get::<_, String>(1)?)?;
        let Some(g) = ws.git else { continue };
        let user = TreeUser {
            thread: ThreadId(row.get(0)?),
            revision: row.get(4)?,
            version: row.get(2)?,
            last: row.get(5)?,
            settled: row.get(6)?,
            blocked: row.get(7)?,
            codex: row.get(3)?,
        };
        for r in g.repositories {
            if r.checkout.is_none() && r.removed_head.is_none() {
                continue;
            }
            let t = trees.entry(r.path.clone()).or_insert_with(|| ManagedTree {
                project: g.source.path.to_string_lossy().into_owned(),
                root: ws.path.clone(),
                repo: r.clone(),
                users: vec![],
                blockers: vec![],
                last_request: None,
                uncertain: false,
            });
            if t.repo != r || t.root != ws.path {
                t.blockers.push("共享检出记录不一致".into())
            }
            t.users.push(user.clone());
        }
    }
    for t in trees.values_mut() {
        let path = t.repo.path.to_str().ok_or(Fault::Workspace)?;
        t.last_request=db.query_row(
            "SELECT request_id FROM cleanups WHERE resource=?1 AND request_id IS NOT ?2 ORDER BY rowid DESC LIMIT 1",
            params![path,own],|r|r.get(0),
        ).optional()?;
        if t.owner().is_none() {
            t.blockers.push("无法核实原始对话".into())
        }
        if t.users.iter().any(|u| u.settled.is_none()) {
            t.blockers.push("仍有未结项的对话".into())
        }
        if t.users.iter().any(|u| u.blocked) {
            t.blockers.push("有关联任务、队列或写入尚未结束".into())
        }
        if t.repo.setup.as_ref().is_some_and(|s| !s.ready()) {
            t.blockers.push("初始化尚未完成".into())
        }
        for (sql, reason) in [
            (
                "SELECT EXISTS(SELECT 1 FROM resource_leases WHERE resource=?1)",
                "任务或后台写入仍占用目录",
            ),
            (
                "SELECT EXISTS(SELECT 1 FROM terminals WHERE resource=?1 AND state IN ('live','unknown'))",
                "终端运行中或退出待核实",
            ),
            (
                "SELECT EXISTS(SELECT 1 FROM git_commits WHERE resource=?1 AND phase!='done' UNION ALL SELECT 1 FROM checkout_edits WHERE resource=?1 AND phase!='done')",
                "Git 写入未结束或待核实",
            ),
        ] {
            if db.query_row(sql, [path], |r| r.get::<_, bool>(0))? {
                t.blockers.push(reason.into())
            }
        }
        let phase:Option<String>=db.query_row(
            "SELECT phase FROM cleanups WHERE resource=?1 AND request_id IS NOT ?2 AND phase NOT IN ('removed','rejected')",
            params![path,own],|r|r.get(0),
        ).optional()?;
        if let Some(phase) = phase {
            t.uncertain = phase == "unknown";
            t.blockers.push(
                if phase == "unknown" {
                    "清理结果待核实"
                } else {
                    "正在清理"
                }
                .into(),
            )
        }
    }
    Ok(trees.into_values().collect())
}
pub(super) fn trees(db: &Connection) -> Db<Vec<ManagedTree>> {
    inventory(db, None)
}
fn check(db: &Connection, work: &CleanupWork, own: Option<&str>) -> Db<()> {
    if !work.tree.available() || !inventory(db, own)?.contains(&work.tree) {
        return Err(Fault::Stale.into());
    }
    Ok(())
}
fn record(request: CleanupRequest, phase: String) -> CleanupRecord {
    let detail = match phase.as_str() {
        "removed" => "已清理目录，任务分支和历史已保留",
        "unknown" => "清理结果待核实，已限制目录写入。请保留现场，不要重试。",
        "rejected" => "未执行移除，已有新活动或无法核实现场，请重新预览",
        _ => "已受理，正在核实工作树",
    };
    CleanupRecord {
        request,
        phase,
        detail: detail.into(),
    }
}
pub(super) fn lookup(
    db: &Connection,
    id: &str,
    req: Option<&CleanupRequest>,
) -> Db<Option<CleanupRecord>> {
    if let Some((raw, phase)) = db
        .query_row(
            "SELECT work,phase FROM cleanups WHERE request_id=?",
            [id],
            |r| Ok((r.get::<_, String>(0)?, r.get(1)?)),
        )
        .optional()?
    {
        let w: CleanupWork = decode(&raw)?;
        if req.is_some_and(|q| *q != w.request) {
            return Err(Fault::Reused.into());
        }
        return Ok(Some(record(w.request, phase)));
    }
    require_open(db, id)?;
    if req.is_some() && (has_receipt(db, id)? || crate::lookup(db, id)?.is_some()) {
        return Err(Fault::Reused.into());
    }
    Ok(None)
}
pub(super) fn reserve(
    db: &mut Connection,
    work: CleanupWork,
    boot: &str,
    notify: &watch::Sender<i64>,
) -> Db<(CleanupRecord, bool)> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let q = &work.request;
    if let Some(old) = lookup(&tx, &q.id, Some(q))? {
        return Ok((old, false));
    }
    if q.boot != boot || work.tree.repo.path.to_str() != Some(&q.path) {
        return Err(Fault::Stale.into());
    }
    check(&tx, &work, None)?;
    tx.execute(
        "INSERT INTO cleanups VALUES(?,?,?,?,'accepted')",
        params![q.id, q.path, boot, json(&work)?],
    )?;
    let pos = bump(&tx)?;
    tx.commit()?;
    notify.send_replace(pos);
    Ok((record(work.request, "accepted".into()), true))
}
fn removed(db: &Connection, w: &CleanupWork) -> Db<()> {
    for u in &w.tree.users {
        let mut ws = workspace(db, &u.thread)?;
        let r = ws
            .git
            .as_mut()
            .and_then(|g| g.repositories.iter_mut().find(|r| **r == w.tree.repo))
            .ok_or(Fault::Stale)?;
        r.checkout = None;
        r.removed_head = Some(w.request.head.clone());
        r.generation = Some(w.request.id.clone());
        r.setup = None;
        r.failure = None;
        if ws.path == r.path {
            ws.device = 0;
            ws.inode = 0;
        }
        save(db, &u.thread, &ws)?;
        db.execute(
            "UPDATE threads SET version=? WHERE id=?",
            params![bump(db)?, u.thread.0],
        )?;
    }
    Ok(())
}
pub(super) fn transition(
    db: &mut Connection,
    id: &str,
    step: CleanupStep,
    boot: &str,
    notify: &watch::Sender<i64>,
) -> Db<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (raw, phase): (String, String) = tx.query_row(
        "SELECT work,phase FROM cleanups WHERE request_id=? AND boot=?",
        params![id, boot],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let w: CleanupWork = decode(&raw)?;
    use CleanupStep::*;
    let next = match (phase.as_str(), step) {
        ("rejected", Reject) => return Ok(()),
        ("accepted", Claim) => "claimed",
        ("claimed", Mark) => {
            check(&tx, &w, Some(id))?;
            "marked"
        }
        ("accepted" | "claimed" | "marked", Reject) => "rejected",
        ("marked", Removed) => {
            removed(&tx, &w)?;
            "removed"
        }
        ("marked", Unknown) => "unknown",
        _ => return Err(Fault::Stale.into()),
    };
    if tx.execute(
        "UPDATE cleanups SET phase=? WHERE request_id=? AND phase=?",
        params![next, id, phase],
    )? != 1
    {
        return Err(Fault::Stale.into());
    }
    let pos = bump(&tx)?;
    tx.commit()?;
    notify.send_replace(pos);
    Ok(())
}
