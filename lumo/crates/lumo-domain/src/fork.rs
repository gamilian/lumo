use crate::{CodexConfig, RunId, ThreadId, Workspace};
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ForkPoint {
    pub source: ThreadId,
    pub anchor: RunId,
    pub side: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ForkRequest {
    pub point: ForkPoint,
    pub preview: String,
    pub prompt: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ForkOrigin {
    pub point: ForkPoint,
    pub history_version: i64,
    pub captured_ms: i64,
    pub partial: bool,
    pub included: Vec<RunId>,
    pub omitted: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imports: Option<crate::ImportCounts>,
}
#[derive(Debug)]
pub struct ForkPlan {
    pub origin: ForkOrigin,
    pub preview: String,
    pub history: String,
    pub workspace: Workspace,
    pub project: Option<String>,
    pub config: Option<CodexConfig>,
}
