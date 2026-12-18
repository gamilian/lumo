//! Bounded observations of the actual checkout. No temporary index or Git objects.
use super::{Cli, SystemGit, changes::snapshot};
use lumo_domain::{Fault, FileStamp, GitPoint, GitWorkspace, Location, Sample};
use lumo_ports::Git;
use rustix::{
    fs::{Mode, OFlags, open, openat},
    io::Errno,
};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs::File, io::Read, os::unix::fs::MetadataExt};

type Manifest = BTreeMap<String, FileStamp>;
const LIMIT: u64 = 32 * 1024 * 1024;
fn stamp(dir: &File, path: &str, budget: &mut u64) -> Result<Option<FileStamp>, Fault> {
    let mut parts = path.split('/').peekable();
    let mut parent = None;
    while let Some(name) = parts.next() {
        if matches!(name, "" | "." | "..")
            || name.eq_ignore_ascii_case(".git")
            || name.chars().any(char::is_control)
        {
            return Err(Fault::Workspace);
        }
        let mut flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
        if parts.peek().is_some() {
            flags |= OFlags::DIRECTORY;
        }
        let fd = match openat(parent.as_ref().unwrap_or(dir), name, flags, Mode::empty()) {
            Ok(fd) => File::from(fd),
            Err(Errno::NOENT) => return Ok(None),
            Err(_) => return Err(Fault::Workspace),
        };
        if parts.peek().is_some() {
            parent = Some(fd);
            continue;
        }
        let m = fd.metadata().map_err(|_| Fault::Workspace)?;
        if !m.is_file() || m.nlink() != 1 || m.len() > *budget {
            return Err(Fault::Workspace);
        }
        let mut data = Sha256::new();
        let len =
            std::io::copy(&mut (&fd).take(m.len() + 1), &mut data).map_err(|_| Fault::Workspace)?;
        let after = fd.metadata().map_err(|_| Fault::Workspace)?;
        if len != m.len()
            || m.ctime() != after.ctime()
            || m.ctime_nsec() != after.ctime_nsec()
            || after.len() != len
        {
            return Err(Fault::Workspace);
        }
        *budget -= len;
        return Ok(Some(FileStamp {
            digest: data.finalize().into(),
            executable: m.mode() & 0o111 != 0,
        }));
    }
    Err(Fault::Workspace)
}
fn manifest(root: &Location, paths: &[u8], previous: &[String]) -> Result<Manifest, Fault> {
    let fd = File::from(
        open(
            &root.path,
            OFlags::RDONLY | OFlags::CLOEXEC | OFlags::DIRECTORY | OFlags::NOFOLLOW,
            Mode::empty(),
        )
        .map_err(|_| Fault::Workspace)?,
    );
    let m = fd.metadata().map_err(|_| Fault::Workspace)?;
    if (m.dev(), m.ino()) != (root.device, root.inode) {
        return Err(Fault::Workspace);
    }
    let mut result = Manifest::new();
    let mut budget = LIMIT;
    for (i, raw) in paths
        .split(|b| *b == 0)
        .filter(|s| !s.is_empty())
        .enumerate()
    {
        if i >= 4096 {
            return Err(Fault::Workspace);
        }
        let path = std::str::from_utf8(raw).map_err(|_| Fault::Workspace)?;
        if let Some(value) = stamp(&fd, path, &mut budget)? {
            result.insert(path.to_owned(), value);
        }
    }
    // Ignore rules can hide an existing path. Only ENOENT through the same
    // descriptor walk proves a deletion. A zero budget avoids reading newly
    // ignored contents; any present or unverifiable path limits the sample.
    for path in previous {
        if !result.contains_key(path) && stamp(&fd, path, &mut 0)?.is_some() {
            return Err(Fault::Workspace);
        }
    }
    Ok(result)
}
fn digest(files: &Manifest) -> String {
    let mut hash = Sha256::new();
    for (path, file) in files {
        hash.update(path.as_bytes());
        hash.update([0, u8::from(file.executable)]);
        hash.update(file.digest);
    }
    format!("{:x}", hash.finalize())
}
async fn contents(
    cli: &Cli<'_>,
    r: &GitWorkspace,
    before: Option<&Sample>,
) -> Result<Manifest, Fault> {
    let root = r
        .checkout
        .as_ref()
        .ok_or(Fault::Workspace)?
        .directory
        .clone();
    let (_, paths) = cli
        .bytes(
            &[
                "ls-files",
                "-z",
                "--cached",
                "--others",
                "--exclude-standard",
            ],
            &[],
            &[],
        )
        .await?;
    let previous = before
        .and_then(|s| s.files.as_ref())
        .map(|m| m.keys().cloned().collect::<Vec<_>>())
        .unwrap_or_default();
    tokio::task::spawn_blocking(move || {
        let files = manifest(&root, &paths, &previous)?;
        if files != manifest(&root, &paths, &previous)? {
            return Err(Fault::Workspace);
        }
        Ok(files)
    })
    .await
    .map_err(|_| Fault::Workspace)?
}
// An ignored directory covers every path below it, including previously invisible
// files. On truncation or read failure we cannot prove an addition.
async fn ignored(cli: &Cli<'_>) -> Option<std::collections::BTreeSet<String>> {
    let (_, raw) = cli
        .bytes(
            &[
                "ls-files",
                "-z",
                "--others",
                "--ignored",
                "--exclude-standard",
                "--directory",
            ],
            &[],
            &[],
        )
        .await
        .ok()?;
    let mut paths = std::collections::BTreeSet::new();
    for path in std::str::from_utf8(&raw).ok()?.split_terminator('\0') {
        if paths.len() >= 4096 {
            return None;
        }
        paths.insert(path.to_owned());
    }
    Some(paths)
}
pub(super) async fn sample(
    git: &SystemGit,
    r: &GitWorkspace,
    before: Option<&Sample>,
) -> Result<Sample, Fault> {
    let cli = Cli::new(&r.path);
    if git.repository(&r.source).await? != r.repository {
        return Err(Fault::Workspace);
    }
    let state = snapshot(&cli, r).await?;
    let ignored = if before.is_none() {
        ignored(&cli).await
    } else {
        None
    };
    let files = contents(&cli, r, before).await.ok();
    if snapshot(&cli, r).await?.version != state.version
        || git.repository(&r.source).await? != r.repository
    {
        return Err(Fault::Workspace);
    }
    Ok(Sample {
        ignored,
        point: GitPoint {
            branch: state.branch,
            head: state.head,
            index: state.index,
            dirty: !state.raw.is_empty(),
            tree: files.as_ref().map(digest),
        },
        files,
    })
}
pub(super) async fn commits(
    r: &GitWorkspace,
    a: &GitPoint,
    b: &GitPoint,
) -> Result<Vec<String>, Fault> {
    if a.branch.as_deref() != Some(&r.branch) || a.branch != b.branch {
        return Err(Fault::Workspace);
    }
    if a.head == b.head {
        return Ok(vec![]);
    }
    let cli = Cli::new(&r.path);
    if Some(super::inspect(r).await?) != r.checkout {
        return Err(Fault::Workspace);
    }
    cli.get(&[
        "--no-replace-objects",
        "merge-base",
        "--is-ancestor",
        &a.head,
        &b.head,
    ])
    .await?;
    let out = cli
        .get(&[
            "--no-replace-objects",
            "rev-list",
            "--max-count=129",
            &format!("{}..{}", a.head, b.head),
        ])
        .await?;
    let ids = out.lines().map(str::to_owned).collect::<Vec<_>>();
    if ids.is_empty() || ids.len() > 128 || Some(super::inspect(r).await?) != r.checkout {
        return Err(Fault::Workspace);
    }
    Ok(ids)
}
