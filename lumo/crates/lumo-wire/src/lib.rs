//! Public HTTP types. Database records and access credentials stay server-side.
use serde::{Deserialize, Serialize};

macro_rules! message {
    ($name:ident { $($(#[$attr:meta])* $field:ident: $ty:ty),* $(,)? }) => {
        #[derive(Debug, Serialize, Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        #[cfg_attr(feature="schemars", derive(schemars::JsonSchema))]
        pub struct $name { $($(#[$attr])* pub $field: $ty),* }
    };
}

/// Private local startup channel only. Never log pairing material.
#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DesktopHost {
    pub protocol: u16,
    pub server_id: String,
    pub epoch: String,
    pub boot_id: String,
    pub port: u16,
    pub managed: bool,
    pub mode: String,
    pub terminal: bool,
    pub code: Option<String>,
}

message!(TreeQuery {
    server_id: String,
    epoch: String,
    boot_id: String
});
message!(TreeMember {
    thread_id: String,
    settled: bool,
    last_activity: String,
    blocked: bool
});
message!(TreeEntry {generation:Option<String>,project:String,thread_id:String,repository:String,path:String,branch:String,actual_branch:String,head:String,bytes:String,users:Vec<TreeMember>,changes:Vec<String>,ignored:Vec<String>,blockers:Vec<String>,confirmation:Option<String>,state:String,last_request:Option<String>});
message!(TreeList {server_id:String,epoch:String,boot_id:String,entries:Vec<TreeEntry>});
message!(ConfirmCleanup {
    server_id: String,
    epoch: String,
    boot_id: String,
    request_id: String,
    thread_id: String,
    repository: String,
    path: String,
    branch: String,
    head: String,
    confirmation: String
});
message!(CleanupReceipt {
    request_id: String,
    thread_id: String,
    repository: String,
    path: String,
    branch: String,
    head: String,
    state: String,
    detail: String
});
message!(TerminalCommand {server_id:String,epoch:String,boot_id:String,request_id:String,thread_id:String,repository:Option<String>,path:String});
message!(TerminalView {id:String,boot_id:String,thread_id:String,repository:Option<String>,path:String,state:String});
message!(LastTerminal {record:Option<TerminalView>});
message!(AttachTerminal {
    server_id: String,
    epoch: String,
    boot_id: String,
    id: String,
    thread_id: String,
    csrf: String,
    sequence: String,
    takeover: bool,
    reset: bool
});
message!(CloseRequest {
    server_id: String,
    epoch: String,
    boot_id: String,
    request_id: String
});
message!(RequestStatus {
    request_id: String,
    closed: bool
});
message!(RecipientView {fingerprint:String, label:String, boot:Option<String>});
message!(Pair { code: String });
message!(Hello { protocol: u16, server_id: String, epoch: String, boot_id: String, csrf: String, capabilities: Vec<String> });
message!(CodexDefaults {
    project: String,
    version: String,
    model: String,
    supervised: bool,
    prefer_queue: bool
});
message!(DefaultsList {entries:Vec<CodexDefaults>});
message!(SaveDefaults {
    server_id: String,
    epoch: String,
    boot_id: String,
    request_id: String,
    config: CodexDefaults
});
message!(HandoffPreview{#[serde(skip_serializing_if="Option::is_none")] imports:Option<ImportCounts>,#[serde(skip_serializing_if="Option::is_none")] objective:Option<String>, thread_id:String,preview:String,recipient:RecipientView,history:String,included:Vec<String>,omitted:String,authorized:bool,resume:bool });
message!(HandoffGrant {
    instance: String,
    model: String,
    supervised: bool,
    fingerprint: String,
    current: bool
});
message!(HandoffView{#[serde(skip_serializing_if="Option::is_none")] imports:Option<ImportCounts>,from:String,to:String,included:Vec<String>,omitted:String,resume:bool,delivered:bool});
message!(AgentList {items:Vec<AgentProfile>});
message!(ModelQuery {
    server_id: String,
    epoch: String,
    boot_id: String,
    instance: String
});
message!(DiscoveredModel {id:String,name:String,thinking:Vec<String>});
message!(ModelList {instance:String,models:Vec<DiscoveredModel>});
message!(AgentProfile {id:String,driver:String,models:Vec<String>});
message!(Settings { version: String, projects: Vec<String>, platform: String, home: String, codex: AgentStatus,instance:Option<CodexInstance> });
message!(CodexInstance{version:String,models:Vec<String>,default_model:Option<String>});
message!(SetupConfigView {version:String,copy_files:Vec<String>,setup_command:String});
message!(SaveSetup {
    server_id: String,
    epoch: String,
    boot_id: String,
    request_id: String,
    project: String,
    source: String,
    config: SetupConfigView
});
message!(SetupReceipt {
    request_id: String,
    version: String
});
message!(SetupView {
    version: String,
    token: String,
    state: String,
    copied: String,
    total: String,
    message: String,
    actionable: bool
});
message!(RepositoryList {paths:Vec<String>});
message!(PreviewPush {
    server_id: String,
    epoch: String,
    boot_id: String,
    thread_id: String,
    repository: String,
    remote: String
});
message!(PushPreview {
    thread_id: String,
    repository: String,
    branch: String,
    head: String,
    remote: String,
    endpoint: String,
    identity: String,
    confirmation: String
});
message!(ConfirmPush {
    server_id: String,
    epoch: String,
    boot_id: String,
    request_id: String,
    plan: PushPreview
});
message!(PushReceipt {
    request_id: String,
    plan: PushPreview,
    state: String,
    code: String,
    detail: String
});
message!(LastPush {record:Option<PushReceipt>});
message!(StageChange {
    server_id: String,
    epoch: String,
    boot_id: String,
    request_id: String,
    thread_id: String,
    repository: String,
    version: String,
    branch: String,
    head: String,
    key: String,
    unstage: bool
});
message!(StageReceipt {
    #[serde(skip_serializing_if="Option::is_none")] code:Option<String>,
    request_id: String,
    thread_id: String,
    repository: String,
    version: String,
    branch: String,
    head: String,
    key: String,
    unstage: bool,
    path: String,
    state: String,
    detail: String
});
message!(LastStage {record:Option<StageReceipt>});
message!(PreviewCommit {
    server_id: String,
    epoch: String,
    boot_id: String,
    thread_id: String,
    repository: String,
    version: String,
    message: String
});
message!(ConfirmCommit {
    server_id: String,
    epoch: String,
    boot_id: String,
    request_id: String,
    plan: CommitPreview
});
message!(CommitPreview {
    thread_id: String,
    repository: String,
    version: String,
    branch: String,
    parent: String,
    tree: String,
    message: String,
    sign: bool,
    confirmation: String
});
message!(CommitReceipt {request_id:String,plan:CommitPreview,state:String,candidate:Option<String>,oid:Option<String>,detail:String});
message!(LastCommit {record:Option<CommitReceipt>});
message!(ReadChanges {server_id:String,epoch:String,boot_id:String,thread_id:String,repository:String,run_id:Option<String>,selection:Option<PatchSelection>});
message!(PatchWindow {page:String,digest:Option<String>});
message!(PatchPage {
    page: String,
    pages: String,
    first_row: String,
    last_row: String,
    total_rows: String,
    bytes: String
});
message!(PatchSelection {
    window: Option<PatchWindow>,
    version: String,
    key: String
});
message!(ChangedLines {
    row: String,
    old: bool,
    start: String,
    end: String
});
message!(GitChanges {#[serde(skip_serializing_if="Option::is_none")] window:Option<PatchPage>,lines:Vec<ChangedLines>,digest:Option<String>,branch:Option<String>,head:String,version:String,entries:Vec<GitEntry>,patch:Option<String>,limited:Option<String>});
message!(GitEntry {key:String,layer:GitLayer,path:String,previous:Option<String>,status:String,submodule:bool});
#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub enum GitLayer {
    Index,
    Worktree,
    Untracked,
    Conflict,
    Committed,
}
message!(ReadFiles {
    server_id: String, epoch: String, boot_id: String, thread_id: String,
    repository: Option<String>, original: bool, path: String, offset: String, version: Option<String>,
    compare: Option<ProjectFile>
});
message!(FileEntry {
    name: String,
    directory: bool,
    available: bool,
    version: String
});
message!(SkillQuery { server_id:String,epoch:String,boot_id:String,thread_id:String,key:Option<String> });
message!(SkillEntry {
    key: String,
    source: String,
    name: String,
    description: String
});
message!(SkillCatalog {items:Vec<SkillEntry>,warnings:Vec<String>,file:Option<ProjectFile>});
message!(SkillRef {
    selection: String,
    key: String,
    instance: String,
    source: String,
    name: String
});
message!(AttachmentMeta {
    #[serde(default,skip_serializing_if="Option::is_none")]
    skill:Option<SkillRef>,
    mime: String,
    size: String
});
message!(AttachmentPreview {
    server_id: String,
    epoch: String,
    boot_id: String,
    thread_id: String,
    file: ProjectFile
});
message!(UploadAttachment {
    server_id: String,
    epoch: String,
    boot_id: String,
    thread_id: String,
    name: String,
    size: String,
    digest: String
});
message!(ProjectFile {#[serde(default,skip_serializing_if="Option::is_none")] attachment:Option<AttachmentMeta>,#[serde(default,skip_serializing_if="Option::is_none")] repository:Option<String>, path:String, original:bool,version:String,digest:String,#[serde(default,skip_serializing_if="Option::is_none")] diff:Option<DiffRange>});
message!(DiffRange {key:String,head:String,previous:Option<String>,staged:bool,old:bool,start:String,end:String});
message!(FileDifference {
    line: String,
    original: String,
    current: String
});
message!(FilePage {
    difference:Option<FileDifference>,
    digest: Option<String>,
    version:String, directory:bool, entries:Vec<FileEntry>, omitted:bool,
    text:Option<String>, bytes:String, next:Option<String>, long_line:bool
});
message!(Directories { path: String, parent: Option<String>, entries: Vec<String>, truncated: bool });
message!(AddProject {
    request_id: String,
    server_id: String,
    epoch: String,
    expected_version: String,
    path: String
});
message!(Receipt {
    request_id: String,
    version: String,
    path: String
});
message!(TaskCommand {
 #[serde(default,skip_serializing_if="Option::is_none")] goal_version:Option<String>,
    request_id: String,
    server_id: String,
    epoch: String,
    boot_id: String,
    action: TaskAction
});
#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum TaskAction {
    ImportHistory {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fill_thread: Option<String>,
        project: String,
        instance: String,
        session: String,
        model: String,
        preview: String,
    },
    Fork {
        source: String,
        anchor: String,
        side: bool,
        preview: String,
        prompt: Option<String>,
    },
    CreateGit {
        #[serde(skip_serializing_if = "Option::is_none")]
        instance: Option<String>,
        project: String,
        model: Option<String>,
        supervised: bool,
        base: Option<String>,
        share: Option<String>,
        repositories: Option<Vec<String>>,
    },
    Control {
        thread_id: String,
        boundary: String,
        operation: QueueOperation,
    },
    CreateCodex {
        #[serde(skip_serializing_if = "Option::is_none")]
        instance: Option<String>,
        project: Option<String>,
        model: String,
        supervised: bool,
    },
    Approve {
        thread_id: String,
        run_id: String,
        target: String,
        key: String,
        allow: bool,
    },
    Answer {
        thread_id: String,
        run_id: String,
        target: String,
        key: String,
        answers: Vec<String>,
    },
    Create {
        project: Option<String>,
    },
    Send {
        thread_id: String,
        version: String,
        boundary: String,
        prompt: String,
        files: Option<Vec<ProjectFile>>,
    },
    Stop {
        thread_id: String,
        version: String,
        boundary: String,
        run_id: String,
        target: String,
    },
}
message!(ItemRef {
    id: String,
    version: String,
    queue_version: String
});
message!(RunRef {
    run_id: String,
    target: String,
    version: String
});
#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum QueueOperation {
    ChangeModel {
        version: String,
        queue_version: String,
        model: String,
    },
    Goal {
        version: String,
        objective: Option<String>,
    },
    Compact {
        version: String,
    },
    Rewind {
        run_id: String,
        version: String,
        queue_version: String,
    },
    Handoff {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        files: Option<Vec<ProjectFile>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        confirm_files: Option<bool>,
        instance: Option<String>,
        model: String,
        supervised: bool,
        fingerprint: String,
        boot: Option<String>,
        preview: String,
        authorize: bool,
        fresh: bool,
        prompt: String,
    },
    RevokeHandoff {
        instance: String,
        version: String,
    },
    Organize {
        revision: String,
        field: String,
        value: String,
    },
    Settle {
        version: String,
        queue_version: String,
        revision: String,
    },
    ConfirmRecipient {
        fingerprint: String,
        boot: Option<String>,
        version: String,
        queue_version: String,
    },
    Enqueue {
        prompt: String,
        files: Option<Vec<ProjectFile>>,
    },
    Edit {
        with_attachments: Option<bool>,
        with_diff: Option<bool>,
        item: ItemRef,
        prompt: String,
        files: Option<Vec<ProjectFile>>,
    },
    Remove {
        item: ItemRef,
    },
    Move {
        item: ItemRef,
        position: String,
    },
    StartOne {
        item: ItemRef,
    },
    Pause {
        queue_version: String,
    },
    Release {
        queue_version: String,
    },
    CancelPending {
        id: String,
        queue_version: String,
    },
    Take {
        with_attachments: Option<bool>,
        with_diff: Option<bool>,
        with_files: Option<bool>,
        id: String,
        queue_version: String,
    },
    Setup {
        token: String,
        version: String,
        skip: bool,
    },
    RetryPreparation {
        run_id: String,
        version: String,
        queue_version: String,
        local: Option<String>,
    },
    Resume {
        run_id: String,
        version: String,
    },
    Steer {
        run_id: String,
        target: String,
        prompt: String,
    },
    StopAndSend {
        files: Option<Vec<ProjectFile>>,
        run: RunRef,
        prompt: String,
    },
    StopAndStart {
        run: RunRef,
        item: ItemRef,
    },
}
message!(DraftScope {instance:Option<String>,model:Option<String>,history:String,goal:String});
message!(TaskReceipt {#[serde(skip_serializing_if="Option::is_none")] draft_scope:Option<DraftScope>,request_id:String,thread_id:String,run_id:Option<String>,cursor:String,item_id:Option<String>,draft:Option<String>,#[serde(skip_serializing_if="Option::is_none")] files:Option<Vec<ProjectFile>>});
message!(ConnectionControl {
    server_id: String,
    epoch: String,
    boot_id: String,
    request_id: String,
    version: String,
    operation: String,
    app_id: String,
    tenant: String,
    bot: String,
    confirmed: bool
});
message!(ObservedText {message_id:String,actor:String,chat:String,group:bool,topic:Option<String>,text:String,created:String,received:String});
message!(FeishuConnection {server_id:String,epoch:String,boot_id:String,version:String,app_id:String,tenant:String,bot:String,state:String,issue:Option<String>,retries:u32,duplicates:u32,conflicts:u32,ignored:u32,total:u32,recent:Vec<ObservedText>});
message!(ReplayDirect {scope:String,app_id:String,tenant:String,chat:String,actor:String,binding:String,selected:Option<String>,sessions:Vec<String>,ticket:Option<String>,expires:Option<String>});
message!(ReplayLinks {server_id:String,epoch:String,boot_id:String,version:String,active:Option<String>,chats:Vec<ReplayDirect>});
message!(UpdateReplayLink {server_id:String,epoch:String,boot_id:String,request_id:String,version:String,previous:Option<String>,scope:String,binding:String,operation:String,ticket:Option<String>,code:Option<String>,thread_id:Option<String>});
message!(ReplayLinkReceipt {
    request_id: String,
    version: String,
    scope: String,
    operation: String
});
message!(ReplyReports {server_id:String,epoch:String,boot_id:String,version:String,items:Vec<ReplyReport>});
message!(ReplyReport {id:String,message_id:String,chat:String,topic:Option<String>,thread_id:String,run_id:String,state:String,remote:Option<String>});
message!(ReplayItem {#[serde(skip_serializing_if="Option::is_none")] card:Option<bool>,#[serde(skip_serializing_if="Option::is_none")] reply:Option<bool>,#[serde(skip_serializing_if="Option::is_none")] revoked:Option<bool>,id:String,scope:String,app_id:String,tenant:String,message_id:String,chat:String,actor:String,group:bool,topic:Option<String>,created:String,text:String,thread_id:Option<String>,version:String,boundary:String,queue_version:String,paused:bool,blocked:bool});
message!(LiveInbox {server_id:String,epoch:String,boot_id:String,connection_version:String,active:bool,pending:u32,items:Vec<ReplayItem>});
message!(ReplayInbox {#[serde(skip_serializing_if="Option::is_none")] batch:Option<String>,server_id:String,epoch:String,boot_id:String,state:String,pending:u32,stored:u32,duplicates:u32,ignored:u32,conflicts:u32,items:Vec<ReplayItem>});
message!(ReviewReplay {#[serde(skip_serializing_if="Option::is_none")] connection_version:Option<String>,server_id:String,epoch:String,boot_id:String,request_id:String,id:String,thread_id:Option<String>,version:String,boundary:String,queue_version:String,decision:String});
message!(RestartReplay {
    server_id: String,
    epoch: String,
    boot_id: String,
    request_id: String,
    batch: String
});
message!(ReplayStarted {
    request_id: String,
    batch: String
});
message!(ReplayReceipt {request_id:String,id:String,thread_id:Option<String>,enqueued:bool});
message!(Board {server_id:String,epoch:String,boot_id:String,cursor:String,threads:Vec<ThreadView>});
message!(SettlementView {revision:String,last_activity:String,settled_at:Option<String>,blocked:bool});
message!(LibraryView {
    title: String,
    pinned: bool,
    archived: bool,
    revision: String
});
message!(HistoryView {
    version: String,
    needs_session: bool
});
message!(ForkView{#[serde(skip_serializing_if="Option::is_none")] imports:Option<ImportCounts>,source:String,anchor:String,side:bool,history_version:String,captured:String,partial:bool,included:Vec<String>,omitted:String});
message!(ForkPreview{#[serde(skip_serializing_if="Option::is_none")] imports:Option<ImportCounts>,preview:String,history:String,source:String,anchor:String,side:bool,partial:bool,captured:String,included:Vec<String>,omitted:String});
message!(GoalView{version:String,objective:Option<String>});
message!(NativeMessage {
    role: String,
    text: String
});
message!(ImportedHistory {instance:String,session:String,directory:String,title:String,timestamp:String,messages:Vec<NativeMessage>,missing:Vec<String>,resumable:bool});
message!(NativeEntry {instance:String,session:String,directory:String,title:String,timestamp:String,messages:Vec<NativeMessage>,missing:Vec<String>,resumable:bool,preview:String,thread_id:Option<String>});
message!(ImportCounts {
    included: String,
    omitted: String
});
message!(NativeQuery {
    server_id: String,
    epoch: String,
    boot_id: String,
    instance: String,
    project: String
});
message!(NativeList{items:Vec<NativeEntry>,warnings:Vec<String>});
message!(ThreadView {#[serde(skip_serializing_if="Option::is_none")] imported:Option<ImportedHistory>,#[serde(skip_serializing_if="Option::is_none")] goal:Option<GoalView>,#[serde(skip_serializing_if="Option::is_none")] can_compact:Option<bool>,#[serde(skip_serializing_if="Option::is_none")] fork:Option<ForkView>,#[serde(skip_serializing_if="Option::is_none")] history:Option<HistoryView>,#[serde(skip_serializing_if="Option::is_none")] grants:Option<Vec<HandoffGrant>>,#[serde(skip_serializing_if="Option::is_none")] instance:Option<String>,#[serde(skip_serializing_if="Option::is_none")] library:Option<LibraryView>,#[serde(skip_serializing_if="Option::is_none")] live_scope:Option<String>,#[serde(skip_serializing_if="Option::is_none")] replay_scope:Option<String>,#[serde(skip_serializing_if="Option::is_none")] settlement:Option<SettlementView>,#[serde(skip_serializing_if="Option::is_none")] recipient:Option<String>,#[serde(skip_serializing_if="Option::is_none")] confirmed:Option<bool>,id:String,project:Option<String>,workspace:String,workspace_restricted:bool,shared_from:Option<String>,requested_base:Option<String>,repositories:Vec<RepositoryView>,version:String,boundary:String,runs:Vec<RunView>,model:Option<String>,supervised:bool,queue:QueueView});
message!(RepositoryView {source:String,#[serde(skip_serializing_if="Option::is_none")] removed_head:Option<String>,#[serde(skip_serializing_if = "Option::is_none")] checked_out:Option<bool>,setup:Option<SetupView>,path:String,branch:String,base:Option<String>,origin:Option<String>,comparison:Option<String>,omitted:Vec<String>,failure:Option<String>,local_commit:Option<String>,local_origin:Option<String>,ready:bool});
message!(QueueView{version:String,paused:Option<String>,items:Vec<QueueItem>,pending:Option<QueueItem>,drafts:Vec<QueueItem>});
message!(QueueItem {#[serde(skip_serializing_if="Option::is_none")] objective:Option<String>,
    #[serde(skip_serializing_if="Option::is_none")] files:Option<Vec<ProjectFile>>,
    id: String,
    version: String,
    prompt: String,
    frozen: bool
});
message!(SteerView {
    id: String,
    prompt: String,
    status: String
});
message!(QuestionView{text:String,options:Vec<String>,custom:bool});
message!(RequestView{key:String,title:String,detail:String,questions:Vec<QuestionView>});
message!(CommandEvidence {tool:String,command:String,cwd:String,status:String,exit_code:Option<String>,duration_ms:Option<String>});
message!(RoundPoint {branch:Option<String>,head:String,index:String,dirty:bool,tree:Option<String>});
message!(NetChange {
    path: String,
    status: String
});
message!(RoundView {repository:String,before:Option<RoundPoint>,after:Option<RoundPoint>,commits:Option<Vec<String>>,net:Option<Vec<NetChange>>,net_count:Option<String>});
#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub enum DecisionChoice {
    Allowed,
    Denied,
    Answered,
    Unrecorded,
}
#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub enum DecisionDelivery {
    Decided,
    Claimed,
    Sending,
    Unconfirmed,
    Resolved,
    Expired,
    Closed,
}
message!(DecisionEvidence {
    key: String,
    title: String,
    decision: DecisionChoice,
    delivery: DecisionDelivery
});
message!(UsageView {total:Option<String>,last:Option<String>,input:Option<String>,output:Option<String>,window:Option<String>});
message!(CompactView {state:String,before:Option<String>,estimated_after:Option<String>});
message!(ContextView {used:Option<String>,window:Option<String>,manual:bool,scheduled:bool,events:Vec<CompactView>});
message!(RunView {#[serde(skip_serializing_if="Option::is_none")] objective:Option<String>,
    #[serde(skip_serializing_if="Option::is_none")] context:Option<ContextView>,
    #[serde(skip_serializing_if="Option::is_none")] rewindable:Option<bool>,
    #[serde(skip_serializing_if="Option::is_none")] handoff:Option<HandoffView>,
    #[serde(skip_serializing_if="Option::is_none")] usage:Option<UsageView>,
    #[serde(skip_serializing_if="Option::is_none")] decisions:Option<Vec<DecisionEvidence>>,
    #[serde(skip_serializing_if="Option::is_none")] rounds:Option<Vec<RoundView>>,
    #[serde(skip_serializing_if="Option::is_none")] commands:Option<Vec<CommandEvidence>>,
    #[serde(skip_serializing_if="Option::is_none")] files:Option<Vec<ProjectFile>>,
    id: String,
    phase: RunPhase,
    resumable:bool,setup_busy:bool,setup_action:bool,repair_only:bool,preparation_input:bool,retryable:bool,steerable:bool,terminal:Option<RunPhase>,steers:Vec<SteerView>,queued:bool,
    target: String,
    prompt: String,
    output: String,tools:Vec<String>, requests:Vec<RequestView>, native_thread:Option<String>,native_turn:Option<String>
});
#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub enum RunPhase {
    Preparing,
    Prepared,
    Claimed,
    Marked,
    Running,
    Stopping,
    Stopped,
    Completed,
    Failed,
    Interrupted,
    Unknown,
}
message!(Watch {
    server_id: String,
    epoch: String,
    boot_id: String
});
message!(Ack {
    cursor: String,
    part: String
});
message!(SnapshotPart {
    cursor: String,
    part: String,
    last: bool,
    data: String
});
message!(Problem {
    code: String,
    message: String
});

#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub enum AgentStatus {
    Missing,
    Disabled,
    Unavailable,
    SignedOut,
    Ready,
}

#[test]
fn ambiguous_commands_are_rejected() {
    for input in [
        r#"{}"#,
        r#"{"code":null}"#,
        r#"{"code":"a","code":"b"}"#,
        r#"{"code":"a","other":1}"#,
    ] {
        assert!(serde_json::from_str::<Pair>(input).is_err());
    }
}
