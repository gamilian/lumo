//! The mutex serializes administrator decisions across HTTP cancellations. A
//! worker owns exactly one private transport and never holds the control lock.
use super::*;
use lumo_app::{Fault, FeishuSource};
use lumo_wire::{ConnectionControl, FeishuConnection, ObservedText, SetupReceipt};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use tokio::{
    sync::{Mutex as Gate, watch},
    task::JoinHandle,
};
mod worker;

#[derive(Default, Clone)]
struct Status {
    state: Option<&'static str>,
    issue: Option<&'static str>,
    retries: u32,
    duplicates: u32,
    conflicts: u32,
    ignored: u32,
}
impl Status {
    fn phase(&self) -> &'static str {
        self.state.unwrap_or("stopped")
    }
}
struct Worker {
    stop: watch::Sender<bool>,
    task: JoinHandle<()>,
}
pub struct Manager {
    dir: PathBuf,
    file: PathBuf,
    worker: Gate<Option<Worker>>,
    status: Arc<Mutex<Status>>,
}
impl Manager {
    pub fn new(dir: PathBuf, file: PathBuf) -> Self {
        Self {
            dir,
            file,
            worker: Gate::default(),
            status: Arc::default(),
        }
    }
    async fn retire(slot: &mut Option<Worker>) {
        if let Some(w) = slot.take() {
            w.stop.send_replace(true);
            let _ = w.task.await;
        }
    }
    pub async fn shutdown(&self) {
        Self::retire(&mut *self.worker.lock().await).await
    }
}
fn manager(app: &App) -> Result<&Manager, Failure> {
    app.connection.as_ref().ok_or(Failure::Forbidden)
}
pub async fn get(State(app): State<App>) -> Result<Json<FeishuConnection>, Failure> {
    let m = manager(&app)?;
    let _guard = m.worker.lock().await;
    let page = app.store.connection_view().await?;
    let p = m.status.lock().map_err(|_| Failure::Internal)?.clone();
    Ok(Json(FeishuConnection {
        server_id: app.store.server_id.clone(),
        epoch: app.store.epoch.clone(),
        boot_id: app.boot_id.clone(),
        version: page.version.to_string(),
        app_id: page.source.app_id,
        bot: page.source.bot,
        tenant: page.source.tenant,
        state: p.phase().into(),
        issue: p.issue.map(String::from),
        retries: p.retries,
        duplicates: p.duplicates,
        conflicts: p.conflicts,
        ignored: p.ignored,
        total: page.total,
        recent: page
            .recent
            .into_iter()
            .map(|(v, ms)| ObservedText {
                message_id: v.message_id,
                actor: v.actor,
                chat: v.chat,
                group: v.group,
                topic: v.topic,
                text: v.text,
                created: v.created,
                received: ms.to_string(),
            })
            .collect(),
    }))
}
pub async fn reports(State(app): State<App>) -> Result<Json<lumo_wire::ReplyReports>, Failure> {
    if !app.replies {
        return Err(Failure::Forbidden);
    }
    let _guard = manager(&app)?.worker.lock().await;
    let (version, _) = app.store.connection_config().await?;
    let items = app
        .store
        .reply_reports()
        .await?
        .into_iter()
        .map(|r| lumo_wire::ReplyReport {
            id: r.id,
            message_id: r.message,
            chat: r.chat,
            topic: r.topic,
            thread_id: r.thread,
            run_id: r.run,
            state: r.state,
            remote: r.remote,
        })
        .collect();
    Ok(Json(lumo_wire::ReplyReports {
        server_id: app.store.server_id.clone(),
        epoch: app.store.epoch.clone(),
        boot_id: app.boot_id.clone(),
        version: version.to_string(),
        items,
    }))
}
fn saved(request_id: String, v: i64) -> Json<SetupReceipt> {
    Json(SetupReceipt {
        request_id,
        version: v.to_string(),
    })
}
pub async fn receipt(
    State(app): State<App>,
    Path(id): Path<String>,
    Query(q): Query<Target>,
) -> Result<Json<SetupReceipt>, Failure> {
    manager(&app)?;
    verify(&app, &id, &q.server_id, &q.epoch)?;
    let v = app
        .store
        .connection_receipt(id.clone(), None)
        .await?
        .ok_or(Failure::Missing)?;
    Ok(saved(id, v))
}
pub async fn update(
    State(app): State<App>,
    crate::api::Input(cmd): crate::api::Input<ConnectionControl>,
) -> Result<Json<SetupReceipt>, Failure> {
    manager(&app)?;
    verify(&app, &cmd.request_id, &cmd.server_id, &cmd.epoch)?;
    tokio::spawn(change(app, cmd))
        .await
        .map_err(|_| Failure::Internal)?
}
async fn change(app: App, cmd: ConnectionControl) -> Result<Json<SetupReceipt>, Failure> {
    let m = manager(&app)?;
    let mut slot = m.worker.lock().await;
    let digest = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&cmd).map_err(|_| Failure::Invalid)?)
    );
    let id = cmd.request_id;
    if let Some(v) = app
        .store
        .connection_receipt(id.clone(), Some(digest.clone()))
        .await?
    {
        return Ok(saved(id, v));
    }
    if cmd.boot_id != app.boot_id || *app.closing.borrow() {
        return Err(Failure::Target);
    }
    let version = number(cmd.version)?;
    let source = FeishuSource {
        app_id: cmd.app_id,
        tenant: cmd.tenant,
        bot: cmd.bot,
    };
    let start = if app.cards {
        "startCards"
    } else if app.replies {
        "startReply"
    } else {
        "start"
    };
    if !source.valid() || cmd.confirmed != (cmd.operation == start) {
        return Err(Failure::Invalid);
    }
    let (saved_version, saved_source) = app.store.connection_config().await?;
    if version != saved_version || (cmd.operation != "save" && source != saved_source) {
        return Err(Fault::Stale.into());
    }
    let phase = m.status.lock().map_err(|_| Failure::Internal)?.phase();
    let idle = matches!(phase, "stopped" | "failed");
    let generation = match cmd.operation.as_str() {
        "save" if idle => None,
        "stop" if phase != "stopped" => None,
        op if op == start && idle => Some(uuid::Uuid::new_v4().to_string()),
        "save" | "start" | "startReply" | "startCards" | "stop" => return Err(Fault::Stale.into()),
        _ => return Err(Failure::Invalid),
    };
    // A queued old receive must either commit before this transaction or fail
    // its generation check. Never give a replacement both transports at once.
    let v = app
        .store
        .change_connection(
            id.clone(),
            digest,
            version,
            source.clone(),
            generation.clone(),
            (app.live_review, app.replies, app.cards),
        )
        .await?;
    Manager::retire(&mut slot).await;
    *m.status.lock().map_err(|_| Failure::Internal)? = Status::default();
    if let Some(generation) = generation {
        let (stop, rx) = watch::channel(false);
        m.status.lock().map_err(|_| Failure::Internal)?.state = Some("connecting");
        let task = tokio::spawn(worker::run(
            m.dir.clone(),
            m.file.clone(),
            app.store.clone(),
            m.status.clone(),
            source,
            (
                generation,
                app.replies,
                app.tasks.clone().filter(|_| app.cards),
            ),
            rx,
        ));
        *slot = Some(Worker { stop, task });
    }
    Ok(saved(id, v))
}
