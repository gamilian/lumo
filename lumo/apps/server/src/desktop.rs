//! The server owns the private data root and its writer lock for this channel's lifetime.
use crate::App;
use anyhow::{Result, ensure};
use lumo_wire::DesktopHost;
use std::{
    fs,
    io::ErrorKind,
    os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{UnixListener, UnixStream},
    sync::mpsc,
    time::timeout,
};

pub(super) struct Channel {
    socket: UnixListener,
    path: PathBuf,
    inode: u64,
    uid: u32,
    managed: bool,
}
impl Channel {
    pub fn bind(root: &Path, managed: bool) -> Result<Self> {
        let path = root.join("desktop.sock");
        let uid = root.metadata()?.uid();
        match path.symlink_metadata() {
            Ok(meta) => {
                ensure!(
                    meta.file_type().is_socket() && meta.uid() == uid,
                    "桌面通道路径被其他文件占用"
                );
                fs::remove_file(&path)?;
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        let socket = UnixListener::bind(&path)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        let inode = path.symlink_metadata()?.ino();
        Ok(Self {
            socket,
            path,
            inode,
            uid,
            managed,
        })
    }
    pub async fn serve(self, app: App, stop: mpsc::Sender<()>) {
        let mut closing = app.closing.subscribe();
        loop {
            let incoming = tokio::select! {biased;
                _=closing.wait_for(|v| *v)=>break,
                r=self.socket.accept()=>r,
            };
            let Ok((stream, _)) = incoming else {
                eprintln!("桌面连接失败，请核实主机状态");
                break;
            };
            if stream.peer_cred().is_ok_and(|c| c.uid() == self.uid)
                && matches!(
                    timeout(Duration::from_secs(1), self.reply(&app, stream)).await,
                    Ok(Ok(true))
                )
            {
                let _ = stop.try_send(());
                break;
            }
        }
    }
    async fn reply(&self, app: &App, mut stream: UnixStream) -> Result<bool> {
        let mut request = String::new();
        BufReader::new((&mut stream).take(96))
            .read_line(&mut request)
            .await?;
        let mut stop = false;
        let bytes = match request.strip_suffix('\n') {
            Some(cmd @ ("info" | "pair")) => {
                let code = if cmd == "pair" {
                    app.access
                        .lock()
                        .ok()
                        .and_then(|mut access| access.desktop_code())
                } else {
                    None
                };
                serde_json::to_vec(&DesktopHost {
                    protocol: 1,
                    server_id: app.store.server_id.clone(),
                    epoch: app.store.epoch.clone(),
                    boot_id: app.boot_id.clone(),
                    port: app.port,
                    managed: self.managed,
                    mode: if !app.profiles.is_empty() {
                        "instances"
                    } else if app.codex.is_some() {
                        "codex"
                    } else if app.tasks.is_some() {
                        "demo"
                    } else {
                        "settings"
                    }
                    .into(),
                    terminal: app.terminals.is_some(),
                    code,
                })?
            }
            Some(cmd) if cmd.starts_with("stop ") => {
                stop = self.managed && cmd.strip_prefix("stop ") == Some(&app.boot_id);
                serde_json::to_vec(&serde_json::json!({"accepted":stop}))?
            }
            _ => return Ok(false),
        };
        stream.write_all(&bytes).await?;
        Ok(stop)
    }
}
impl Drop for Channel {
    fn drop(&mut self) {
        if self
            .path
            .symlink_metadata()
            .is_ok_and(|m| m.ino() == self.inode && m.file_type().is_socket())
        {
            let _ = fs::remove_file(&self.path);
        }
    }
}
