//! Adapter input and administrator decisions use separate types and transports.
use crate::{Fault, ThreadId};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CardClick {
    pub event: String,
    pub actor: String,
    pub chat: String,
    pub message: String,
    pub revision: String,
    pub button: u32,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FeishuText {
    pub app_id: String,
    pub tenant: String,
    pub message_id: String,
    pub chat: String,
    pub actor: String,
    pub group: bool,
    pub topic: Option<String>,
    pub created: String,
    pub text: String,
}
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FeishuSource {
    pub app_id: String,
    pub tenant: String,
    pub bot: String,
}
impl FeishuSource {
    pub fn valid(&self) -> bool {
        self.app_id.starts_with("cli_")
            && self.app_id.len() == 20
            && self.app_id.as_bytes()[4..]
                .iter()
                .all(u8::is_ascii_hexdigit)
            && self.bot.starts_with("ou_")
            && self.bot.len() > 3
            && [&self.app_id, &self.tenant, &self.bot]
                .iter()
                .all(|s| valid_id(s))
    }
    pub fn admits(&self, event: &FeishuText) -> bool {
        self.app_id == event.app_id
            && self.tenant == event.tenant
            && self.bot != event.actor
            && event.scope().is_ok()
            && !event.link_request()
    }
}
fn valid_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 160
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}
#[derive(Serialize)]
pub enum ChatScope<'a> {
    Direct,
    Member(&'a str),
    Topic(&'a str),
}
impl FeishuText {
    pub fn link_request(&self) -> bool {
        !self.group && self.topic.is_none() && self.text.trim() == "/link"
    }
    pub fn scope(&self) -> Result<ChatScope<'_>, Fault> {
        if [
            &self.app_id,
            &self.tenant,
            &self.message_id,
            &self.chat,
            &self.actor,
        ]
        .iter()
        .any(|v| !valid_id(v))
            || self.topic.as_deref().is_some_and(|s| !valid_id(s))
            || self.created.len() != 13
            || !self.created.bytes().all(|b| b.is_ascii_digit())
            || self.text.len() > 8192
            || self.text.trim().is_empty()
            || (self.text.trim_start().starts_with('/') && !self.link_request())
            || self.text.contains('\0')
        {
            return Err(Fault::Invalid);
        }
        match (self.group, self.topic.as_deref()) {
            (false, None) => Ok(ChatScope::Direct),
            (true, None) => Ok(ChatScope::Member(&self.actor)),
            (true, Some(id)) => Ok(ChatScope::Topic(id)),
            _ => Err(Fault::Invalid),
        }
    }
}
#[derive(Debug, PartialEq, Eq)]
pub enum Received {
    Stored,
    Duplicate,
    Conflict,
}

pub struct DirectChat {
    pub scope: String,
    pub app: String,
    pub tenant: String,
    pub chat: String,
    pub actor: String,
    pub binding: i64,
    pub selected: Option<ThreadId>,
    pub sessions: Vec<ThreadId>,
    pub ticket: Option<String>,
    pub expires: Option<i64>,
}
pub struct ReplayLinks {
    pub version: i64,
    pub active: Option<String>,
    pub chats: Vec<DirectChat>,
}
#[derive(Serialize)]
pub enum LinkAction {
    Confirm { ticket: String, code: String },
    Cancel { ticket: String },
    Revoke,
    Select(Option<ThreadId>),
}
#[derive(Serialize)]
pub struct LinkCommand {
    pub request: String,
    pub boot: String,
    pub version: i64,
    pub previous: Option<String>,
    pub scope: String,
    pub binding: i64,
    pub action: LinkAction,
}
#[derive(Serialize, Deserialize)]
pub struct LinkReceipt {
    pub request: String,
    pub version: i64,
    pub scope: String,
    pub operation: String,
}
impl LinkCommand {
    pub fn check(
        &self,
        boot: &str,
        version: i64,
        active: Option<&str>,
        binding: i64,
    ) -> Result<(), Fault> {
        if self.boot != boot
            || self.version != version
            || self.previous.as_deref() != active
            || self.binding != binding
        {
            return Err(Fault::Stale);
        }
        let linked = active == Some(&self.scope);
        match self.action {
            LinkAction::Confirm { .. } if linked => Err(Fault::Stale),
            LinkAction::Revoke | LinkAction::Select(_) if !linked => Err(Fault::Stale),
            _ => Ok(()),
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InboxTarget {
    pub thread: Option<ThreadId>,
    pub boundary: i64,
    pub version: i64,
    pub queue: i64,
}
pub struct InboxEntry {
    pub id: String,
    pub scope: String,
    pub message: FeishuText,
    pub target: InboxTarget,
    pub paused: bool,
    pub blocked: bool,
    pub revoked: bool,
    pub reply: bool,
    pub card: bool,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum InboxChannel {
    Replay,
    Live,
}

pub struct InboxPage {
    pub connection: Option<(i64, bool)>,
    pub pending: u32,
    pub items: Vec<InboxEntry>,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct ReviewMessage {
    // Keep pre-v23 replay command digests unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_version: Option<i64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reply: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub card: bool,
    pub request: String,
    pub boot: String,
    pub id: String,
    pub target: InboxTarget,
    pub enqueue: bool,
}
impl ReviewMessage {
    pub fn channel(&self) -> InboxChannel {
        if self.connection_version.is_some() {
            InboxChannel::Live
        } else {
            InboxChannel::Replay
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Reviewed {
    pub request: String,
    pub id: String,
    pub thread: Option<ThreadId>,
    pub enqueued: bool,
}
