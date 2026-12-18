use super::{Tasks, checkpoint};
use lumo_domain::*;
use lumo_ports::{Agent, Git, Journal};
use std::{
    fs,
    io::ErrorKind,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::sync::watch;

fn present(path: &Path) -> Result<bool, Fault> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        _ => Err(Fault::Workspace),
    }
}
pub(super) fn location(path: &Path) -> Result<Location, Fault> {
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
fn marker(dir: &Path) -> Result<bool, Fault> {
    if present(&dir.join(".git"))? {
        return Ok(true);
    }
    if present(&dir.join("HEAD"))?
        && (present(&dir.join("objects"))? || present(&dir.join("commondir"))?)
    {
        return Err(Fault::Git);
    }
    Ok(false)
}
// Stop at the first checkout on each path. Never walk a link or silently skip
// an unreadable subtree. Limit directory discovery independently of file sizes.
fn discover(path: &Path) -> Result<Vec<Location>, Fault> {
    for dir in path.ancestors() {
        if marker(dir)? {
            return Ok(vec![location(dir)?]);
        }
    }
    let mut pending = vec![path.to_owned()];
    let mut roots = vec![];
    let mut count = 0;
    while let Some(dir) = pending.pop() {
        if dir != path && marker(&dir)? {
            roots.push(location(&dir)?);
            continue;
        }
        for item in fs::read_dir(dir).map_err(|_| Fault::Workspace)? {
            let item = item.map_err(|_| Fault::Workspace)?;
            if item.file_type().map_err(|_| Fault::Workspace)?.is_dir() {
                count += 1;
                if count > 10000 {
                    return Err(Fault::GitPreparation(
                        "目录过多，请登记更具体的子目录".into(),
                    ));
                }
                pending.push(item.path());
            }
        }
    }
    roots.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(roots)
}
async fn scan(path: PathBuf) -> Result<(Location, Vec<Location>), Fault> {
    tokio::task::spawn_blocking(move || Ok((location(&path)?, discover(&path)?)))
        .await
        .map_err(|_| Fault::Workspace)?
}
fn plain(dir: Location) -> Workspace {
    Workspace {
        path: dir.path,
        device: dir.device,
        inode: dir.inode,
        git: None,
    }
}
pub(super) fn repo(ws: &Workspace, i: usize) -> Result<&GitWorkspace, Fault> {
    ws.git
        .as_ref()
        .and_then(|g| g.repositories.get(i))
        .ok_or(Fault::Workspace)
}
pub(super) fn repo_mut(ws: &mut Workspace, i: usize) -> Result<&mut GitWorkspace, Fault> {
    ws.git
        .as_mut()
        .and_then(|g| g.repositories.get_mut(i))
        .ok_or(Fault::Workspace)
}

impl<J: Journal, A: Agent, G: Git, S: lumo_ports::Initializer> Tasks<J, A, G, S> {
    pub async fn repositories(&self, project: String) -> Result<Vec<String>, Fault> {
        if !self.journal.project_registered(project.clone()).await? {
            return Err(Fault::Workspace);
        }
        scan(project.into())
            .await?
            .1
            .into_iter()
            .map(|r| {
                r.path
                    .into_os_string()
                    .into_string()
                    .map_err(|_| Fault::Workspace)
            })
            .collect()
    }
    pub(super) async fn create_workspace(
        &self,
        action: &Action,
    ) -> Result<Option<(ThreadId, Workspace)>, Fault> {
        let (project, requested, share) = match action {
            Action::ImportHistory(req) => (Some(&req.project), None, None),
            Action::Create { project } | Action::CreateCodex { project, .. } => {
                (project.as_ref(), None, None)
            }
            Action::CreateGit {
                project,
                base,
                share,
                ..
            } => (Some(project), base.clone(), share.clone()),
            _ => return Ok(None),
        };
        let id = ThreadId::fresh();
        let Some(project) = project else {
            let path = self.root.join(format!("scratch-{}", id.0));
            for dir in self.root.ancestors() {
                if marker(dir)? {
                    return Err(Fault::Git);
                }
            }
            tokio::fs::create_dir(&path)
                .await
                .map_err(|_| Fault::Workspace)?;
            return Ok(Some((id, plain(location(&path)?))));
        };
        if !self.journal.project_registered(project.clone()).await? {
            return Err(Fault::Workspace);
        }
        let (source, mut roots) = scan(project.into()).await?;
        if let Action::CreateGit {
            repositories: Some(paths),
            ..
        } = action
        {
            let chosen: std::collections::HashSet<_> = paths.iter().map(Path::new).collect();
            if paths.is_empty() || chosen.len() != paths.len() {
                return Err(Fault::Invalid);
            }
            roots.retain(|r| chosen.contains(r.path.as_path()));
            if roots.len() != paths.len() {
                return Err(Fault::Workspace);
            }
        } else if roots.len() > 1 {
            return Err(Fault::GitPreparation("请明确选择本次对话使用的仓库".into()));
        }
        if roots.is_empty() {
            if matches!(action, Action::CreateGit { .. }) {
                return Err(Fault::GitPreparation("指定的项目没有可用仓库".into()));
            }
            return Ok(Some((id, plain(source))));
        }
        if self.root.starts_with(&source.path) || source.path.starts_with(&self.root) {
            return Err(Fault::Workspace);
        }
        for dir in self.root.ancestors() {
            if marker(dir)? {
                return Err(Fault::Git);
            }
        }
        if let Some(owner) = share {
            if requested.is_some() {
                return Err(Fault::Invalid);
            }
            let mut ws = self
                .journal
                .workspace(owner.clone())
                .await?
                .ok_or(Fault::Stale)?;
            let mapping = ws.git.as_mut().ok_or(Fault::Workspace)?;
            if mapping.source != source
                || !mapping
                    .repositories
                    .iter()
                    .map(|r| &r.source)
                    .eq(roots.iter())
            {
                return Err(Fault::Workspace);
            }
            if mapping
                .repositories
                .iter()
                .any(|r| r.setup.as_ref().is_some_and(|s| !s.ready()))
            {
                return Err(Fault::Workspace);
            }
            mapping.shared = Some(owner);
            self.verify_workspace(&ws).await?;
            return Ok(Some((id, ws)));
        }
        let path = self.root.join("worktrees").join(&id.0);
        let mut repositories: Vec<GitWorkspace> = Vec::new();
        for origin in roots {
            if self.root.starts_with(&origin.path) || origin.path.to_str().is_none() {
                return Err(Fault::Workspace);
            }
            let repository = self.git.repository(&origin).await?;
            if repositories.iter().any(|r| r.repository == repository) {
                return Err(Fault::GitPreparation(
                    "同一仓库存在多个检出，请登记具体目录".into(),
                ));
            }
            let target = if origin.path.starts_with(&source.path) {
                path.join(
                    origin
                        .path
                        .strip_prefix(&source.path)
                        .map_err(|_| Fault::Workspace)?,
                )
            } else {
                path.clone()
            };
            repositories.push(GitWorkspace {
                removed_head: None,
                generation: None,
                source: origin,
                repository,
                path: target,
                branch: format!("lumo/{}", id.0),
                base: None,
                checkout: None,
                local_choice: None,
                setup: None,
                failure: None,
            });
        }
        if repositories.len() == 1 {
            repositories[0].path = path.clone();
        }
        Ok(Some((
            id,
            Workspace {
                path,
                device: 0,
                inode: 0,
                git: Some(GitProject {
                    source,
                    requested,
                    shared: None,
                    repositories,
                }),
            },
        )))
    }
    pub(super) async fn verify_workspace(&self, ws: &Workspace) -> Result<(), Fault> {
        let actual = location(&ws.path)?;
        if (actual.device, actual.inode) != (ws.device, ws.inode) {
            return Err(Fault::Workspace);
        }
        if let Some(project) = &ws.git {
            if project.repositories.is_empty() || location(&project.source.path)? != project.source
            {
                return Err(Fault::Workspace);
            }
            for r in &project.repositories {
                self.git.verify(r).await?;
            }
        } else if !scan(ws.path.clone()).await?.1.is_empty() {
            return Err(Fault::Git);
        }
        Ok(())
    }
    pub(super) async fn baseline(&self, ws: &Workspace) -> Option<String> {
        use sha2::{Digest, Sha256};
        let files = baseline(ws).await?;
        let Some(git) = &ws.git else {
            return Some(files);
        };
        let mut hash = Sha256::new();
        hash.update(files);
        for r in &git.repositories {
            let (head, index) = self.git.checkpoint(r).await.ok()?;
            for part in [&r.branch, &head, &index] {
                hash.update(part.len().to_le_bytes());
                hash.update(part.as_bytes());
            }
        }
        Some(format!("{:x}", hash.finalize()))
    }
    pub(super) async fn save_workspace(
        &self,
        work: &mut Work,
        next: Workspace,
    ) -> Result<(), Fault> {
        self.journal
            .set_workspace(work.clone(), next.clone())
            .await?;
        work.workspace = next;
        Ok(())
    }
    async fn prepare_one(
        &self,
        work: &mut Work,
        i: usize,
        mut cancel: watch::Receiver<bool>,
    ) -> Result<(), Fault> {
        let initial = repo(&work.workspace, i)?;
        if initial.checkout.is_some() {
            self.git.verify(initial).await?;
            if initial.failure.is_some() {
                let mut next = work.workspace.clone();
                repo_mut(&mut next, i)?.failure = None;
                self.save_workspace(work, next).await?;
            }
            return Ok(());
        }
        let lock = {
            let mut locks = self.workspace_locks.lock().await;
            locks.retain(|_, v| v.strong_count() > 0);
            let key = initial.repository.path.clone();
            let guard = locks
                .get(&key)
                .and_then(|v| v.upgrade())
                .unwrap_or_default();
            locks.insert(key, Arc::downgrade(&guard));
            guard
        };
        let _guard =
            tokio::select! {biased;_=cancel.changed()=>return Err(Fault::Stale),g=lock.lock()=>g};
        if *cancel.borrow() {
            return Err(Fault::Stale);
        }
        let project = work.workspace.git.as_ref().ok_or(Fault::Workspace)?;
        let project_path = project.source.path.to_string_lossy().into_owned();
        if (project.shared.is_some() && initial.removed_head.is_none())
            || location(&project.source.path)? != project.source
        {
            return Err(Fault::Workspace);
        }
        if work.workspace.inode != 0 {
            let dir = location(&work.workspace.path)?;
            if (dir.device, dir.inode) != (work.workspace.device, work.workspace.inode) {
                return Err(Fault::Workspace);
            }
        }
        if initial.base.is_none() {
            let base = if let Some(oid) = &work.run.local_commit {
                let chosen = initial
                    .local_choice
                    .as_ref()
                    .filter(|b| &b.commit == oid)
                    .ok_or(Fault::Workspace)?;
                self.git.verify_commit(initial, oid).await?;
                chosen.clone()
            } else {
                self.git
                    .plan(initial, project.requested.as_deref(), cancel.clone())
                    .await?
            };
            let mut next = work.workspace.clone();
            let r = repo_mut(&mut next, i)?;
            r.base = Some(base);
            r.local_choice = None;
            r.failure = None;
            self.save_workspace(work, next).await?;
        }
        // A retry fixes only the failed fetch, never creates a checkout or a turn.
        if work.run.repair_only {
            return Ok(());
        }
        checkpoint("checkoutPlanned").await;
        if *cancel.borrow() {
            return Err(Fault::Stale);
        }
        let mut next = work.workspace.clone();
        let r = repo_mut(&mut next, i)?;
        let parent = r.path.parent().ok_or(Fault::Workspace)?;
        let mut dir = self.root.clone();
        for c in parent
            .strip_prefix(&self.root)
            .map_err(|_| Fault::Workspace)?
            .components()
        {
            dir.push(c);
            match tokio::fs::create_dir(&dir).await {
                Ok(()) => {}
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                _ => return Err(Fault::Workspace),
            }
            location(&dir)?;
            if marker(&dir)? {
                return Err(Fault::Workspace);
            }
        }
        let config = self
            .journal
            .setup_for(project_path, r.source.path.to_string_lossy().into_owned())
            .await?;
        if let Some(config) = config.filter(|cfg| !cfg.empty()) {
            if config.source != r.source || config.repository != r.repository {
                return Err(Fault::Workspace);
            }
            r.setup = Some(Setup::new(config));
        }
        *work = self
            .journal
            .advance(work.clone(), Step::CheckoutBusy(true))
            .await?;
        r.checkout = Some(if let Some(head) = &r.removed_head {
            self.git.restore_tree(r, head).await?
        } else {
            self.git.checkout(r, cancel).await?
        });
        r.removed_head = None;
        checkpoint("checkoutCreated").await;
        r.failure = None;
        let dir = location(&next.path)?;
        if next.inode != 0 && (next.device, next.inode) != (dir.device, dir.inode) {
            return Err(Fault::Workspace);
        }
        next.device = dir.device;
        next.inode = dir.inode;
        self.persist("checkoutWriteFailed", || {
            self.journal.set_workspace(work.clone(), next.clone())
        })
        .await?;
        work.workspace = next;
        *work = self
            .journal
            .advance(work.clone(), Step::CheckoutBusy(false))
            .await?;
        Ok(())
    }
    pub(super) async fn prepare_git(
        &self,
        work: &mut Work,
        mut cancel: watch::Receiver<bool>,
    ) -> Result<(), Fault> {
        // A shared rebuild holds the workspace lock through setup. A waiting
        // conversation must reload all checkout identities before doing any I/O.
        let _rebuild = if work
            .workspace
            .git
            .as_ref()
            .is_some_and(|g| g.repositories.iter().any(|r| r.removed_head.is_some()))
        {
            let lock = {
                let mut locks = self.workspace_locks.lock().await;
                locks.retain(|_, v| v.strong_count() > 0);
                let key = work.workspace.path.clone();
                let guard = locks
                    .get(&key)
                    .and_then(|v| v.upgrade())
                    .unwrap_or_default();
                locks.insert(key, Arc::downgrade(&guard));
                guard
            };
            let guard = tokio::select! {biased; _=cancel.wait_for(|v|*v)=>return Err(Fault::Stale),g=lock.lock_owned()=>g};
            work.workspace = self
                .journal
                .workspace(work.thread.clone())
                .await?
                .ok_or(Fault::Workspace)?;
            Some(guard)
        } else {
            None
        };
        let count = work
            .workspace
            .git
            .as_ref()
            .ok_or(Fault::Workspace)?
            .repositories
            .len();
        if let Some(decision) = &work.run.setup_decision {
            let i = (0..count)
                .find(|&i| {
                    repo(&work.workspace, i)
                        .ok()
                        .and_then(|r| r.setup.as_ref())
                        .is_some_and(|s| s.token == decision.token)
                })
                .ok_or(Fault::Workspace)?;
            self.git.verify(repo(&work.workspace, i)?).await?;
            return self.initialize(work, i, false, cancel).await;
        }
        for i in 0..count {
            if *cancel.borrow() {
                return Err(Fault::Stale);
            }
            let fresh = repo(&work.workspace, i)?.checkout.is_none();
            let repairing = work.run.repair_only && fresh;
            if let Err(err) = self.prepare_one(work, i, cancel.clone()).await {
                if work.run.checkout_busy && err != Fault::Stale && *cancel.borrow() {
                    return Err(err);
                }
                if err == Fault::Stale || *cancel.borrow() {
                    return Err(Fault::Stale);
                }
                let mut next = work.workspace.clone();
                let requested = next.git.as_ref().and_then(|g| g.requested.clone());
                let r = repo_mut(&mut next, i)?;
                r.failure = Some(err.to_string());
                if r.base.is_none() {
                    r.local_choice = self
                        .git
                        .local_choice(r, requested.as_deref(), cancel.clone())
                        .await
                        .ok();
                }
                self.save_workspace(work, next).await?;
                return Err(err);
            }
            if repairing {
                return Ok(());
            }
            if !work.run.repair_only {
                self.initialize(work, i, fresh, cancel.clone()).await?;
            }
            if i + 1 < count {
                checkpoint("partialWorkspaceReady").await;
            }
        }
        Ok(())
    }
}
pub async fn baseline(ws: &Workspace) -> Option<String> {
    use sha2::{Digest, Sha256};
    let root = ws.path.clone();
    tokio::task::spawn_blocking(move || {
        let mut paths = vec![root];
        let mut count = 0;
        let mut hash = Sha256::new();
        while let Some(p) = paths.pop() {
            let m = fs::symlink_metadata(&p).ok()?;
            let n = p.as_os_str().as_encoded_bytes();
            hash.update(n.len().to_le_bytes());
            hash.update(n);
            for x in [
                m.dev(),
                m.ino(),
                m.size(),
                m.mtime() as u64,
                m.mtime_nsec() as u64,
                m.ctime() as u64,
                m.ctime_nsec() as u64,
            ] {
                hash.update(x.to_le_bytes())
            }
            if m.is_dir() {
                let mut children = vec![];
                for e in fs::read_dir(&p).ok()? {
                    count += 1;
                    if count > 10000 {
                        return None;
                    }
                    children.push(e.ok()?.path())
                }
                children.sort();
                paths.extend(children)
            }
        }
        Some(format!("{:x}", hash.finalize()))
    })
    .await
    .ok()
    .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ordinary_directory_is_unchanged() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().canonicalize().unwrap();
        assert!(discover(&p).unwrap().is_empty());
        assert_eq!(plain(location(&p).unwrap()).path, p);
    }
    #[test]
    fn detect_nested_and_reject_bare() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().canonicalize().unwrap();
        fs::create_dir_all(p.join("child/.git")).unwrap();
        assert_eq!(discover(&p).unwrap()[0].path, p.join("child"));
        fs::write(p.join("HEAD"), "ref: refs/heads/main").unwrap();
        fs::create_dir(p.join("objects")).unwrap();
        assert_eq!(discover(&p), Err(Fault::Git));
    }
}
