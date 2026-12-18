use lumo_domain::*;
use std::future::Future;
use tokio::sync::watch;

pub enum TerminalInput {
    Bytes(Vec<u8>),
    Resize(u16, u16),
}
pub struct TerminalIo {
    pub input: tokio::sync::mpsc::Receiver<(u64, TerminalInput)>,
    pub output: tokio::sync::mpsc::Sender<TerminalInput>,
    pub control: watch::Receiver<u64>,
    pub stop: watch::Receiver<bool>,
}
/// Implementations commit a command, receipt and cursor together before waking observers.
pub trait Journal: Send + Sync + 'static {
    fn native_owners(
        &self,
        instance: String,
    ) -> impl Future<Output = Result<Vec<(String, Option<ThreadId>)>, Fault>> + Send;
    fn replay_links(&self) -> impl Future<Output = Result<ReplayLinks, Fault>> + Send;
    fn replay_code(&self, ticket: String) -> impl Future<Output = Result<String, Fault>> + Send;
    fn update_link(
        &self,
        cmd: LinkCommand,
    ) -> impl Future<Output = Result<LinkReceipt, Fault>> + Send;
    fn link_receipt(&self, id: String) -> impl Future<Output = Result<LinkReceipt, Fault>> + Send;
    fn receive_replay(
        &self,
        event: FeishuText,
    ) -> impl Future<Output = Result<Received, Fault>> + Send;
    fn click_card(
        &self,
        generation: String,
        click: CardClick,
    ) -> impl Future<Output = Result<Option<RunId>, Fault>> + Send;
    fn inbox(&self, channel: InboxChannel)
    -> impl Future<Output = Result<InboxPage, Fault>> + Send;
    fn inbox_receipt(
        &self,
        channel: InboxChannel,
        id: String,
    ) -> impl Future<Output = Result<Reviewed, Fault>> + Send;
    fn review_message(
        &self,
        cmd: ReviewMessage,
        creation: Option<(ThreadId, Workspace)>,
    ) -> impl Future<Output = Result<Reviewed, Fault>> + Send;
    fn trees(&self) -> impl Future<Output = Result<Vec<ManagedTree>, Fault>> + Send;
    fn cleanup_receipt(
        &self,
        id: String,
        req: Option<CleanupRequest>,
    ) -> impl Future<Output = Result<CleanupRecord, Fault>> + Send;
    fn reserve_cleanup(
        &self,
        work: CleanupWork,
    ) -> impl Future<Output = Result<(CleanupRecord, bool), Fault>> + Send;
    fn change_cleanup(
        &self,
        id: String,
        step: CleanupStep,
    ) -> impl Future<Output = Result<(), Fault>> + Send;
    /// Cancel handoffs and persist stop intent before interrupting local workers.
    fn settle_idle(&self) -> impl Future<Output = Result<(), Fault>> + Send;
    fn quiesce(&self) -> impl Future<Output = Result<(), Fault>> + Send;
    /// The owner is gone. Reconcile only its last durable evidence, never re-dispatch.
    fn worker_lost(
        &self,
        thread: ThreadId,
        run: RunId,
        owner: i64,
    ) -> impl Future<Output = Result<(), Fault>> + Send;
    /// Atomically prevent future acceptance. False means a receipt already exists.
    fn close_request(&self, id: String) -> impl Future<Output = Result<bool, Fault>> + Send;
    fn receipt(
        &self,
        id: String,
        original: Option<Command>,
    ) -> impl Future<Output = Result<Receipt, Fault>> + Send;
    fn accept(
        &self,
        command: Command,
        creation: Option<(ThreadId, Workspace)>,
        codex: bool,
    ) -> impl Future<Output = Result<Accepted, Fault>> + Send;
    fn attachment_target(
        &self,
        thread: ThreadId,
    ) -> impl Future<Output = Result<Option<CodexConfig>, Fault>> + Send;
    fn selected_files(
        &self,
        thread: ThreadId,
        selection: Selection,
    ) -> impl Future<Output = Result<Vec<ProjectFile>, Fault>> + Send;
    fn edit_receipt(
        &self,
        id: String,
        original: Option<EditRequest>,
    ) -> impl Future<Output = Result<EditRecord, Fault>> + Send;
    fn latest_edit(
        &self,
        kind: &'static str,
        thread: ThreadId,
        repository: String,
    ) -> impl Future<Output = Result<Option<EditRecord>, Fault>> + Send;
    fn accept_edit(
        &self,
        work: EditWork,
        codex: bool,
    ) -> impl Future<Output = Result<(EditRecord, bool), Fault>> + Send;
    fn transition_edit(
        &self,
        id: String,
        step: EditStep,
    ) -> impl Future<Output = Result<(), Fault>> + Send;
    fn git_receipt(
        &self,
        id: String,
        original: Option<CommitRequest>,
    ) -> impl Future<Output = Result<CommitRecord, Fault>> + Send;
    fn accept_commit(
        &self,
        work: CommitWork,
        codex: bool,
    ) -> impl Future<Output = Result<(CommitRecord, bool), Fault>> + Send;
    fn transition_commit(
        &self,
        id: String,
        step: CommitStep,
    ) -> impl Future<Output = Result<(), Fault>> + Send;
    fn latest_commit(
        &self,
        thread: ThreadId,
        repository: String,
    ) -> impl Future<Output = Result<Option<CommitRecord>, Fault>> + Send;
    fn commit_range(
        &self,
        thread: ThreadId,
        run: RunId,
        repository: String,
    ) -> impl Future<Output = Result<CommitRange, Fault>> + Send;
    fn workspace(
        &self,
        thread: ThreadId,
    ) -> impl Future<Output = Result<Option<Workspace>, Fault>> + Send;
    fn set_workspace(
        &self,
        work: Work,
        updated: Workspace,
    ) -> impl Future<Output = Result<(), Fault>> + Send;
    fn setup_receipt(
        &self,
        id: String,
        hash: Option<String>,
    ) -> impl Future<Output = Result<Option<i64>, Fault>> + Send;
    fn configure(
        &self,
        id: String,
        hash: String,
        project: String,
        cfg: SetupConfig,
    ) -> impl Future<Output = Result<i64, Fault>> + Send;
    fn setup_for(
        &self,
        project: String,
        source: String,
    ) -> impl Future<Output = Result<Option<SetupConfig>, Fault>> + Send;
    fn project_registered(&self, path: String) -> impl Future<Output = Result<bool, Fault>> + Send;
    fn has_ready(&self, codex: bool) -> impl Future<Output = Result<bool, Fault>> + Send;
    fn claim_next(&self, codex: bool) -> impl Future<Output = Result<Option<Work>, Fault>> + Send;
    /// Recheck ownership and shared writers after the last filesystem check.
    fn before_dispatch(&self, work: Work) -> impl Future<Output = Result<bool, Fault>> + Send;
    fn finish(
        &self,
        work: Work,
        completion: Completion,
    ) -> impl Future<Output = Result<Option<Work>, Fault>> + Send;
    fn advance(&self, work: Work, step: Step) -> impl Future<Output = Result<Work, Fault>> + Send;
    fn fork(&self, point: ForkPoint) -> impl Future<Output = Result<ForkPlan, Fault>> + Send;
    fn handoff(
        &self,
        thread: ThreadId,
        target: CodexConfig,
        fresh: bool,
    ) -> impl Future<Output = Result<HandoffPlan, Fault>> + Send;
    fn snapshot(&self) -> impl Future<Output = Result<Snapshot, Fault>> + Send;
    fn subscribe(&self) -> watch::Receiver<i64>;
}

/// A plan pins an immutable commit. A checkout must be verified before dispatch.
pub trait Git: Send + Sync + 'static {
    fn tree_presence(&self, repo: &GitWorkspace) -> impl Future<Output = String> + Send;
    fn tree_files(
        &self,
        repo: &GitWorkspace,
    ) -> impl Future<Output = Result<TreeFiles, Fault>> + Send;
    fn remove_tree(&self, work: &CleanupWork) -> impl Future<Output = CleanupStep> + Send;
    fn restore_tree(
        &self,
        repo: &GitWorkspace,
        head: &str,
    ) -> impl Future<Output = Result<Checkout, Fault>> + Send;
    /// Local inspection only. The caller must confirm this exact target and commit.
    fn push_target(
        &self,
        repo: &GitWorkspace,
        remote: &str,
        head: &str,
    ) -> impl Future<Output = Result<PushTarget, Fault>> + Send;
    /// A marked request is never retried, including after a lost transport response.
    fn push(&self, work: &EditWork) -> impl Future<Output = EditResult> + Send;
    /// Only a durably marked owner may replace the live index. No implicit retry.
    fn stage(&self, work: &EditWork) -> impl Future<Output = EditResult> + Send;
    fn preview_commit(
        &self,
        thread: &ThreadId,
        repo: &GitWorkspace,
        version: &str,
        message: &str,
    ) -> impl Future<Output = Result<CommitPlan, Fault>> + Send;
    fn build_commit(
        &self,
        work: &CommitWork,
    ) -> impl Future<Output = Result<String, CandidateError>> + Send;
    fn publish_commit(
        &self,
        work: &CommitWork,
        candidate: &str,
    ) -> impl Future<Output = CommitResult> + Send;
    fn post_commit(
        &self,
        work: &CommitWork,
        oid: &str,
    ) -> impl Future<Output = Result<(), CandidateError>> + Send;
    fn repository(&self, source: &Location)
    -> impl Future<Output = Result<Location, Fault>> + Send;
    fn changes(
        &self,
        thread: &ThreadId,
        repo: &GitWorkspace,
        selection: Option<PatchRequest>,
    ) -> impl Future<Output = Result<Changes, Fault>> + Send;
    fn history(
        &self,
        thread: &ThreadId,
        range: &CommitRange,
        selection: Option<PatchRequest>,
    ) -> impl Future<Output = Result<Changes, Fault>> + Send;
    fn sample(
        &self,
        repo: &GitWorkspace,
        before: Option<&Sample>,
    ) -> impl Future<Output = Result<Sample, Fault>> + Send;
    fn commits(
        &self,
        repo: &GitWorkspace,
        before: &GitPoint,
        after: &GitPoint,
    ) -> impl Future<Output = Result<Vec<String>, Fault>> + Send;
    fn checkpoint(
        &self,
        repo: &GitWorkspace,
    ) -> impl Future<Output = Result<(String, String), Fault>> + Send;
    fn verify_commit(
        &self,
        repo: &GitWorkspace,
        commit: &str,
    ) -> impl Future<Output = Result<(), Fault>> + Send;
    fn local_choice(
        &self,
        repo: &GitWorkspace,
        requested: Option<&str>,
        cancel: watch::Receiver<bool>,
    ) -> impl Future<Output = Result<Basis, Fault>> + Send;
    fn plan(
        &self,
        repo: &GitWorkspace,
        requested: Option<&str>,
        cancel: watch::Receiver<bool>,
    ) -> impl Future<Output = Result<Basis, Fault>> + Send;
    fn checkout(
        &self,
        repo: &GitWorkspace,
        cancel: watch::Receiver<bool>,
    ) -> impl Future<Output = Result<Checkout, Fault>> + Send;
    fn verify(&self, repo: &GitWorkspace) -> impl Future<Output = Result<(), Fault>> + Send;
}
pub trait Initializer: Send + Sync + 'static {
    fn copy(
        &self,
        repo: &GitWorkspace,
        path: &str,
        previous: Option<&str>,
    ) -> impl Future<Output = Result<String, Fault>> + Send;
    fn command(
        &self,
        repo: &GitWorkspace,
        cancel: watch::Receiver<bool>,
    ) -> impl Future<Output = SetupResult> + Send;
}
pub trait Reporter: Send + Sync {
    fn record(&self, event: NativeEvent) -> impl Future<Output = Result<Run, Fault>> + Send;
}
/// Native connections belong to one attempt and may never replay an uncertain write.
pub trait Agent: Send + Sync + 'static {
    type Running: Send;
    fn check_model(
        &self,
        config: &CodexConfig,
        model: &str,
        boot: &str,
    ) -> impl Future<Output = Result<(), Fault>> + Send;
    fn discover_models(
        &self,
        instance: &str,
        boot: &str,
    ) -> impl Future<Output = Result<Vec<lumo_domain::DiscoveredModel>, Fault>> + Send;
    fn native_history(
        &self,
        instance: &str,
        boot: &str,
        project: &str,
    ) -> impl Future<Output = Result<NativeList, Fault>> + Send;
    fn codex(&self) -> bool;
    fn check_images(
        &self,
        config: Option<&CodexConfig>,
        boot: &str,
        name: &str,
    ) -> impl Future<Output = Result<(), Fault>> + Send;
    fn recipient(
        &self,
        boot: &str,
        instance: Option<&str>,
    ) -> impl Future<Output = Result<Recipient, Fault>> + Send;
    fn prepare(
        &self,
        work: &Work,
        reporter: &impl Reporter,
        cancel: watch::Receiver<bool>,
    ) -> impl Future<Output = Result<Self::Running, Completion>> + Send;
    /// Close a prepared attempt without another dispatch. Report surviving writers.
    fn close(
        &self,
        running: Self::Running,
        outcome: Outcome,
    ) -> impl Future<Output = Completion> + Send;
    fn verify_recipient(
        &self,
        session: &mut Self::Running,
    ) -> impl Future<Output = Result<(), Outcome>> + Send;
    fn start(
        &self,
        session: &mut Self::Running,
        work: &Work,
        attachments: Vec<AttachmentInput>,
    ) -> impl Future<Output = Result<Dispatch, Outcome>> + Send;
    fn finish(
        &self,
        running: Self::Running,
        cancel: watch::Receiver<bool>,
        replies: tokio::sync::mpsc::Receiver<Signal>,
        reporter: impl Reporter,
    ) -> impl Future<Output = Completion> + Send;
}
