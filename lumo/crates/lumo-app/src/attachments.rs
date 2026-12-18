//! Immutable, thread-scoped input. The database stores metadata only.
use super::*;
use lumo_ports::Initializer;
use rustix::fs::{
    AtFlags, Mode, OFlags, RenameFlags, mkdirat, open, openat, renameat_with, unlinkat,
};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Write},
    os::unix::fs::MetadataExt,
    path::Path,
};
use uuid::Uuid;

pub const MAX_UPLOAD: usize = 2 * 1024 * 1024;
fn unavailable(name: &str) -> Fault {
    Fault::Attachment(format!(
        "{name} 缺失、已变化或不属于本对话，请移除或重新上传"
    ))
}
fn mime(name: &str, size: u64) -> Result<&'static str, Fault> {
    if name.len() > 200
        || name.trim() != name
        || name
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\'))
        || size == 0
        || size > MAX_UPLOAD as u64
    {
        return Err(Fault::Invalid);
    }
    let ext = name
        .rsplit_once('.')
        .filter(|(stem, _)| !stem.is_empty())
        .ok_or(Fault::Invalid)?
        .1
        .to_ascii_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" => Ok("image/jpeg"),
        "png" => Ok("image/png"),
        "txt" | "md" | "json" | "csv" | "log" if size <= 32768 => Ok("text/plain"),
        _ => Err(Fault::Invalid),
    }
}
fn validate(bytes: &[u8], mime: &str) -> Result<(), Fault> {
    if mime == "text/plain" {
        if bytes.contains(&0) || std::str::from_utf8(bytes).is_err() {
            return Err(Fault::Invalid);
        }
        return Ok(());
    }
    let format = if mime == "image/png" {
        image::ImageFormat::Png
    } else {
        image::ImageFormat::Jpeg
    };
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().map_err(|_| Fault::Invalid)?;
    Ok(())
}
fn token(thread: &ThreadId, name: &str, digest: &str) -> String {
    let mut hash = Sha256::new();
    for part in [thread.0.as_str(), name, digest] {
        hash.update(part.as_bytes());
        hash.update([0]);
    }
    format!("{:x}", hash.finalize())
}
fn version_token(thread: &ThreadId, name: &str, digest: &str, skill: Option<&Skill>) -> String {
    let plain = token(thread, name, digest);
    match skill {
        None => plain,
        Some(s) => format!(
            "{:x}",
            Sha256::digest(format!("skill-v1:{plain}:{}", s.key))
        ),
    }
}
fn storage<T>(_: T) -> Fault {
    Fault::Storage
}
fn directory(root: &Path, create: bool) -> Result<File, Fault> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::NOFOLLOW;
    let parent = File::from(open(root, flags, Mode::empty()).map_err(storage)?);
    if create {
        match mkdirat(&parent, "attachments", Mode::RWXU) {
            Ok(()) | Err(rustix::io::Errno::EXIST) => {}
            Err(e) => return Err(storage(e)),
        }
        parent.sync_all().map_err(storage)?;
    }
    let dir = File::from(openat(&parent, "attachments", flags, Mode::empty()).map_err(storage)?);
    let st = dir.metadata().map_err(storage)?;
    if st.mode() & 0o077 != 0 || st.uid() != parent.metadata().map_err(storage)?.uid() {
        return Err(Fault::Storage);
    }
    Ok(dir)
}
fn check(thread: &ThreadId, f: &ProjectFile) -> Result<&'static str, Fault> {
    let a = f.attachment.as_ref().ok_or(Fault::Invalid)?;
    let kind = mime(&f.path, a.size)?;
    if f.diff.is_some()
        || f.repository.is_some()
        || f.original
        || a.mime != kind
        || f.digest.len() != 64
        || f.version != version_token(thread, &f.path, &f.digest, f.skill())
    {
        return Err(unavailable(&f.path));
    }
    Ok(kind)
}
fn load(dir: &File, thread: &ThreadId, f: &ProjectFile) -> Result<AttachmentInput, Fault> {
    let kind = check(thread, f)?;
    let bad = |_| unavailable(&f.path);
    let file = File::from(
        openat(
            dir,
            f.version.as_str(),
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK,
            Mode::empty(),
        )
        .map_err(bad)?,
    );
    let meta = file.metadata().map_err(storage)?;
    if !meta.is_file()
        || meta.nlink() != 1
        || meta.mode() & 0o377 != 0
        || meta.len() != f.attachment.as_ref().ok_or(Fault::Invalid)?.size
    {
        return Err(unavailable(&f.path));
    }
    let mut bytes = Vec::new();
    file.take(meta.len() + 1)
        .read_to_end(&mut bytes)
        .map_err(storage)?;
    if bytes.len() as u64 != meta.len() || format!("{:x}", Sha256::digest(&bytes)) != f.digest {
        return Err(unavailable(&f.path));
    }
    Ok(AttachmentInput {
        skill: f.skill().is_some(),
        name: f.path.clone(),
        mime: kind.into(),
        bytes,
    })
}
fn publish(dir: &File, f: &ProjectFile, bytes: &[u8]) -> Result<(), Fault> {
    let tmp = format!(".{}.part", Uuid::new_v4());
    let mut file = File::from(
        openat(
            dir,
            tmp.as_str(),
            OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY | OFlags::CLOEXEC,
            Mode::RUSR,
        )
        .map_err(storage)?,
    );
    let result = (|| {
        file.write_all(bytes).map_err(storage)?;
        file.sync_all().map_err(storage)?;
        // One atomic publication. A crash must never leave two names for a live blob.
        match renameat_with(
            dir,
            tmp.as_str(),
            dir,
            f.version.as_str(),
            RenameFlags::NOREPLACE,
        ) {
            Ok(()) => Ok(true),
            Err(rustix::io::Errno::EXIST) => Ok(false),
            Err(e) => Err(storage(e)),
        }
    })();
    drop(file);
    if !matches!(result, Ok(true)) {
        unlinkat(dir, tmp.as_str(), AtFlags::empty()).map_err(storage)?;
    }
    result?;
    dir.sync_all().map_err(storage)
}
impl<J: Journal, A: Agent, G: Git, S: Initializer> Tasks<J, A, G, S> {
    pub async fn upload(
        &self,
        thread: ThreadId,
        name: String,
        digest: String,
        bytes: Vec<u8>,
    ) -> Result<ProjectFile, Fault> {
        self.snapshot_file(thread, name, digest, bytes, None).await
    }
    pub async fn snapshot_file(
        &self,
        thread: ThreadId,
        name: String,
        digest: String,
        bytes: Vec<u8>,
        skill: Option<Skill>,
    ) -> Result<ProjectFile, Fault> {
        self.lifecycle.admit()?;
        self.journal.attachment_target(thread.clone()).await?;
        let root = self.root.clone();
        let permit = self
            .uploads
            .clone()
            .try_acquire_owned()
            .map_err(|_| Fault::TransferBusy)?;
        let worker = {
            let _gate = self.controls.lock().await;
            self.lifecycle.admit()?;
            self.lifecycle.shutdown.subscribe()
        };
        tokio::task::spawn_blocking(move || {
            let _worker = worker;
            let _permit = permit;
            let size = bytes.len() as u64;
            let kind = mime(&name, size)?;
            if digest != format!("{:x}", Sha256::digest(&bytes)) {
                return Err(Fault::Invalid);
            }
            validate(&bytes, kind)?;
            let version = version_token(&thread, &name, &digest, skill.as_ref());
            let f = ProjectFile {
                path: name,
                version,
                digest,
                repository: None,
                diff: None,
                original: false,
                attachment: Some(Attachment {
                    skill,
                    mime: kind.into(),
                    size,
                }),
            };
            let dir = directory(&root, true)?;
            publish(&dir, &f, &bytes)?;
            load(&dir, &thread, &f)?;
            Ok(f)
        })
        .await
        .map_err(storage)?
    }
    pub async fn preview_attachment(
        &self,
        thread: ThreadId,
        file: ProjectFile,
    ) -> Result<AttachmentInput, Fault> {
        self.journal.attachment_target(thread.clone()).await?;
        self.inputs(&thread, &[file])
            .await?
            .pop()
            .ok_or(Fault::Invalid)
    }
    pub(super) async fn inputs(
        &self,
        thread: &ThreadId,
        files: &[ProjectFile],
    ) -> Result<Vec<AttachmentInput>, Fault> {
        let mut selected = vec![];
        let mut sum = 0;
        let mut seen = std::collections::HashSet::new();
        for f in files.iter().filter(|f| f.attachment.is_some()) {
            check(thread, f)?;
            sum += f.attachment.as_ref().ok_or(Fault::Invalid)?.size;
            if sum > MAX_UPLOAD as u64 || !seen.insert(&f.version) {
                return Err(Fault::Attachment(format!(
                    "{} 重复或总量超过 2 MiB",
                    f.path
                )));
            }
            selected.push(f.clone());
        }
        if selected.is_empty() {
            return Ok(vec![]);
        }
        let root = self.root.clone();
        let thread = thread.clone();
        tokio::task::spawn_blocking(move || {
            let dir = directory(&root, false).map_err(|_| unavailable(&selected[0].path))?;
            selected.iter().map(|f| load(&dir, &thread, f)).collect()
        })
        .await
        .map_err(storage)?
    }
    pub(super) async fn preflight_attachments(
        &self,
        thread: &ThreadId,
        files: &[ProjectFile],
    ) -> Result<(), Fault> {
        let inputs = self.inputs(thread, files).await?;
        if let Some(image) = inputs.iter().find(|f| f.mime.starts_with("image/")) {
            let config = self.journal.attachment_target(thread.clone()).await?;
            self.agent
                .check_images(config.as_ref(), &self.boot, &image.name)
                .await?;
        }
        Ok(())
    }
}
