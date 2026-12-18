//! Read-only status for an existing checkout. A selection always names one layer.
/// A larger line is omitted, even from a range spanning its neighbours.
pub const PATCH_PAGE_BYTES: usize = 64 * 1024;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    Index,
    Worktree,
    Untracked,
    Conflict,
    Committed,
}
#[derive(Debug)]
pub struct ChangeEntry {
    pub key: String,
    pub layer: Layer,
    pub path: String,
    pub previous: Option<String>,
    pub status: String,
    pub submodule: bool,
}
pub struct CommitRange {
    pub run: crate::RunId,
    pub before: String,
    pub after: String,
    pub repo: crate::GitWorkspace,
}
pub struct PatchWindow {
    pub page: usize,
    pub digest: Option<String>,
}
pub struct PatchPage {
    pub page: usize,
    pub pages: usize,
    pub first_row: u32,
    pub last_row: u32,
    pub total_rows: u32,
    pub bytes: usize,
}
pub struct PatchRequest {
    pub window: Option<PatchWindow>,
    pub version: String,
    pub key: String,
}
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DiffRange {
    pub key: String,
    pub head: String,
    pub previous: Option<String>,
    pub staged: bool,
    pub old: bool,
    pub start: u32,
    pub end: u32,
}
/// One contiguous block on one side of a unified hunk. Rows are one-based.
pub struct ChangedLines {
    pub row: u32,
    pub old: bool,
    pub start: u32,
    pub end: u32,
}
pub struct Changes {
    pub index_digest: Option<String>,
    pub window: Option<PatchPage>,
    pub lines: Vec<ChangedLines>,
    pub digest: Option<String>,
    pub branch: Option<String>,
    pub head: String,
    pub version: String,
    pub entries: Vec<ChangeEntry>,
    pub patch: Option<String>,
    pub limited: Option<String>,
}
