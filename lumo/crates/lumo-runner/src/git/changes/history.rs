//! Only a persisted, settled attempt supplies the two object names.
use super::*;
use lumo_domain::{CommitRange, ThreadId};

fn unavailable() -> Fault {
    fail("无法核实本轮提交对象或来源仓库，请检查历史记录和本地仓库")
}
fn entries(raw: &[u8]) -> Result<Vec<Entry<'_>>, Fault> {
    let mut result = vec![];
    let mut records = raw.split(|b| *b == 0);
    while let Some(header) = records.next() {
        if header.is_empty() {
            continue;
        }
        let parts = header
            .strip_prefix(b":")
            .ok_or_else(unavailable)?
            .split(|b| *b == b' ')
            .collect::<Vec<_>>();
        if parts.len() != 5 {
            return Err(unavailable());
        }
        let status = *parts[4].first().ok_or_else(unavailable)?;
        if !matches!(status, b'A' | b'D' | b'M' | b'R' | b'C' | b'T') {
            return Err(unavailable());
        }
        let first = path(records.next().ok_or_else(unavailable)?)?;
        let (name, previous) = if matches!(status, b'R' | b'C') {
            (path(records.next().ok_or_else(unavailable)?)?, Some(first))
        } else {
            (first, None)
        };
        let mut key = Sha256::new();
        key.update(b"Committed\0");
        key.update(header);
        key.update([0]);
        key.update(name.as_bytes());
        if let Some(old) = previous {
            key.update([0]);
            key.update(old.as_bytes());
        }
        result.push(Entry {
            path: name,
            previous,
            view: ChangeEntry {
                key: format!("{:x}", key.finalize()),
                layer: Layer::Committed,
                path: display(name),
                previous: previous.map(display),
                status: char::from(status).to_string(),
                submodule: parts[..2].contains(&b"160000".as_slice()),
            },
        });
        if result.len() > MAX_ENTRIES {
            return Err(fail("提交差异超过 4096 项，请在终端核对"));
        }
    }
    Ok(result)
}
async fn check(git: &SystemGit, r: &GitWorkspace) -> Result<(), Fault> {
    if r.checkout.is_none() || git.repository(&r.source).await? != r.repository {
        return Err(Fault::Workspace);
    }
    Ok(())
}
pub(in crate::git) async fn read(
    git: &SystemGit,
    thread: &ThreadId,
    range: &CommitRange,
    selection: Option<PatchRequest>,
) -> Result<Changes, Fault> {
    let r = &range.repo;
    check(git, r).await?;
    let cli = Cli::new(&r.source.path);
    for oid in [&range.before, &range.after] {
        if !matches!(oid.len(), 40 | 64)
            || !oid.bytes().all(|b| b.is_ascii_hexdigit())
            || cli
                .get(&[
                    "--no-replace-objects",
                    "rev-parse",
                    "--verify",
                    &format!("{oid}^{{commit}}"),
                ])
                .await
                .map_err(|_| unavailable())?
                != *oid
        {
            return Err(unavailable());
        }
    }
    let (_, raw) = cli
        .bytes(
            &[
                "--no-replace-objects",
                "diff",
                "--raw",
                "--no-abbrev",
                "-z",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "--find-renames",
                "--ignore-submodules=none",
                &range.before,
                &range.after,
                "--",
            ],
            &[],
            &[],
        )
        .await
        .map_err(|_| unavailable())?;
    let mut hash = Sha256::new();
    for part in [
        thread.0.as_bytes(),
        range.run.0.as_bytes(),
        r.source.path.as_os_str().as_bytes(),
        r.path.as_os_str().as_bytes(),
        range.before.as_bytes(),
        range.after.as_bytes(),
        &raw,
    ] {
        hash.update(part.len().to_le_bytes());
        hash.update(part)
    }
    let version = format!("{:x}", hash.finalize());
    let list = entries(&raw)?;
    let (patch, limited) = if let Some(sel) = selection {
        if version != sel.version {
            return Err(Fault::Stale);
        }
        let entry = list
            .iter()
            .find(|e| e.view.key == sel.key)
            .ok_or(Fault::Stale)?;
        patch(&cli, entry, Some(range))
            .await
            .map_err(|_| fail("历史补丁不可用，请核对本地对象和 4 MiB 输出限制"))?
    } else {
        (None, None)
    };
    check(git, r).await?;
    Ok(Changes {
        index_digest: None,
        window: None,
        branch: Some(r.branch.clone()),
        head: range.after.clone(),
        version,
        entries: list.into_iter().map(|e| e.view).collect(),
        digest: patch
            .as_ref()
            .map(|s| format!("{:x}", Sha256::digest(s.as_bytes()))),
        lines: patch.as_deref().and_then(lines::blocks).unwrap_or_default(),
        patch,
        limited,
    })
}
