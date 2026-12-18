//! Non-interactive system Git. Never expose transport stderr or unvalidated addresses.
use lumo_domain::{Basis, Checkout, Fault, GitWorkspace, Location};
use lumo_ports::Git;
use rustix::process::{Pid, Signal, kill_process_group};
use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{io::AsyncReadExt, process::Command, sync::watch, time::timeout};

mod changes;
mod cleanup;
mod commit;
mod pin;
mod push;
mod stage;
use lumo_domain::{CandidateError, CommitPlan, CommitResult, CommitWork, ThreadId};
mod round;
pub struct SystemGit;
fn fail(msg: &str) -> Fault {
    Fault::GitPreparation(msg.to_owned())
}
fn identity(path: &Path) -> Result<Location, Fault> {
    let m = fs::metadata(path).map_err(|_| Fault::Workspace)?;
    if !m.is_dir() || path.canonicalize().map_err(|_| Fault::Workspace)? != path {
        return Err(Fault::Workspace);
    }
    Ok(Location {
        path: path.into(),
        device: m.dev(),
        inode: m.ino(),
    })
}
struct Cli<'a> {
    cwd: &'a Path,
    stop: Option<watch::Receiver<bool>>,
}
impl<'a> Cli<'a> {
    fn new(cwd: &'a Path) -> Self {
        Self { cwd, stop: None }
    }
    fn command(&self) -> Command {
        let mut cmd = Command::new("git");
        for (name, _) in std::env::vars_os() {
            if name.as_encoded_bytes().starts_with(b"GIT_") {
                cmd.env_remove(name);
            }
        }
        cmd.args([
            "--no-pager",
            "--no-optional-locks",
            "-c",
            "gc.auto=0",
            "-c",
            "maintenance.auto=false",
            "-c",
            "credential.interactive=false",
            "-c",
            "submodule.recurse=false",
        ])
        .current_dir(self.cwd)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "/usr/bin/false")
        .env("SSH_ASKPASS", "/usr/bin/false")
        .env("GCM_INTERACTIVE", "Never")
        .env("GIT_SSH_COMMAND", "ssh -oBatchMode=yes -oConnectTimeout=15")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .kill_on_drop(true);
        cmd
    }
    async fn run(&self, args: &[&str], allowed: &[i32]) -> Result<(i32, String), Fault> {
        let (code, mut data) = self.bytes(args, &[], allowed).await?;
        if data.last() == Some(&b'\n') {
            data.pop();
        }
        Ok((code, String::from_utf8(data).map_err(|_| Fault::Git)?))
    }
    async fn bytes(
        &self,
        args: &[&str],
        paths: &[&std::ffi::OsStr],
        allowed: &[i32],
    ) -> Result<(i32, Vec<u8>), Fault> {
        self.bounded_bytes(args, paths, allowed, 1024 * 1024).await
    }
    async fn bounded_bytes(
        &self,
        args: &[&str],
        paths: &[&std::ffi::OsStr],
        allowed: &[i32],
        limit: usize,
    ) -> Result<(i32, Vec<u8>), Fault> {
        let mut cancel = self.stop.clone();
        if cancel.as_ref().is_some_and(|c| *c.borrow()) {
            return Err(Fault::Stale);
        }
        let mut cmd = self.command();
        cmd.args(["-c", "core.hooksPath=/dev/null"])
            .args(args)
            .args(paths);
        let mut child = cmd
            .spawn()
            .map_err(|_| fail("无法启动系统 Git，请检查安装和 PATH"))?;
        let mut stdout = child
            .stdout
            .take()
            .ok_or(Fault::Git)?
            .take(limit as u64 + 1);
        let mut data = vec![];
        let read = async {
            stdout
                .read_to_end(&mut data)
                .await
                .map_err(|_| Fault::Git)?;
            if data.len() > limit {
                return Err(fail(&format!(
                    "Git 输出超过 {} MiB，无法核实",
                    limit / (1024 * 1024)
                )));
            }
            child.wait().await.map_err(|_| Fault::Git)
        };
        let result = tokio::select! {biased;
            _=async{match &mut cancel{Some(rx)=>{let _=rx.wait_for(|v|*v).await;},None=>std::future::pending::<()>().await}}=>Err(Fault::Stale),
            result=timeout(Duration::from_secs(90),read)=>result.unwrap_or_else(|_|Err(fail("Git 超时，请检查远端和已有检出")))
        };
        let status = match result {
            Ok(status) => status,
            Err(e) => {
                if let Some(pid) = child.id().and_then(|v| Pid::from_raw(v as i32)) {
                    let _ = kill_process_group(pid, Signal::KILL);
                }
                let _ = child.kill().await;
                return Err(e);
            }
        };
        let code = status.code().ok_or(Fault::Git)?;
        if !status.success() && !allowed.contains(&code) {
            return Err(fail(match args[0] {
                "ls-remote" | "fetch" => "远端访问失败，请检查网络、认证与分支后重试",
                "worktree" => "检出失败，请检查任务分支与目录，已有文件将保留",
                "check-ref-format" => "基准分支名无效",
                _ => "Git 无法核实仓库或引用，请检查当前目录和 Git 版本",
            }));
        }
        Ok((code, data))
    }
    async fn get(&self, args: &[&str]) -> Result<String, Fault> {
        Ok(self.run(args, &[]).await?.1)
    }
    async fn optional(&self, args: &[&str]) -> Result<Option<String>, Fault> {
        let (code, s) = self.run(args, &[1]).await?;
        Ok((code == 0).then_some(s))
    }
    async fn location(&self, arg: &str) -> Result<Location, Fault> {
        let raw = self.get(&["rev-parse", arg]).await?;
        let p = self
            .cwd
            .join(raw)
            .canonicalize()
            .map_err(|_| Fault::Workspace)?;
        identity(&p)
    }
    async fn common(&self) -> Result<Location, Fault> {
        if self.location("--show-toplevel").await?.path != self.cwd {
            return Err(Fault::Workspace);
        }
        self.location("--git-common-dir").await
    }
    async fn version(&self) -> Result<(u32, u32), Fault> {
        let info = self.get(&["--version"]).await?;
        let mut parts = info.split_whitespace().nth(2).ok_or(Fault::Git)?.split('.');
        let mut part = || parts.next().and_then(|n| n.parse().ok()).ok_or(Fault::Git);
        let v = (part()?, part()?);
        if v < (2, 25) {
            return Err(fail("请使用 Git 2.25 或更高版本"));
        }
        Ok(v)
    }
    async fn local(&self, branch: &str) -> Result<Option<String>, Fault> {
        self.optional(&[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}^{{commit}}"),
        ])
        .await
    }
    async fn default_branch(&self, origin: bool) -> Result<String, Fault> {
        if origin {
            let refs = self
                .get(&["ls-remote", "--symref", "origin", "HEAD"])
                .await?;
            if let Some(branch) = refs.lines().find_map(|line| {
                line.strip_prefix("ref: refs/heads/")?
                    .strip_suffix("\tHEAD")
            }) {
                return Ok(branch.into());
            }
            if !refs.is_empty() {
                return Err(fail("无法确定远端默认分支，请指定基准分支"));
            }
        }
        for name in ["main", "master"] {
            if self.local(name).await?.is_some() {
                return Ok(name.into());
            }
        }
        self.optional(&["symbolic-ref", "--quiet", "HEAD"])
            .await?
            .and_then(|s| s.strip_prefix("refs/heads/").map(str::to_string))
            .ok_or_else(|| fail("无法确定默认分支，请指定基准分支"))
    }
    async fn remote_commit(&self, remote: &str, branch: &str) -> Result<Option<String>, Fault> {
        if remote.starts_with('-') || remote.is_empty() {
            return Err(Fault::Git);
        }
        if branch.is_empty()
            || branch.starts_with('-')
            || branch.contains("..")
            || branch.contains('\0')
        {
            return Err(Fault::Git);
        }
        let reference = format!("refs/heads/{branch}");
        self.get(&["check-ref-format", &reference]).await?;
        // Only a successful listing with no matching ref proves absence.
        let listing = self
            .get(&["ls-remote", "--refs", remote, &reference])
            .await?;
        if listing.is_empty() {
            return Ok(None);
        }
        let oid = listing
            .lines()
            .filter_map(|l| l.split_once('\t'))
            .find(|(_, name)| *name == reference)
            .map(|(id, _)| id)
            .ok_or(Fault::Git)?;
        if !matches!(oid.len(), 40 | 64) || !oid.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Fault::Git);
        }
        // Keep the advertised object pinned even when the branch advances.
        // No remote-tracking updates and no reliance on a shared FETCH_HEAD.
        let mut args = vec![
            "fetch",
            "--no-tags",
            "--no-recurse-submodules",
            "--no-prune",
            "--refmap=",
        ];
        if self.version().await? >= (2, 29) {
            args.push("--no-write-fetch-head")
        }
        args.extend([remote, oid]);
        self.get(&args).await?;
        self.get(&["cat-file", "-e", &format!("{oid}^{{commit}}")])
            .await?;
        Ok(Some(oid.to_owned()))
    }
    async fn basis(&self, requested: Option<&str>) -> Result<Basis, Fault> {
        let remotes = self.get(&["remote"]).await?;
        let origin = remotes.lines().any(|r| r == "origin");
        let name = match requested {
            Some(s) => s.to_owned(),
            None => self.default_branch(origin).await?,
        };
        if name.starts_with('-') || name.starts_with("refs/") {
            return Err(fail("请填写分支短名"));
        }
        self.get(&["check-ref-format", &format!("refs/heads/{name}")])
            .await?;
        let local = self.local(&name).await?;
        let get_config = |key: &str| format!("branch.{name}.{key}");
        let upstream = self
            .optional(&["config", "--get", &get_config("remote")])
            .await?;
        let merge = self
            .optional(&["config", "--get", &get_config("merge")])
            .await?;
        let target = match (upstream, merge) {
            (Some(remote), Some(refname)) if remote != "." => {
                if !remotes.lines().any(|s| s == remote) {
                    return Err(fail("所跟踪的远端未配置"));
                }
                Some((
                    remote,
                    refname
                        .strip_prefix("refs/heads/")
                        .ok_or(Fault::Git)?
                        .to_owned(),
                ))
            }
            _ if origin => Some(("origin".into(), name.clone())),
            _ => None,
        };
        let mut fetched = None;
        if let Some((remote, branch)) = target
            && let Some(id) = self.remote_commit(&remote, &branch).await?
        {
            fetched = Some((id, format!("{remote}/{branch}")));
        }
        let (commit, origin) = match fetched {
            Some(pair) => pair,
            None => (
                local
                    .clone()
                    .ok_or_else(|| fail("没有可用基准，请检查分支或先创建初始提交"))?,
                format!("本地 {name}"),
            ),
        };
        let mut basis = Basis {
            commit,
            origin,
            comparison: "无法比较本地基准".into(),
            omitted: vec![],
        };
        if let Some(local) = local {
            let range = format!("{}...{local}", basis.commit);
            if let Ok(counts) = self
                .get(&["rev-list", "--left-right", "--count", &range])
                .await
                && let Some((behind, ahead)) = counts.split_once('\t')
            {
                basis.comparison = match (behind, ahead) {
                    ("0", "0") => "与本地基准一致".into(),
                    ("0", n) => format!("本地领先 {n} 个提交"),
                    (n, "0") => format!("本地落后 {n} 个提交"),
                    _ => format!("本地已分叉，领先 {ahead}，落后 {behind}"),
                };
                if ahead != "0" {
                    basis.omitted = self
                        .get(&[
                            "rev-list",
                            "--max-count=20",
                            &format!("{}..{local}", basis.commit),
                        ])
                        .await?
                        .lines()
                        .map(str::to_owned)
                        .collect();
                }
            }
        }
        Ok(basis)
    }
}
async fn inspect(r: &GitWorkspace) -> Result<Checkout, Fault> {
    let (checkout, branch) = inspect_checkout(r).await?;
    if branch.as_deref() != Some(&r.branch) {
        return Err(fail("任务分支已变化，已阻止派发"));
    }
    Ok(checkout)
}
async fn inspect_checkout(r: &GitWorkspace) -> Result<(Checkout, Option<String>), Fault> {
    let directory = identity(&r.path)?;
    let cli = Cli::new(&r.path);
    if cli.common().await? != r.repository {
        return Err(fail("检出仓库或任务分支已变化，已阻止派发"));
    }
    let git_dir = cli.location("--absolute-git-dir").await?;
    if git_dir.path.parent() != Some(r.repository.path.join("worktrees").as_path()) {
        return Err(Fault::Workspace);
    }
    let back = fs::read_to_string(git_dir.path.join("gitdir")).map_err(|_| Fault::Workspace)?;
    if PathBuf::from(back.trim_end_matches('\n'))
        .canonicalize()
        .map_err(|_| Fault::Workspace)?
        != r.path.join(".git")
    {
        return Err(Fault::Workspace);
    }
    cli.get(&["rev-parse", "--verify", "HEAD^{commit}"]).await?;
    let branch = cli
        .optional(&["symbolic-ref", "--quiet", "HEAD"])
        .await?
        .map(|s| {
            s.strip_prefix("refs/heads/")
                .map(str::to_owned)
                .ok_or(Fault::Workspace)
        })
        .transpose()?;
    Ok((Checkout { directory, git_dir }, branch))
}
impl Git for SystemGit {
    async fn tree_presence(&self, r: &GitWorkspace) -> String {
        cleanup::presence(self, r).await
    }
    async fn tree_files(&self, r: &GitWorkspace) -> Result<lumo_domain::TreeFiles, Fault> {
        cleanup::files(self, r).await
    }
    async fn remove_tree(&self, w: &lumo_domain::CleanupWork) -> lumo_domain::CleanupStep {
        cleanup::remove(self, w).await
    }
    async fn restore_tree(&self, r: &GitWorkspace, head: &str) -> Result<Checkout, Fault> {
        cleanup::restore(self, r, head).await
    }
    async fn push_target(
        &self,
        r: &GitWorkspace,
        remote: &str,
        head: &str,
    ) -> Result<lumo_domain::PushTarget, Fault> {
        push::target(self, r, remote, head).await
    }
    async fn push(&self, w: &lumo_domain::EditWork) -> lumo_domain::EditResult {
        push::apply(self, w).await
    }
    async fn stage(&self, work: &lumo_domain::EditWork) -> lumo_domain::EditResult {
        stage::apply(self, work).await
    }
    async fn preview_commit(
        &self,
        thread: &ThreadId,
        r: &GitWorkspace,
        version: &str,
        message: &str,
    ) -> Result<CommitPlan, Fault> {
        commit::preview(self, thread, r, version, message).await
    }
    async fn build_commit(&self, work: &CommitWork) -> Result<String, CandidateError> {
        commit::build(self, work).await
    }
    async fn publish_commit(&self, work: &CommitWork, oid: &str) -> CommitResult {
        commit::publish(self, work, oid).await
    }
    async fn post_commit(&self, work: &CommitWork, oid: &str) -> Result<(), CandidateError> {
        commit::post_commit(self, work, oid).await
    }
    async fn repository(&self, source: &Location) -> Result<Location, Fault> {
        if identity(&source.path)? != *source {
            return Err(Fault::Workspace);
        }
        let cli = Cli::new(&source.path);
        cli.version().await?;
        cli.common().await
    }
    async fn changes(
        &self,
        thread: &lumo_domain::ThreadId,
        r: &GitWorkspace,
        selection: Option<lumo_domain::PatchRequest>,
    ) -> Result<lumo_domain::Changes, Fault> {
        changes::read(self, thread, r, selection).await
    }
    async fn history(
        &self,
        thread: &lumo_domain::ThreadId,
        range: &lumo_domain::CommitRange,
        selection: Option<lumo_domain::PatchRequest>,
    ) -> Result<lumo_domain::Changes, Fault> {
        changes::history::read(self, thread, range, selection).await
    }
    async fn sample(
        &self,
        repo: &GitWorkspace,
        before: Option<&lumo_domain::Sample>,
    ) -> Result<lumo_domain::Sample, Fault> {
        round::sample(self, repo, before).await
    }
    async fn commits(
        &self,
        repo: &GitWorkspace,
        before: &lumo_domain::GitPoint,
        after: &lumo_domain::GitPoint,
    ) -> Result<Vec<String>, Fault> {
        round::commits(repo, before, after).await
    }
    async fn checkpoint(&self, r: &GitWorkspace) -> Result<(String, String), Fault> {
        let cli = Cli::new(&r.path);
        let dir = &r.checkout.as_ref().ok_or(Fault::Workspace)?.git_dir.path;
        if dir
            .join("index.lock")
            .try_exists()
            .map_err(|_| Fault::Workspace)?
        {
            return Err(Fault::Workspace);
        }
        let head = cli.get(&["rev-parse", "--verify", "HEAD^{commit}"]).await?;
        let index = cli.get(&["ls-files", "--stage"]).await?;
        Ok((head, index))
    }
    async fn verify_commit(&self, r: &GitWorkspace, commit: &str) -> Result<(), Fault> {
        if self.repository(&r.source).await? != r.repository
            || !matches!(commit.len(), 40 | 64)
            || !commit.bytes().all(|c| c.is_ascii_hexdigit())
        {
            return Err(Fault::Workspace);
        }
        let cli = Cli::new(&r.source.path);
        if cli
            .get(&["rev-parse", "--verify", &format!("{commit}^{{commit}}")])
            .await?
            != commit
        {
            return Err(Fault::Workspace);
        }
        Ok(())
    }
    async fn local_choice(
        &self,
        r: &GitWorkspace,
        requested: Option<&str>,
        cancel: watch::Receiver<bool>,
    ) -> Result<Basis, Fault> {
        if self.repository(&r.source).await? != r.repository {
            return Err(Fault::Workspace);
        }
        let cli = Cli {
            cwd: &r.source.path,
            stop: Some(cancel),
        };
        let name = match requested {
            Some(name) => name.to_owned(),
            None => cli.default_branch(false).await?,
        };
        if name.starts_with('-') || name.starts_with("refs/") {
            return Err(Fault::Invalid);
        }
        cli.get(&["check-ref-format", &format!("refs/heads/{name}")])
            .await?;
        let commit = cli.local(&name).await?.ok_or(Fault::Git)?;
        Ok(Basis {
            commit,
            origin: format!("本地 {name}（手动选择）"),
            comparison: "已固定所选提交，未核实远端最新版本".into(),
            omitted: vec![],
        })
    }
    async fn plan(
        &self,
        r: &GitWorkspace,
        requested: Option<&str>,
        cancel: watch::Receiver<bool>,
    ) -> Result<Basis, Fault> {
        if self.repository(&r.source).await? != r.repository {
            return Err(Fault::Workspace);
        }
        Cli {
            cwd: &r.source.path,
            stop: Some(cancel),
        }
        .basis(requested)
        .await
    }
    async fn checkout(
        &self,
        r: &GitWorkspace,
        cancel: watch::Receiver<bool>,
    ) -> Result<Checkout, Fault> {
        let base = &r.base.as_ref().ok_or(Fault::Workspace)?.commit;
        if self.repository(&r.source).await? != r.repository {
            return Err(Fault::Workspace);
        }
        let cli = Cli {
            cwd: &r.source.path,
            stop: Some(cancel),
        };
        if fs::symlink_metadata(&r.path).is_ok() || cli.local(&r.branch).await?.is_some() {
            return Err(fail("发现已有任务分支或未核实检出，保留现场，请检查后处理"));
        }
        if cli.stop.as_ref().is_some_and(|stop| *stop.borrow()) {
            return Err(Fault::Stale);
        }
        // Once add starts, let it finish under the Git timeout. The original
        // owner must verify and register the directory even if stopped.
        Cli::new(&r.source.path)
            .get(&[
                "worktree",
                "add",
                "-b",
                &r.branch,
                r.path.to_str().ok_or(Fault::Workspace)?,
                base,
            ])
            .await?;
        let found = inspect(r).await?;
        if Cli::new(&r.path).get(&["rev-parse", "HEAD"]).await? != *base {
            return Err(Fault::Workspace);
        }
        Ok(found)
    }
    async fn verify(&self, r: &GitWorkspace) -> Result<(), Fault> {
        if r.checkout.is_none()
            || self.repository(&r.source).await? != r.repository
            || r.checkout.as_ref() != Some(&inspect(r).await?)
        {
            return Err(Fault::Workspace);
        }
        Ok(())
    }
}
