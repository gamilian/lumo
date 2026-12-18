use super::*;
use lumo_ports::Initializer;
impl<J: Journal, A: Agent, G: Git, S: Initializer> Tasks<J, A, G, S> {
    pub(super) async fn commit_repo(
        &self,
        thread: &ThreadId,
        source: &str,
    ) -> Result<GitWorkspace, Fault> {
        let ws = self
            .journal
            .workspace(thread.clone())
            .await?
            .ok_or(Fault::Workspace)?;
        ws.git
            .ok_or(Fault::Workspace)?
            .repositories
            .into_iter()
            .find(|r| {
                r.source.path.to_str() == Some(source)
                    && r.checkout.is_some()
                    && r.setup.as_ref().is_none_or(|s| s.ready())
            })
            .ok_or(Fault::Workspace)
    }
    pub async fn preview_commit(
        self: &Arc<Self>,
        thread: ThreadId,
        source: String,
        version: String,
        message: String,
    ) -> Result<CommitPlan, Fault> {
        CommitPlan::validate_message(&message)?;
        let repo = self.commit_repo(&thread, &source).await?;
        let _read = self.readers.register(&repo.path).await;
        let _permit = self
            .readers
            .slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| Fault::Storage)?;
        self.git
            .preview_commit(&thread, &repo, &version, &message)
            .await
    }
    pub async fn latest_commit(
        &self,
        thread: ThreadId,
        source: String,
    ) -> Result<Option<CommitRecord>, Fault> {
        self.journal.latest_commit(thread, source).await
    }
    pub async fn git_receipt(&self, id: String) -> Result<CommitRecord, Fault> {
        self.journal.git_receipt(id, None).await
    }
    pub async fn submit_commit(
        self: &Arc<Self>,
        request: CommitRequest,
    ) -> Result<CommitRecord, Fault> {
        let service = self.clone();
        tokio::spawn(async move {
            let lookup = || {
                service
                    .journal
                    .git_receipt(request.id.clone(), Some(request.clone()))
            };
            match lookup().await {
                Err(Fault::Missing) => {}
                res => return res,
            }
            if request.boot != service.boot {
                return Err(Fault::Stale);
            }
            service.lifecycle.admit()?;
            let p = &request.plan;
            let repo = service.commit_repo(&p.thread, &p.repository).await?;
            let checked = service
                .preview_commit(
                    p.thread.clone(),
                    p.repository.clone(),
                    p.version.clone(),
                    p.message.clone(),
                )
                .await;
            if checked.as_ref() != Ok(p) {
                return match lookup().await {
                    Err(Fault::Missing) => Err(checked.err().unwrap_or(Fault::Stale)),
                    res => res,
                };
            }
            let work = CommitWork { request, repo };
            let gate = service.controls.lock().await;
            service.lifecycle.admit()?;
            let (record, fresh) = service
                .journal
                .accept_commit(work.clone(), service.agent.codex())
                .await?;
            let worker = fresh.then(|| service.lifecycle.shutdown.subscribe());
            drop(gate);
            if let Some(worker) = worker {
                tokio::spawn(async move {
                    let _worker = worker;
                    let id = work.request.id.clone();
                    let result = match service.perform_commit(work).await {
                        Ok(r) => r,
                        // No reference update was invoked. Only the transition
                        // to the next phase failed, so never repeat the hooks.
                        Err(err) => CommitStep::Finish(CommitResult::Rejected(format!(
                            "未发起分支更新：{err}，请重新预览"
                        ))),
                    };
                    if let Err(err) = service
                        .persist("commitWriteFailed", || {
                            service
                                .journal
                                .transition_commit(id.clone(), result.clone())
                        })
                        .await
                    {
                        eprintln!("提交状态需要核实 {err}");
                    }
                    service.schedule.notify_one();
                });
            }
            Ok(record)
        })
        .await
        .map_err(|_| Fault::Storage)?
    }
    async fn perform_commit(&self, work: CommitWork) -> Result<CommitStep, Fault> {
        let step = |s| self.journal.transition_commit(work.request.id.clone(), s);
        checkpoint("commitAccepted").await;
        step(CommitStep::Claim).await?;
        checkpoint("commitClaimed").await;
        step(CommitStep::Build).await?;
        checkpoint("commitBuilding").await;
        let result = match self.git.build_commit(&work).await {
            Ok(oid) => {
                step(CommitStep::Candidate(oid.clone())).await?;
                checkpoint("commitCandidate").await;
                step(CommitStep::Publish).await?;
                checkpoint("commitPublishing").await;
                let outcome = self.git.publish_commit(&work, &oid).await;
                checkpoint("commitPublished").await;
                outcome
            }
            Err(CandidateError::Rejected(reason)) => CommitResult::Rejected(reason),
            Err(CandidateError::Unknown) => CommitResult::Unknown,
        };
        let CommitResult::Committed { oid, .. } = result else {
            return Ok(CommitStep::Finish(result));
        };
        // From here on a failed hook or journal write cannot undo the verified
        // reference update. Only the first durable mark authorizes the hook.
        let warning = if step(CommitStep::PostHook(oid.clone())).await.is_err() {
            Some("本地提交已确认，未能登记提交后钩子，未运行该钩子".into())
        } else {
            checkpoint("postHookMarked").await;
            match self.git.post_commit(&work, &oid).await {
                Ok(()) => None,
                Err(CandidateError::Rejected(reason)) => Some(reason),
                Err(CandidateError::Unknown) => return Ok(CommitStep::PostUnknown),
            }
        };
        Ok(CommitStep::Finish(CommitResult::Committed { oid, warning }))
    }
}
