use super::{FileEntry, FilePage, FileRequest};
use lumo_domain::{Fault, Location};
use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags, Stat, fstat, open, openat, statat};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
};

const PAGE: usize = 32 * 1024;
const MAX_REFERENCE: u64 = 4 * 1024 * 1024;
const ENTRIES: usize = 128;
const MAX_SCAN: usize = 10000;
fn changed<T>(_: T) -> Fault {
    Fault::Workspace
}
fn valid(name: &str) -> bool {
    !matches!(name, "" | "." | "..")
        && !name.eq_ignore_ascii_case(".git")
        && !name.chars().any(char::is_control)
}
fn kind(st: &Stat) -> FileType {
    FileType::from_raw_mode(st.st_mode)
}
fn available(st: &Stat) -> bool {
    kind(st) == FileType::Directory || (kind(st) == FileType::RegularFile && st.st_nlink == 1)
}
// A child token binds the exact path, directory chain and stat, including ctime.
// Directory identity excludes parent mtimes so unrelated sibling edits are harmless.
fn stamp(chain: &Sha256, st: &Stat) -> String {
    let mut hash = chain.clone();
    hash.update(format!(
        "{:?}",
        (
            st.st_dev,
            st.st_ino,
            st.st_mode,
            st.st_size,
            st.st_mtime,
            st.st_mtime_nsec,
            st.st_ctime,
            st.st_ctime_nsec
        )
    ));
    format!("{:x}", hash.finalize())
}
fn descend(chain: &mut Sha256, name: &str, st: &Stat) {
    chain.update(format!("/{}/{}/{}:", st.st_dev, st.st_ino, name.len()));
    chain.update(name);
}
fn resolve(root: &Location, q: &FileRequest) -> Result<(File, Stat, Sha256), Fault> {
    if q.path.len() > 4096
        || (!q.path.is_empty() && !q.path.split('/').all(valid))
        || ((!q.path.is_empty() || q.offset != 0)
            && q.version.as_ref().is_none_or(|s| s.len() != 64))
    {
        return Err(Fault::Invalid);
    }
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let mut fd =
        File::from(open(&root.path, flags | OFlags::DIRECTORY, Mode::empty()).map_err(changed)?);
    let mut st = fstat(&fd).map_err(changed)?;
    if (st.st_dev as u64, st.st_ino as u64) != (root.device, root.inode) {
        return Err(Fault::Workspace);
    }
    let mut hash = Sha256::new();
    hash.update(q.thread.0.as_bytes());
    hash.update([u8::from(q.original)]);
    hash.update(root.path.as_os_str().as_encoded_bytes());
    descend(&mut hash, "", &st);
    if !q.path.is_empty() {
        for name in q.path.split('/') {
            let next = statat(&fd, name, AtFlags::SYMLINK_NOFOLLOW).map_err(changed)?;
            if !available(&next) {
                return Err(Fault::Workspace);
            }
            let file = File::from(openat(&fd, name, flags, Mode::empty()).map_err(changed)?);
            st = fstat(&file).map_err(changed)?;
            if !available(&st) || st.st_dev != next.st_dev || st.st_ino != next.st_ino {
                return Err(Fault::Workspace);
            }
            descend(&mut hash, name, &st);
            fd = file;
        }
    }
    Ok((fd, st, hash))
}
pub(super) fn verify(root: &Location, q: &FileRequest, version: &str) -> Result<(), Fault> {
    let (_, st, chain) = resolve(root, q)?;
    if stamp(&chain, &st) != version {
        return Err(Fault::Workspace);
    }
    Ok(())
}
fn reference_text(file: &mut File, len: u64) -> Result<Option<String>, Fault> {
    if len > MAX_REFERENCE {
        return Ok(None);
    }
    let mut bytes = vec![0; len as usize];
    file.read_exact(&mut bytes).map_err(changed)?;
    if bytes.contains(&0) {
        return Ok(None);
    }
    Ok(String::from_utf8(bytes).ok())
}
fn text_digest(file: &mut File, len: u64) -> Result<Option<String>, Fault> {
    Ok(reference_text(file, len)?.map(|s| format!("{:x}", Sha256::digest(s.as_bytes()))))
}
fn checked_text(root: &Location, q: &FileRequest, digest: &str) -> Result<String, Fault> {
    let (mut file, st, chain) = resolve(root, q)?;
    let version = stamp(&chain, &st);
    if kind(&st) != FileType::RegularFile || q.version.as_ref() != Some(&version) {
        return Err(Fault::Workspace);
    }
    let text = reference_text(&mut file, st.st_size.try_into().map_err(changed)?)?
        .ok_or(Fault::Workspace)?;
    if format!("{:x}", Sha256::digest(text.as_bytes())) != digest {
        return Err(Fault::Workspace);
    }
    verify(root, q, &version)?;
    Ok(text)
}
// Return only a bounded excerpt. Old content is never taken from a newer
// source revision, even if its name still matches the original preview.
pub(super) fn difference(
    source: &Location,
    root: &Location,
    q: &FileRequest,
    old: &lumo_domain::ProjectFile,
    page: &FilePage,
) -> Result<Option<super::FileDifference>, Fault> {
    let before = checked_text(
        source,
        &FileRequest::reference(&q.thread, old, true),
        &old.digest,
    )?;
    let after = checked_text(root, q, page.digest.as_deref().ok_or(Fault::Workspace)?)?;
    if before == after {
        return Ok(None);
    }
    let common = before
        .chars()
        .zip(after.chars())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum::<usize>();
    let line = before[..common].bytes().filter(|b| *b == b'\n').count() + 1;
    let excerpt = |text: &str| {
        let prefix = text[..common].rsplit('\n').next().unwrap_or_default();
        let suffix = &text[common..];
        let start = prefix.char_indices().rev().nth(59).map_or(0, |(i, _)| i);
        let snippet = suffix.split_inclusive('\n').next().unwrap_or_default();
        let end = snippet
            .char_indices()
            .nth(160)
            .map_or(snippet.len(), |(i, _)| i);
        format!(
            "{}{}{}{}",
            if start > 0 { "…" } else { "" },
            &prefix[start..],
            snippet[..end].replace('\r', "␍").replace('\n', "↵"),
            if end < snippet.len() {
                "…"
            } else if suffix.is_empty() {
                "〈文件结束〉"
            } else {
                ""
            }
        )
    };
    Ok(Some(super::FileDifference {
        line,
        original: excerpt(&before),
        current: excerpt(&after),
    }))
}
pub(super) fn check_reference(
    root: &Location,
    q: &FileRequest,
    reference: &lumo_domain::ProjectFile,
) -> Result<(), Fault> {
    let (mut fd, st, chain) = resolve(root, q)?;
    let current = stamp(&chain, &st);
    if kind(&st) != FileType::RegularFile
        || ((!reference.original || q.original) && current != reference.version)
        || text_digest(&mut fd, st.st_size.try_into().map_err(changed)?)?.as_ref()
            != Some(&reference.digest)
    {
        return Err(Fault::Workspace);
    }
    verify(root, q, &current)
}
pub(super) fn read(root: &Location, q: &FileRequest) -> Result<FilePage, Fault> {
    let (mut fd, st, chain) = resolve(root, q)?;
    let version = stamp(&chain, &st);
    if q.version.as_ref().is_some_and(|v| v != &version) {
        return Err(Fault::Workspace);
    }
    let mut page = FilePage {
        version,
        directory: kind(&st) == FileType::Directory,
        ..Default::default()
    };
    if page.directory {
        let mut names = Vec::new();
        for (index, entry) in Dir::read_from(&fd).map_err(changed)?.enumerate() {
            if index >= MAX_SCAN {
                page.omitted = true;
                break;
            }
            let entry = entry.map_err(changed)?;
            let Ok(name) = entry.file_name().to_str() else {
                page.omitted = true;
                continue;
            };
            if matches!(name, "." | "..") || name.eq_ignore_ascii_case(".git") {
                continue;
            }
            if !valid(name) {
                page.omitted = true;
                continue;
            }
            names.push(name.to_owned());
        }
        names.sort_unstable();
        if q.offset > names.len() as u64 {
            return Err(Fault::Invalid);
        }
        let start = q.offset as usize;
        if start + ENTRIES < names.len() {
            page.next = Some((start + ENTRIES) as u64);
        }
        for name in names.into_iter().skip(start).take(ENTRIES) {
            let child = statat(&fd, name.as_str(), AtFlags::SYMLINK_NOFOLLOW).map_err(changed)?;
            let mut key = chain.clone();
            descend(&mut key, &name, &child);
            page.entries.push(FileEntry {
                name,
                directory: kind(&child) == FileType::Directory,
                available: available(&child),
                version: stamp(&key, &child),
            });
        }
    } else {
        page.bytes = st.st_size.try_into().map_err(changed)?;
        if q.offset > page.bytes {
            return Err(Fault::Invalid);
        }
        page.digest = text_digest(&mut fd, page.bytes)?;
        fd.seek(SeekFrom::Start(q.offset)).map_err(changed)?;
        let mut data = vec![0u8; (page.bytes - q.offset).min(PAGE as u64) as usize];
        fd.read_exact(&mut data).map_err(changed)?;
        if data.contains(&0) {
            return Ok(page);
        }
        let text = match std::str::from_utf8(&data) {
            Ok(s) => s,
            Err(e) if e.error_len().is_none() && page.bytes > q.offset + data.len() as u64 => {
                std::str::from_utf8(&data[..e.valid_up_to()]).map_err(changed)?
            }
            Err(_) => return Ok(page),
        };
        let end = q.offset + text.len() as u64;
        if end < page.bytes {
            page.next = Some(end);
        }
        page.long_line = text.split('\n').any(|s| s.len() > 4096);
        page.text = Some(text.to_owned());
    }
    Ok(page)
}
