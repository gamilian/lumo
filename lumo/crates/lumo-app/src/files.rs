//! Short-lived, versioned reads. Only the workspace mapping selects the root.
mod local;
mod pages;
use super::*;
use lumo_ports::Initializer;
use tokio::sync::RwLock;

pub struct FileRequest {
    pub thread: ThreadId,
    pub repository: Option<String>,
    pub original: bool,
    pub path: String,
    pub offset: u64,
    pub version: Option<String>,
    pub compare: Option<ProjectFile>,
}
impl FileRequest {
    fn reference(thread: &ThreadId, f: &ProjectFile, original: bool) -> Self {
        Self {
            thread: thread.clone(),
            repository: f.repository.clone(),
            original,
            path: f.path.clone(),
            offset: 0,
            version: Some(f.version.clone()),
            compare: None,
        }
    }
}
pub struct FileEntry {
    pub name: String,
    pub directory: bool,
    pub available: bool,
    pub version: String,
}
pub struct FileDifference {
    pub line: usize,
    pub original: String,
    pub current: String,
}
#[derive(Default)]
pub struct FilePage {
    pub difference: Option<FileDifference>,
    pub version: String,
    pub directory: bool,
    pub entries: Vec<FileEntry>,
    pub omitted: bool,
    pub text: Option<String>,
    pub bytes: u64,
    pub digest: Option<String>,
    pub next: Option<u64>,
    pub long_line: bool,
}
// Read-only operations have no external writers to recover after process exit.
// Shared checkouts use the same lock, independent of the conversation that opened them.
pub(super) struct Readers {
    pub(super) slots: Arc<Semaphore>,
    paths: Mutex<HashMap<PathBuf, std::sync::Weak<RwLock<()>>>>,
}
impl Readers {
    pub(super) fn new() -> Self {
        Self {
            slots: Arc::new(Semaphore::new(8)),
            paths: Mutex::default(),
        }
    }
    async fn lock_for(&self, path: &std::path::Path) -> Arc<RwLock<()>> {
        let mut paths = self.paths.lock().await;
        paths.retain(|_, v| v.strong_count() > 0);
        let current = paths
            .get(path)
            .and_then(|v| v.upgrade())
            .unwrap_or_default();
        paths.insert(path.to_owned(), Arc::downgrade(&current));
        current
    }
    pub(super) async fn register(
        &self,
        path: &std::path::Path,
    ) -> tokio::sync::OwnedRwLockReadGuard<()> {
        self.lock_for(path).await.read_owned().await
    }
    pub(super) async fn exclusive(
        &self,
        path: &std::path::Path,
    ) -> Result<tokio::sync::OwnedRwLockWriteGuard<()>, Fault> {
        let lock = self.lock_for(path).await;
        if let Ok(guard) = lock.clone().try_write_owned() {
            return Ok(guard);
        }
        checkpoint("cleanupWaiting").await;
        tokio::time::timeout(std::time::Duration::from_secs(5), lock.write_owned())
            .await
            .map_err(|_| Fault::Busy)
    }
}
#[derive(Clone, PartialEq, Eq)]
struct Target {
    root: Location,
    git: Option<GitWorkspace>,
}
impl<J: Journal, A: Agent, G: Git, S: Initializer> Tasks<J, A, G, S> {
    async fn file_target(&self, q: &FileRequest) -> Result<Target, Fault> {
        let ws = self
            .journal
            .workspace(q.thread.clone())
            .await?
            .ok_or(Fault::Workspace)?;
        if let Some(g) = ws.git {
            let r = g
                .repositories
                .into_iter()
                .find(|r| r.source.path.to_str() == q.repository.as_deref())
                .ok_or(Fault::Workspace)?;
            let root = match (&r.checkout, q.original) {
                (Some(c), false) => c.directory.clone(),
                (None, true) => r.source.clone(),
                _ => return Err(Fault::Workspace),
            };
            Ok(Target { root, git: Some(r) })
        } else {
            let scratch = self.root.join(format!("scratch-{}", q.thread.0));
            if q.repository.is_some()
                || q.original
                || (ws.path != scratch
                    && (ws.path.starts_with(&self.root) || self.root.starts_with(&ws.path)))
            {
                return Err(Fault::Workspace);
            }
            Ok(Target {
                root: Location {
                    path: ws.path,
                    device: ws.device,
                    inode: ws.inode,
                },
                git: None,
            })
        }
    }
    async fn check_target(&self, target: &Target) -> Result<(), Fault> {
        if workspace::location(&target.root.path)? != target.root {
            return Err(Fault::Workspace);
        }
        if let Some(r) = &target.git {
            if r.checkout.is_some() {
                self.git.verify(r).await?;
            } else if self.git.repository(&r.source).await? != r.repository {
                return Err(Fault::Workspace);
            }
        }
        Ok(())
    }
    pub async fn terminal_target(&self, req: &TerminalRequest) -> Result<Location, Fault> {
        if req.boot != self.boot {
            return Err(Fault::Stale);
        }
        self.lifecycle.admit()?;
        let target = self
            .file_target(&FileRequest {
                thread: req.thread.clone(),
                repository: req.repository.clone(),
                path: String::new(),
                original: false,
                version: None,
                offset: 0,
                compare: None,
            })
            .await?;
        if target.root.path.to_str() != Some(&req.path) {
            return Err(Fault::Workspace);
        }
        self.check_target(&target).await?;
        Ok(target.root)
    }
    pub(super) async fn preflight_files(self: &Arc<Self>, action: &Action) -> Result<(), Fault> {
        // Validate the selected revision before stopping the old owner. Queue::reserve
        // checks the same revision again inside the stop transaction.
        if let Action::Control {
            thread,
            operation: Operation::Replace(_, _, _, Replacement::Queued(sel)),
            ..
        } = action
        {
            let files = self
                .journal
                .selected_files(thread.clone(), sel.clone())
                .await?;
            if files.is_empty() {
                return Ok(());
            }
            let ws = self
                .journal
                .workspace(thread.clone())
                .await?
                .ok_or(Fault::Workspace)?;
            self.preflight_attachments(thread, &files).await?;
            self.check_files(thread, &ws, &files, true).await?;
            checkpoint("replacementChecked").await;
            return Ok(());
        }
        let (thread, files) = match action {
            Action::Control {
                thread,
                operation: Operation::Handoff(h),
                ..
            } => (thread, &h.files),
            Action::Send { thread, files, .. }
            | Action::Control {
                thread,
                operation:
                    Operation::EnqueueFiles(_, files)
                    | Operation::Change(
                        _,
                        Change::EditFiles(_, files)
                        | Change::EditReferences(_, files)
                        | Change::EditAttachments(_, files),
                    )
                    | Operation::Replace(_, _, _, Replacement::WithFiles(_, files)),
                ..
            } => (thread, files),
            _ => return Ok(()),
        };
        if files.len() > 8 {
            return Err(Fault::Invalid);
        }
        let mut seen = std::collections::HashSet::new();
        if let Action::Control {
            operation: Operation::Handoff(h),
            ..
        } = action
        {
            let inputs = self.inputs(thread, files).await?;
            if let Some(image) = inputs.iter().find(|f| f.mime.starts_with("image/")) {
                self.agent
                    .check_images(Some(&h.target), &self.boot, &image.name)
                    .await?;
            }
        } else {
            self.preflight_attachments(thread, files).await?;
        }
        self.check_ranges(thread, files).await?;
        for f in files
            .iter()
            .filter(|f| f.diff.is_none() && f.attachment.is_none())
        {
            if f.path.is_empty()
                || !seen.insert((&f.repository, &f.path))
                || f.digest.len() != 64
                || f.version.len() != 64
            {
                return Err(Fault::Invalid);
            }
            let page = self
                .read_files(FileRequest::reference(thread, f, f.original))
                .await
                .map_err(|err| match err {
                    Fault::Storage => err,
                    _ => f.changed(),
                })?;
            if page.digest.as_ref() != Some(&f.digest) {
                return Err(f.changed());
            }
        }
        Ok(())
    }
    // Re-read one patch per selected layer. Never use display names as pathspecs.
    async fn check_ranges(
        self: &Arc<Self>,
        thread: &ThreadId,
        files: &[ProjectFile],
    ) -> Result<(), Fault> {
        let mut seen = std::collections::HashSet::new();
        let mut patches = std::collections::HashMap::new();
        for f in files {
            let Some(d) = &f.diff else { continue };
            let repo = f.repository.as_ref().ok_or(Fault::Invalid)?;
            if f.original
                || d.start == 0
                || d.start > d.end
                || d.key.len() != 64
                || f.version.len() != 64
                || f.digest.len() != 64
                || !seen.insert((repo, &d.key, d.old, d.start, d.end))
            {
                return Err(Fault::Invalid);
            }
            let key = (repo, &d.key);
            let page = match patches.entry(key) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => e.insert(
                    self.read_changes(
                        thread.clone(),
                        None,
                        repo.clone(),
                        Some(PatchRequest {
                            window: None,
                            key: d.key.clone(),
                            version: f.version.clone(),
                        }),
                    )
                    .await
                    .map_err(|err| match err {
                        Fault::Storage => err,
                        _ => f.changed(),
                    })?,
                ),
            };
            let entry = page
                .entries
                .iter()
                .find(|v| v.key == d.key)
                .ok_or_else(|| f.changed())?;
            if page.version != f.version
                || page.digest.as_ref() != Some(&f.digest)
                || page.head != d.head
                || entry.path != f.path
                || entry.previous != d.previous
                || entry.layer
                    != if d.staged {
                        Layer::Index
                    } else {
                        Layer::Worktree
                    }
                || !page
                    .lines
                    .iter()
                    .any(|b| b.old == d.old && b.start <= d.start && b.end >= d.end)
            {
                return Err(f.changed());
            }
        }
        Ok(())
    }
    // No source-directory fallback. The first checkout has a different inode,
    // so references made before checkout are matched by their full content.
    pub(super) async fn verify_files(
        self: &Arc<Self>,
        work: &Work,
    ) -> Result<Vec<AttachmentInput>, Fault> {
        self.check_files(&work.thread, &work.workspace, &work.run.files, false)
            .await?;
        self.inputs(&work.thread, &work.run.files).await
    }
    async fn check_files(
        self: &Arc<Self>,
        thread: &ThreadId,
        ws: &Workspace,
        files: &[ProjectFile],
        preflight: bool,
    ) -> Result<(), Fault> {
        if files.is_empty() {
            return Ok(());
        }
        self.check_ranges(thread, files).await?;
        let mut checks = Vec::new();
        for f in files
            .iter()
            .filter(|f| f.diff.is_none() && f.attachment.is_none())
        {
            let (expected, original) = match (&ws.git, &f.repository) {
                (Some(g), Some(repo)) => {
                    let r = g
                        .repositories
                        .iter()
                        .find(|r| r.source.path.to_str() == Some(repo))
                        .ok_or_else(|| f.changed())?;
                    match &r.checkout {
                        Some(c) => (c.directory.clone(), false),
                        None if preflight && f.original => (r.source.clone(), true),
                        _ => return Err(f.changed()),
                    }
                }
                (None, None) if !f.original => (
                    Location {
                        path: ws.path.clone(),
                        device: ws.device,
                        inode: ws.inode,
                    },
                    false,
                ),
                _ => return Err(f.changed()),
            };
            let q = FileRequest::reference(thread, f, original);
            let target = self.file_target(&q).await.map_err(|_| f.changed())?;
            if target.root != expected {
                return Err(f.changed());
            }
            let guard = self.readers.register(&target.root.path).await;
            if preflight {
                self.check_target(&target).await.map_err(|_| f.changed())?;
            }
            checks.push((target.root, q, f.clone(), guard));
        }
        tokio::task::spawn_blocking(move || {
            for (root, q, f, _guard) in checks {
                local::check_reference(&root, &q, &f).map_err(|_| f.changed())?;
            }
            Ok(())
        })
        .await
        .map_err(|_| Fault::Workspace)?
    }
    pub async fn changes(
        self: &Arc<Self>,
        thread: ThreadId,
        run: Option<RunId>,
        repository: String,
        selection: Option<PatchRequest>,
    ) -> Result<Changes, Fault> {
        let changes = self
            .read_changes(thread, run, repository, selection)
            .await?;
        if changes.window.is_none()
            && changes
                .patch
                .as_ref()
                .is_some_and(|s| s.len() > 1024 * 1024)
        {
            return Err(Fault::GitPreparation(
                "完整补丁超过 1 MiB，请使用支持分段读取的工作台".into(),
            ));
        }
        Ok(changes)
    }
    async fn read_changes(
        self: &Arc<Self>,
        thread: ThreadId,
        run: Option<RunId>,
        repository: String,
        selection: Option<PatchRequest>,
    ) -> Result<Changes, Fault> {
        let permit = self
            .readers
            .slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| Fault::Storage)?;
        let service = self.clone();
        tokio::spawn(async move {
            let _permit = permit;
            let mut selection = selection;
            let window = selection.as_mut().and_then(|s| s.window.take());
            let mut changes = if let Some(run) = run {
                // A settled attempt binds the repository even after checkout removal.
                let range = service
                    .journal
                    .commit_range(thread.clone(), run, repository)
                    .await?;
                let _guard = service.readers.register(&range.repo.source.path).await;
                service.git.history(&thread, &range, selection).await?
            } else {
                let q = FileRequest {
                    thread,
                    repository: Some(repository),
                    original: false,
                    path: String::new(),
                    offset: 0,
                    version: None,
                    compare: None,
                };
                let target = service.file_target(&q).await?;
                let _guard = service.readers.register(&target.root.path).await;
                let repo = target.git.as_ref().ok_or(Fault::Workspace)?;
                let changes = service.git.changes(&q.thread, repo, selection).await?;
                if service.file_target(&q).await? != target {
                    return Err(Fault::Workspace);
                }
                changes
            };
            if let Some(window) = window {
                pages::select(&mut changes, window)?;
                // A paged selection already has the verified list for this version.
                changes.entries.clear();
            }
            Ok(changes)
        })
        .await
        .map_err(|_| Fault::Workspace)?
    }
    pub async fn read_files(self: &Arc<Self>, q: FileRequest) -> Result<FilePage, Fault> {
        let permit = self
            .readers
            .slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| Fault::Storage)?;
        let service = self.clone();
        // Keep the permit and directory guard through blocking I/O, even on disconnect.
        tokio::spawn(async move {
            let _permit = permit;
            let target = service.file_target(&q).await?;
            let _guard = service.readers.register(&target.root.path).await;
            service.check_target(&target).await?;
            let source = if let Some(old) = &q.compare {
                let repo = target
                    .git
                    .as_ref()
                    .filter(|r| r.checkout.is_some())
                    .ok_or(Fault::Workspace)?;
                if q.original
                    || !old.original
                    || q.path.is_empty()
                    || q.path != old.path
                    || q.repository != old.repository
                {
                    return Err(Fault::Invalid);
                }
                Some(repo.source.clone())
            } else {
                None
            };
            let _source_guard = if let Some(src) = &source {
                Some(service.readers.register(&src.path).await)
            } else {
                None
            };
            let root = target.root.clone();
            let (q, page) = tokio::task::spawn_blocking(move || {
                let mut page = local::read(&root, &q)?;
                if let (Some(src), Some(old)) = (&source, &q.compare) {
                    page.difference = local::difference(src, &root, &q, old, &page)?;
                }
                Ok::<_, Fault>((q, page))
            })
            .await
            .map_err(|_| Fault::Workspace)??;
            checkpoint("filesRead").await;
            service.check_target(&target).await?;
            let latest = service.file_target(&q).await?;
            if latest.root != target.root
                || latest.git.as_ref().map(|r| &r.checkout)
                    != target.git.as_ref().map(|r| &r.checkout)
            {
                return Err(Fault::Workspace);
            }
            tokio::task::spawn_blocking(move || {
                local::verify(&latest.root, &q, &page.version)?;
                Ok(page)
            })
            .await
            .map_err(|_| Fault::Workspace)?
        })
        .await
        .map_err(|_| Fault::Workspace)?
    }
}
