//! Publish the reviewed OID to exactly one ref. Never expose transport output.
use super::*;
use lumo_domain::{EditAction, EditResult, EditWork, PushTarget};
use rustix::{io::Errno, process::test_kill_process_group};
use sha2::{Digest, Sha256};
fn invalid() -> Fault {
    Fault::Commit(
        "请检查远端名、单一推送地址和任务分支。镜像、地址重写、内嵌凭据等配置请用终端处理".into(),
    )
}
fn safe_url(url: &str) -> bool {
    if url.len() > 2048
        || url
            .chars()
            .any(|c| c.is_control() || matches!(c, '?' | '#' | '%' | '\\'))
    {
        return false;
    }
    if url.starts_with('/') {
        return true;
    }
    let Some((host, path)) = url
        .strip_prefix("https://")
        .and_then(|s| s.split_once('/'))
        .or_else(|| {
            url.strip_prefix("ssh://")
                .and_then(|s| s.strip_prefix("git@").unwrap_or(s).split_once('/'))
        })
        .or_else(|| url.strip_prefix("git@").and_then(|s| s.split_once(':')))
    else {
        return false;
    };
    !host.is_empty()
        && host
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".-:".contains(&c))
        && !path.is_empty()
        && path
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-/~".contains(&c))
}
pub(super) async fn target(
    git: &SystemGit,
    r: &GitWorkspace,
    remote: &str,
    head: &str,
) -> Result<PushTarget, Fault> {
    if remote.is_empty()
        || remote.starts_with('-')
        || remote.len() > 128
        || !remote
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    {
        return Err(invalid());
    }
    let cli = Cli::new(&r.path);
    if cli.version().await? < (2, 36) {
        return Err(Fault::Commit("工作台推送需要 Git 2.36 或更高版本".into()));
    }
    commit::check(git, r, head).await?;
    // A URL used as the command argument must not be rewritten or treated as a remote alias.
    if cli
        .optional(&[
            "config",
            "--name-only",
            "--get-regexp",
            r"^url[.].*[.](insteadof|pushinsteadof)$",
        ])
        .await?
        .is_some()
        || cli
            .optional(&[
                "config",
                "--bool",
                "--get",
                &format!("remote.{remote}.mirror"),
            ])
            .await?
            .as_deref()
            == Some("true")
        || cli
            .optional(&["config", "--get", &format!("remote.{remote}.vcs")])
            .await?
            .is_some()
        || cli
            .optional(&["config", "--get", &format!("remote.{remote}.receivepack")])
            .await?
            .is_some()
    {
        return Err(invalid());
    }
    let endpoint = cli
        .get(&["remote", "get-url", "--push", "--all", remote])
        .await
        .map_err(|_| invalid())?;
    if !safe_url(&endpoint) || cli.get(&["remote"]).await?.lines().any(|v| v == endpoint) {
        return Err(invalid());
    }
    let local = if endpoint.starts_with('/') {
        Some(identity(Path::new(&endpoint))?)
    } else {
        None
    };
    let evidence = serde_json::to_vec(&(&r.repository, &r.checkout, &endpoint, local))
        .map_err(|_| Fault::Storage)?;
    Ok(PushTarget {
        remote: remote.into(),
        endpoint,
        identity: format!("{:x}", Sha256::digest(evidence)),
    })
}
fn interpret(data: &[u8], exit: Option<i32>, refspec: &str) -> EditResult {
    let Ok(text) = std::str::from_utf8(data) else {
        return EditResult::Unknown;
    };
    let mut lines = text.lines();
    let (Some(header), Some(row), Some("Done"), None) =
        (lines.next(), lines.next(), lines.next(), lines.next())
    else {
        return EditResult::Unknown;
    };
    let mut parts = row.split('\t');
    let (Some(flag), Some(pair), Some(summary), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return EditResult::Unknown;
    };
    if !header.starts_with("To ") || pair != refspec || summary.is_empty() {
        return EditResult::Unknown;
    }
    match (exit, flag) {
        (Some(0), " " | "*" | "=") => EditResult::Applied,
        (Some(1), "!")
            if summary.starts_with("[rejected]") || summary.starts_with("[remote rejected]") =>
        {
            EditResult::Failed(
                "refused".into(),
                "推送被拒绝，请检查远端分支和仓库规则。本地提交已保留。".into(),
            )
        }
        _ => EditResult::Unknown,
    }
}
async fn send(cli: &Cli<'_>, url: &str, refspec: &str) -> EditResult {
    let Ok(mut child) = cli
        .command()
        .args([
            "--no-replace-objects",
            "-c",
            "http.followRedirects=false",
            "-c",
            "push.followTags=false",
            "-c",
            "push.recurseSubmodules=no",
            "-c",
            "push.autoSetupRemote=false",
            "-c",
            "push.pushOption=",
            "push",
            "--porcelain",
            "--no-follow-tags",
            "--recurse-submodules=no",
            "--",
            url,
            refspec,
        ])
        .spawn()
    else {
        return EditResult::Failed("spawn".into(), "无法启动 Git".into());
    };
    let Some(pid) = child.id().and_then(|id| Pid::from_raw(id as i32)) else {
        return EditResult::Unknown;
    };
    let Some(pipe) = child.stdout.take() else {
        return EditResult::Unknown;
    };
    let mut bytes = Vec::new();
    let wait = async {
        pipe.take(65537).read_to_end(&mut bytes).await?;
        if bytes.len() > 65536 {
            return Err(std::io::Error::other("limit"));
        }
        child.wait().await
    };
    let Ok(Ok(status)) = timeout(Duration::from_secs(90), wait).await else {
        let _ = kill_process_group(pid, Signal::KILL);
        let _ = child.kill().await;
        return EditResult::Unknown;
    };
    if test_kill_process_group(pid) != Err(Errno::SRCH) {
        return EditResult::Unknown;
    }
    interpret(&bytes, status.code(), refspec)
}
pub(super) async fn apply(git: &SystemGit, w: &EditWork) -> EditResult {
    let p = &w.request;
    let EditAction::Push(expected) = &p.action else {
        return EditResult::Rejected("推送目标无效".into());
    };
    let stale = || {
        EditResult::Failed(
            "stale".into(),
            "分支、源提交、锁或推送地址已变化，请重新预览".into(),
        )
    };
    let cli = Cli::new(&w.repo.path);
    let Ok(mut pin) = pin::Pin::acquire(&cli, &p.head).await else {
        return stale();
    };
    let result = if target(git, &w.repo, &expected.remote, &p.head)
        .await
        .as_ref()
        .ok()
        == Some(expected)
        && pin.valid(&w.repo)
    {
        // A bare OID can resolve as refs/heads/<oid> before Git parses the
        // object expression. The peel syntax cannot be a legal ref name.
        let refspec = format!("{}^{{commit}}:refs/heads/{}", p.head, p.branch);
        send(&cli, &expected.endpoint, &refspec).await
    } else {
        stale()
    };
    if !pin.release().await {
        return EditResult::Unknown;
    }
    result
}
