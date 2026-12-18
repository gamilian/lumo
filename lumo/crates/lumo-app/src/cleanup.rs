use super::*;
use sha2::{Digest, Sha256};

impl<J: Journal, A: Agent, G: Git, S: lumo_ports::Initializer> Tasks<J, A, G, S> {
    async fn preview_tree(&self, mut tree: ManagedTree) -> TreePreview {
        let r = &tree.repo;
        let expected = tree
            .owner()
            .map(|u| self.root.join("worktrees").join(&u.thread.0));
        let managed = expected.as_ref() == Some(&tree.root)
            && r.path.starts_with(&tree.root)
            && r.path
                .components()
                .all(|p| !matches!(p, std::path::Component::ParentDir))
            && r.checkout
                .as_ref()
                .is_none_or(|c| c.directory.path == r.path);
        let files = if !managed {
            TreeFiles {
                warning: Some("检出路径不属于此主机".into()),
                ..Default::default()
            }
        } else if let Some(head) = &r.removed_head {
            TreeFiles {
                head: head.clone(),
                ..Default::default()
            }
        } else {
            self.git.tree_files(r).await.unwrap_or_else(|e| TreeFiles {
                warning: Some(e.to_string()),
                ..Default::default()
            })
        };
        if managed && tree.uncertain {
            tree.blockers.push(self.git.tree_presence(r).await);
        }
        if !files.changes.is_empty() {
            tree.blockers
                .push("有未提交修改、未跟踪文件或空目录".into())
        }
        if !files.ignored.is_empty() {
            tree.blockers
                .push("请先移走私有或用途未核实的忽略文件".into())
        }
        if let Some(msg) = &files.warning {
            tree.blockers.push(msg.clone())
        }
        let confirmation = if tree.available() {
            files.fingerprint.as_ref().and_then(|fp| {
                let raw = serde_json::to_vec(&(&self.boot, &tree, &files.head, fp)).ok()?;
                Some(format!("{:x}", Sha256::digest(raw)))
            })
        } else {
            None
        };
        TreePreview {
            tree,
            files,
            confirmation,
        }
    }
    pub async fn worktrees(&self) -> Result<Vec<TreePreview>, Fault> {
        let _permit = self.scans.try_acquire().map_err(|_| Fault::Storage)?;
        let mut list = Vec::new();
        for tree in self.journal.trees().await? {
            self.lifecycle.admit()?;
            list.push(self.preview_tree(tree).await);
        }
        list.sort_by_key(|p| std::cmp::Reverse(p.files.bytes));
        Ok(list)
    }
    pub async fn cleanup_receipt(&self, id: String) -> Result<CleanupRecord, Fault> {
        self.journal.cleanup_receipt(id, None).await
    }
    async fn checked_cleanup(&self, q: &CleanupRequest) -> Result<CleanupWork, Fault> {
        self.lifecycle.admit()?;
        if q.boot != self.boot {
            return Err(Fault::Stale);
        }
        let tree = self
            .journal
            .trees()
            .await?
            .into_iter()
            .find(|t| {
                t.owner().is_some_and(|u| u.thread == q.thread)
                    && t.repo.source.path.to_str() == Some(&q.repository)
                    && t.repo.path.to_str() == Some(&q.path)
                    && t.repo.branch == q.branch
            })
            .ok_or(Fault::Workspace)?;
        if !tree.available() {
            return Err(Fault::Stale);
        }
        let p = self.preview_tree(tree).await;
        if p.confirmation.as_ref() != Some(&q.confirmation) || p.files.head != q.head {
            return Err(Fault::Stale);
        }
        Ok(CleanupWork {
            request: q.clone(),
            tree: p.tree,
            fingerprint: p.files.fingerprint.ok_or(Fault::Stale)?,
        })
    }
    pub async fn cleanup(self: &Arc<Self>, q: CleanupRequest) -> Result<CleanupRecord, Fault> {
        let service = self.clone();
        tokio::spawn(async move {
            let lookup = || {
                service
                    .journal
                    .cleanup_receipt(q.id.clone(), Some(q.clone()))
            };
            match lookup().await {
                Err(Fault::Missing) => {}
                r => return r,
            }
            let permit = service
                .scans
                .clone()
                .try_acquire_owned()
                .map_err(|_| Fault::Storage)?;
            let work = match service.checked_cleanup(&q).await {
                Ok(w) => w,
                Err(e) => {
                    return match lookup().await {
                        Err(Fault::Missing) => Err(e),
                        r => r,
                    };
                }
            };
            let gate = service.controls.lock().await;
            service.lifecycle.admit()?;
            let (rec, fresh) = service.journal.reserve_cleanup(work.clone()).await?;
            let worker = fresh.then(|| service.lifecycle.shutdown.subscribe());
            drop(gate);
            if let Some(worker) = worker {
                tokio::spawn(async move {
                    let _worker = worker;
                    let _permit = permit;
                    let change = |s| service.journal.change_cleanup(q.id.clone(), s);
                    let mark = async {
                        checkpoint("cleanupAccepted").await;
                        change(CleanupStep::Claim).await?;
                        checkpoint("cleanupClaimed").await;
                        let guard = service.readers.exclusive(&work.tree.repo.path).await?;
                        let _gate = service.controls.lock().await;
                        service.lifecycle.admit()?;
                        change(CleanupStep::Mark).await.map(|()| guard)
                    }
                    .await;
                    let result = if mark.is_ok() {
                        checkpoint("cleanupMarked").await;
                        let runner = service.clone();
                        tokio::spawn(async move { runner.git.remove_tree(&work).await })
                            .await
                            .unwrap_or(CleanupStep::Unknown)
                    } else {
                        CleanupStep::Reject
                    };
                    checkpoint("cleanupRemoved").await;
                    if service
                        .persist("cleanupWriteFailed", || change(result))
                        .await
                        .is_err()
                    {
                        eprintln!("清理回执未保存，请保留工作树并核实结果")
                    }
                    // Keep exclusive access until the result and checkout mapping are durable.
                    drop(mark);
                    service.schedule.notify_one();
                });
            }
            Ok(rec)
        })
        .await
        .map_err(|_| Fault::Storage)?
    }
}
