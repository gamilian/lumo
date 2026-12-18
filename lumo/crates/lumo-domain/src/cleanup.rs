use super::*;
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct CleanupRequest {
    pub id: String,
    pub boot: String,
    pub thread: ThreadId,
    pub repository: String,
    pub path: String,
    pub branch: String,
    pub head: String,
    pub confirmation: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct TreeUser {
    pub thread: ThreadId,
    pub revision: i64,
    pub version: i64,
    pub last: i64,
    pub settled: Option<i64>,
    pub blocked: bool,
    pub codex: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ManagedTree {
    pub project: String,
    pub root: PathBuf,
    pub repo: GitWorkspace,
    pub users: Vec<TreeUser>,
    pub blockers: Vec<String>,
    pub last_request: Option<String>,
    pub uncertain: bool,
}
impl ManagedTree {
    pub fn owner(&self) -> Option<&TreeUser> {
        self.users
            .iter()
            .find(|u| self.repo.branch == format!("lumo/{}", u.thread.0))
    }
    pub fn available(&self) -> bool {
        self.blockers.is_empty()
            && self.repo.checkout.is_some()
            && self.owner().is_some()
            && self.users.iter().all(|u| u.settled.is_some() && !u.blocked)
    }
}
#[derive(Debug, Default)]
pub struct TreeFiles {
    pub bytes: u64,
    pub changes: Vec<String>,
    pub ignored: Vec<String>,
    pub head: String,
    pub branch: String,
    pub fingerprint: Option<String>,
    pub warning: Option<String>,
}
pub struct TreePreview {
    pub tree: ManagedTree,
    pub files: TreeFiles,
    pub confirmation: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CleanupWork {
    pub request: CleanupRequest,
    pub tree: ManagedTree,
    pub fingerprint: String,
}
#[derive(Clone, Debug)]
pub struct CleanupRecord {
    pub request: CleanupRequest,
    pub phase: String,
    pub detail: String,
}
#[derive(Clone, Copy, Debug)]
pub enum CleanupStep {
    Claim,
    Mark,
    Reject,
    Removed,
    Unknown,
}
