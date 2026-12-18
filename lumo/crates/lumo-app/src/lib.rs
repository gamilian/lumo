//! Task orchestration. Persist transitions before dispatching, independent of HTTP lifetime.
mod attachments;
mod cleanup;
mod feishu;
pub mod terminal;
pub use attachments::MAX_UPLOAD;
mod commits;
mod files;
mod imports;
mod lifecycle;
mod round;
mod stages;
pub use files::{FileEntry, FilePage, FileRequest};
mod setup;
pub use setup::SetupChange;
mod workspace;
pub use lumo_domain::*;
use lumo_ports::{Agent, Git, Journal, Reporter};
use tokio::sync::mpsc;
struct Control {
    prep: String,
    stop: watch::Sender<bool>,
    replies: mpsc::Sender<Signal>,
}
struct Events<J> {
    journal: Arc<J>,
    work: Work,
}
impl<J: Journal> Reporter for Events<J> {
    async fn record(&self, event: NativeEvent) -> Result<Run, Fault> {
        if matches!(event, NativeEvent::Claim(_)) {
            checkpoint("decisionRecorded").await;
        }
        let run = self
            .journal
            .advance(self.work.clone(), Step::Native(event))
            .await?
            .run;
        if matches!(
            run.opening.as_ref().map(|op| &op.state),
            Some(OpeningState::Conflict(_))
        ) {
            return Err(Fault::Instance);
        }
        Ok(run)
    }
}
use std::{collections::HashMap, path::PathBuf, sync::Arc};
use tokio::sync::{Mutex, Notify, OwnedSemaphorePermit, Semaphore, watch};

pub struct Tasks<J, A, G, S> {
    lifecycle: lifecycle::Lifecycle,
    initializer: S,
    git: G,
    journal: Arc<J>,
    agent: A,
    root: PathBuf,
    boot: String,
    controls: Mutex<HashMap<RunId, Control>>,
    workspace_locks: Mutex<HashMap<PathBuf, std::sync::Weak<Mutex<()>>>>,
    scans: Arc<Semaphore>,
    uploads: Arc<Semaphore>,
    readers: files::Readers,
    slots: Arc<Semaphore>,
    schedule: Arc<Notify>,
}
impl<J: Journal, A: Agent, G: Git, S: lumo_ports::Initializer> Tasks<J, A, G, S> {
    pub fn new(
        journal: Arc<J>,
        agent: A,
        git: G,
        initializer: S,
        root: PathBuf,
        boot: String,
        limit: usize,
    ) -> Arc<Self> {
        let service = Arc::new(Self {
            lifecycle: lifecycle::Lifecycle::new(),
            git,
            initializer,
            scans: Arc::new(Semaphore::new(3)),
            uploads: Arc::new(Semaphore::new(2)),
            readers: files::Readers::new(),
            slots: Arc::new(Semaphore::new(limit)),
            schedule: Arc::default(),
            journal,
            agent,
            root,
            boot,
            controls: Mutex::default(),
            workspace_locks: Mutex::default(),
        });
        let weak = Arc::downgrade(&service);
        let mut closing = service.lifecycle.shutdown.subscribe();
        let maintenance = weak.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {biased;
                    _ = closing.wait_for(|v| *v) => break,
                    _ = tokio::time::sleep(std::time::Duration::from_secs(60)) => {}
                }
                let Some(service) = maintenance.upgrade() else {
                    break;
                };
                if service.lifecycle.admit().is_ok()
                    && let Err(e) = service.journal.settle_idle().await
                {
                    eprintln!("自动结项检查失败 {e}");
                }
            }
        });
        let schedule = service.schedule.clone();
        let mut shutdown = service.lifecycle.shutdown.subscribe();
        tokio::spawn(async move {
            while !*shutdown.borrow() {
                tokio::select! { biased; _=shutdown.changed()=>break, _=schedule.notified()=>{}, _=tokio::time::sleep(std::time::Duration::from_secs(5))=>{} }
                let Some(service) = weak.upgrade() else { break };
                if let Err(err) = service.dispatch(&mut shutdown).await {
                    eprintln!("队列调度失败 {err}")
                }
            }
        });
        service
    }
    // Notifications coalesce. The durable ready cursor and the periodic sweep cover
    // missed wakes. No command or approval lock is held while awaiting a permit.
    async fn dispatch(self: &Arc<Self>, shutdown: &mut watch::Receiver<bool>) -> Result<(), Fault> {
        let codex = self.agent.codex();
        loop {
            let permit = match self.slots.clone().try_acquire_owned() {
                Ok(slot) => slot,
                Err(_) => {
                    if !self.journal.has_ready(codex).await? {
                        return Ok(());
                    }
                    checkpoint("capacityWait").await;
                    let slot = tokio::select! {biased; _=shutdown.changed()=>return Ok(()),slot=self.wait_for_slot()=>slot?};
                    checkpoint("capacityAvailable").await;
                    slot
                }
            };
            let mut controls = self.controls.lock().await;
            if self.lifecycle.admit().is_err() {
                return Ok(());
            }
            let Some(work) = self.journal.claim_next(codex).await? else {
                return Ok(());
            };
            self.register(&mut controls, work, Some(permit));
        }
    }
    async fn wait_for_slot(&self) -> Result<OwnedSemaphorePermit, Fault> {
        let future = self.slots.clone().acquire_owned();
        tokio::pin!(future);
        #[cfg(feature = "test-hooks")]
        tokio::select! {
            biased;
            result=&mut future=>return result.map_err(|_|Fault::Storage),
            _=checkpoint("capacityRegistered")=>{}
        }
        future.await.map_err(|_| Fault::Storage)
    }
    pub fn subscribe(&self) -> watch::Receiver<i64> {
        self.journal.subscribe()
    }
    pub async fn fork(&self, point: ForkPoint) -> Result<ForkPlan, Fault> {
        self.journal.fork(point).await
    }
    pub async fn handoff(
        &self,
        thread: ThreadId,
        target: CodexConfig,
        fresh: bool,
    ) -> Result<HandoffPlan, Fault> {
        self.journal.handoff(thread, target, fresh).await
    }
    pub async fn discover_models(&self, instance: &str) -> Result<Vec<DiscoveredModel>, Fault> {
        let _running = self.lifecycle.shutdown.subscribe();
        self.lifecycle.admit()?;
        let _permit = self.scans.try_acquire().map_err(|_| Fault::Busy)?;
        self.agent.discover_models(instance, &self.boot).await
    }
    pub async fn snapshot(&self) -> Result<Snapshot, Fault> {
        self.journal.snapshot().await
    }
    pub async fn close_request(&self, id: String, boot: String) -> Result<bool, Fault> {
        if boot != self.boot {
            return Err(Fault::Stale);
        }
        self.lifecycle.admit()?;
        self.journal.close_request(id).await
    }
    pub async fn receipt(&self, id: String) -> Result<Receipt, Fault> {
        self.journal.receipt(id, None).await
    }
    pub async fn submit(self: &Arc<Self>, cmd: Command) -> Result<Receipt, Fault> {
        let service = self.clone();
        tokio::spawn(async move { service.commit(cmd).await })
            .await
            .map_err(|_| Fault::Storage)?
    }
    async fn commit(self: Arc<Self>, mut cmd: Command) -> Result<Receipt, Fault> {
        match self
            .journal
            .receipt(cmd.id.clone(), Some(cmd.clone()))
            .await
        {
            Err(Fault::Missing) => {}
            result => return result,
        }
        if cmd.boot != self.boot {
            return Err(Fault::Stale);
        }
        let stopping_run = matches!(cmd.action, Action::Stop { .. });
        if !stopping_run {
            self.lifecycle.admit()?;
        }
        if let Action::Control {
            operation: Operation::ChangeModel {
                model, verified, ..
            },
            thread,
            ..
        } = &mut cmd.action
        {
            let cfg = self
                .journal
                .attachment_target(thread.clone())
                .await?
                .ok_or(Fault::Instance)?;
            if let Err(err) = self.agent.check_model(&cfg, model, &self.boot).await {
                return match self.journal.receipt(cmd.id.clone(), Some(cmd)).await {
                    Err(Fault::Missing) => Err(err),
                    other => other,
                };
            }
            *verified = Some(cfg);
        }
        if let Action::Control {
            operation: Operation::ConfirmRecipient(expected, ..),
            thread,
            ..
        } = &cmd.action
        {
            let cfg = self
                .journal
                .attachment_target(thread.clone())
                .await?
                .ok_or(Fault::Instance)?;
            if self
                .agent
                .recipient(&self.boot, cfg.instance.as_deref())
                .await?
                .ne(expected)
            {
                return Err(Fault::Instance);
            }
        }
        if let Action::Control {
            operation: Operation::Handoff(h),
            ..
        } = &cmd.action
        {
            let recipient = self
                .agent
                .recipient(&self.boot, h.target.instance.as_deref())
                .await?;
            if h.target.recipient.as_ref() != Some(&recipient) {
                return Err(Fault::Instance);
            }
        }
        if let Err(err) = self.preflight_files(&cmd.action).await {
            // A concurrent retry may have committed before this preflight finished.
            return match self.journal.receipt(cmd.id.clone(), Some(cmd)).await {
                Err(Fault::Missing) => Err(err),
                result => result,
            };
        }
        let fork_workspace = if let Action::Fork(request) = &cmd.action {
            let plan = self.fork(request.point.clone()).await?;
            if plan.preview != request.preview {
                return Err(Fault::Stale);
            }
            if let Some(cfg) = &plan.config
                && cfg.recipient.as_ref()
                    != Some(
                        &self
                            .agent
                            .recipient(&self.boot, cfg.instance.as_deref())
                            .await?,
                    )
            {
                return Err(Fault::Instance);
            }
            Some(match (plan.project, plan.workspace.git) {
                (Some(project), Some(g)) => Action::CreateGit {
                    project,
                    base: g.requested,
                    share: None,
                    config: None,
                    repositories: Some(
                        g.repositories
                            .iter()
                            .map(|r| {
                                r.source
                                    .path
                                    .to_str()
                                    .map(str::to_owned)
                                    .ok_or(Fault::Workspace)
                            })
                            .collect::<Result<_, _>>()?,
                    ),
                },
                (project, None) => Action::Create { project },
                _ => return Err(Fault::Workspace),
            })
        } else {
            None
        };
        let creation_action = fork_workspace.as_ref().unwrap_or(&cmd.action);
        let creation = self.create_workspace(creation_action).await?;
        let scratch = creation
            .as_ref()
            .filter(|_| {
                matches!(
                    creation_action,
                    Action::Create { project: None } | Action::CreateCodex { project: None, .. }
                )
            })
            .map(|(t, w)| (t.clone(), w.path.clone()));
        if let Action::ImportHistory(req) = &mut cmd.action {
            let (_, ws) = creation.as_ref().ok_or(Fault::Workspace)?;
            if let Err(err) = self.verify_import(req, ws).await {
                return match self.journal.receipt(cmd.id.clone(), Some(cmd)).await {
                    Err(Fault::Missing) => Err(err),
                    other => other,
                };
            }
        }
        let reply = match &cmd.action {
            Action::Decide { key, .. } => Some(Signal::Decision(key.clone())),
            Action::Control {
                operation: Operation::Steer(..),
                ..
            } => Some(Signal::Steer(cmd.id.clone())),
            _ => None,
        };
        #[cfg(feature = "test-hooks")]
        let replacement = matches!(
            &cmd.action,
            Action::Control {
                operation: Operation::Replace(..),
                ..
            }
        );
        let stop = matches!(
            cmd.action,
            Action::Stop { .. }
                | Action::Control {
                    operation: Operation::Replace(..),
                    ..
                }
        );
        // A stop cannot commit between acceptance and registration of the cancellation channel.
        let mut controls = self.controls.lock().await;
        let result =
            if self.lifecycle.stopping() || (!stopping_run && self.lifecycle.admit().is_err()) {
                Err(Fault::Storage)
            } else {
                self.journal.accept(cmd, creation, self.agent.codex()).await
            };
        if let Some((id, path)) = scratch
            && !result.as_ref().is_ok_and(|a| a.receipt.thread == id)
        {
            let _ = tokio::fs::remove_dir(path).await;
        }
        let Accepted {
            receipt,
            work,
            fresh,
        } = result?;
        if !fresh {
            return Ok(receipt);
        }
        let cancel = stop
            .then(|| {
                receipt
                    .run
                    .as_ref()
                    .and_then(|id| controls.get(id))
                    .map(|c| c.stop.clone())
            })
            .flatten();
        if let Some(key) = reply
            && let Some(id) = &receipt.run
            && let Some(control) = controls.get(id)
        {
            let _ = control.replies.try_send(key);
        }
        if let Some(work) = work {
            self.register(&mut controls, work, None);
        }
        #[cfg(feature = "test-hooks")]
        drop(controls);
        if let Some(cancel) = cancel {
            #[cfg(feature = "test-hooks")]
            checkpoint(if replacement {
                "stopSlotSaved"
            } else {
                "stopAccepted"
            })
            .await;
            cancel.send_replace(true);
        }
        if receipt.item.is_some() || receipt.run.is_none() {
            self.schedule.notify_one();
        }
        Ok(receipt)
    }
    fn register(
        self: &Arc<Self>,
        controls: &mut HashMap<RunId, Control>,
        work: Work,
        permit: Option<OwnedSemaphorePermit>,
    ) {
        let id = work.run.id.clone();
        let prep = work.run.prep.clone();
        let (cancel, rx) = watch::channel(false);
        let (replies, answers) = mpsc::channel(256);
        controls.insert(
            id.clone(),
            Control {
                stop: cancel,
                prep: prep.clone(),
                replies,
            },
        );
        let service = self.clone();
        let worker = self.lifecycle.shutdown.subscribe();
        let thread = work.thread.clone();
        let owner = work.run.owner;
        let runner = self.clone();
        let execution =
            tokio::spawn(async move { runner.execute(work, rx, answers, permit).await });
        tokio::spawn(async move {
            let _worker = worker;
            if !matches!(execution.await, Ok(Ok(()))) {
                // A normal stop can also invalidate the owner. A stale worker
                // must never settle a replacement attempt of the same Run.
                if let Err(err) = service
                    .persist("workerWriteFailed", || {
                        service
                            .journal
                            .worker_lost(thread.clone(), id.clone(), owner)
                    })
                    .await
                {
                    eprintln!("任务中断状态待核实 {err}");
                }
            }
            let mut controls = service.controls.lock().await;
            if controls.get(&id).is_some_and(|c| c.prep == prep) {
                controls.remove(&id);
            }
        });
    }
    async fn execute(
        self: &Arc<Self>,
        work: Work,
        mut cancel: watch::Receiver<bool>,
        answers: mpsc::Receiver<Signal>,
        permit: Option<OwnedSemaphorePermit>,
    ) -> Result<(), Fault> {
        if work.run.source.is_some() {
            checkpoint("headClaimed").await;
        }
        let work = if work.workspace.git.is_none()
            && work.run.source.is_none()
            && work.run.baseline.is_none()
            && let Some(hash) = workspace::baseline(&work.workspace).await
        {
            self.journal.advance(work, Step::Observe(hash)).await?
        } else {
            work
        };
        checkpoint("accepted").await;
        let _slot = match permit {
            Some(slot) => slot,
            None => tokio::select! {
                biased;
                _=cancel.changed()=>return Ok(()),
                slot=self.slots.clone().acquire_owned()=>slot.map_err(|_|Fault::Storage)?,
            },
        };
        let mut work = work;
        if work.workspace.git.is_some()
            && let Err(err) = self.prepare_git(&mut work, cancel.clone()).await
        {
            if err == Fault::Stale || (*cancel.borrow() && !work.run.checkout_busy) {
                if work.run.setup_busy || work.run.checkout_busy {
                    return self.finish(work, Outcome::Stopped).await;
                }
                return Ok(());
            }
            self.finish(work, Outcome::Failed(err.to_string())).await?;
            checkpoint("prepFailed").await;
            return Ok(());
        }
        if work.run.repair_only {
            return self.finish(work, Outcome::Prepared).await;
        }
        if work.workspace.git.is_some()
            && work.run.source.is_none()
            && work.run.baseline.is_none()
            && let Some(hash) = self.baseline(&work.workspace).await
        {
            work = self.journal.advance(work, Step::Observe(hash)).await?;
        }
        if work.run.resume_from.is_some()
            && self.baseline(&work.workspace).await != work.run.baseline
        {
            return self
                .finish(
                    work,
                    Outcome::Failed("工作区文件已变化，请核对后取回原输入".into()),
                )
                .await;
        }
        if let Err(e) = self.verify_workspace(&work.workspace).await {
            return self.finish(work, Outcome::Failed(e.to_string())).await;
        }
        if let Err(err) = self.verify_files(&work).await {
            return self.finish(work, Outcome::Failed(err.to_string())).await;
        }
        let work = match self.journal.advance(work.clone(), Step::Claim).await {
            Err(Fault::Restricted) => {
                return self
                    .finish(work, Outcome::Failed(Fault::Restricted.to_string()))
                    .await;
            }
            result => result?,
        };
        checkpoint("claimed").await;
        let preparation = Events {
            work: work.clone(),
            journal: self.journal.clone(),
        };
        let mut running = match self
            .agent
            .prepare(&work, &preparation, cancel.clone())
            .await
        {
            Ok(r) => r,
            Err(completion) => return self.finish(work, completion).await,
        };
        let mut work = work;
        // Keep ownership of the prepared process outside every fallible preflight.
        let dispatch = async {
            if let Err(e) = self.verify_workspace(&work.workspace).await {
                return Err(Outcome::Failed(e.to_string()));
            }
            if work.run.resume_from.is_some()
                && self.baseline(&work.workspace).await != work.run.baseline
            {
                return Err(Outcome::Failed(
                    "准备期间文件已变化，请核对后取回原输入".into(),
                ));
            }
            let samples = self.begin_round(&work.workspace).await;
            let reports = samples
                .iter()
                .map(|(name, s)| Round::start(name.clone(), s.as_ref()))
                .collect();
            work = match self
                .journal
                .advance(work.clone(), Step::Mark(reports))
                .await
            {
                Err(Fault::Restricted) => {
                    return Err(Outcome::Failed(Fault::Restricted.to_string()));
                }
                Ok(updated) => updated,
                Err(Fault::Stale) if *cancel.borrow() => return Err(Outcome::Stopped),
                Err(err) => return Err(Outcome::Failed(err.to_string())),
            };
            checkpoint("marked").await;
            if work.run.source.is_some() {
                checkpoint("laterPromptMarked").await;
            }
            if *cancel.borrow() {
                return Err(Outcome::Stopped);
            }
            // Account I/O may block. Recheck cancellation, workspace and owner after it.
            let verified = tokio::select! {biased;
                _=cancel.changed()=>return Err(Outcome::Stopped),
                result=self.agent.verify_recipient(&mut running)=>result,
            };
            verified?;
            if let Err(e) = self.verify_workspace(&work.workspace).await {
                return Err(Outcome::Failed(e.to_string()));
            }
            if *cancel.borrow() {
                return Err(Outcome::Stopped);
            }
            if work.run.resume_from.is_some()
                && self.baseline(&work.workspace).await != work.run.baseline
            {
                return Err(Outcome::Failed(
                    "派发前工作区已变化，请核对后取回原输入".into(),
                ));
            }
            if *cancel.borrow() {
                return Err(Outcome::Stopped);
            }
            let attachments = self
                .verify_files(&work)
                .await
                .map_err(|e| Outcome::Failed(e.to_string()))?;
            // A concurrent writer may have lost its reply while we verified the checkout.
            match self.journal.before_dispatch(work.clone()).await {
                Ok(true) => {}
                Ok(false) => return Err(Outcome::Stopped),
                Err(err) => return Err(Outcome::Failed(err.to_string())),
            }
            let session = self.agent.start(&mut running, &work, attachments).await?;
            Ok((samples, session))
        }
        .await;
        let (samples, session) = match dispatch {
            Ok(started) => started,
            Err(outcome) => {
                let completion = self.agent.close(running, outcome).await;
                return self.finish(work, completion).await;
            }
        };
        checkpoint("started").await;
        let step = match session {
            Dispatch::Started(s) => Some(Step::Native(NativeEvent::Started(s))),
            Dispatch::Demo => Some(Step::Started),
            Dispatch::AwaitEvidence => None,
        };
        if let Some(step) = step {
            match self.journal.advance(work.clone(), step).await {
                Ok(_) => {}
                Err(Fault::Stale) if work.codex.is_none() => {}
                Err(err) => {
                    self.agent.close(running, Outcome::Unknown).await;
                    return Err(err);
                }
            }
        }
        let events = Events {
            work: work.clone(),
            journal: self.journal.clone(),
        };
        let result = self.agent.finish(running, cancel, answers, events).await;
        checkpoint("finished").await;
        if !result.writers_uncertain && !matches!(result.outcome, Outcome::Unknown) {
            self.end_round(&mut work, &samples).await;
        }
        self.finish(work, result).await
    }
    async fn finish(
        self: &Arc<Self>,
        work: Work,
        outcome: impl Into<Completion>,
    ) -> Result<(), Fault> {
        let completion = outcome.into();
        self.persist("runWriteFailed", || async {
            let mut controls = self.controls.lock().await;
            if let Some(next) = self
                .journal
                .finish(work.clone(), completion.clone())
                .await?
            {
                self.register(&mut controls, next, None)
            }
            Ok(())
        })
        .await?;
        self.schedule.notify_one();
        Ok(())
    }
}
#[cfg(not(feature = "test-hooks"))]
async fn checkpoint(_: &str) {}
#[cfg(feature = "test-hooks")]
async fn checkpoint(name: &str) {
    if let Some(dir) = std::env::var_os("LUMO_TEST_STEPS").map(PathBuf::from) {
        let wait = dir.join(format!("{name}.pause"));
        if wait.exists() {
            tokio::fs::write(dir.join(format!("{name}.ready")), b"")
                .await
                .unwrap();
            while wait.exists() {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        }
    }
}
