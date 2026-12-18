use super::{Arc, FeishuSource, Mutex, PathBuf, Status, watch};
use lumo_app::{FeishuText, Received};
use lumo_store::Store;
use rustix::fs::{Mode, OFlags, open};
use serde::Deserialize;
use std::{
    fs::File, io::Read, os::unix::fs::MetadataExt, path::Path, process::Stdio, time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdin, ChildStdout, Command},
    time::{Instant, timeout},
};

type Shared = Arc<Mutex<Status>>;
type Result<T> = std::result::Result<T, &'static str>;
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Credential {
    app_id: String,
    app_secret: String,
}
fn private(file: &File) -> bool {
    file.metadata().is_ok_and(|m| {
        m.is_file()
            && m.nlink() == 1
            && m.uid() == rustix::process::geteuid().as_raw()
            && m.mode() & 0o077 == 0
    })
}
fn acquire(app: &str) -> Result<File> {
    let uid = rustix::process::geteuid().as_raw();
    let path = format!("/tmp/lumo-feishu-{uid}-{}.lock", app.to_ascii_lowercase());
    let f = File::from(
        open(
            path,
            OFlags::CREATE | OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK,
            Mode::RUSR | Mode::WUSR,
        )
        .map_err(|_| "lock")?,
    );
    if !private(&f) {
        return Err("lock");
    }
    f.try_lock().map_err(|_| "occupied")?;
    Ok(f)
}
fn secret(path: &Path, app: &str) -> Option<String> {
    if !path.is_absolute() {
        return None;
    }
    let file = File::from(
        open(
            path,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .ok()?,
    );
    if !private(&file) {
        return None;
    }
    let mut input = Vec::new();
    file.take(4097).read_to_end(&mut input).ok()?;
    if input.len() > 4096 {
        return None;
    }
    let c: Credential = serde_json::from_slice(&input).ok()?;
    (c.app_id == app
        && !c.app_secret.is_empty()
        && c.app_secret.len() <= 512
        && c.app_secret.bytes().all(|v| v.is_ascii_graphic()))
    .then_some(c.app_secret)
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
enum Frame {
    Ready,
    Reconnecting,
    Heartbeat,
    Poll,
    Click {
        seq: u64,
        click: lumo_app::CardClick,
    },
    Abandon {
        id: String,
    },
    Verified {
        id: String,
        valid: bool,
    },
    Result {
        id: String,
        state: String,
        remote: Option<String>,
    },
    Failed {
        reason: String,
    },
    Message {
        seq: u64,
        event: Option<FeishuText>,
    },
}
#[derive(Default)]
enum Delivery {
    #[default]
    Idle,
    AfterCard,
    Checking(String, bool),
    Sending(String, bool),
}
impl Delivery {
    async fn handle(
        &mut self,
        w: &Worker,
        connected: bool,
        frame: Frame,
    ) -> Result<serde_json::Value> {
        use serde_json::json;
        let generation = w.generation.clone();
        let msg = match frame {
            Frame::Poll if matches!(self, Self::Idle | Self::AfterCard) => {
                if !connected {
                    return Ok(json!({"kind":"idle"}));
                }
                if matches!(self, Self::AfterCard) {
                    *self = Self::Idle;
                    if let Some(target) = w
                        .store
                        .next_reply(generation.clone())
                        .await
                        .map_err(|_| "storage")?
                    {
                        *self = Self::Checking(target.id.clone(), false);
                        return Ok(json!({"kind":"check","id":target.id,"event":target.event}));
                    }
                }
                if w.cards.is_some()
                    && let Some(card) = w
                        .store
                        .next_card(generation.clone())
                        .await
                        .map_err(|_| "storage")?
                {
                    *self = Self::Checking(card.id.clone(), true);
                    return Ok(
                        json!({"kind":"check","id":card.id,"event":card.event,"card":true,"remote":card.remote}),
                    );
                }
                let Some(target) = w
                    .store
                    .next_reply(generation)
                    .await
                    .map_err(|_| "storage")?
                else {
                    return Ok(json!({"kind":"idle"}));
                };
                *self = Self::Checking(target.id.clone(), false);
                json!({"kind":"check","id":target.id,"event":target.event})
            }
            Frame::Abandon { id } if matches!(self,Self::Checking(key,_) if *key==id) => {
                *self = Self::Idle;
                json!({"kind":"idle"})
            }
            Frame::Verified { id, valid } if matches!(self,Self::Checking(key,_) if *key==id) => {
                let card = matches!(self, Self::Checking(_, true));
                *self = Self::Idle;
                if !connected {
                    return Ok(json!({"kind":"idle"}));
                }
                if card {
                    *self = Self::AfterCard;
                    let Some(data) = w
                        .store
                        .mark_card(generation, id.clone(), valid)
                        .await
                        .map_err(|_| "storage")?
                    else {
                        return Ok(json!({"kind":"idle"}));
                    };
                    *self = Self::Sending(id.clone(), true);
                    return Ok(json!({"kind":"send","id":id,"card":data}));
                }
                let Some(body) = w
                    .store
                    .mark_reply(generation, id.clone(), valid)
                    .await
                    .map_err(|_| "storage")?
                else {
                    return Ok(json!({"kind":"idle"}));
                };
                *self = Self::Sending(id.clone(), false);
                json!({"kind":"send","id":id,"body":body})
            }
            Frame::Result { id, state, remote } if matches!(self,Self::Sending(key,_) if *key==id) =>
            {
                let card = matches!(self, Self::Sending(_, true));
                if card {
                    w.store.finish_card(generation, id, state, remote).await
                } else {
                    w.store.finish_reply(generation, id, state, remote).await
                }
                .map_err(|_| "storage")?;
                *self = if card { Self::AfterCard } else { Self::Idle };
                json!({"kind":"idle"})
            }
            _ => return Err("protocol"),
        };
        Ok(msg)
    }
}
struct Worker {
    store: Arc<Store>,
    status: Shared,
    source: FeishuSource,
    generation: String,
    replies: bool,
    cards: Option<crate::TaskService>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.store.connection_ready(&self.generation, false);
    }
}
impl Worker {
    fn update(&self, cb: impl FnOnce(&mut Status)) -> Result<()> {
        cb(&mut *self.status.lock().map_err(|_| "component")?);
        Ok(())
    }
    async fn pump(&self, mut input: ChildStdin, output: ChildStdout, key: String) -> Result<()> {
        let protocol = if self.cards.is_some() {
            4
        } else if self.replies {
            3
        } else {
            2
        };
        let init = serde_json::json!({"protocol":protocol,"source":self.source,"secret":key});
        let mut delivery = Delivery::default();
        input
            .write_all(format!("{init}\n").as_bytes())
            .await
            .map_err(|_| "component")?;
        let mut reader = BufReader::new(output);
        let mut sequence = 0;
        let mut connected = false;
        let mut deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let mut line = String::new();
            let limit = if connected {
                Duration::from_secs(12)
            } else {
                deadline.saturating_duration_since(Instant::now())
            };
            if limit.is_zero() {
                return Err("timeout");
            }
            timeout(limit, (&mut reader).take(65537).read_line(&mut line))
                .await
                .map_err(|_| "timeout")?
                .map_err(|_| "component")?;
            if line.len() > 65536 || !line.ends_with('\n') {
                return Err("component");
            }
            match serde_json::from_str(&line).map_err(|_| "protocol")? {
                Frame::Ready => {
                    self.store.connection_ready(&self.generation, true);
                    connected = true;
                    self.update(|s| {
                        s.state = Some("connected");
                        s.issue = None
                    })?;
                }
                Frame::Reconnecting => {
                    self.store.connection_ready(&self.generation, false);
                    if connected {
                        deadline = Instant::now() + Duration::from_secs(30);
                        connected = false;
                    }
                    self.update(|s| {
                        s.state = Some("reconnecting");
                        s.retries = s.retries.saturating_add(1)
                    })?;
                }
                Frame::Heartbeat => (),
                f @ (Frame::Poll
                | Frame::Abandon { .. }
                | Frame::Verified { .. }
                | Frame::Result { .. }) => {
                    if !self.replies {
                        return Err("protocol");
                    }
                    let msg = delivery.handle(self, connected, f).await?;
                    timeout(
                        Duration::from_secs(3),
                        input.write_all(format!("{msg}\n").as_bytes()),
                    )
                    .await
                    .map_err(|_| "timeout")?
                    .map_err(|_| "component")?;
                }
                Frame::Click { seq, click } => {
                    let tasks = self.cards.as_ref().ok_or("protocol")?;
                    let result = if !connected {
                        "stale"
                    } else {
                        match tasks.click_card(self.generation.clone(), click).await {
                            Ok(()) => "accepted",
                            Err(lumo_app::Fault::Storage) => "unavailable",
                            Err(_) => "stale",
                        }
                    };
                    let reply = serde_json::json!({"kind":"clickAck","seq":seq,"result":result});
                    timeout(
                        Duration::from_secs(3),
                        input.write_all(format!("{reply}\n").as_bytes()),
                    )
                    .await
                    .map_err(|_| "timeout")?
                    .map_err(|_| "component")?;
                }
                Frame::Failed { reason } => {
                    return Err(match reason.as_str() {
                        "unstable" => "unstable",
                        "identity" => "identity",
                        "auth" => "auth",
                        _ => "network",
                    });
                }
                Frame::Message { seq, event } => {
                    if !connected || seq != sequence {
                        return Err("protocol");
                    }
                    sequence += 1;
                    let result = match event {
                        None => {
                            self.update(|s| s.ignored = s.ignored.saturating_add(1))?;
                            "ignored"
                        }
                        Some(event) if !self.source.admits(&event) => "conflict",
                        Some(event) => match self
                            .store
                            .observe_feishu(self.generation.clone(), event)
                            .await
                            .map_err(|_| "storage")?
                        {
                            Received::Stored => "stored",
                            Received::Duplicate => {
                                self.update(|s| s.duplicates = s.duplicates.saturating_add(1))?;
                                "duplicate"
                            }
                            Received::Conflict => "conflict",
                        },
                    };
                    if result == "conflict" {
                        self.update(|s| s.conflicts = s.conflicts.saturating_add(1))?
                    }
                    let reply = serde_json::json!({"seq":seq,"result":result});
                    timeout(
                        Duration::from_secs(3),
                        input.write_all(format!("{reply}\n").as_bytes()),
                    )
                    .await
                    .map_err(|_| "timeout")?
                    .map_err(|_| "component")?;
                }
            }
        }
    }
    async fn listen(
        &self,
        dir: PathBuf,
        path: PathBuf,
        mut stop: watch::Receiver<bool>,
    ) -> Result<()> {
        if !dir.is_absolute() {
            return Err("component");
        }
        let app = self.source.app_id.clone();
        let pending = tokio::task::spawn_blocking(move || -> Result<_> {
            Ok((acquire(&app)?, secret(&path, &app).ok_or("credential")?))
        });
        let (lock, key) = tokio::select! {
            biased;
            _=stop.wait_for(|v|*v)=>return Ok(()),
            r=timeout(Duration::from_secs(5),pending)=>r.map_err(|_|"timeout")?.map_err(|_|"component")??,
        };
        if *stop.borrow() {
            return Ok(());
        }
        let mut command = Command::new(dir.join("node"));
        command
            .arg(dir.join("connect.mjs"))
            .env_clear()
            .current_dir("/")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        // SAFETY: fcntl is async-signal-safe. Only this child inherits the open
        // lock description, so a crashed parent cannot admit a second consumer.
        unsafe {
            command.pre_exec(move || {
                rustix::io::fcntl_setfd(&lock, rustix::io::FdFlags::empty())
                    .map_err(std::io::Error::from)
            });
        }
        let mut child = command.spawn().map_err(|_| "component")?;
        let input = child.stdin.take().ok_or("component")?;
        let output = child.stdout.take().ok_or("component")?;
        let result =
            tokio::select! {biased;_=stop.wait_for(|v|*v)=>Ok(()),r=self.pump(input,output,key)=>r};
        self.store.connection_ready(&self.generation, false);
        let _ = child.start_kill();
        timeout(Duration::from_secs(4), child.wait())
            .await
            .map_err(|_| "exit")?
            .map_err(|_| "exit")?;
        result
    }
}
pub(super) async fn run(
    dir: PathBuf,
    file: PathBuf,
    store: Arc<Store>,
    status: Shared,
    source: FeishuSource,
    mode: (String, bool, Option<crate::TaskService>),
    stop: watch::Receiver<bool>,
) {
    let w = Worker {
        store,
        status,
        source,
        generation: mode.0,
        replies: mode.1,
        cards: mode.2,
    };
    let result = w.listen(dir, file, stop).await;
    let retired = w
        .store
        .retire_connection(w.generation.clone())
        .await
        .map_err(|_| "storage");
    if let Err(e) = retired.and(result) {
        let _ = w.update(|s| {
            s.state = Some("failed");
            s.issue = Some(e)
        });
    }
}
