//! Single-publication checkout operations share durable admission, fencing and recovery.
use crate::{Changes, Fault, GitWorkspace, Layer, ThreadId};
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct PushTarget {
    pub remote: String,
    pub endpoint: String,
    pub identity: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(untagged)] // v13 stage requests stored the selector fields inline.
pub enum EditAction {
    Stage {
        version: String,
        key: String,
        unstage: bool,
    },
    Push(PushTarget),
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct EditRequest {
    pub id: String,
    pub boot: String,
    pub thread: ThreadId,
    pub repository: String,
    pub branch: String,
    pub head: String,
    #[serde(flatten)]
    pub action: EditAction,
}
impl EditRequest {
    pub fn kind(&self) -> &'static str {
        match self.action {
            EditAction::Stage { .. } => "stage",
            EditAction::Push(_) => "push",
        }
    }
    pub fn validate(&self, page: &Changes, repo: &GitWorkspace) -> Result<String, Fault> {
        let EditAction::Stage {
            version,
            key,
            unstage,
        } = &self.action
        else {
            return Err(Fault::Invalid);
        };
        if page.version != *version
            || page.head != self.head
            || repo.branch != self.branch
            || page.branch.as_ref() != Some(&self.branch)
        {
            return Err(Fault::Stale);
        }
        if page.entries.iter().any(|e| e.layer == Layer::Conflict) {
            return Err(Fault::Commit("请先在终端处理冲突".into()));
        }
        let entry = page
            .entries
            .iter()
            .find(|e| e.key == *key)
            .ok_or(Fault::Stale)?;
        if entry.submodule
            || !matches!(
                (*unstage, entry.layer),
                (true, Layer::Index) | (false, Layer::Worktree | Layer::Untracked)
            )
        {
            return Err(Fault::Stale);
        }
        if !matches!(entry.status.as_str(), "M" | "A" | "D" | "?" | "R")
            || (entry.previous.is_some() && !*unstage)
        {
            return Err(Fault::Commit("此类变更请在终端暂存".into()));
        }
        Ok(entry.previous.as_ref().map_or_else(
            || entry.path.clone(),
            |old| format!("{old} → {}", entry.path),
        ))
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EditWork {
    pub request: EditRequest,
    pub repo: GitWorkspace,
    pub path: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum EditResult {
    Pending,
    Applied,
    Rejected(String),
    Failed(String, String),
    Unknown,
}
#[derive(Clone, Debug)]
pub struct EditRecord {
    pub request: EditRequest,
    pub path: String,
    pub result: EditResult,
}
#[derive(Clone)]
pub enum EditStep {
    Claim,
    Mark,
    Finish(EditResult),
}
