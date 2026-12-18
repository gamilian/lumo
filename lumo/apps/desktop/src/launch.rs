//! Local discovery only. The server owns the database and server.lock.
use anyhow::{Context, Result, bail, ensure};
use lumo_wire::DesktopHost;
use std::{
    env,
    fs::{self, DirBuilder, File, OpenOptions, TryLockError},
    io::{ErrorKind, Read, Write},
    os::unix::{
        fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt},
        net::UnixStream,
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

pub struct Launch {
    pub root: PathBuf,
    pub start: bool,
}
fn private(meta: &fs::Metadata) -> bool {
    meta.uid() == rustix::process::geteuid().as_raw() && meta.mode() & 0o077 == 0
}
fn lock(path: &Path, create: bool) -> Result<Option<File>> {
    let file = match OpenOptions::new()
        .read(true)
        .write(true)
        .create(create)
        .truncate(false)
        .mode(0o600)
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32)
        .open(path)
    {
        Ok(f) => f,
        Err(e) if !create && e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let m = file.metadata()?;
    ensure!(
        private(&m) && m.is_file() && m.nlink() == 1,
        "启动锁无法核实"
    );
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(e) => Err(e.into()),
    }
}
impl Launch {
    pub fn options() -> Result<Self> {
        let mut args = env::args_os().skip(1);
        let (root, start) = match (args.next(), args.next(), args.next()) {
            (None, None, None) => (
                PathBuf::from(env::var_os("HOME").context("无法确认主目录")?)
                    .join("Library/Application Support/Lumo/Trial"),
                true,
            ),
            (Some(flag), Some(dir), None) if flag == "--connect" => (PathBuf::from(dir), false),
            _ => bail!("用法 lumo-desktop [--connect 数据目录]"),
        };
        ensure!(root.is_absolute(), "请使用数据目录的绝对路径");
        Ok(Self { root, start })
    }
    fn validate(&self) -> Result<()> {
        let m = self
            .root
            .symlink_metadata()
            .context("请检查数据目录是否可用")?;
        ensure!(private(&m) && m.is_dir(), "请使用当前用户独占的 0700 目录");
        ensure!(
            self.root.join("desktop.sock").as_os_str().len() < 104,
            "数据目录过长，无法使用本机通道"
        );
        Ok(())
    }
    fn exchange(&self, command: &str) -> Result<Vec<u8>> {
        self.validate()?;
        let socket = self.root.join("desktop.sock");
        let m = socket.symlink_metadata()?;
        ensure!(
            private(&m) && m.file_type().is_socket(),
            "请检查本机通道类型和权限"
        );
        let mut stream = UnixStream::connect(socket)?;
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        stream.set_write_timeout(Some(Duration::from_secs(2)))?;
        writeln!(stream, "{command}")?;
        let mut data = Vec::new();
        stream.take(2049).read_to_end(&mut data)?;
        ensure!(data.len() <= 2048, "启动通道响应过大");
        Ok(data)
    }
    pub fn host(&self, pair: bool) -> Result<DesktopHost> {
        let data = self.exchange(if pair { "pair" } else { "info" })?;
        let h: DesktopHost = serde_json::from_slice(&data).context("请检查桌面与主机的版本")?;
        ensure!(
            h.protocol == 1
                && h.port != 0
                && [h.server_id.as_str(), h.boot_id.as_str(), h.epoch.as_str()]
                    .iter()
                    .all(|s| s.len() == 36 && s.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'))
                && matches!(h.mode.as_str(), "demo" | "settings" | "codex" | "instances"),
            "主机版本或标识不兼容"
        );
        ensure!(
            !self.start || (h.managed && h.mode == "demo" && !h.terminal),
            "试用目录已有其他模式的服务，请明确使用 --connect"
        );
        ensure!(
            !pair
                || h.code
                    .as_ref()
                    .is_some_and(|c| c.len() == 32 && c.bytes().all(|b| b.is_ascii_hexdigit())),
            "配对码暂不可用，请稍后重试"
        );
        Ok(h)
    }
    pub fn stop(&self, boot: &str) -> Result<()> {
        let current = self.host(false)?;
        ensure!(
            self.start && current.managed && current.boot_id == boot,
            "仅可停止刚刚核实的试用主机"
        );
        let result: serde_json::Value =
            serde_json::from_slice(&self.exchange(&format!("stop {boot}"))?)?;
        ensure!(result["accepted"] == true, "主机没有确认停机");
        Ok(())
    }
    pub fn wait_stopped(&self) -> bool {
        let deadline = Instant::now() + Duration::from_secs(12);
        while Instant::now() < deadline {
            match lock(&self.root.join("server.lock"), false) {
                Ok(Some(_)) => return true,
                Ok(None) => thread::sleep(Duration::from_millis(120)),
                Err(_) => break,
            }
        }
        false
    }
    pub fn discover(&self) -> Result<DesktopHost> {
        if self.start {
            DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&self.root)?;
        }
        self.validate()?;
        let deadline = Instant::now() + Duration::from_secs(12);
        let mut coordinator = None;
        let mut started = false;
        loop {
            match self.host(false) {
                Ok(h) => return Ok(h),
                Err(e)
                    if e.downcast_ref::<std::io::Error>().is_some_and(|e| {
                        matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused)
                    }) => {}
                Err(e) => return Err(e),
            }
            if self.start && coordinator.is_none() {
                coordinator = lock(&self.root.join("desktop.lock"), true)?;
                if coordinator.is_some() {
                    // Recheck after acquiring the launch lock. A live writer can be
                    // preparing, closing or running without desktop support.
                    let owner = self.root.join("server.lock");
                    let vacant = if owner.try_exists()? {
                        lock(&owner, false)?.is_some()
                    } else {
                        true
                    };
                    if vacant {
                        let exe = env::current_exe()?.with_file_name("lumo-server");
                        let mut child = Command::new(exe)
                            .args([
                                "--desktop-managed",
                                "--demo-agent",
                                "--disable-codex",
                                "--port",
                                "0",
                                "--data-dir",
                            ])
                            .arg(&self.root)
                            .current_dir(&self.root)
                            .stdin(Stdio::null())
                            .stdout(Stdio::null())
                            .stderr(Stdio::null())
                            .process_group(0)
                            .spawn()
                            .context("无法启动随附的 Lumo Server，请检查安装目录")?;
                        thread::spawn(move || {
                            let _ = child.wait();
                        });
                        started = true;
                    }
                }
            }
            if Instant::now() >= deadline {
                if started {
                    bail!("试用主机未就绪，请检查安装、磁盘空间和数据版本")
                }
                bail!("等待主机超时，请核对目录及 Server 的 --desktop 选项")
            }
            thread::sleep(Duration::from_millis(120));
        }
    }
}
