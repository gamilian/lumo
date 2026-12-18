//! Build a candidate on a private index. Only the final rename changes the live index.
use super::pin::Pin;
use super::{
    commit::{Index, check, output},
    *,
};
use lumo_domain::{EditRequest, EditResult, EditWork};
use std::{
    ffi::OsStr,
    io::{Read, Write},
    os::unix::{
        ffi::OsStrExt,
        fs::{OpenOptionsExt, PermissionsExt},
    },
};

fn stale() -> Fault {
    fail("检出、分支、索引或文件已变化，请刷新变更后重新选择")
}
fn unsupported() -> Fault {
    fail("无法隔离这项索引变更，请用终端处理")
}
fn verify_version(p: &EditRequest, r: &GitWorkspace, state: &changes::State) -> Result<(), Fault> {
    let lumo_domain::EditAction::Stage { version, .. } = &p.action else {
        return Err(Fault::Invalid);
    };
    if state.branch.as_ref() != Some(&p.branch)
        || state.head != p.head
        || changes::scoped_version(&p.thread, r, &state.version) != *version
    {
        return Err(stale());
    }
    Ok(())
}
fn read_index(path: &Path) -> Result<(Vec<u8>, fs::Permissions), Fault> {
    let flags = rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK;
    let f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(flags.bits() as i32)
        .open(path)
        .map_err(|_| stale())?;
    let m = f.metadata().map_err(|_| stale())?;
    if !m.is_file() || m.nlink() != 1 || m.len() > 16 * 1024 * 1024 {
        return Err(unsupported());
    }
    let mut bytes = Vec::new();
    f.take(m.len() + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| stale())?;
    if bytes.len() as u64 != m.len() {
        return Err(stale());
    }
    Ok((bytes, fs::Permissions::from_mode(m.mode() & 0o777)))
}
pub(super) struct Lock {
    path: PathBuf,
    file: fs::File,
}
impl Lock {
    pub(super) fn acquire(dir: &Path) -> Result<Self, Fault> {
        let path = dir.join("index.lock");
        let file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&path)
            .map_err(|_| fail("无法锁定索引，请等待其他 Git 操作完成后刷新"))?;
        Ok(Self { path, file })
    }
    pub(super) fn owned(&self) -> bool {
        matches!((self.file.metadata(),fs::symlink_metadata(&self.path)),(Ok(a),Ok(b)) if a.dev()==b.dev() && a.ino()==b.ino() && a.nlink()==1)
    }
}
impl Drop for Lock {
    fn drop(&mut self) {
        if self.owned() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

// Only read the private index here. Exceeding the listing budget cannot publish it.
async fn entries(cli: &Cli<'_>, index: &Index) -> Result<Vec<u8>, EditError> {
    let mut cmd = index.command(cli);
    cmd.args([
        "-c",
        "core.hooksPath=/dev/null",
        "ls-files",
        "--stage",
        "-z",
    ]);
    let mut child = cmd.spawn().map_err(|_| unsupported())?;
    let mut bytes = Vec::new();
    let mut pipe = child
        .stdout
        .take()
        .ok_or_else(unsupported)?
        .take(1024 * 1024 + 1);
    let result = timeout(Duration::from_secs(15), async {
        pipe.read_to_end(&mut bytes).await?;
        if bytes.len() > 1024 * 1024 {
            return Ok(false);
        }
        Ok::<_, std::io::Error>(child.wait().await?.success())
    })
    .await;
    if matches!(result, Ok(Ok(true))) {
        return Ok(bytes);
    }
    let _ = child.kill().await;
    if bytes.len() > 1024 * 1024 {
        return Err(EditError::Denied(
            "limit",
            "暂存条目超过 1 MiB，请使用终端处理".into(),
        ));
    }
    Err(unsupported().into())
}
enum EditError {
    Denied(&'static str, String),
    Unknown,
}
impl From<Fault> for EditError {
    fn from(e: Fault) -> Self {
        Self::Denied("workspace", e.to_string())
    }
}
impl From<CandidateError> for EditError {
    fn from(e: CandidateError) -> Self {
        match e {
            CandidateError::Unknown => Self::Unknown,
            CandidateError::Rejected(reason) => Self::Denied("git", reason),
        }
    }
}
// Check the exact set of changed entries, including old and new paths of a rename.
fn outside<'a>(data: &'a [u8], paths: &[&OsStr]) -> Result<Vec<&'a [u8]>, Fault> {
    let mut other = vec![];
    for row in data.split(|&c| c == 0).filter(|v| !v.is_empty()) {
        let tab = row.iter().position(|&c| c == b'\t').ok_or_else(stale)?;
        if !paths.contains(&OsStr::from_bytes(&row[tab + 1..])) {
            other.push(row)
        }
    }
    Ok(other)
}
struct Candidate {
    original: Vec<u8>,
    replacement: Vec<u8>,
}
async fn build(
    git: &SystemGit,
    w: &EditWork,
    cli: &Cli<'_>,
    dir: &Path,
) -> Result<Candidate, EditError> {
    let p = &w.request;
    let r = &w.repo;
    if cli.version().await? < (2, 36) {
        return Err(EditError::Denied(
            "unsupported",
            "工作台暂存需要 Git 2.36 或更高版本，请在终端处理".into(),
        ));
    }
    if !cli
        .get(&["rev-parse", "--shared-index-path"])
        .await?
        .is_empty()
        || cli
            .optional(&["config", "--bool", "--get", "core.sparseCheckout"])
            .await?
            .as_deref()
            == Some("true")
        || cli
            .optional(&["config", "--get", "extensions.refStorage"])
            .await?
            .is_some_and(|s| s != "files")
    {
        return Err(unsupported().into());
    }
    check(git, r, &p.head).await?;
    let state = changes::snapshot(cli, r).await?;
    verify_version(p, r, &state)?;
    let lumo_domain::EditAction::Stage { key, unstage, .. } = &p.action else {
        return Err(Fault::Invalid.into());
    };
    let entry = changes::parse(&state.raw)?
        .into_iter()
        .find(|e| e.view.key == *key)
        .ok_or_else(stale)?;
    let mut paths = vec![entry.path];
    if let Some(old) = entry.previous {
        paths.push(old)
    }
    if !*unstage {
        let path = r.path.join(entry.path);
        match fs::symlink_metadata(&path) {
            Ok(m) if m.is_file() && entry.view.status != "D" => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && entry.view.status == "D" => {}
            _ => return Err(unsupported().into()),
        }
        let (_, attr) = cli
            .bytes(&["check-attr", "-z", "filter", "--"], &paths, &[])
            .await?;
        if !matches!(
            attr.split(|&b| b == 0).nth(2),
            Some(b"unspecified" | b"unset")
        ) {
            return Err(fail("此文件需要 Git 过滤器，请用终端暂存").into());
        }
    }
    let index = Index::copy(r, false).await?;
    let (original, _) = read_index(&index.path())?;
    let before = entries(cli, &index).await?;
    use sha2::{Digest, Sha256};
    if format!("{:x}", Sha256::digest(&before)) != state.index
        || read_index(&dir.join("index"))?.0 != original
    {
        return Err(stale().into());
    }
    let mut cmd = index.command(cli);
    cmd.args([
        "--literal-pathspecs",
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "core.ignoreCase=false",
    ]);
    if *unstage {
        cmd.args(["restore", "--staged", "--source", &p.head, "--"]);
    } else if entry.view.status == "D" {
        cmd.args(["update-index", "--force-remove", "--"]);
    } else {
        cmd.args(["add", "-A", "--"]);
    }
    output(cmd.args(&paths), "无法更新指定文件，请刷新或在终端处理").await?;
    let after = entries(cli, &index).await?;
    // An empty intent-to-add becomes a real entry without changing ls-files --stage.
    let intent = entry.view.status == "A" && !*unstage;
    if (after == before && !intent) || outside(&after, &paths)? != outside(&before, &paths)? {
        return Err(unsupported().into());
    }
    let (replacement, _) = read_index(&index.path())?;
    if original == replacement {
        return Err(stale().into());
    }
    Ok(Candidate {
        original,
        replacement,
    })
}

async fn replace(
    git: &SystemGit,
    w: &EditWork,
    cli: &Cli<'_>,
    dir: &Path,
    candidate: Candidate,
    refs: &mut Pin,
) -> Result<(), EditError> {
    let r = &w.repo;
    let p = &w.request;
    let index = dir.join("index");
    let mut lock = Lock::acquire(dir).map_err(|e| EditError::Denied("locked", e.to_string()))?;
    let (current, permissions) = read_index(&index)?;
    if current != candidate.original {
        return Err(stale().into());
    }
    lock.file
        .write_all(&candidate.replacement)
        .and_then(|_| lock.file.set_permissions(permissions))
        .and_then(|_| lock.file.sync_all())
        .map_err(|_| Fault::Storage)?;
    #[cfg(feature = "test-hooks")]
    commit::pause("stageLocked").await;
    check(git, r, &p.head).await?;
    let state = changes::inspect_state(cli, r, true).await?;
    verify_version(p, r, &state)?;
    if read_index(&index)?.0 != candidate.original
        || !lock.owned()
        || read_index(&lock.path)?.0 != candidate.replacement
        || !refs.valid(r)
    {
        return Err(stale().into());
    }
    fs::rename(&lock.path, &index).map_err(|_| fail("未能替换索引，请刷新核对"))?;
    if fs::File::open(dir).and_then(|f| f.sync_all()).is_err()
        || !read_index(&index).is_ok_and(|(data, _)| data == candidate.replacement)
    {
        return Err(EditError::Unknown);
    }
    Ok(())
}
async fn execute(git: &SystemGit, w: &EditWork) -> Result<(), EditError> {
    let cli = Cli::new(&w.repo.path);
    let dir = &w
        .repo
        .checkout
        .as_ref()
        .ok_or(Fault::Workspace)?
        .git_dir
        .path;
    let candidate = build(git, w, &cli, dir).await?;
    #[cfg(feature = "test-hooks")]
    commit::pause("stageBeforeLock").await;
    let mut pin = Pin::acquire(&cli, &w.request.head).await?;
    let result = replace(git, w, &cli, dir, candidate, &mut pin).await;
    if !pin.release().await {
        return Err(EditError::Unknown);
    }
    result
}
pub(super) async fn apply(git: &SystemGit, w: &EditWork) -> EditResult {
    match execute(git, w).await {
        Ok(()) => EditResult::Applied,
        Err(EditError::Denied(code, reason)) => EditResult::Failed(code.into(), reason),
        Err(EditError::Unknown) => EditResult::Unknown,
    }
}
