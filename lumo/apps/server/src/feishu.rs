//! Offline replay and the separately authorized observation connection.
pub mod connection;
use crate::{
    App, Failure,
    api::{Target, verify},
    tasks::number,
};
use axum::{
    Json,
    extract::{Path, Query, State},
};
use lumo_app::{InboxChannel, InboxEntry, InboxTarget, ReviewMessage, Reviewed, ThreadId};
use lumo_wire::{ReplayInbox, ReplayItem, ReplayReceipt, ReviewReplay};
use std::{path::PathBuf, sync::Mutex};
mod adapter;
pub mod links;
pub use adapter::run;

#[derive(clap::Args)]
#[group(id = "FeishuReplay")]
pub struct Options {
    /// 离线回放合成飞书事件，仅限模拟服务。使用可信的本地 JSONL 文件
    #[arg(long="feishu-replay",requires_all=["demo_agent","disable_codex","feishu_node","feishu_entry"],conflicts_with="desktop_managed")]
    pub file: Option<PathBuf>,
    /// 运行离线适配器的 Node 绝对路径
    #[arg(long, requires = "file")]
    feishu_node: Option<PathBuf>,
    /// 可信的本机适配器入口绝对路径（以本机用户权限执行）
    #[arg(long, requires = "file")]
    feishu_entry: Option<PathBuf>,
}
#[derive(Default, Clone)]
struct Progress {
    batch: uuid::Uuid,
    state: Option<&'static str>,
    stored: u32,
    duplicates: u32,
    conflicts: u32,
    ignored: u32,
}
#[derive(Default)]
pub struct Replay(Mutex<Progress>, tokio::sync::Notify);
impl Replay {
    pub fn restart(&self, expected: Option<&str>) -> Option<String> {
        let mut p = self.0.lock().ok()?;
        if p.state.is_none() || expected.is_some_and(|v| v != p.batch.to_string()) {
            return None;
        }
        let batch = uuid::Uuid::new_v4();
        *p = Progress {
            batch,
            ..Progress::default()
        };
        self.1.notify_one();
        Some(batch.to_string())
    }
}
// Starting a batch is a process-local operation. A new boot or a new batch
// fences every outstanding start, including delayed browser retries.
pub async fn restart(
    State(app): State<App>,
    crate::api::Input(cmd): crate::api::Input<lumo_wire::RestartReplay>,
) -> Result<Json<lumo_wire::ReplayStarted>, Failure> {
    let replay = app.replay.as_ref().ok_or(Failure::Forbidden)?;
    verify(&app, &cmd.request_id, &cmd.server_id, &cmd.epoch)?;
    if cmd.boot_id != app.boot_id || *app.closing.borrow() {
        return Err(Failure::Target);
    }
    let batch = replay
        .restart(Some(&cmd.batch))
        .ok_or(lumo_app::Fault::Stale)?;
    Ok(Json(lumo_wire::ReplayStarted {
        request_id: cmd.request_id,
        batch,
    }))
}
#[derive(serde::Deserialize, Default)]
pub struct InboxOptions {
    #[serde(default)]
    links: bool,
}
pub async fn inbox(
    State(app): State<App>,
    Query(options): Query<InboxOptions>,
) -> Result<Json<ReplayInbox>, Failure> {
    let replay = app.replay.as_ref().ok_or(Failure::Forbidden)?;
    let p = replay.0.lock().map_err(|_| Failure::Internal)?.clone();
    let page = app
        .tasks
        .as_ref()
        .ok_or(Failure::Forbidden)?
        .inbox(InboxChannel::Replay)
        .await?;
    let items = items(page.items, options.links);
    Ok(Json(ReplayInbox {
        batch: options.links.then(|| p.batch.to_string()),
        server_id: app.store.server_id.clone(),
        epoch: app.store.epoch.clone(),
        boot_id: app.boot_id.clone(),
        state: p.state.unwrap_or("reading").into(),
        pending: page.pending,
        stored: p.stored,
        duplicates: p.duplicates,
        ignored: p.ignored,
        conflicts: p.conflicts,
        items,
    }))
}
fn items(rows: Vec<InboxEntry>, links: bool) -> Vec<ReplayItem> {
    rows.into_iter()
        .map(|r| {
            let m = r.message;
            let t = r.target;
            ReplayItem {
                reply: r.reply.then_some(true),
                card: r.card.then_some(true),
                id: r.id,
                scope: r.scope,
                app_id: m.app_id,
                tenant: m.tenant,
                message_id: m.message_id,
                actor: m.actor,
                chat: m.chat,
                group: m.group,
                topic: m.topic,
                text: m.text,
                created: m.created,
                thread_id: t.thread.map(|id| id.0),
                boundary: t.boundary.to_string(),
                version: t.version.to_string(),
                queue_version: t.queue.to_string(),
                paused: r.paused,
                blocked: r.blocked,
                revoked: links.then_some(r.revoked),
            }
        })
        .collect()
}
fn live(app: &App) -> Result<(), Failure> {
    if app.live_review {
        Ok(())
    } else {
        Err(Failure::Forbidden)
    }
}
pub async fn live_inbox(State(app): State<App>) -> Result<Json<lumo_wire::LiveInbox>, Failure> {
    live(&app)?;
    let page = app
        .tasks
        .as_ref()
        .ok_or(Failure::Forbidden)?
        .inbox(InboxChannel::Live)
        .await?;
    let (version, active) = page.connection.ok_or(Failure::Internal)?;
    Ok(Json(lumo_wire::LiveInbox {
        server_id: app.store.server_id.clone(),
        epoch: app.store.epoch.clone(),
        boot_id: app.boot_id.clone(),
        connection_version: version.to_string(),
        active,
        pending: page.pending,
        items: items(page.items, false),
    }))
}
fn saved(r: Reviewed) -> Json<ReplayReceipt> {
    Json(ReplayReceipt {
        request_id: r.request,
        id: r.id,
        thread_id: r.thread.map(|v| v.0),
        enqueued: r.enqueued,
    })
}
pub async fn review(
    State(app): State<App>,
    crate::api::Input(cmd): crate::api::Input<ReviewReplay>,
) -> Result<Json<ReplayReceipt>, Failure> {
    app.replay.as_ref().ok_or(Failure::Forbidden)?;
    if cmd.connection_version.is_some() {
        return Err(Failure::Invalid);
    }
    decide(app, cmd).await
}
pub async fn live_review(
    State(app): State<App>,
    crate::api::Input(cmd): crate::api::Input<ReviewReplay>,
) -> Result<Json<ReplayReceipt>, Failure> {
    live(&app)?;
    if cmd.connection_version.is_none() {
        return Err(Failure::Invalid);
    }
    decide(app, cmd).await
}
async fn decide(app: App, cmd: ReviewReplay) -> Result<Json<ReplayReceipt>, Failure> {
    verify(&app, &cmd.request_id, &cmd.server_id, &cmd.epoch)?;
    let enqueue = match cmd.decision.as_str() {
        "enqueue" | "enqueueReply" | "enqueueCard" => true,
        "cancel" => false,
        _ => return Err(Failure::Invalid),
    };
    let request = ReviewMessage {
        card: cmd.decision == "enqueueCard",
        reply: matches!(cmd.decision.as_str(), "enqueueReply" | "enqueueCard"),
        connection_version: cmd.connection_version.map(number).transpose()?,
        request: cmd.request_id,
        boot: cmd.boot_id,
        id: cmd.id,
        enqueue,
        target: InboxTarget {
            thread: cmd.thread_id.map(ThreadId),
            boundary: number(cmd.boundary)?,
            version: number(cmd.version)?,
            queue: number(cmd.queue_version)?,
        },
    };
    Ok(saved(
        app.tasks
            .as_ref()
            .ok_or(Failure::Forbidden)?
            .review_message(request)
            .await?,
    ))
}
pub async fn receipt(
    State(app): State<App>,
    Path(id): Path<String>,
    Query(q): Query<Target>,
) -> Result<Json<ReplayReceipt>, Failure> {
    app.replay.as_ref().ok_or(Failure::Forbidden)?;
    lookup(app, id, q, InboxChannel::Replay).await
}
pub async fn live_receipt(
    State(app): State<App>,
    Path(id): Path<String>,
    Query(q): Query<Target>,
) -> Result<Json<ReplayReceipt>, Failure> {
    live(&app)?;
    lookup(app, id, q, InboxChannel::Live).await
}
async fn lookup(
    app: App,
    id: String,
    q: Target,
    channel: InboxChannel,
) -> Result<Json<ReplayReceipt>, Failure> {
    verify(&app, &id, &q.server_id, &q.epoch)?;
    Ok(saved(
        app.tasks
            .as_ref()
            .ok_or(Failure::Forbidden)?
            .inbox_receipt(channel, id)
            .await?,
    ))
}
