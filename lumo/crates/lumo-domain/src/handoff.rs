use crate::{CodexConfig, RunId, Session};
use serde::{Deserialize, Serialize};

impl CodexConfig {
    pub fn name(&self) -> &str {
        self.instance.as_deref().unwrap_or("codex")
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Handoff {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<crate::ProjectFile>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub confirm_files: bool,
    pub target: CodexConfig,
    pub preview: String,
    pub authorize: bool,
    pub fresh: bool,
    pub prompt: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HandoffRecord {
    pub from: String,
    pub to: String,
    pub included: Vec<RunId>,
    pub omitted: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imports: Option<crate::ImportCounts>,
    pub resume: bool,
    pub preview: String,
}
#[derive(Debug)]
pub struct HandoffPlan {
    pub objective: Option<String>,
    pub record: HandoffRecord,
    pub authorized: bool,
    pub history: String,
    pub previous: Option<Session>,
}
