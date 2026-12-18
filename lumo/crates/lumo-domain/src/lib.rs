//! Main-line state shared by the application, executor and persistence adapters.
mod feishu;
pub use feishu::*;
mod changes;
mod cleanup;
pub use cleanup::*;
mod commit;
mod stage;
pub use commit::*;
pub use stage::*;
mod round;
pub use changes::*;
pub use round::*;
mod context;
pub use context::*;
mod fork;
pub use fork::*;
mod imports;
pub use imports::*;
mod handoff;
pub use handoff::*;
mod native;
mod queue;
mod setup;
pub use native::*;
pub use queue::*;
use serde::{Deserialize, Serialize};
pub use setup::*;
use std::path::{Path, PathBuf};
use uuid::Uuid;

macro_rules! id {
    ($name:ident) => {
        #[derive(Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
        pub struct $name(pub String);
        impl $name {
            pub fn fresh() -> Self {
                Self(Uuid::new_v4().to_string())
            }
        }
    };
}
id!(ThreadId);
id!(RunId);
id!(AttemptId);
id!(EffectId);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Command {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal_version: Option<i64>,
    pub id: String,
    pub boot: String,
    pub action: Action,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Action {
    ImportHistory(Box<ImportRequest>),
    Fork(ForkRequest),
    CreateGit {
        project: String,
        config: Option<CodexConfig>,
        base: Option<String>,
        share: Option<ThreadId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repositories: Option<Vec<String>>,
    },
    Control {
        thread: ThreadId,
        boundary: i64,
        operation: Operation,
    },
    CreateCodex {
        project: Option<String>,
        config: CodexConfig,
    },
    Decide {
        thread: ThreadId,
        run: RunId,
        target: String,
        key: String,
        decision: Decision,
    },
    Create {
        project: Option<String>,
    },
    Send {
        thread: ThreadId,
        version: i64,
        boundary: i64,
        prompt: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        files: Vec<ProjectFile>,
    },
    Stop {
        thread: ThreadId,
        version: i64,
        boundary: i64,
        run: RunId,
        target: String,
    },
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DraftScope {
    pub instance: Option<String>,
    pub model: Option<String>,
    pub history: i64,
    pub goal: i64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Receipt {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft_scope: Option<DraftScope>,
    pub request: String,
    pub thread: ThreadId,
    pub run: Option<RunId>,
    pub cursor: i64,
    #[serde(default)]
    pub item: Option<String>,
    #[serde(default)]
    pub draft: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<ProjectFile>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Location {
    pub path: PathBuf,
    pub device: u64,
    pub inode: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Basis {
    pub commit: String,
    pub origin: String,
    pub comparison: String,
    pub omitted: Vec<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checkout {
    pub directory: Location,
    pub git_dir: Location,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitWorkspace {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed_head: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generation: Option<String>,
    pub source: Location,
    pub repository: Location,
    pub path: PathBuf,
    pub branch: String,
    pub base: Option<Basis>,
    pub checkout: Option<Checkout>,
    pub failure: Option<String>,
    #[serde(default)]
    pub local_choice: Option<Basis>,
    #[serde(default)]
    pub setup: Option<Setup>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitProject {
    pub source: Location,
    pub requested: Option<String>,
    pub shared: Option<ThreadId>,
    pub repositories: Vec<GitWorkspace>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workspace {
    pub path: PathBuf,
    pub device: u64,
    pub inode: u64,
    #[serde(default)]
    pub git: Option<GitProject>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalRequest {
    pub id: String,
    pub thread: ThreadId,
    pub boot: String,
    pub repository: Option<String>,
    pub path: String,
}
#[derive(Clone, Debug)]
pub struct TerminalRecord {
    pub request: TerminalRequest,
    pub state: String,
}
impl Workspace {
    pub fn project_path(&self) -> &Path {
        self.git.as_ref().map_or(&self.path, |git| &git.source.path)
    }
}
#[derive(Debug, Clone)]
pub struct Settlement {
    pub revision: i64,
    pub last_ms: i64,
    pub settled_ms: Option<i64>,
    pub blocked: bool,
}
#[derive(Debug, Clone)]
pub struct Thread {
    pub imported: Option<ImportedHistory>,
    pub objective: Option<String>,
    pub goal_version: i64,
    pub can_compact: bool,
    pub fork: Option<ForkOrigin>,
    pub history_version: i64,
    pub needs_session: bool,
    pub grants: Vec<CodexConfig>,
    pub title: String,
    pub pinned: bool,
    pub archived: bool,
    pub library_version: i64,
    pub replay_scope: Option<String>,
    pub live_scope: Option<String>,
    pub settlement: Settlement,
    pub id: ThreadId,
    pub project: Option<String>,
    pub workspace: Workspace,
    pub workspace_restricted: bool,
    pub codex: Option<CodexConfig>,
    pub boundary: i64,
    pub version: i64,
    pub runs: Vec<Run>,
    pub queue: Queue,
}
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub cursor: i64,
    pub threads: Vec<Thread>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Run {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub objective: Option<String>,
    #[serde(default)]
    pub context: Context,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff: Option<HandoffRecord>,
    pub id: RunId,
    pub boot: String,
    pub prep: String,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<ProjectFile>,
    pub phase: Phase,
    pub attempt: Option<AttemptId>,
    pub effect: Option<EffectId>,
    pub output: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<TokenUsage>,
    #[serde(default)]
    pub native: Option<Session>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opening: Option<Opening>,
    #[serde(default)]
    pub tools: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commands: Vec<CommandEvidence>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rounds: Vec<Round>,
    #[serde(default)]
    pub requests: Vec<Request>,
    #[serde(default)]
    pub interrupt_sent: bool,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub delivered: bool,
    /// The protocol result is independent of a writer that may still be active.
    #[serde(default)]
    pub writers_uncertain: bool,
    #[serde(default)]
    pub owner: i64,
    #[serde(default)]
    pub resume_from: Option<i64>,
    #[serde(default)]
    pub repair_only: bool,
    #[serde(default)]
    pub setup_decision: Option<SetupDecision>,
    #[serde(default)]
    pub setup_busy: bool,
    #[serde(default)]
    pub checkout_busy: bool,
    #[serde(default)]
    pub local_commit: Option<String>,
    #[serde(default)]
    pub retry_item_version: Option<i64>,
    #[serde(default)]
    pub baseline: Option<String>,
    #[serde(default)]
    pub steers: Vec<Steer>,
    #[serde(default)]
    pub terminal: Option<Phase>,
    #[serde(skip)]
    pub resumable: bool,
    #[serde(skip)]
    pub retryable: bool,
    #[serde(default)]
    pub preparation_input: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Phase {
    Preparing,
    Prepared,
    Claimed,
    Marked,
    Running,
    Stopping,
    Completed,
    Stopped,
    Failed,
    Interrupted,
    Unknown,
}
#[derive(Debug)]
pub enum Step {
    Observe(String),
    SetupBusy(bool),
    CheckoutBusy(bool),
    Native(NativeEvent),
    Claim,
    Mark(Vec<Round>),
    Started,
    Stop,
    Finish(Outcome),
    Recover,
    RecoverUnsent,
    RecoverUncertain,
}
#[derive(Debug, Clone)]
pub struct Completion {
    pub checkpoint: Option<Box<SessionFile>>,
    pub outcome: Outcome,
    pub writers_uncertain: bool,
}
impl From<Outcome> for Completion {
    fn from(outcome: Outcome) -> Self {
        Self {
            outcome,
            checkpoint: None,
            writers_uncertain: false,
        }
    }
}
#[derive(Debug, Clone)]
pub enum Outcome {
    Prepared,
    Success(String),
    Stopped,
    Failed(String),
    Unknown,
}
#[derive(thiserror::Error, Debug, PartialEq, Eq)]
pub enum Fault {
    #[error("主机已重启或对话已变化，请核对最新状态")]
    Stale,
    #[error("请先处理运行、等待队列、终端或待核实的写入，再结项")]
    SettlementBlocked,
    #[error("当前对话有未结束的任务")]
    Busy,
    #[error("工作区仍有未核实的占用，已暂停派发")]
    Restricted,
    #[error("原任务的执行结果待核实，已暂停此对话")]
    Unresolved,
    #[error("同一请求编号不能用于其他内容")]
    Reused,
    #[error("原请求未受理且已关闭，请核对当前目标后重新操作")]
    Closed,
    #[error("找不到原目标")]
    Missing,
    #[error("无法确认 Git 仓库，请核对 Git 安装、目录权限和仓库范围")]
    Git,
    #[error("Git 工作树准备失败：{0}")]
    GitPreparation(String),
    #[error("{0}")]
    Commit(String),
    #[error("目录已变化或无法核实，请重新选择")]
    Workspace,
    #[error("暂时无法读写任务记录")]
    Storage,
    #[error("当前实例与对话不匹配或模型不可用，请核对主机设置")]
    Instance,
    #[error("项目文件 {0} 与预览不符或无法读取，请重新选择或移除引用")]
    FileChanged(String),
    #[error("附件 {0}")]
    Attachment(String),
    #[error("初始化设置已变化，请重新读取")]
    SetupVersion,
    #[error("附件传输繁忙，请稍后重试")]
    TransferBusy,
    #[error("终端正在使用、未核实退出或达到主机上限，请检查终端状态")]
    TerminalBusy,
    #[error("当前会话未确认支持手动压缩，请先核对实例和会话状态")]
    CompactUnsupported,
    #[error("任务输入无效")]
    Invalid,
}
impl Phase {
    pub fn active(self) -> bool {
        matches!(
            self,
            Self::Preparing | Self::Claimed | Self::Marked | Self::Running | Self::Stopping
        )
    }
    pub fn blocks(self) -> bool {
        self.active() || self == Self::Unknown
    }
}
impl Run {
    pub fn new(boot: String, prompt: String) -> Self {
        Self {
            objective: None,
            context: Context::default(),
            handoff: None,
            id: RunId::fresh(),
            boot,
            prep: Uuid::new_v4().to_string(),
            prompt,
            files: vec![],
            phase: Phase::Preparing,
            attempt: None,
            effect: None,
            output: String::new(),
            usage: None,
            native: None,
            opening: None,
            tools: vec![],
            commands: vec![],
            rounds: vec![],
            requests: vec![],
            interrupt_sent: false,
            source: None,
            delivered: false,
            writers_uncertain: false,
            owner: 0,
            resume_from: None,
            repair_only: false,
            setup_decision: None,
            setup_busy: false,
            checkout_busy: false,
            local_commit: None,
            retry_item_version: None,
            baseline: None,
            steers: vec![],
            terminal: None,
            resumable: false,
            retryable: false,
            preparation_input: false,
        }
    }
    pub fn target(&self) -> &str {
        self.attempt.as_ref().map_or(&self.prep, |id| &id.0)
    }
    pub fn advance(&mut self, step: Step) -> Result<(), Fault> {
        use Phase::*;
        if matches!(step, Step::Stop) {
            self.context.scheduled = None;
        }
        if let Step::Native(event) = step {
            return self.native_event(event);
        }
        let opening = self
            .opening
            .as_ref()
            .is_some_and(|op| op.state == OpeningState::Marked);
        self.phase = match (self.phase, step) {
            (Claimed, Step::Stop) if self.opening.is_some() => Stopping,
            (Stopping, Step::RecoverUncertain) => {
                self.writers_uncertain = true;
                Unknown
            }
            (Stopping | Unknown, Step::RecoverUnsent)
                if self.opening.is_some()
                    && !self.delivered
                    && self.native.is_none()
                    && self.terminal.is_none() =>
            {
                if opening {
                    self.opening.as_mut().ok_or(Fault::Stale)?.state = OpeningState::Unknown;
                }
                self.writers_uncertain = true;
                self.preparation_input = true;
                self.output = "停止期间主机中断，输入未派发。请核实后台进程和工作区。".into();
                Interrupted
            }
            (Claimed, Step::Recover) if !opening && self.opening.is_some() => {
                self.writers_uncertain = true;
                Interrupted
            }
            (Claimed | Stopping, Step::Recover | Step::Finish(_)) if opening => {
                self.opening.as_mut().ok_or(Fault::Stale)?.state = OpeningState::Unknown;
                self.writers_uncertain = true;
                self.output = "原生会话操作待核实，本轮输入未派发。请保留现场。".into();
                Interrupted
            }
            (Preparing, Step::CheckoutBusy(value))
                if !self.setup_busy && self.checkout_busy != value =>
            {
                self.checkout_busy = value;
                Preparing
            }
            (Preparing, Step::SetupBusy(value))
                if !self.checkout_busy && self.setup_busy != value =>
            {
                self.setup_busy = value;
                Preparing
            }
            (Preparing, Step::Observe(hash)) if self.baseline.is_none() => {
                self.baseline = Some(hash);
                Preparing
            }
            (Preparing, Step::Finish(Outcome::Prepared))
                if self.repair_only && !self.setup_busy =>
            {
                Prepared
            }
            (Preparing, Step::Claim)
                if !self.repair_only && !self.setup_busy && !self.checkout_busy =>
            {
                self.attempt = Some(AttemptId::fresh());
                self.effect = Some(EffectId::fresh());
                Claimed
            }
            (Claimed, Step::Mark(rounds))
                if self
                    .opening
                    .as_ref()
                    .is_none_or(|op| matches!(op.state, OpeningState::Replied(_))) =>
            {
                self.rounds = rounds;
                Marked
            }
            (Marked, Step::Started) => Running,
            (Stopping, Step::Started) if !self.delivered => Stopping,
            (Preparing, Step::Stop) if self.setup_busy || self.checkout_busy => Stopping,
            (Preparing | Claimed, Step::Stop) => Stopped,
            (Marked | Running, Step::Stop) => Stopping,
            (Marked | Running | Stopping, Step::Finish(Outcome::Success(text))) => {
                self.output = text;
                Completed
            }
            (Running | Stopping, Step::Finish(Outcome::Stopped)) => Stopped,
            (
                Preparing | Claimed | Marked | Running | Stopping,
                Step::Finish(Outcome::Failed(reason)),
            ) => {
                self.output = reason;
                Failed
            }
            // The native terminal may already be durable when cleanup is interrupted.
            // Queue settlement still checks all unresolved steers before handing off.
            (Stopping, Step::Recover) if self.setup_busy || self.checkout_busy => Interrupted,
            (Running | Stopping, Step::Recover) => self.terminal.unwrap_or(Unknown),
            (Marked, Step::Recover)
            | (Marked | Running | Stopping, Step::Finish(Outcome::Unknown)) => Unknown,
            (Preparing | Claimed, Step::Recover) => Interrupted,
            _ => return Err(Fault::Stale),
        };
        if self.phase != Running {
            for q in &mut self.requests {
                if !matches!(q.state, Delivery::Resolved | Delivery::Sending(_)) {
                    q.state = Delivery::Expired
                }
            }
        }
        Ok(())
    }
}
#[derive(Clone, Debug)]
pub struct Work {
    pub history: String,
    pub codex: Option<CodexConfig>,
    pub previous: Option<Session>,
    pub thread: ThreadId,
    pub workspace: Workspace,
    pub run: Run,
}
pub struct Accepted {
    pub fresh: bool,
    pub receipt: Receipt,
    pub work: Option<Work>,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stop_fences_claims_but_does_not_override_success() {
        let mut a = Run::new("one".into(), "hello".into());
        a.advance(Step::Claim).unwrap();
        let mut b = a.clone();
        a.advance(Step::Stop).unwrap();
        assert_eq!(a.advance(Step::Mark(vec![])), Err(Fault::Stale));
        b.advance(Step::Mark(vec![])).unwrap();
        b.advance(Step::Stop).unwrap();
        b.advance(Step::Finish(Outcome::Success("done".into())))
            .unwrap();
        assert_eq!(b.phase, Phase::Completed);
        assert_eq!(b.advance(Step::Stop), Err(Fault::Stale));
    }
    #[test]
    fn recovery_uses_dispatch_evidence() {
        let mut a = Run::new("one".into(), "hello".into());
        a.advance(Step::Claim).unwrap();
        let mut b = a.clone();
        b.advance(Step::Mark(vec![])).unwrap();
        a.advance(Step::Recover).unwrap();
        b.advance(Step::Recover).unwrap();
        assert_eq!(a.phase, Phase::Interrupted);
        assert_eq!(b.phase, Phase::Unknown);
    }
}
