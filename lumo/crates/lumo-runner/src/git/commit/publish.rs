use super::*;
use CommitResult::{Committed, Rejected, Unknown};
use tokio::process::Child;

// Explicitly prepare an update of HEAD. With the files backend, Git locks
// both the worktree HEAD and the resolved branch until commit or abort.
async fn locked(
    git: &SystemGit,
    w: &CommitWork,
    id: &str,
    index: &Index,
) -> Result<(), CandidateError> {
    let p = &w.request.plan;
    let r = &w.repo;
    let cli = Cli::new(&r.path);
    check(git, r, &p.parent).await?;
    let dir = &r.checkout.as_ref().ok_or_else(stale)?.git_dir.path;
    let branch = r
        .repository
        .path
        .join(format!("refs/heads/{}.lock", p.branch));
    if !dir.join("HEAD.lock").is_file() || !branch.is_file() || signing(&cli).await? != p.sign {
        return Err(stale().into());
    }
    candidate_matches(&cli, p, id).await?;
    index
        .verify_tree(&cli, &p.tree, "reference-transaction")
        .await
}
async fn exchange(
    child: &mut Child,
    git: &SystemGit,
    w: &CommitWork,
    id: &str,
    index: &Index,
) -> Option<CommitResult> {
    let mut input = child.stdin.take()?;
    let mut output = child.stdout.take()?;
    let old = &w.request.plan.parent;
    input
        .write_all(format!("start\nupdate HEAD {id} {old}\nprepare\n").as_bytes())
        .await
        .ok()?;
    let mut reply = [0; b"start: ok\nprepare: ok\n".len()];
    if output.read_exact(&mut reply).await.is_err() || reply != *b"start: ok\nprepare: ok\n" {
        drop(input);
        drop(output);
        let status = child.wait().await.ok()?;
        return status
            .code()
            .map(|_| Rejected("Git 未能锁定原父提交，请核对分支、索引锁及仓库钩子".into()));
    }
    #[cfg(feature = "test-hooks")]
    pause("commitLocked").await;
    let checked = locked(git, w, id, index).await;
    let valid = checked.is_ok();
    input
        .write_all(if valid { b"commit\n" } else { b"abort\n" })
        .await
        .ok()?;
    drop(input);
    let mut result = Vec::new();
    output.take(128).read_to_end(&mut result).await.ok()?;
    if !child.wait().await.ok()?.success() {
        return None;
    }
    if let Err(reason) = checked
        && result == b"abort: ok\n"
    {
        return Some(match reason {
            CandidateError::Rejected(reason) => Rejected(reason),
            CandidateError::Unknown => Unknown,
        });
    }
    (valid && result == b"commit: ok\n").then(|| Committed {
        oid: id.into(),
        warning: None,
    })
}
async fn isolated(cli: &Cli<'_>, tree: &str) -> Result<Index, CandidateError> {
    let dir = tempfile::tempdir().map_err(|_| Fault::Storage)?;
    let index = Index { dir, objects: None };
    execute(
        index.command(cli).args(["read-tree", tree]),
        "无法准备隔离索引",
    )
    .await?;
    Ok(index)
}
async fn post(cli: &Cli<'_>, tree: &str) -> Result<(), CandidateError> {
    let index = isolated(cli, tree).await?;
    execute(
        index
            .command(cli)
            .args(["hook", "run", "--ignore-missing", "post-commit"]),
        "提交后钩子失败",
    )
    .await?;
    Ok(())
}
pub(in crate::git) async fn publish(git: &SystemGit, work: &CommitWork, id: &str) -> CommitResult {
    let cli = Cli::new(&work.repo.path);
    let p = &work.request.plan;
    if !oid(&p.parent)
        || check(git, &work.repo, &p.parent).await.is_err()
        || candidate_matches(&cli, p, id).await.is_err()
    {
        return Rejected(stale().to_string());
    }
    let index = match isolated(&cli, &p.tree).await {
        Ok(index) => index,
        Err(CandidateError::Rejected(reason)) => return Rejected(reason),
        Err(CandidateError::Unknown) => return Unknown,
    };
    #[cfg(feature = "test-hooks")]
    pause("commitBeforeLock").await;
    let Ok(mut child) = index
        .command(&cli)
        .args(["update-ref", "--stdin", "-m", "commit: Lumo"])
        .stdin(Stdio::piped())
        .spawn()
    else {
        return Rejected("无法启动分支更新".into());
    };
    let Some(pid) = child.id().and_then(|v| Pid::from_raw(v as i32)) else {
        return Unknown;
    };
    let result = timeout(
        Duration::from_secs(90),
        exchange(&mut child, git, work, id, &index),
    )
    .await;
    let Ok(Some(outcome)) = result else {
        if child.id().is_some() {
            let _ = kill_process_group(pid, Signal::KILL);
            let _ = child.kill().await;
        }
        return Unknown;
    };
    if test_kill_process_group(pid) != Err(Errno::SRCH) {
        return Unknown;
    }
    if !matches!(outcome, Committed { .. }) {
        return outcome;
    }
    if check(git, &work.repo, id).await.is_err() || candidate_matches(&cli, p, id).await.is_err() {
        return Unknown;
    }
    outcome
}
pub(in crate::git) async fn post_commit(
    git: &SystemGit,
    work: &CommitWork,
    id: &str,
) -> Result<(), CandidateError> {
    check(git, &work.repo, id)
        .await
        .map_err(|_| CandidateError::Unknown)?;
    let result = post(&Cli::new(&work.repo.path), &work.request.plan.tree).await;
    check(git, &work.repo, id)
        .await
        .map_err(|_| CandidateError::Unknown)?;
    result
}
