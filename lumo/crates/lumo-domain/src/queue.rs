use crate::{Fault, Phase, Run, RunId};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skill {
    pub selection: String,
    pub key: String,
    pub instance: String,
    pub source: String,
    pub name: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skill: Option<Skill>,
    pub mime: String,
    pub size: u64,
}
/// In memory only, passed to one dispatch after final validation.
pub struct AttachmentInput {
    pub skill: bool,
    pub name: String,
    pub mime: String,
    pub bytes: Vec<u8>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment: Option<Attachment>,
    pub repository: Option<String>,
    pub path: String,
    pub original: bool,
    pub version: String,
    pub digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff: Option<crate::DiffRange>,
}
impl ProjectFile {
    pub fn skill(&self) -> Option<&Skill> {
        self.attachment.as_ref()?.skill.as_ref()
    }
    pub fn changed(&self) -> Fault {
        let source = self.repository.as_deref().unwrap_or("当前目录");
        let detail = self
            .diff
            .as_ref()
            .map(|d| {
                format!(
                    " · {}{}第 {}–{} 行，请刷新变更列表",
                    if d.staged { "已暂存" } else { "未暂存" },
                    if d.old { "旧侧" } else { "新侧" },
                    d.start,
                    d.end
                )
            })
            .unwrap_or_default();
        Fault::FileChanged(format!("{source} · {}{detail}", self.path))
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Item {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub objective: Option<String>,
    pub id: String,
    pub version: i64,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<ProjectFile>,
    pub frozen: bool,
}
impl Item {
    pub fn new(id: String, prompt: String) -> Result<Self, Fault> {
        Self::with_files(id, prompt, vec![])
    }
    pub fn with_files(id: String, prompt: String, files: Vec<ProjectFile>) -> Result<Self, Fault> {
        if prompt.split_whitespace().next() == Some("/compact") {
            return Err(Fault::CompactUnsupported);
        }
        if (prompt.trim().is_empty()
            && !files
                .iter()
                .any(|f| f.attachment.is_some() && f.skill().is_none()))
            || prompt.len() > 8192
        {
            return Err(Fault::Invalid);
        }
        Ok(Self {
            id,
            version: 1,
            prompt,
            files,
            objective: None,
            frozen: false,
        })
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Selection {
    pub id: String,
    pub version: i64,
    pub queue: i64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Change {
    Edit(String),
    EditFiles(String, Vec<ProjectFile>),
    EditReferences(String, Vec<ProjectFile>),
    EditAttachments(String, Vec<ProjectFile>),
    Remove,
    Move(usize),
    Start,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Replacement {
    New(String),
    WithFiles(String, Vec<ProjectFile>),
    Queued(Selection),
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Operation {
    ChangeModel {
        version: i64,
        queue: i64,
        model: String,
        #[serde(skip)]
        verified: Option<crate::CodexConfig>,
    },
    Goal {
        version: i64,
        objective: Option<String>,
    },

    Compact(i64),
    Rewind {
        run: RunId,
        version: i64,
        queue: i64,
    },
    Handoff(Box<crate::Handoff>),
    RevokeHandoff {
        instance: String,
        version: i64,
    },
    Organize {
        revision: i64,
        field: String,
        value: String,
    },
    Settle {
        version: i64,
        queue: i64,
        revision: i64,
    },
    ConfirmRecipient(crate::Recipient, i64, i64),
    Enqueue(String),
    EnqueueFiles(String, Vec<ProjectFile>),
    Change(Selection, Change),
    Pause(i64),
    Release(i64),
    CancelPending(String, i64),
    Take(String, i64),
    TakeFiles(String, i64),
    TakeReferences(String, i64),
    TakeAttachments(String, i64),
    Resume(RunId, i64),
    Setup(crate::SetupDecision, i64),
    RetryPreparation {
        run: RunId,
        version: i64,
        queue: i64,
        local: Option<String>,
    },
    Steer(RunId, String, String),
    Replace(RunId, String, i64, Replacement),
}
impl Operation {
    pub fn requires_recipient(&self) -> bool {
        matches!(
            self,
            Self::ChangeModel { .. }
                | Self::Compact(..)
                | Self::Enqueue(..)
                | Self::EnqueueFiles(..)
                | Self::Change(_, Change::Start)
                | Self::Release(..)
                | Self::Resume(..)
                | Self::Steer(..)
                | Self::Replace(..)
        )
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Pending {
    pub item: Item,
    pub queued: bool,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Queue {
    pub version: i64,
    pub paused: Option<String>,
    pub items: Vec<Item>,
    pub pending: Option<Pending>,
    pub drafts: Vec<Item>,
    /// First cursor at which this queue became ready. Edits retain its turn.
    #[serde(default)]
    pub ready_since: Option<i64>,
}
impl Queue {
    pub fn check(&self, version: i64) -> Result<(), Fault> {
        if self.version != version {
            return Err(Fault::Stale);
        }
        Ok(())
    }
    pub fn pause(&mut self, reason: &str) {
        self.paused = Some(reason.into());
        self.version += 1;
    }
    pub fn push(&mut self, item: Item) {
        self.items.push(item);
        self.version += 1;
    }
    fn index(&self, s: &Selection) -> Result<usize, Fault> {
        self.check(s.queue)?;
        self.items
            .iter()
            .position(|i| i.id == s.id && i.version == s.version && !i.frozen)
            .ok_or(Fault::Stale)
    }
    pub fn selected_files(&self, s: &Selection) -> Result<&[ProjectFile], Fault> {
        Ok(&self.items[self.index(s)?].files)
    }
    pub fn change(&mut self, s: &Selection, change: Change) -> Result<Option<Pending>, Fault> {
        let i = self.index(s)?;
        match change {
            Change::Start => return self.freeze(i).map(Some),
            Change::Edit(_) if !self.items[i].files.is_empty() => return Err(Fault::Stale),
            Change::Edit(prompt) => {
                let mut edited = Item::new(s.id.clone(), prompt)?;
                edited.objective = self.items[i].objective.clone();
                edited.version = s.version + 1;
                self.items[i] = edited
            }
            Change::EditFiles(..) | Change::EditReferences(..)
                if self.items[i].files.iter().any(|f| f.attachment.is_some()) =>
            {
                return Err(Fault::Stale);
            }
            Change::EditFiles(..) if self.items[i].files.iter().any(|f| f.diff.is_some()) => {
                return Err(Fault::Stale);
            }
            Change::EditFiles(prompt, files)
            | Change::EditReferences(prompt, files)
            | Change::EditAttachments(prompt, files) => {
                let mut edited = Item::with_files(s.id.clone(), prompt, files)?;
                edited.objective = self.items[i].objective.clone();
                edited.version = s.version + 1;
                self.items[i] = edited
            }
            Change::Remove => {
                self.items.remove(i);
            }
            Change::Move(to) => {
                if to >= self.items.len()
                    || self.items[i.min(to)..=i.max(to)].iter().any(|x| x.frozen)
                {
                    return Err(Fault::Stale);
                }
                let mut item = self.items.remove(i);
                item.version += 1;
                self.items.insert(to, item)
            }
        }
        self.version += 1;
        Ok(None)
    }
    fn freeze(&mut self, i: usize) -> Result<Pending, Fault> {
        let item = self
            .items
            .get_mut(i)
            .filter(|i| !i.frozen)
            .ok_or(Fault::Stale)?;
        item.version += 1;
        item.frozen = true;
        self.version += 1;
        Ok(Pending {
            item: item.clone(),
            queued: true,
        })
    }
    pub fn head(&mut self) -> Result<Option<Pending>, Fault> {
        if self.paused.is_some() || self.items.is_empty() {
            return Ok(None);
        }
        self.freeze(0).map(Some)
    }
    pub fn reserve(&mut self, request: String, input: Replacement) -> Result<(), Fault> {
        if self.pending.is_some() {
            return Err(Fault::Busy);
        }
        self.pending = Some(match input {
            Replacement::WithFiles(prompt, files) => Pending {
                item: Item::with_files(request, prompt, files)?,
                queued: false,
            },
            Replacement::New(prompt) => Pending {
                item: Item::new(request, prompt)?,
                queued: false,
            },
            Replacement::Queued(sel) => self.freeze(self.index(&sel)?)?,
        });
        self.version += 1;
        Ok(())
    }
    pub fn release_item(&mut self, id: &str, delivered: bool) -> Result<(), Fault> {
        let i = self
            .items
            .iter()
            .position(|i| i.id == id && i.frozen)
            .ok_or(Fault::Stale)?;
        if delivered {
            self.items.remove(i);
        } else {
            self.items[i].version += 1;
            self.items[i].frozen = false
        }
        self.version += 1;
        Ok(())
    }
    pub fn cancel(&mut self) -> Result<(), Fault> {
        if let Some(p) = self.pending.take() {
            if p.queued {
                self.release_item(&p.item.id, false)?
            } else {
                self.drafts.push(p.item)
            }
            self.version += 1;
        }
        Ok(())
    }
    pub fn take(&mut self, id: &str, version: i64) -> Result<Item, Fault> {
        self.check(version)?;
        let i = self
            .drafts
            .iter()
            .position(|i| i.id == id)
            .ok_or(Fault::Stale)?;
        self.version += 1;
        Ok(self.drafts.remove(i))
    }
    pub fn retryable(&self, run: &Run) -> bool {
        if run.phase != Phase::Failed
            || run.delivered
            || run.attempt.is_some()
            || self.paused.is_none()
        {
            return false;
        }
        match &run.source {
            Some(id) => self
                .items
                .iter()
                .any(|i| &i.id == id && !i.frozen && Some(i.version) == run.retry_item_version),
            None => self.drafts.iter().any(|d| d.id == run.id.0),
        }
    }
    pub fn reserve_retry(&mut self, run: &Run) -> Result<(), Fault> {
        if !self.retryable(run) {
            return Err(Fault::Stale);
        }
        if let Some(id) = &run.source {
            let index = self
                .items
                .iter()
                .position(|i| &i.id == id)
                .ok_or(Fault::Stale)?;
            self.freeze(index)?;
        } else {
            self.take(&run.id.0, self.version)?;
        }
        Ok(())
    }
    pub fn settle(&mut self, run: &mut Run, restart: bool) -> Result<Option<Pending>, Fault> {
        if !run.delivered
            && run.phase != Phase::Unknown
            && let Some(id) = &run.source
        {
            self.release_item(id, false)?
        }
        for s in &mut run.steers {
            match s.state {
                SteerState::Waiting | SteerState::Claimed => {
                    s.state = SteerState::Queued;
                    self.push(s.item.clone())
                }
                SteerState::Sending | SteerState::Unknown => {
                    s.state = SteerState::Unknown;
                    run.phase = Phase::Unknown
                }
                _ => {}
            }
        }
        if restart || run.writers_uncertain || run.phase != Phase::Stopped {
            self.cancel()?
        }
        if restart {
            self.pause("主机已重启");
            return Ok(None);
        }
        if run.writers_uncertain {
            self.pause("后台进程是否已退出仍待核实");
            return Ok(None);
        }
        match run.phase {
            // Automatic heads are claimed only after the scheduler obtains capacity.
            Phase::Completed | Phase::Prepared => {}
            Phase::Stopped => {
                self.pause("任务已停止");
                return Ok(self.pending.take());
            }
            Phase::Unknown => self.pause("执行结果待核实"),
            Phase::Failed if run.context.manual && run.native.is_some() => {}
            Phase::Failed => self.pause("任务失败，请检查后继续"),
            Phase::Interrupted => self.pause("任务中断"),
            _ => return Err(Fault::Stale),
        }
        Ok(None)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SteerState {
    Waiting,
    Claimed,
    Sending,
    Accepted,
    Queued,
    Rejected,
    Unknown,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Steer {
    pub item: Item,
    pub state: SteerState,
}
#[derive(Debug, Clone)]
pub enum Signal {
    Decision(String),
    Steer(String),
}
impl Run {
    pub fn uncertain_steer(&self) -> bool {
        self.steers.iter().any(|s| s.state == SteerState::Unknown)
    }
    pub fn steerable(&self) -> bool {
        self.phase == Phase::Running
            && !self.context.manual
            && self
                .native
                .as_ref()
                .is_some_and(|s| !s.provider.starts_with("lumo-external:"))
            && !self.uncertain_steer()
            && self.terminal.is_none()
            && self.requests.iter().all(|q| {
                matches!(
                    q.state,
                    crate::Delivery::Resolved | crate::Delivery::Expired
                )
            })
    }
    pub fn transition_steer(&mut self, id: &str, next: SteerState) -> Result<(), Fault> {
        use SteerState::*;
        let open = self.steerable();
        let s = self
            .steers
            .iter_mut()
            .find(|s| s.item.id == id)
            .ok_or(Fault::Stale)?;
        match (s.state, next) {
            (Waiting, Claimed) | (Claimed, Sending) if open => {}
            (Sending, Accepted | Queued | Rejected | Unknown)
            | (Unknown, Accepted | Queued | Rejected | Unknown) => {}
            (Waiting | Claimed, Queued) => {}
            _ => return Err(Fault::Stale),
        }
        s.state = next;
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn pick(id: &str, q: &Queue) -> Selection {
        Selection {
            id: id.into(),
            version: 1,
            queue: q.version,
        }
    }
    fn sample() -> Queue {
        let mut q = Queue::default();
        for id in ["a", "b", "c"] {
            q.push(Item::new(id.into(), id.into()).unwrap())
        }
        q
    }
    #[test]
    fn frozen_slot_cannot_be_crossed_or_deleted() {
        let mut q = sample();
        let old = pick("b", &q);
        q.reserve("r".into(), Replacement::Queued(old.clone()))
            .unwrap();
        assert!(q.change(&old, Change::Remove).is_err());
        assert!(q.change(&pick("a", &q), Change::Move(2)).is_err());
        q.cancel().unwrap();
        assert_eq!(q.items[1].id, "b");
        assert!(!q.items[1].frozen);
        assert!(q.drafts.is_empty());
        assert!(q.change(&old, Change::Remove).is_err())
    }
    #[test]
    fn replacement_requires_confirmed_stop() {
        for phase in [
            Phase::Completed,
            Phase::Failed,
            Phase::Unknown,
            Phase::Stopped,
        ] {
            let mut q = sample();
            q.pause("stop");
            q.reserve("d".into(), Replacement::New("D".into())).unwrap();
            let mut run = Run::new("b".into(), "a".into());
            run.phase = phase;
            let next = q.settle(&mut run, false).unwrap();
            assert_eq!(next.is_some(), phase == Phase::Stopped);
            assert_eq!(q.drafts.is_empty(), phase == Phase::Stopped);
            assert!(q.paused.is_some());
            assert_eq!(q.items.len(), 3)
        }
    }
}
