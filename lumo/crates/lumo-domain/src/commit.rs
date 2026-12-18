//! A confirmation binds the entire staged tree, never a list of working paths.
use crate::{Fault, GitWorkspace, ThreadId};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitPlan {
    pub thread: ThreadId,
    pub repository: String,
    pub version: String,
    pub branch: String,
    pub parent: String,
    pub tree: String,
    pub message: String,
    pub sign: bool,
}
impl CommitPlan {
    pub fn validate_message(message: &str) -> Result<(), Fault> {
        if message.trim().is_empty()
            || message.len() > 8192
            || message.contains(['\0', '\r'])
            || message.ends_with('\n')
        {
            return Err(Fault::Invalid);
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CommitRequest {
    pub id: String,
    pub boot: String,
    pub plan: CommitPlan,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CommitWork {
    pub request: CommitRequest,
    pub repo: GitWorkspace,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum CommitResult {
    Pending,
    Rejected(String),
    Committed {
        oid: String,
        warning: Option<String>,
    },
    Unknown,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CommitRecord {
    pub request: CommitRequest,
    pub candidate: Option<String>,
    pub result: CommitResult,
}
#[derive(Clone)]
pub enum CommitStep {
    Claim,
    Build,
    Candidate(String),
    Publish,
    PostHook(String),
    PostUnknown,
    Finish(CommitResult),
}
#[derive(Debug)]
pub enum CandidateError {
    Rejected(String),
    Unknown,
}
impl From<Fault> for CandidateError {
    fn from(value: Fault) -> Self {
        Self::Rejected(value.to_string())
    }
}
