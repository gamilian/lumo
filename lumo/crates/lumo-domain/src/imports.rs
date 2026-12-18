//! Native source records are not Lumo runs or evidence of tool execution.
use crate::ThreadId;
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ImportRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill_thread: Option<ThreadId>,
    pub project: String,
    pub instance: String,
    pub model: String,
    pub session: String,
    pub preview: String,
    // Only the host adapter can supply a verified snapshot. The preview binds its bytes.
    #[serde(skip)]
    pub verified: Option<NativeSource>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HistoryMessage {
    pub role: String,
    pub text: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ImportedHistory {
    pub instance: String,
    pub session: String,
    pub directory: String,
    pub title: String,
    pub timestamp: String,
    pub messages: Vec<HistoryMessage>,
    pub missing: Vec<String>,
    pub resumable: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionFile {
    pub path: std::path::PathBuf,
    pub digest: String,
    pub device: u64,
    pub inode: u64,
}
#[derive(Clone, Debug)]
pub struct NativeSource {
    pub history: ImportedHistory,
    pub file: Option<SessionFile>,
    pub digest: String,
    pub preview: String,
    pub fingerprint: String,
    pub thread: Option<ThreadId>,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ImportCounts {
    pub included: usize,
    pub omitted: usize,
}
#[derive(Default)]
pub struct NativeList {
    pub items: Vec<NativeSource>,
    pub warnings: Vec<String>,
}
