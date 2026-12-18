//! A private index for hooks and a prepared Git reference transaction for HEAD.
use super::*;
use lumo_domain::Layer;
use sha2::{Digest, Sha256};
#[cfg(feature = "test-hooks")]
pub(super) async fn pause(name: &str) {
    if let Some(dir) = std::env::var_os("LUMO_TEST_STEPS").map(PathBuf::from) {
        let wait = dir.join(format!("{name}.pause"));
        if wait.exists() {
            tokio::fs::write(dir.join(format!("{name}.ready")), b"")
                .await
                .unwrap();
            while wait.exists() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }
    }
}
use rustix::{io::Errno, process::test_kill_process_group};
use tokio::io::AsyncWriteExt;
mod publish;
pub(super) use publish::{post_commit, publish};
fn invalid(msg: &str) -> Fault {
    Fault::Commit(msg.into())
}
fn stale() -> Fault {
    invalid("检出、分支、父提交或暂存范围已变化，请重新预览")
}
fn oid(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|v| v.is_ascii_hexdigit())
}
async fn signing(cli: &Cli<'_>) -> Result<bool, Fault> {
    Ok(cli
        .optional(&["config", "--bool", "--get", "commit.gpgSign"])
        .await?
        .as_deref()
        == Some("true"))
}
pub(super) async fn check(git: &SystemGit, r: &GitWorkspace, head: &str) -> Result<(), Fault> {
    git.verify(r).await.map_err(|_| stale())?;
    let cli = Cli::new(&r.path);
    let branch = format!("refs/heads/{}", r.branch);
    if cli.get(&["symbolic-ref", "--no-recurse", "HEAD"]).await? != branch
        || cli
            .optional(&["symbolic-ref", "-q", "--no-recurse", &branch])
            .await?
            .is_some()
        || cli
            .get(&["--no-replace-objects", "rev-parse", "--verify", "HEAD"])
            .await?
            != head
    {
        return Err(stale());
    }
    let dir = &r.checkout.as_ref().ok_or(Fault::Workspace)?.git_dir.path;
    for marker in [
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "rebase-apply",
        "rebase-merge",
        "sequencer",
        "BISECT_LOG",
    ] {
        if dir.join(marker).try_exists().map_err(|_| stale())? {
            return Err(invalid("请先在终端处理进行中的 Git 操作"));
        }
    }
    Ok(())
}
// A preview writes temporary tree objects only. A confirmed build stores objects
// in the repository and leaves the live index untouched, including stat entries.
pub(super) struct Index {
    dir: tempfile::TempDir,
    objects: Option<PathBuf>,
}
impl Index {
    pub(super) fn path(&self) -> PathBuf {
        self.dir.path().join("index")
    }
    pub(super) async fn copy(r: &GitWorkspace, preview: bool) -> Result<Self, Fault> {
        let path = r
            .checkout
            .as_ref()
            .ok_or(Fault::Workspace)?
            .git_dir
            .path
            .join("index");
        let objects = r.repository.path.join("objects");
        tokio::task::spawn_blocking(move || {
            use std::{io::Read, os::unix::fs::OpenOptionsExt};
            let dir = tempfile::tempdir().map_err(|_| Fault::Storage)?;
            let flags = rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK;
            let f = fs::OpenOptions::new()
                .read(true)
                .custom_flags(flags.bits() as i32)
                .open(path)
                .map_err(|_| stale())?;
            let meta = f.metadata().map_err(|_| stale())?;
            if !meta.is_file() || meta.nlink() != 1 || meta.len() > 16 * 1024 * 1024 {
                return Err(invalid("暂存区过大或无法读取，请在终端提交"));
            }
            let mut dest =
                fs::File::create(dir.path().join("index")).map_err(|_| Fault::Storage)?;
            if std::io::copy(&mut f.take(meta.len() + 1), &mut dest).map_err(|_| stale())?
                != meta.len()
            {
                return Err(stale());
            }
            if preview {
                if objects.as_os_str().as_encoded_bytes().contains(&b':') {
                    return Err(invalid("此仓库路径不支持隔离预览，请使用终端"));
                }
                fs::create_dir(dir.path().join("objects")).map_err(|_| Fault::Storage)?;
            }
            Ok(Self {
                dir,
                objects: preview.then_some(objects),
            })
        })
        .await
        .map_err(|_| Fault::Storage)?
    }
    pub(super) fn command(&self, cli: &Cli<'_>) -> Command {
        let mut cmd = cli.command();
        cmd.args([
            "--no-replace-objects",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.splitIndex=false",
        ])
        .env("GIT_INDEX_FILE", self.dir.path().join("index"))
        .env("GIT_EDITOR", ":")
        .env("GIT_NO_LAZY_FETCH", "1");
        if let Some(objects) = &self.objects {
            cmd.args(["-c", "core.hooksPath=/dev/null"])
                .env("GIT_OBJECT_DIRECTORY", self.dir.path().join("objects"))
                .env("GIT_ALTERNATE_OBJECT_DIRECTORIES", objects);
        }
        cmd
    }
    async fn tree(&self, cli: &Cli<'_>) -> Result<String, CandidateError> {
        let out = execute(
            self.command(cli).arg("write-tree"),
            "无法核实暂存树，请先处理冲突或使用终端",
        )
        .await?;
        if !oid(&out) {
            return Err(stale().into());
        }
        Ok(out)
    }
    async fn verify_tree(
        &self,
        cli: &Cli<'_>,
        expected: &str,
        hook: &str,
    ) -> Result<(), CandidateError> {
        let tree = self.tree(cli).await?;
        if tree == expected {
            return Ok(());
        }
        let changed = cli
            .get(&[
                "--no-replace-objects",
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--name-status",
                expected,
                &tree,
                "--",
            ])
            .await
            .unwrap_or_default();
        Err(CandidateError::Rejected(format!(
            "{hook} 改写了暂存树，请重新预览。变化路径 {}",
            changed.chars().take(1024).collect::<String>()
        )))
    }
}
async fn execute(cmd: &mut Command, reason: &str) -> Result<String, CandidateError> {
    let bytes = output(cmd, reason).await?;
    Ok(String::from_utf8_lossy(&bytes).trim_end().to_owned())
}
pub(super) async fn output(cmd: &mut Command, reason: &str) -> Result<Vec<u8>, CandidateError> {
    use CandidateError::*;
    let mut child = cmd.spawn().map_err(|_| Rejected("无法启动 Git".into()))?;
    let pid = child
        .id()
        .and_then(|v| Pid::from_raw(v as i32))
        .ok_or(Unknown)?;
    let mut stdout = child.stdout.take().ok_or(Unknown)?.take(1024 * 1024 + 1);
    let mut bytes = Vec::new();
    let wait = async {
        stdout.read_to_end(&mut bytes).await?;
        if bytes.len() > 1024 * 1024 {
            return Err(std::io::Error::other("limit"));
        }
        child.wait().await
    };
    let Ok(Ok(status)) = timeout(Duration::from_secs(90), wait).await else {
        let _ = kill_process_group(pid, Signal::KILL);
        let _ = child.kill().await;
        return Err(Unknown);
    };
    if test_kill_process_group(pid) != Err(Errno::SRCH) {
        return Err(Unknown);
    }
    if !status.success() {
        return Err(Rejected(reason.into()));
    }
    Ok(bytes)
}
pub(super) async fn preview(
    git: &SystemGit,
    thread: &ThreadId,
    r: &GitWorkspace,
    version: &str,
    message: &str,
) -> Result<CommitPlan, Fault> {
    CommitPlan::validate_message(message)?;
    let cli = Cli::new(&r.path);
    if cli.version().await? < (2, 36) {
        return Err(invalid("直接提交需要 Git 2.36 或更高版本，请用终端提交"));
    }
    if cli
        .optional(&["config", "--get", "extensions.refStorage"])
        .await?
        .is_some_and(|s| s != "files")
    {
        return Err(invalid("当前引用存储方式无法核实锁定范围，请用终端提交"));
    }
    let list = git.changes(thread, r, None).await?;
    if list.version != version || list.branch.as_deref() != Some(&r.branch) {
        return Err(stale());
    }
    if !list.entries.iter().any(|e| e.layer == Layer::Index)
        || list.entries.iter().any(|e| e.layer == Layer::Conflict)
    {
        return Err(invalid("请先处理冲突并暂存待提交的文件"));
    }
    check(git, r, &list.head).await?;
    #[cfg(feature = "test-hooks")]
    pause("previewBeforeCopy").await;
    let index = Index::copy(r, true).await?;
    #[cfg(feature = "test-hooks")]
    pause("previewAfterCopy").await;
    // Compare the copied entries directly. Bracketing the copy with two live
    // status checks alone cannot detect an intervening change and restoration.
    let entries = output(
        index.command(&cli).args(["ls-files", "--stage", "-z"]),
        "暂存条目无法核实",
    )
    .await
    .map_err(|_| stale())?;
    if list.index_digest != Some(format!("{:x}", Sha256::digest(entries))) {
        return Err(stale());
    }
    let tree = index
        .tree(&cli)
        .await
        .map_err(|_| invalid("无法生成隔离暂存树，请检查索引"))?;
    if tree
        == cli
            .get(&["--no-replace-objects", "rev-parse", "HEAD^{tree}"])
            .await?
        || git.changes(thread, r, None).await?.version != version
    {
        return Err(stale());
    }
    Ok(CommitPlan {
        thread: thread.clone(),
        repository: r.source.path.to_str().ok_or(Fault::Workspace)?.into(),
        version: version.into(),
        branch: r.branch.clone(),
        parent: list.head,
        tree,
        message: message.into(),
        sign: signing(&cli).await?,
    })
}
async fn candidate_matches(cli: &Cli<'_>, plan: &CommitPlan, id: &str) -> Result<(), Fault> {
    if !oid(id) {
        return Err(stale());
    }
    let (_, bytes) = cli
        .bytes(
            &["--no-replace-objects", "cat-file", "commit", id],
            &[],
            &[],
        )
        .await?;
    let text = std::str::from_utf8(&bytes).map_err(|_| stale())?;
    let (headers, msg) = text.split_once("\n\n").ok_or_else(stale)?;
    let fields = |prefix: &'static str| headers.lines().filter_map(move |v| v.strip_prefix(prefix));
    if !fields("tree ").eq([plan.tree.as_str()])
        || !fields("parent ").eq([plan.parent.as_str()])
        || msg != format!("{}\n", plan.message)
        || (plan.sign
            && !headers
                .lines()
                .any(|l| l.starts_with("gpgsig ") || l.starts_with("gpgsig-sha256 ")))
    {
        return Err(stale());
    }
    Ok(())
}
pub(super) async fn build(git: &SystemGit, work: &CommitWork) -> Result<String, CandidateError> {
    let r = &work.repo;
    let plan = &work.request.plan;
    let cli = Cli::new(&r.path);
    if preview(git, &plan.thread, r, &plan.version, &plan.message).await? != *plan {
        return Err(stale().into());
    }
    let index = Index::copy(r, false).await?;
    if index.tree(&cli).await? != plan.tree {
        return Err(stale().into());
    }
    let message = format!("{}\n", plan.message);
    let file = index.dir.path().join("COMMIT_EDITMSG");
    tokio::fs::write(&file, message.as_bytes())
        .await
        .map_err(|_| Fault::Storage)?;
    for name in ["pre-commit", "prepare-commit-msg", "commit-msg"] {
        let mut cmd = index.command(&cli);
        cmd.args(["hook", "run", "--ignore-missing", name]);
        if name != "pre-commit" {
            cmd.arg("--").arg(&file);
        }
        if name == "prepare-commit-msg" {
            cmd.arg("message");
        }
        execute(&mut cmd, &format!("{name} 钩子拒绝了提交，请检查仓库")).await?;
        index.verify_tree(&cli, &plan.tree, name).await?;
        let path = file.clone();
        let content = tokio::task::spawn_blocking(move || {
            use std::{io::Read, os::unix::fs::OpenOptionsExt};
            let flags = rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK;
            let input = fs::OpenOptions::new()
                .read(true)
                .custom_flags(flags.bits() as i32)
                .open(path)
                .map_err(|_| stale())?;
            let meta = input.metadata().map_err(|_| stale())?;
            if !meta.is_file() || meta.nlink() != 1 {
                return Err(stale());
            }
            let mut bytes = Vec::new();
            input
                .take(8194)
                .read_to_end(&mut bytes)
                .map_err(|_| stale())?;
            Ok(bytes)
        })
        .await
        .map_err(|_| Fault::Storage)??;
        if content != message.as_bytes() {
            return Err(CandidateError::Rejected(format!(
                "{name} 改写了提交信息，请重新核对"
            )));
        }
    }
    check(git, r, &plan.parent).await?;
    if signing(&cli).await? != plan.sign {
        return Err(stale().into());
    }
    let mut cmd = index.command(&cli);
    cmd.args(["commit-tree", &plan.tree, "-p", &plan.parent]);
    if plan.sign {
        cmd.arg("-S");
    }
    let id = execute(
        cmd.arg("-F").arg(&file),
        "生成提交失败，请核对 Git 用户信息和签名设置",
    )
    .await?;
    candidate_matches(&cli, plan, &id).await?;
    Ok(id)
}
