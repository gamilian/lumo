use crate::{
    App, Failure,
    access::Identity,
    api::{Input, verify},
};
use axum::{
    Extension, Json,
    extract::{
        Query, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    response::Response,
};
use lumo_app::{
    Fault, TerminalRecord, TerminalRequest, ThreadId,
    terminal::{AttachError, Attachment, Event, Terminal},
};
use lumo_runner::terminal::Shell;
use lumo_wire::{AttachTerminal, LastTerminal, TerminalCommand, TerminalView};
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::{sync::Mutex, time::timeout};

#[derive(Default)]
pub struct Service {
    live: Mutex<HashMap<String, Arc<Terminal>>>,
}
impl Service {
    pub async fn drain(&self) -> anyhow::Result<()> {
        timeout(Duration::from_secs(7), async {
            loop {
                let live = self.live.lock().await;
                if live.is_empty() {
                    return;
                }
                for term in live.values() {
                    term.close()
                }
                drop(live);
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await?;
        Ok(())
    }
}
fn service(app: &App) -> Result<&Service, Failure> {
    app.terminals.as_ref().ok_or(Failure::Forbidden)
}
fn active(app: &App, who: &Identity) -> bool {
    !*app.closing.borrow() && app.access.lock().is_ok_and(|a| a.active(&who.id))
}
fn view(r: TerminalRecord) -> TerminalView {
    let q = r.request;
    TerminalView {
        id: q.id,
        boot_id: q.boot,
        thread_id: q.thread.0,
        path: q.path,
        repository: q.repository,
        state: r.state,
    }
}
fn parse(app: &App, q: TerminalCommand) -> Result<TerminalRequest, Failure> {
    service(app)?;
    verify(app, &q.request_id, &q.server_id, &q.epoch)?;
    verify(app, &q.thread_id, &q.server_id, &q.epoch)?;
    if q.boot_id != app.boot_id {
        return Err(Failure::Target);
    }
    Ok(TerminalRequest {
        id: q.request_id,
        thread: ThreadId(q.thread_id),
        boot: q.boot_id,
        repository: q.repository,
        path: q.path,
    })
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Lookup {
    server_id: String,
    epoch: String,
    thread_id: String,
    id: Option<String>,
}
pub async fn latest(
    State(app): State<App>,
    Query(q): Query<Lookup>,
) -> Result<Json<LastTerminal>, Failure> {
    service(&app)?;
    verify(&app, &q.thread_id, &q.server_id, &q.epoch)?;
    Ok(Json(LastTerminal {
        record: app
            .store
            .terminal(ThreadId(q.thread_id), q.id)
            .await?
            .map(view),
    }))
}
pub async fn open(
    State(app): State<App>,
    Extension(who): Extension<Identity>,
    Input(q): Input<TerminalCommand>,
) -> Result<Json<TerminalView>, Failure> {
    let req = parse(&app, q)?;
    // A disconnected HTTP caller cannot abandon a reserved PTY.
    tokio::spawn(async move {
        let tasks = app.tasks.as_ref().ok_or(Failure::Forbidden)?;
        let mut live = service(&app)?.live.lock().await;
        if let Some(old) = app
            .store
            .terminal(req.thread.clone(), Some(req.id.clone()))
            .await?
        {
            if old.request != req {
                return Err(Fault::Reused.into());
            }
            return Ok(Json(view(old)));
        }
        let root = tasks.terminal_target(&req).await?;
        if !active(&app, &who) {
            return Err(Failure::Unauthorized);
        }
        app.store
            .reserve_terminal(
                req.clone(),
                root.clone(),
                app.codex.is_some() || !app.profiles.is_empty(),
            )
            .await?;
        let shell = if active(&app, &who) {
            Shell::spawn(&root).ok()
        } else {
            None
        };
        let Some(shell) = shell else {
            app.store.finish_terminal(req.id.clone(), "failed").await?;
            return Ok(Json(view(TerminalRecord {
                request: req,
                state: "failed".into(),
            })));
        };
        let (term, io, pump) = Terminal::channel();
        let id = req.id.clone();
        live.insert(id.clone(), term);
        let host = app.clone();
        tokio::spawn(async move {
            let clean = tokio::spawn(shell.drive(io)).await.unwrap_or(false);
            let _ = pump.await;
            let state = if clean { "ended" } else { "unknown" };
            if host.store.finish_terminal(id.clone(), state).await.is_err() {
                eprintln!("终端退出记录未保存，请保留目录并核实现场");
            }
            if let Some(service) = &host.terminals {
                service.live.lock().await.remove(&id);
            }
        });
        Ok(Json(view(TerminalRecord {
            request: req,
            state: "live".into(),
        })))
    })
    .await
    .map_err(|_| Failure::Internal)?
}
pub async fn end(
    State(app): State<App>,
    Input(q): Input<TerminalCommand>,
) -> Result<Json<TerminalView>, Failure> {
    let req = parse(&app, q)?;
    let live = service(&app)?.live.lock().await;
    let record = app
        .store
        .terminal(req.thread.clone(), Some(req.id.clone()))
        .await?
        .ok_or(Failure::Missing)?;
    if record.request != req {
        return Err(Failure::Target);
    }
    if let Some(term) = live.get(&req.id) {
        term.close()
    }
    Ok(Json(view(record)))
}
pub async fn stream(
    State(app): State<App>,
    Extension(who): Extension<Identity>,
    ws: WebSocketUpgrade,
) -> Result<Response, Failure> {
    service(&app)?;
    Ok(ws
        .max_frame_size(16384)
        .max_message_size(16384)
        .on_upgrade(move |mut socket| async move {
            let mut closing = app.closing.subscribe();
            tokio::select! {
                _ = closing.wait_for(|v| *v) => {},
                _ = attach(&app, &who, &mut socket) => {},
            }
        }))
}
async fn attach(app: &App, who: &Identity, ws: &mut WebSocket) -> Option<()> {
    let Message::Text(raw) = timeout(Duration::from_secs(5), ws.recv())
        .await
        .ok()??
        .ok()?
    else {
        return None;
    };
    let q: AttachTerminal = serde_json::from_str(&raw).ok()?;
    verify(app, &q.id, &q.server_id, &q.epoch).ok()?;
    if q.boot_id != app.boot_id || q.csrf != who.csrf || !active(app, who) {
        return None;
    }
    let record = app
        .store
        .terminal(ThreadId(q.thread_id), Some(q.id.clone()))
        .await
        .ok()??;
    if record.request.boot != app.boot_id || record.state != "live" {
        return None;
    }
    let term = service(app).ok()?.live.lock().await.get(&q.id)?.clone();
    let result = match term.attach(q.sequence.parse().ok()?, q.takeover, q.reset) {
        Ok(lease) => serve(app, who, ws, lease).await,
        Err(e) => e,
    };
    let reason = match result {
        AttachError::Busy => "busy",
        AttachError::Gap => "gap",
        AttachError::Closed => "closed",
    };
    let _ = timeout(
        Duration::from_secs(1),
        ws.send(Message::Text(reason.into())),
    )
    .await;
    Some(())
}
async fn transmit(ws: &mut WebSocket, msg: Message) -> bool {
    matches!(
        timeout(Duration::from_secs(4), ws.send(msg)).await,
        Ok(Ok(()))
    )
}
fn decode_input(data: &[u8]) -> Option<Event> {
    match data {
        [0, rest @ ..] if !rest.is_empty() => Some(Event::Bytes(rest.to_vec())),
        [1, a, b, c, d] => {
            let rows = u16::from_be_bytes([*a, *b]);
            let cols = u16::from_be_bytes([*c, *d]);
            ((2..=300).contains(&rows) && (2..=500).contains(&cols))
                .then_some(Event::Resize(rows, cols))
        }
        _ => None,
    }
}
async fn serve(
    app: &App,
    who: &Identity,
    ws: &mut WebSocket,
    mut lease: Attachment,
) -> AttachError {
    let mut seq = lease.start;
    let mut pending = false;
    let mut live = false;
    if !transmit(
        ws,
        Message::Text(
            format!(
                "start {seq} {} {} {}",
                lease.replay_end, lease.size.0, lease.size.1
            )
            .into(),
        ),
    )
    .await
    {
        return AttachError::Closed;
    }
    let mut check = tokio::time::interval(Duration::from_millis(500));
    let mut sent = tokio::time::Instant::now();
    loop {
        if !active(app, who) {
            break;
        }
        if !pending {
            if !live && seq == lease.replay_end {
                if !transmit(ws, Message::Text("live".into())).await {
                    break;
                }
                live = true;
            }
            match lease.frame(seq) {
                Err(e) => return e,
                Ok(None) => {}
                Ok(Some(event)) => {
                    let mut bytes = Vec::new();
                    match &*event {
                        Event::Bytes(data) => {
                            bytes.push(0);
                            bytes.extend_from_slice(data)
                        }
                        Event::Resize(r, c) => {
                            bytes.push(1);
                            bytes.extend(r.to_be_bytes());
                            bytes.extend(c.to_be_bytes());
                        }
                    }
                    if !transmit(ws, Message::Binary(bytes.into())).await {
                        break;
                    }
                    pending = true;
                    sent = tokio::time::Instant::now();
                }
            }
        }
        tokio::select! {
            _ = check.tick() => {
                if pending && sent.elapsed() > Duration::from_secs(15) { break; }
            },
            _ = lease.updates.changed() => {
                if let Err(e) = lease.frame(seq) { return e; }
            },
            msg = ws.recv() => {
                if !active(app,who) { break; }
                match msg {
                    Some(Ok(Message::Text(s))) if pending && s.as_str() == format!("ack {seq}") => {
                        seq += 1;
                        pending = false;
                    },
                    Some(Ok(Message::Binary(data))) if live => {
                        if !decode_input(&data).is_some_and(|event| lease.send(event)) { break; }
                    },
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => {},
                    _ => break,
                }
            }
        }
    }
    AttachError::Closed
}
