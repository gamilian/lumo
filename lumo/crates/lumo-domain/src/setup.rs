use crate::{EffectId, Fault, Location};
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupConfig {
    pub version: i64,
    pub source: Location,
    pub repository: Location,
    pub files: Vec<String>,
    pub command: String,
}
impl SetupConfig {
    pub fn validate(&self) -> Result<(), Fault> {
        if self.version < 0
            || self.command.len() > 8192
            || self.command.contains('\0')
            || self.files.len() > 128
        {
            return Err(Fault::Invalid);
        }
        let mut seen = std::collections::HashSet::new();
        for path in &self.files {
            if path.len() > 1024
                || path.chars().any(char::is_control)
                || !seen.insert(path)
                || path
                    .split('/')
                    .any(|p| matches!(p, "" | "." | "..") || p.eq_ignore_ascii_case(".git"))
            {
                return Err(Fault::Invalid);
            }
        }
        Ok(())
    }
    pub fn empty(&self) -> bool {
        self.files.is_empty() && self.command.trim().is_empty()
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SetupState {
    Pending,
    Copying,
    Claimed,
    Marked,
    Failed,
    Ready,
    Skipped,
    Unknown,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Setup {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<i64>,
    pub config: SetupConfig,
    pub token: EffectId,
    pub state: SetupState,
    pub copies: Vec<String>,
    pub message: String,
}
impl Setup {
    pub fn new(config: SetupConfig) -> Self {
        Self {
            config,
            owner: None,
            token: EffectId::fresh(),
            state: SetupState::Pending,
            copies: vec![],
            message: String::new(),
        }
    }
    pub fn ready(&self) -> bool {
        matches!(self.state, SetupState::Ready | SetupState::Skipped)
    }
    pub fn actionable(&self) -> bool {
        matches!(
            self.state,
            SetupState::Pending | SetupState::Copying | SetupState::Claimed | SetupState::Failed
        )
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetupDecision {
    pub token: EffectId,
    pub skip: bool,
}
pub enum SetupResult {
    Success(String),
    Failed(String),
    Unknown,
}
