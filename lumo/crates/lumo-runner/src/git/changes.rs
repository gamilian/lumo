//! Parse NUL-delimited porcelain. Display names are never used as Git arguments.
pub(super) mod history;
mod lines;
use super::{Cli, SystemGit, fail};
use lumo_domain::{ChangeEntry, Changes, Fault, GitWorkspace, Layer, PatchRequest};
use lumo_ports::Git;
use sha2::{Digest, Sha256};
use std::{
    ffi::OsStr,
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Component, Path},
};

const MAX_ENTRIES: usize = 4096;
pub(super) struct Entry<'a> {
    pub(super) view: ChangeEntry,
    pub(super) path: &'a OsStr,
    pub(super) previous: Option<&'a OsStr>,
}
fn path(bytes: &[u8]) -> Result<&OsStr, Fault> {
    let value = OsStr::from_bytes(bytes);
    if bytes.is_empty()
        || Path::new(value)
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(Fault::Git);
    }
    Ok(value)
}
fn display(name: &OsStr) -> String {
    match name.to_str() {
        Some(s) if !s.chars().any(char::is_control) => s.to_owned(),
        _ => format!("{name:?}"),
    }
}
pub(super) fn parse<'a>(data: &'a [u8]) -> Result<Vec<Entry<'a>>, Fault> {
    let mut entries = vec![];
    let mut records = data.split(|v| *v == 0);
    while let Some(record) = records.next() {
        if record.is_empty() {
            continue;
        }
        let fields = match record[0] {
            b'1' => 9,
            b'2' => 10,
            b'u' => 11,
            b'?' => 2,
            _ => return Err(Fault::Git),
        };
        let parts = record.splitn(fields, |v| *v == b' ').collect::<Vec<_>>();
        if parts.len() != fields {
            return Err(Fault::Git);
        }
        let name = path(parts[fields - 1])?;
        let previous = if record[0] == b'2' {
            Some(path(records.next().ok_or(Fault::Git)?)?)
        } else {
            None
        };
        let mut add = |layer: Layer, status: String, old: Option<&'a OsStr>| {
            let mut hash = Sha256::new();
            hash.update(format!("{layer:?}"));
            hash.update(name.as_bytes());
            entries.push(Entry {
                path: name,
                previous: old,
                view: ChangeEntry {
                    key: format!("{:x}", hash.finalize()),
                    layer,
                    path: display(name),
                    previous: old.map(display),
                    status,
                    submodule: fields > 2 && parts[2].starts_with(b"S"),
                },
            });
        };
        if fields == 2 {
            add(Layer::Untracked, "?".into(), None);
        } else if parts[1].len() != 2 || !parts[1].is_ascii() {
            return Err(Fault::Git);
        } else if record[0] == b'u' {
            add(
                Layer::Conflict,
                String::from_utf8_lossy(parts[1]).into_owned(),
                None,
            );
        } else {
            for (layer, code) in [Layer::Index, Layer::Worktree].into_iter().zip(parts[1]) {
                if *code != b'.' {
                    add(
                        layer,
                        char::from(*code).to_string(),
                        previous.filter(|_| matches!(code, b'R' | b'C')),
                    );
                }
            }
        }
        if entries.len() > MAX_ENTRIES {
            return Err(fail("变更超过 4096 项，请在终端分批检查"));
        }
    }
    Ok(entries)
}
fn refresh() -> Fault {
    fail("分支、暂存区或工作目录已变化，请刷新变更列表")
}
fn fingerprint(root: &Path, head: &str, index: &[u8], status: &[u8]) -> Result<String, Fault> {
    let mut hash = Sha256::new();
    let info = std::fs::symlink_metadata(root).map_err(|_| refresh())?;
    hash.update(info.dev().to_le_bytes());
    hash.update(info.ino().to_le_bytes());
    for part in [root.as_os_str().as_bytes(), head.as_bytes(), index, status] {
        hash.update(part.len().to_le_bytes());
        hash.update(part);
    }
    for entry in parse(status)? {
        if entry.view.layer == Layer::Index {
            continue;
        }
        let mut p = root.to_owned();
        for part in Path::new(entry.path).components() {
            p.push(part);
            let m = match std::fs::symlink_metadata(&p) {
                Ok(m) => m,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    hash.update(b"missing");
                    break;
                }
                Err(_) => return Err(refresh()),
            };
            if m.is_dir() {
                hash.update(m.dev().to_le_bytes());
                hash.update(m.ino().to_le_bytes());
                continue;
            }
            hash.update(format!(
                "{:?}",
                (
                    m.dev(),
                    m.ino(),
                    m.mode(),
                    m.size(),
                    m.mtime(),
                    m.mtime_nsec(),
                    m.ctime(),
                    m.ctime_nsec()
                )
            ));
            break;
        }
    }
    Ok(format!("{:x}", hash.finalize()))
}
pub(super) struct State {
    pub(super) index: String,
    pub(super) head: String,
    pub(super) branch: Option<String>,
    pub(super) version: String,
    pub(super) raw: Vec<u8>,
}
pub(super) async fn snapshot(cli: &Cli<'_>, r: &GitWorkspace) -> Result<State, Fault> {
    inspect_state(cli, r, false).await
}
pub(super) async fn inspect_state(
    cli: &Cli<'_>,
    r: &GitWorkspace,
    owns_lock: bool,
) -> Result<State, Fault> {
    let (checkout, branch) = super::inspect_checkout(r).await?;
    if Some(&checkout) != r.checkout.as_ref() {
        return Err(Fault::Workspace);
    }
    let lock = r
        .checkout
        .as_ref()
        .ok_or(Fault::Workspace)?
        .git_dir
        .path
        .join("index.lock");
    if !owns_lock && lock.try_exists().map_err(|_| Fault::Workspace)? {
        return Err(refresh());
    }
    let head = cli.get(&["rev-parse", "--verify", "HEAD^{commit}"]).await?;
    let (_, index) = cli.bytes(&["ls-files", "--stage", "-z"], &[], &[]).await?;
    let (_, status) = cli
        .bytes(
            &[
                "-c",
                "core.fsmonitor=false",
                "-c",
                "status.renames=true",
                "--no-replace-objects",
                "status",
                "--porcelain=v2",
                "-z",
                "--untracked-files=all",
                "--ignore-submodules=none",
                "--renames",
            ],
            &[],
            &[],
        )
        .await?;
    let root = r.path.clone();
    tokio::task::spawn_blocking(move || {
        let version = fingerprint(&root, &format!("{branch:?}:{head}"), &index, &status)?;
        Ok(State {
            index: format!("{:x}", Sha256::digest(&index)),
            head,
            branch,
            version,
            raw: status,
        })
    })
    .await
    .map_err(|_| Fault::Workspace)?
}
async fn patch(
    cli: &Cli<'_>,
    entry: &Entry<'_>,
    range: Option<&lumo_domain::CommitRange>,
) -> Result<(Option<String>, Option<String>), Fault> {
    let limited = |reason: &str| Ok((None, Some(reason.to_owned())));
    if entry.view.submodule {
        return limited("子模块只列出状态，请在相应仓库核对变更");
    }
    if entry.view.layer == Layer::Untracked {
        return limited("未跟踪文件尚无 Git 基准，请在工作区文件中查看内容");
    }
    let mut args = vec![
        "--no-replace-objects",
        "--literal-pathspecs",
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.quotePath=true",
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "--no-color",
        "--find-renames",
        "--ignore-submodules=none",
        "--submodule=short",
        "--full-index",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        "--unified=3",
        "--output-indicator-new=+",
        "--output-indicator-old=-",
        "--output-indicator-context= ",
    ];
    match entry.view.layer {
        Layer::Index => args.push("--cached"),
        Layer::Conflict => args.push("--cc"),
        Layer::Committed => {
            let range = range.ok_or(Fault::Workspace)?;
            args.extend([range.before.as_str(), range.after.as_str()]);
        }
        _ => {}
    }
    args.push("--");
    let mut paths = vec![entry.path];
    if let Some(old) = entry.previous {
        paths.push(old)
    }
    let (_, data) = cli
        .bounded_bytes(&args, &paths, &[], 4 * 1024 * 1024)
        .await?;
    if data.is_empty() {
        return limited("此项没有可显示的文本补丁，请刷新核对状态");
    }
    if data
        .split(|v| *v == b'\n')
        .any(|l| l.starts_with(b"Binary files "))
    {
        return limited("二进制文件，无法显示文本差异");
    }
    let Ok(text) = String::from_utf8(data) else {
        return limited("内容不是 UTF-8，无法显示文本差异");
    };
    if text.lines().filter(|l| l.starts_with("diff ")).count() != 1 {
        return limited("路径涉及多项差异，请在终端核对");
    }
    Ok((Some(text), None))
}
pub(super) fn scoped_version(
    thread: &lumo_domain::ThreadId,
    r: &GitWorkspace,
    fingerprint: &str,
) -> String {
    let mut scope = Sha256::new();
    scope.update(thread.0.as_bytes());
    scope.update([0]);
    scope.update(r.source.path.as_os_str().as_bytes());
    scope.update([0]);
    scope.update(fingerprint.as_bytes());
    format!("{:x}", scope.finalize())
}
pub(super) async fn read(
    git: &SystemGit,
    thread: &lumo_domain::ThreadId,
    r: &GitWorkspace,
    selection: Option<PatchRequest>,
) -> Result<Changes, Fault> {
    let cli = Cli::new(&r.path);
    if git.repository(&r.source).await? != r.repository {
        return Err(Fault::Workspace);
    }
    let State {
        head,
        branch,
        version: fingerprint,
        raw,
        index,
    } = snapshot(&cli, r).await?;
    // Shared checkouts have identical content, but drafts belong to one thread.
    let version = scoped_version(thread, r, &fingerprint);
    let entries = parse(&raw)?;
    let mut lines = vec![];
    let (patch, limited) = if let Some(sel) = selection {
        if sel.version != version {
            return Err(refresh());
        }
        let entry = entries
            .iter()
            .find(|v| v.view.key == sel.key)
            .ok_or_else(refresh)?;
        let result = patch(&cli, entry, None).await?;
        // Escaped display names cannot be used as Agent paths. A combined
        // conflict patch has more than one old side.
        if let Some(text) = result.0.as_deref()
            && branch.as_deref() == Some(&r.branch)
            && matches!(entry.view.layer, Layer::Index | Layer::Worktree)
            && entry.path.to_str() == Some(entry.view.path.as_str())
            && entry
                .previous
                .is_none_or(|p| p.to_str() == entry.view.previous.as_deref())
            && !text.contains('\0')
        {
            lines = lines::blocks(text).unwrap_or_default();
        }
        result
    } else {
        (None, None)
    };
    if snapshot(&cli, r).await?.version != fingerprint
        || git.repository(&r.source).await? != r.repository
    {
        return Err(refresh());
    }
    Ok(Changes {
        index_digest: Some(index),
        window: None,
        lines,
        digest: patch
            .as_ref()
            .map(|p| format!("{:x}", Sha256::digest(p.as_bytes()))),
        branch,
        head,
        version,
        patch,
        limited,
        entries: entries.into_iter().map(|v| v.view).collect(),
    })
}
