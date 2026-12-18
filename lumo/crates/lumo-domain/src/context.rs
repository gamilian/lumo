use crate::{Phase, Run, RunId};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CompactState {
    Running,
    Completed,
    Failed,
    Stopped,
    Unknown,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompactEvent {
    pub id: String,
    pub state: CompactState,
    pub before: Option<u64>,
    pub estimated_after: Option<u64>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Context {
    pub used: Option<u64>,
    pub window: Option<u64>,
    pub events: Vec<CompactEvent>,
    pub scheduled: Option<RunId>,
    pub manual: bool,
}
impl Context {
    pub fn observe(&mut self, event: CompactEvent) {
        if let Some(old) = self.events.iter_mut().find(|e| e.id == event.id) {
            if old.state == CompactState::Running {
                *old = event
            }
        } else if self.events.len() < 32 && event.id.len() <= 256 && !event.id.is_empty() {
            self.events.push(event)
        }
    }
    pub fn close(&mut self, phase: Phase) {
        for event in &mut self.events {
            if event.state == CompactState::Running {
                event.state = if phase == Phase::Stopped {
                    CompactState::Stopped
                } else {
                    CompactState::Unknown
                };
            }
        }
    }
}
impl Run {
    pub fn compact(boot: &str, id: RunId) -> Self {
        let mut run = Self::new(boot.into(), String::new());
        run.id = id;
        run.context.manual = true;
        run
    }
}
