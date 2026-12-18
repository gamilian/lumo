//! A clean status can conceal ignored files, filters and assume-unchanged entries.
//! Compare the actual directory to the unmodified commit, including every extra file.
mod objects;
use super::*;
use lumo_domain::{CleanupStep, CleanupWork, TreeFiles};
use objects::Blobs;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    os::unix::fs::OpenOptionsExt,
};

fn names(raw: &[u8]) -> Result<Vec<String>, Fault> {
    raw.split(|b| *b == 0)
        .filter(|v| !v.is_empty())
        .map(|v| String::from_utf8(v.to_vec()).map_err(|_| Fault::Git))
        .collect()
}
fn hash_file(
    mut file: fs::File,
    size: u64,
    oid: &str,
    hash: &mut Sha256,
    blobs: &mut Blobs,
) -> Result<bool, Fault> {
    let header = format!("blob {size}\0");
    let mut sha1 = sha1::Sha1::new().chain_update(&header);
    let mut sha256 = Sha256::new().chain_update(&header);
    let mut buf = [0u8; 65536];
    let mut remaining = size;
    while remaining > 0 {
        let n = file.read(&mut buf).map_err(|_| Fault::Workspace)?;
        if n == 0 || n as u64 > remaining {
            return Err(Fault::Stale);
        }
        remaining -= n as u64;
        if oid.len() == 40 {
            sha1.update(&buf[..n])
        }
        sha256.update(&buf[..n]);
    }
    if file.read(&mut buf[..1]).map_err(|_| Fault::Workspace)? != 0 {
        return Err(Fault::Stale);
    }
    let digest = sha256.finalize();
    hash.update(digest);
    blobs.record(oid, size, digest.into())?;
    Ok(if oid.len() == 40 {
        format!("{:x}", sha1.finalize()) == oid
    } else {
        format!("{digest:x}") == oid
    })
}
fn scan(
    r: &GitWorkspace,
    tree: &[u8],
    out: &mut TreeFiles,
    pinned: bool,
) -> Result<(String, Blobs), Fault> {
    let mut blobs = Blobs::default();
    let mut tracked = BTreeMap::new();
    let mut dirs = BTreeSet::new();
    for line in names(tree)? {
        let (entry, path) = line.split_once('\t').ok_or(Fault::Git)?;
        let (mode, oid) = entry
            .split_once(" blob ")
            .ok_or_else(|| fail("子模块或特殊检出需手动核实"))?;
        if !matches!(mode, "100644" | "100755") {
            return Err(fail("包含链接或特殊文件，保留工作树"));
        }
        for parent in Path::new(path).ancestors().skip(1) {
            dirs.insert(parent.to_owned());
        }
        tracked.insert(path.to_owned(), (mode.to_owned(), oid.to_owned()));
    }
    let mut hash = Sha256::new();
    let mut stack = vec![r.path.clone()];
    let mut count = 0;
    let mut total = 0u64;
    let ignored: BTreeSet<_> = out.ignored.iter().cloned().collect();
    while let Some(path) = stack.pop() {
        count += 1;
        if count > 100000 {
            return Err(fail("目录超过十万项，无法完整核对"));
        }
        let meta = fs::symlink_metadata(&path).map_err(|_| Fault::Workspace)?;
        out.bytes = out.bytes.saturating_add(meta.blocks() * 512);
        let rel = path.strip_prefix(&r.path).map_err(|_| Fault::Workspace)?;
        let name = rel.to_str().ok_or(Fault::Workspace)?;
        hash.update(name.as_bytes());
        hash.update([0]);
        for n in [
            meta.dev(),
            meta.ino(),
            meta.mode() as u64,
            meta.size(),
            meta.ctime() as u64,
            meta.ctime_nsec() as u64,
            meta.mtime() as u64,
            meta.mtime_nsec() as u64,
        ] {
            hash.update(n.to_le_bytes())
        }
        if meta.dev()
            != r.checkout
                .as_ref()
                .ok_or(Fault::Workspace)?
                .directory
                .device
            || meta.is_symlink()
        {
            return Err(fail("检测到挂载点或符号链接，保留目录"));
        }
        if meta.is_dir() {
            if !name.is_empty()
                && (path.join(".git").symlink_metadata().is_ok()
                    || path.join("HEAD").exists() && path.join("objects").exists())
            {
                return Err(fail("包含嵌套仓库，保留目录"));
            }
            let mut children = Vec::new();
            for e in fs::read_dir(&path).map_err(|_| Fault::Workspace)? {
                children.push(e.map_err(|_| Fault::Workspace)?.path());
                if count + children.len() + stack.len() > 100000 {
                    return Err(fail("目录超过十万项，无法完整核对"));
                }
            }
            if children.is_empty() && !name.is_empty() && !dirs.contains(rel) {
                out.changes.push(format!("空目录 {name}"));
            }
            children.sort();
            stack.extend(children);
            continue;
        }
        if !meta.is_file() || meta.nlink() != 1 {
            return Err(fail("发现特殊文件或硬链接，保留目录"));
        }
        if name == ".git" {
            continue;
        }
        let Some((mode, oid)) = tracked.remove(name) else {
            if !ignored.contains(name) {
                out.changes.push(format!("未跟踪 {name}"))
            }
            continue;
        };
        total = total.saturating_add(meta.len());
        if total > 512 * 1024 * 1024 {
            return Err(fail("跟踪文件超过 512 MiB，无法完整核对"));
        }
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(
                (rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32,
            )
            .open(&path)
            .map_err(|_| Fault::Workspace)?;
        let actual = file.metadata().map_err(|_| Fault::Workspace)?;
        if (actual.dev(), actual.ino()) != (meta.dev(), meta.ino()) {
            return Err(Fault::Workspace);
        }
        if !hash_file(file, meta.len(), &oid, &mut hash, &mut blobs)?
            || (mode == "100755") != (meta.mode() & 0o100 != 0)
        {
            out.changes.push(format!("内容或权限变化 {name}"))
        }
    }
    for name in tracked.into_keys() {
        out.changes.push(format!("缺失 {name}"))
    }
    let gitdir = &r.checkout.as_ref().ok_or(Fault::Workspace)?.git_dir.path;
    let mut dirs = vec![gitdir.clone()];
    while let Some(dir) = dirs.pop() {
        for item in fs::read_dir(dir).map_err(|_| Fault::Workspace)? {
            let path = item.map_err(|_| Fault::Workspace)?.path();
            let name = path
                .strip_prefix(gitdir)
                .ok()
                .and_then(Path::to_str)
                .ok_or(Fault::Workspace)?;
            let m = fs::symlink_metadata(&path).map_err(|_| Fault::Workspace)?;
            match name {
                "logs" | "refs" if m.is_dir() => dirs.push(path),
                "HEAD.lock" | "index.lock" if pinned && m.is_file() => {}
                "logs/HEAD" | "HEAD" | "index" | "commondir" | "gitdir" | "ORIG_HEAD"
                | "FETCH_HEAD" | "COMMIT_EDITMSG"
                    if m.is_file() && m.nlink() == 1 => {}
                _ => return Err(fail("检出管理目录有锁、操作记录或未知文件，请核实")),
            }
        }
    }
    for path in [
        gitdir.join("index"),
        gitdir.join("HEAD"),
        r.path.join(".git"),
    ] {
        let m = path.symlink_metadata().map_err(|_| Fault::Workspace)?;
        if !m.is_file() || m.len() > 16 * 1024 * 1024 || m.nlink() != 1 {
            return Err(Fault::Workspace);
        }
        hash.update(Sha256::digest(
            fs::read(path).map_err(|_| Fault::Workspace)?,
        ));
    }
    Ok((format!("{:x}", hash.finalize()), blobs))
}
async fn branch_head(r: &GitWorkspace) -> Result<String, Fault> {
    let cli = Cli::new(&r.source.path);
    let name = format!("refs/heads/{}", r.branch);
    if cli
        .optional(&["symbolic-ref", "-q", &name])
        .await?
        .is_some()
    {
        return Err(Fault::Workspace);
    }
    cli.get(&[
        "--no-replace-objects",
        "show-ref",
        "--verify",
        "--hash",
        &name,
    ])
    .await
}
pub(super) async fn files(git: &SystemGit, r: &GitWorkspace) -> Result<TreeFiles, Fault> {
    inspect_files(git, r, false).await
}
async fn inspect_files(
    git: &SystemGit,
    r: &GitWorkspace,
    pinned: bool,
) -> Result<TreeFiles, Fault> {
    if git.repository(&r.source).await? != r.repository {
        return Err(Fault::Workspace);
    }
    let (checkout, branch) = inspect_checkout(r).await?;
    if Some(&checkout) != r.checkout.as_ref() {
        return Err(Fault::Workspace);
    }
    let cli = Cli::new(&r.path);
    let head = cli
        .get(&[
            "--no-replace-objects",
            "rev-parse",
            "--verify",
            "HEAD^{commit}",
        ])
        .await?;
    let mut out = TreeFiles {
        head: head.clone(),
        branch: branch.unwrap_or_else(|| "detached HEAD".into()),
        ..Default::default()
    };
    if cli.version().await? < (2, 36) {
        out.warning = Some("清理需要 Git 2.36 或更高版本".into())
    }
    if out.branch != r.branch || branch_head(r).await? != head {
        out.warning = Some("实际分支或提交与任务分支不一致".into())
    }
    let (_, ignored) = cli
        .bytes(
            &[
                "ls-files",
                "--others",
                "--ignored",
                "--exclude-standard",
                "-z",
            ],
            &[],
            &[],
        )
        .await?;
    out.ignored = names(&ignored)?;
    let (_, status) = cli
        .bytes(
            &[
                "--no-replace-objects",
                "-c",
                "core.fsmonitor=false",
                "status",
                "--porcelain=v1",
                "-z",
                "--untracked-files=no",
                "--ignore-submodules=none",
            ],
            &[],
            &[],
        )
        .await?;
    out.changes = names(&status)?;
    let (_, tree) = cli
        .bounded_bytes(
            &["--no-replace-objects", "ls-tree", "-rz", &head],
            &[],
            &[],
            8 * 1024 * 1024,
        )
        .await?;
    let owned = r.clone();
    let (mut out, result) = tokio::task::spawn_blocking(move || {
        let res = scan(&owned, &tree, &mut out, pinned);
        (out, res)
    })
    .await
    .map_err(|_| Fault::Workspace)?;
    match result {
        Err(e) => out.warning = Some(e.to_string()),
        Ok((fingerprint, blobs))
            if out.warning.is_none() && out.changes.is_empty() && out.ignored.is_empty() =>
        {
            if !blobs.verify(&cli).await {
                out.warning = Some("无法从本地 Git 对象还原文件，保留工作树".into());
                return Ok(out);
            }
            git.verify(r).await?;
            if branch_head(r).await? != head {
                return Err(Fault::Stale);
            }
            out.fingerprint = Some(fingerprint);
        }
        _ => {}
    }
    Ok(out)
}
fn absent(path: &Path) -> bool {
    matches!(path.symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound)
}
// Observations after interruption cannot prove which process changed the directory.
pub(super) async fn presence(git: &SystemGit, r: &GitWorkspace) -> String {
    let directory = match r.path.symlink_metadata() {
        Ok(m) if m.is_dir() => "目录存在",
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => "目录不存在",
        _ => "目录状态异常",
    };
    let registered = async {
        if git.repository(&r.source).await? != r.repository {
            return Err(Fault::Workspace);
        }
        let (_, raw) = Cli::new(&r.source.path)
            .bytes(&["worktree", "list", "--porcelain", "-z"], &[], &[])
            .await?;
        if !raw.starts_with(b"worktree ") || !raw.ends_with(&[0, 0]) {
            return Err(Fault::Git);
        }
        let found = raw.split(|b| *b == 0).any(|field| {
            field.strip_prefix(b"worktree ") == Some(r.path.as_os_str().as_encoded_bytes())
        });
        Ok(if found {
            "Git 已登记"
        } else {
            "Git 未登记"
        })
    }
    .await
    .unwrap_or("Git 登记无法核实");
    format!("当前{directory}，{registered}。请核实原操作，写入仍受限")
}
pub(super) async fn remove(git: &SystemGit, w: &CleanupWork) -> CleanupStep {
    let r = &w.tree.repo;
    let Some(c) = &r.checkout else {
        return CleanupStep::Reject;
    };
    let Ok(mut pin) = pin::Pin::acquire(&Cli::new(&r.path), &w.request.head).await else {
        return CleanupStep::Reject;
    };
    let Ok(index) = stage::Lock::acquire(&c.git_dir.path) else {
        pin.release().await;
        return CleanupStep::Reject;
    };
    let checked = inspect_files(git, r, true).await;
    if !checked
        .is_ok_and(|v| v.head == w.request.head && v.fingerprint.as_ref() == Some(&w.fingerprint))
        || !index.owned()
        || !pin.valid(r)
    {
        pin.release().await;
        return CleanupStep::Reject;
    }
    let cli = Cli::new(&r.source.path);
    let removed = cli
        .get(&[
            "--no-replace-objects",
            "worktree",
            "remove",
            "--",
            &w.request.path,
        ])
        .await
        .is_ok();
    if !pin.release().await
        || !removed
        || !absent(&r.path)
        || !absent(&c.git_dir.path)
        || branch_head(r).await.as_ref() != Ok(&w.request.head)
    {
        return CleanupStep::Unknown;
    }
    CleanupStep::Removed
}
pub(super) async fn restore(
    git: &SystemGit,
    r: &GitWorkspace,
    head: &str,
) -> Result<Checkout, Fault> {
    git.verify_commit(r, head).await?;
    if !absent(&r.path) || branch_head(r).await.as_deref() != Ok(head) {
        return Err(fail("原路径被占用或任务分支已变化，保留现场和输入"));
    }
    let cli = Cli::new(&r.source.path);
    cli.get(&[
        "--no-replace-objects",
        "worktree",
        "add",
        "--no-guess-remote",
        "--",
        r.path.to_str().ok_or(Fault::Workspace)?,
        &r.branch,
    ])
    .await
    .map_err(|_| fail("无法按原分支重建，请检查分支占用和原路径"))?;
    let c = inspect(r).await?;
    if branch_head(r).await? != head {
        return Err(Fault::Workspace);
    }
    Ok(c)
}
