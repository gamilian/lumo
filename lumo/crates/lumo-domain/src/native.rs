use crate::{Fault, Phase, Run};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DiscoveredModel {
    pub id: String,
    pub name: String,
    pub thinking: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CodexConfig {
    /// Absent on the original Codex profile and pre-registry receipts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance: Option<String>,
    pub model: String,
    pub supervised: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipient: Option<Recipient>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Recipient {
    pub fingerprint: String,
    pub boot: Option<String>,
}
impl Recipient {
    pub fn valid_for(&self, boot: &str) -> bool {
        self.fingerprint.contains(':') && self.boot.as_deref().is_none_or(|b| b == boot)
    }
}
impl CodexConfig {
    pub fn confirm(&mut self, recipient: Recipient, boot: &str) -> Result<(), Fault> {
        if !recipient.valid_for(boot)
            || self.recipient.as_ref().is_some_and(|r| {
                r.fingerprint != recipient.fingerprint
                    && recipient
                        .fingerprint
                        .split_once(':')
                        .is_none_or(|(_, account)| account != r.fingerprint)
            })
        {
            return Err(Fault::Instance);
        }
        self.recipient = Some(recipient);
        Ok(())
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Opening {
    pub effect: crate::EffectId,
    pub previous: Option<String>,
    pub state: OpeningState,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum OpeningState {
    Claimed,
    Marked,
    Replied(String),
    Conflict(String),
    Refused(i64),
    Unknown,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Session {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<Box<crate::SessionFile>>,
    #[serde(default)]
    pub can_compact: bool,
    pub thread: String,
    pub provider: String,
    pub home: String,
    pub turn: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Question {
    pub id: String,
    pub text: String,
    pub options: Vec<String>,
    pub custom: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Request {
    pub key: String,
    pub native_id: String,
    pub title: String,
    pub detail: String,
    pub questions: Vec<Question>,
    pub state: Delivery,
    #[serde(default)]
    pub choice: Option<Choice>,
    #[serde(default)]
    pub marked: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Delivery {
    Pending,
    Decided(Decision),
    Claimed(Decision),
    Sending(Decision),
    Resolved,
    Expired,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Choice {
    Allowed,
    Denied,
    Answered,
}
impl From<&Decision> for Choice {
    fn from(value: &Decision) -> Self {
        match value {
            Decision::Approval(true) => Self::Allowed,
            Decision::Approval(false) => Self::Denied,
            Decision::Answers(_) => Self::Answered,
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Decision {
    Approval(bool),
    Answers(Vec<String>),
}
impl Request {
    pub fn new(native_id: String, title: String, detail: String, questions: Vec<Question>) -> Self {
        Self {
            key: Uuid::new_v4().to_string(),
            native_id,
            title,
            detail,
            questions,
            state: Delivery::Pending,
            choice: None,
            marked: false,
        }
    }
    fn valid(&self, decision: &Decision) -> bool {
        match decision {
            Decision::Approval(_) => self.questions.is_empty(),
            Decision::Answers(a) => {
                !a.is_empty()
                    && a.len() == self.questions.len()
                    && a.iter().zip(&self.questions).all(|(answer, q)| {
                        !answer.trim().is_empty()
                            && answer.len() <= 8192
                            && (q.custom || q.options.contains(answer))
                    })
            }
        }
    }
}
/// A native command event, linked to the unmodified output in Run.tools.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct CommandEvidence {
    pub tool: usize,
    pub command: String,
    pub cwd: String,
    pub status: String,
    pub exit_code: Option<i32>,
    pub duration_ms: Option<u64>,
}
/// A transport write alone leaves the attempt marked until the event stream confirms execution.
pub enum Dispatch {
    Demo,
    Started(Session),
    AwaitEvidence,
}
#[derive(Debug)]
pub enum NativeEvent {
    ContextUsage(Option<u64>, Option<u64>),
    Compact(crate::CompactEvent),
    ClaimOpening(Option<String>),
    MarkOpening(crate::EffectId),
    Opened(crate::EffectId, String),
    OpeningRefused(crate::EffectId, i64),
    Steer(String, crate::SteerState),
    Terminal(Phase),
    Started(Session),
    Progress {
        usage: Option<TokenUsage>,
        output: String,
        tools: Vec<String>,
        commands: Vec<CommandEvidence>,
    },
    Ask(Request),
    Resolved(String),
    Withdrawn(String),
    Claim(String),
    Mark(String),
    Interrupt,
}
/// Provider observations, scoped to the native session and last request.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct TokenUsage {
    pub total: Option<u64>,
    pub last: Option<u64>,
    pub input: Option<u64>,
    pub output: Option<u64>,
    pub window: Option<u64>,
}
impl Run {
    pub fn decide(&mut self, key: &str, decision: Decision) -> Result<(), Fault> {
        if self.phase != Phase::Running || self.terminal.is_some() {
            return Err(Fault::Stale);
        }
        let q = self
            .requests
            .iter_mut()
            .find(|r| r.key == key && matches!(r.state, Delivery::Pending))
            .ok_or(Fault::Stale)?;
        if !q.valid(&decision) {
            return Err(Fault::Invalid);
        }
        q.choice = Some(Choice::from(&decision));
        q.state = Delivery::Decided(decision);
        Ok(())
    }
    pub(super) fn native_event(&mut self, event: NativeEvent) -> Result<(), Fault> {
        use NativeEvent::*;
        match (self.phase, event) {
            (Phase::Claimed, ClaimOpening(previous)) if self.opening.is_none() => {
                self.opening = Some(Opening {
                    effect: crate::EffectId::fresh(),
                    previous,
                    state: OpeningState::Claimed,
                });
            }
            (Phase::Claimed, MarkOpening(id)) => {
                let op = self
                    .opening
                    .as_mut()
                    .filter(|op| op.effect == id && op.state == OpeningState::Claimed)
                    .ok_or(Fault::Stale)?;
                op.state = OpeningState::Marked;
            }
            (Phase::Claimed | Phase::Stopping, OpeningRefused(id, code)) => {
                let op = self
                    .opening
                    .as_mut()
                    .filter(|op| op.effect == id && op.state == OpeningState::Marked)
                    .ok_or(Fault::Stale)?;
                op.state = OpeningState::Refused(code);
            }
            (Phase::Claimed | Phase::Stopping, Opened(id, thread)) if !thread.is_empty() => {
                let op = self
                    .opening
                    .as_mut()
                    .filter(|op| op.effect == id && op.state == OpeningState::Marked)
                    .ok_or(Fault::Stale)?;
                op.state = OpeningState::Replied(thread);
            }
            (Phase::Running | Phase::Stopping, ContextUsage(used, window))
                if self.terminal.is_none() =>
            {
                self.context.used = used;
                self.context.window = window;
            }
            (Phase::Running | Phase::Stopping, Compact(event)) if self.terminal.is_none() => {
                self.context.observe(event)
            }
            (Phase::Running | Phase::Stopping, Steer(id, next)) => {
                self.transition_steer(&id, next)?
            }
            (Phase::Running | Phase::Stopping, Terminal(p)) if self.terminal.is_none() => {
                self.terminal = Some(p);
                for q in &mut self.requests {
                    if matches!(
                        q.state,
                        Delivery::Pending | Delivery::Decided(_) | Delivery::Claimed(_)
                    ) {
                        q.state = Delivery::Expired
                    }
                }
            }
            (Phase::Marked | Phase::Stopping, Started(session)) if self.native.is_none() => {
                self.native = Some(session);
                if self.phase == Phase::Marked {
                    self.phase = Phase::Running
                }
            }
            (
                Phase::Running | Phase::Stopping,
                Progress {
                    usage,
                    output,
                    tools,
                    commands,
                },
            ) if self.terminal.is_none() => {
                self.usage = usage;
                self.commands = commands;
                self.output = output;
                self.tools = tools
            }
            (Phase::Running, Ask(q))
                if self.requests.len() < 128
                    && !self.requests.iter().any(|old| old.native_id == q.native_id) =>
            {
                self.requests.push(q)
            }
            (Phase::Running | Phase::Stopping, Withdrawn(id)) => {
                if let Some(q) = self.requests.iter_mut().find(|r| r.native_id == id)
                    && matches!(
                        q.state,
                        Delivery::Pending | Delivery::Decided(_) | Delivery::Claimed(_)
                    )
                {
                    q.state = Delivery::Expired;
                }
            }
            (Phase::Running | Phase::Stopping, Resolved(id)) => {
                if let Some(q) = self.requests.iter_mut().find(|r| r.native_id == id) {
                    q.state = match q.state {
                        Delivery::Sending(_) | Delivery::Resolved => Delivery::Resolved,
                        _ => Delivery::Expired,
                    }
                }
            }
            (Phase::Running, Claim(key)) => {
                let q = self
                    .requests
                    .iter_mut()
                    .find(|r| r.key == key)
                    .ok_or(Fault::Stale)?;
                let Delivery::Decided(d) = &q.state else {
                    return Err(Fault::Stale);
                };
                q.state = Delivery::Claimed(d.clone())
            }
            (Phase::Running, Mark(key)) => {
                let q = self
                    .requests
                    .iter_mut()
                    .find(|r| r.key == key)
                    .ok_or(Fault::Stale)?;
                let Delivery::Claimed(d) = &q.state else {
                    return Err(Fault::Stale);
                };
                q.marked = true;
                q.state = Delivery::Sending(d.clone())
            }
            (Phase::Stopping, Interrupt)
                if !self.interrupt_sent
                    && (self.native.is_some()
                        || self
                            .opening
                            .as_ref()
                            .is_some_and(|op| matches!(op.state, OpeningState::Replied(_)))) =>
            {
                self.interrupt_sent = true
            }
            _ => return Err(Fault::Stale),
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stop_invalidates_a_claimed_approval() {
        let mut r = Run::new("b".into(), "q".into());
        r.phase = Phase::Running;
        let q = Request::new("1".into(), "command".into(), String::new(), vec![]);
        let k = q.key.clone();
        r.native_event(NativeEvent::Ask(q)).unwrap();
        r.decide(&k, Decision::Approval(false)).unwrap();
        assert_eq!(r.decide(&k, Decision::Approval(true)), Err(Fault::Stale));
        r.native_event(NativeEvent::Claim(k.clone())).unwrap();
        r.advance(crate::Step::Stop).unwrap();
        assert_eq!(r.native_event(NativeEvent::Mark(k)), Err(Fault::Stale));
    }
}
