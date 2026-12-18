//! A single owner per checkout. Never retry a hook or reference transaction after a crash.
use super::*;
const SQL: &str = include_str!("../../migrations/009.sql");
pub(super) fn migrate(db: &Connection) -> anyhow::Result<()> {
    let hash = format!("{:x}", Sha256::digest(SQL));
    if db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? == 8 {
        db.execute_batch(SQL)?;
        db.execute("UPDATE task_meta SET commits_hash=?", [&hash])?;
    }
    let saved: String = db.query_row("SELECT commits_hash FROM task_meta", [], |r| r.get(0))?;
    anyhow::ensure!(saved == hash, "Git 提交迁移校验失败");
    // The checkout is still owned while the post hook runs, even though the
    // branch transaction is already confirmed. Preserve its receipt on restart.
    if db.execute(
        "UPDATE git_commits SET phase='unknown',cursor=(SELECT cursor+1 FROM task_meta)
        WHERE phase='publishing' AND json_extract(result,'$.Committed.oid')=candidate",
        [],
    )? > 0
    {
        bump(db)?;
    }
    let interrupted = CommitResult::Rejected("主机已重启，未发起分支更新。请重新预览。".into());
    for (phases, phase, result) in [
        ("'accepted','claimed','candidate'", "done", interrupted),
        ("'building','publishing'", "unknown", CommitResult::Unknown),
    ] {
        let sql = format!(
            "UPDATE git_commits SET phase=?,result=?,cursor=(SELECT cursor+1 FROM task_meta) WHERE phase IN ({phases})"
        );
        if db.execute(&sql, params![phase, json(&result)?])? > 0 {
            bump(db)?;
        }
    }
    Ok(())
}
pub(super) fn receipt(
    db: &Connection,
    id: &str,
    original: Option<&CommitRequest>,
) -> Db<Option<CommitRecord>> {
    let raw: Option<(String, Option<String>, String, bool)> = db
        .query_row(
            "SELECT work,candidate,result,phase='publishing' FROM git_commits WHERE request_id=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    if let Some((work, candidate, state, publishing)) = raw {
        let request = decode::<CommitWork>(&work)?.request;
        if original.is_some_and(|o| o.boot != request.boot || o.plan != request.plan) {
            return Err(Fault::Reused.into());
        }
        return Ok(Some(CommitRecord {
            request,
            candidate,
            result: if publishing {
                CommitResult::Pending
            } else {
                decode(&state)?
            },
        }));
    }
    require_open(db, id)?;
    if original.is_some() && (has_receipt(db, id)? || crate::lookup(db, id)?.is_some()) {
        return Err(Fault::Reused.into());
    }
    Ok(None)
}
pub(super) fn repo(db: &Connection, thread: &ThreadId, source: &str) -> Db<GitWorkspace> {
    let raw: String = db
        .query_row(
            "SELECT workspace FROM threads WHERE id=?",
            [&thread.0],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(Fault::Workspace)?;
    decode::<Workspace>(&raw)?
        .git
        .ok_or(Fault::Workspace)?
        .repositories
        .into_iter()
        .find(|r| r.source.path.to_str() == Some(source))
        .ok_or(Fault::Workspace.into())
}
pub(super) fn latest(db: &Connection, thread: &ThreadId, source: &str) -> Db<Option<CommitRecord>> {
    let repo = repo(db, thread, source)?;
    let path = repo.path.to_str().ok_or(Fault::Workspace)?;
    let id:Option<String>=db.query_row("SELECT request_id FROM git_commits WHERE thread_id=? AND resource=? ORDER BY cursor DESC LIMIT 1",params![thread.0,path],|r|r.get(0)).optional()?;
    match id {
        Some(id) => receipt(db, &id, None),
        None => Ok(None),
    }
}
fn available(db: &Connection, work: &CommitWork) -> Db<()> {
    let plan = &work.request.plan;
    available_checkout(db, &work.repo, &plan.thread, &plan.repository, &plan.branch)
}
pub(super) fn available_checkout(
    db: &Connection,
    expected: &GitWorkspace,
    thread: &ThreadId,
    source: &str,
    branch: &str,
) -> Db<()> {
    if repo(db, thread, source)? != *expected
        || expected.checkout.is_none()
        || expected.setup.as_ref().is_some_and(|s| !s.ready())
        || expected.branch != branch
    {
        return Err(Fault::Workspace.into());
    }
    let path = expected.path.to_str().ok_or(Fault::Workspace)?;
    if db.query_row(
        "SELECT EXISTS(SELECT 1 FROM resource_leases WHERE resource=?)",
        [path],
        |r| r.get::<_, bool>(0),
    )? {
        return Err(Fault::Commit("工作树还有运行中或待核实的任务，请稍后重新预览".into()).into());
    }
    Ok(())
}
// Agent admission checks every repository. A Git edit only owns its target.
pub(super) fn require_idle(db: &Connection, repo: &GitWorkspace) -> Db<()> {
    let key = repo.path.to_str().ok_or(Fault::Workspace)?;
    if db.query_row(
        "SELECT EXISTS(SELECT 1 FROM checkout_writers WHERE resource=?)",
        [key],
        |row| row.get::<_, bool>(0),
    )? {
        return Err(Fault::Restricted.into());
    }
    Ok(())
}
pub(super) fn accept(
    db: &mut Connection,
    boot: &str,
    work: CommitWork,
    codex: bool,
    notify: &watch::Sender<i64>,
) -> Db<(CommitRecord, bool)> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let request = &work.request;
    if let Some(record) = receipt(&tx, &request.id, Some(request))? {
        return Ok((record, false));
    }
    if request.boot != boot {
        return Err(Fault::Stale.into());
    }
    let thread = &request.plan.thread;
    available(&tx, &work)?;
    let real: bool = tx.query_row(
        "SELECT codex IS NOT NULL FROM threads WHERE id=?",
        [&thread.0],
        |r| r.get(0),
    )?;
    if codex != real {
        return Err(Fault::Instance.into());
    }
    require_idle(&tx, &work.repo)?;
    let cursor = bump(&tx)?;
    let result = CommitResult::Pending;
    tx.execute("INSERT INTO git_commits(request_id,thread_id,resource,boot,work,phase,result,cursor) VALUES(?,?,?,?,?,'accepted',?,?)",params![request.id,thread.0,work.repo.path.to_str(),boot,json(&work)?,json(&result)?,cursor])?;
    tx.commit()?;
    notify.send_replace(cursor);
    Ok((
        CommitRecord {
            request: work.request,
            candidate: None,
            result,
        },
        true,
    ))
}
pub(super) fn advance(
    db: &mut Connection,
    boot: &str,
    id: &str,
    step: CommitStep,
    notify: &watch::Sender<i64>,
) -> Db<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (state, raw, mut candidate, saved): (String, String, Option<String>, String) = tx
        .query_row(
            "SELECT phase,work,candidate,result FROM git_commits WHERE request_id=? AND boot=?",
            params![id, boot],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?
        .ok_or(Fault::Stale)?;
    let mut result = CommitResult::Pending;
    let prior: CommitResult = decode(&saved)?;
    if matches!(prior, CommitResult::Committed { .. })
        && !matches!(
            step,
            CommitStep::PostUnknown | CommitStep::Finish(CommitResult::Committed { .. })
        )
    {
        return Err(Fault::Stale.into());
    }
    let next = match (state.as_str(), step) {
        ("accepted", CommitStep::Claim) => "claimed",
        ("claimed", CommitStep::Build) => {
            available(&tx, &decode(&raw)?)?;
            "building"
        }
        ("building", CommitStep::Candidate(oid)) => {
            candidate = Some(oid);
            "candidate"
        }
        ("candidate", CommitStep::Publish) => {
            available(&tx, &decode(&raw)?)?;
            "publishing"
        }
        ("publishing", CommitStep::PostHook(oid))
            if candidate.as_ref() == Some(&oid) && prior == CommitResult::Pending =>
        {
            result = CommitResult::Committed {
                oid,
                warning: Some("本地提交已确认，提交后钩子或工作区状态待核实，已限制写入".into()),
            };
            "publishing"
        }
        ("publishing", CommitStep::PostUnknown)
            if matches!(prior, CommitResult::Committed { .. }) =>
        {
            result = prior;
            "unknown"
        }
        ("building" | "publishing", CommitStep::Finish(CommitResult::Unknown)) => {
            result = CommitResult::Unknown;
            "unknown"
        }
        ("publishing", CommitStep::Finish(CommitResult::Committed { oid, warning }))
            if candidate.as_ref() == Some(&oid) =>
        {
            result = CommitResult::Committed { oid, warning };
            "done"
        }
        (
            "accepted" | "building" | "publishing" | "claimed" | "candidate",
            CommitStep::Finish(rejected @ CommitResult::Rejected(_)),
        ) => {
            result = rejected;
            "done"
        }
        _ => return Err(Fault::Stale.into()),
    };
    let position = bump(&tx)?;
    if tx.execute("UPDATE git_commits SET phase=?,candidate=?,result=?,cursor=? WHERE request_id=? AND boot=? AND phase=?",params![next,candidate,json(&result)?,position,id,boot,state])?!=1{return Err(Fault::Stale.into())}
    tx.commit()?;
    notify.send_replace(position);
    Ok(())
}
