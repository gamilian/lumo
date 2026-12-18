use super::*;
use lumo_ports::Initializer;
impl<J: Journal, A: Agent, G: Git, S: Initializer> Tasks<J, A, G, S> {
    pub async fn preview_push(
        &self,
        thread: ThreadId,
        source: &str,
        remote: &str,
    ) -> Result<(String, String, PushTarget), Fault> {
        let repo = self.commit_repo(&thread, source).await?;
        let (head, _) = self.git.checkpoint(&repo).await?;
        let target = self.git.push_target(&repo, remote, &head).await?;
        Ok((repo.branch, head, target))
    }
    pub async fn edit_receipt(&self, id: String) -> Result<EditRecord, Fault> {
        self.journal.edit_receipt(id, None).await
    }
    pub async fn latest_edit(
        &self,
        kind: &'static str,
        thread: ThreadId,
        repository: String,
    ) -> Result<Option<EditRecord>, Fault> {
        self.journal.latest_edit(kind, thread, repository).await
    }
    pub async fn submit_edit(self: &Arc<Self>, request: EditRequest) -> Result<EditRecord, Fault> {
        // Ownership passes to the worker even if the HTTP client disconnects.
        let service = self.clone();
        tokio::spawn(async move {
            let lookup = || {
                service
                    .journal
                    .edit_receipt(request.id.clone(), Some(request.clone()))
            };
            match lookup().await {
                Err(Fault::Missing) => {}
                r => return r,
            }
            if request.boot != service.boot {
                return Err(Fault::Stale);
            }
            service.lifecycle.admit()?;
            let checked = async {
                let repo = service
                    .commit_repo(&request.thread, &request.repository)
                    .await?;
                if let EditAction::Push(target) = &request.action {
                    if request.branch != repo.branch
                        || service
                            .git
                            .push_target(&repo, &target.remote, &request.head)
                            .await?
                            != *target
                    {
                        return Err(Fault::Stale);
                    }
                    return Ok((request.branch.clone(), repo));
                }
                let page = service
                    .changes(
                        request.thread.clone(),
                        None,
                        request.repository.clone(),
                        None,
                    )
                    .await?;
                Ok::<_, Fault>((request.validate(&page, &repo)?, repo))
            }
            .await;
            let (path, repo) = match checked {
                Ok(v) => v,
                Err(err) => {
                    return match lookup().await {
                        Err(Fault::Missing) => Err(err),
                        r => r,
                    };
                }
            };
            let work = EditWork {
                request,
                repo,
                path,
            };
            let gate = service.controls.lock().await;
            service.lifecycle.admit()?;
            let (record, fresh) = service
                .journal
                .accept_edit(work.clone(), service.agent.codex())
                .await?;
            let worker = fresh.then(|| service.lifecycle.shutdown.subscribe());
            drop(gate);
            if let Some(worker) = worker {
                tokio::spawn(async move {
                    let _worker = worker;
                    let id = work.request.id.clone();
                    let kind = work.request.kind();
                    let mark = async {
                        checkpoint(&format!("{kind}Accepted")).await;
                        service
                            .journal
                            .transition_edit(id.clone(), EditStep::Claim)
                            .await?;
                        checkpoint(&format!("{kind}Claimed")).await;
                        let _gate = service.controls.lock().await;
                        service.lifecycle.admit()?;
                        service
                            .journal
                            .transition_edit(id.clone(), EditStep::Mark)
                            .await
                    }
                    .await;
                    let result = match mark {
                        Ok(()) => {
                            checkpoint(&format!("{kind}Marked")).await;
                            let git = service.clone();
                            let result = tokio::spawn(async move {
                                match work.request.action {
                                    EditAction::Push(_) => git.git.push(&work).await,
                                    EditAction::Stage { .. } => git.git.stage(&work).await,
                                }
                            })
                            .await
                            .unwrap_or(EditResult::Unknown);
                            checkpoint(&format!("{kind}Published")).await;
                            result
                        }
                        Err(err) => EditResult::Rejected(format!("操作未发出：{err}")),
                    };
                    if let Err(e) = service
                        .persist(
                            if kind == "stage" {
                                "stageWriteFailed"
                            } else {
                                "pushWriteFailed"
                            },
                            || {
                                service
                                    .journal
                                    .transition_edit(id.clone(), EditStep::Finish(result.clone()))
                            },
                        )
                        .await
                    {
                        eprintln!("Git 结果需要核实 {e}")
                    }
                    service.schedule.notify_one();
                });
            }
            Ok(record)
        })
        .await
        .map_err(|_| Fault::Storage)?
    }
}
