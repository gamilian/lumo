//! The server owns the PTY across browser disconnects.
use lumo_domain::Location;
use lumo_ports::{TerminalInput as Event, TerminalIo};
use pty_process::{Command, Size};
use rustix::{
    fs::{Mode, OFlags, open},
    process::{Pid, fchdir, getsid},
};
use std::{fs::File, io, os::unix::fs::MetadataExt, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Child,
    time::timeout,
};

pub struct Shell {
    child: Child,
    pty: pty_process::Pty,
}
impl Shell {
    pub fn spawn(location: &Location) -> anyhow::Result<Self> {
        let dir = File::from(open(
            &location.path,
            OFlags::DIRECTORY | OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?);
        let meta = dir.metadata()?;
        anyhow::ensure!(
            (meta.dev(), meta.ino()) == (location.device, location.inode),
            "目录已变化"
        );
        let (pty, slave) = pty_process::open()?;
        pty.resize(Size::new(24, 80))?;
        let command = Command::new("/bin/bash")
            .args(["--noprofile", "--norc", "-i"])
            .env_clear()
            .env("HOME", std::env::var_os("HOME").unwrap_or_default())
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env(
                "LANG",
                std::env::var_os("LANG").unwrap_or_else(|| "en_US.UTF-8".into()),
            )
            .env("TERM", "xterm-256color")
            .env("HISTFILE", "/dev/null")
            .env("PS1", "lumo$ ")
            .kill_on_drop(true);
        // SAFETY: fchdir is async-signal-safe. The descriptor pins the checked inode.
        let child = unsafe { command.pre_exec(move || fchdir(&dir).map_err(io::Error::from)) }
            .spawn(slave)?;
        Ok(Self { child, pty })
    }
    pub async fn drive(self, mut io: TerminalIo) -> bool {
        let Self { mut child, pty } = self;
        let Some(pid) = child.id().and_then(|p| Pid::from_raw(p as i32)) else {
            return false;
        };
        let (mut reader, mut writer) = pty.into_split();
        let output = io.output.clone();
        let mut reader_task = tokio::spawn(async move {
            let mut buf = [0; 8192];
            loop {
                match reader.read(&mut buf).await {
                    Ok(0) => return true,
                    Ok(n) => {
                        if output.send(Event::Bytes(buf[..n].to_vec())).await.is_err() {
                            return false;
                        }
                    }
                    Err(e) => return cfg!(target_os = "linux") && e.raw_os_error() == Some(5),
                }
            }
        });
        let mut write_stop = io.stop.clone();
        let input = async {
            loop {
                let Some((owner, event)) = io.input.recv().await else {
                    break;
                };
                if *io.control.borrow_and_update() != owner {
                    continue;
                }
                match event {
                    Event::Bytes(data) => {
                        tokio::select! {
                            biased;
                            _ = io.control.changed() => continue,
                            result = writer.write_all(&data) => if result.is_err() { break; }
                        }
                    }
                    Event::Resize(rows, cols) => {
                        if writer.resize(Size::new(rows, cols)).is_err()
                            || io.output.send(Event::Resize(rows, cols)).await.is_err()
                        {
                            break;
                        }
                    }
                }
            }
        };
        let mut eof = None;
        let exited = tokio::select! {
            result = child.wait() => result.is_ok(),
            _ = write_stop.wait_for(|v| *v) => false,
            _ = input => false,
            result = &mut reader_task => {
                eof = Some(result.unwrap_or(false));
                false
            }
        };
        drop(writer);
        if !exited && child.id().is_some() {
            let _ = child.start_kill();
            if !matches!(
                timeout(Duration::from_secs(2), child.wait()).await,
                Ok(Ok(_))
            ) {
                reader_task.abort();
                return false;
            }
        }
        let clean = match eof {
            Some(v) => v,
            None => match timeout(Duration::from_secs(1), &mut reader_task).await {
                Ok(Ok(v)) => v,
                _ => {
                    reader_task.abort();
                    false
                }
            },
        };
        clean
            && tokio::task::spawn_blocking(move || session_empty(pid))
                .await
                .unwrap_or(false)
    }
}
// Job control creates separate process groups. Also check the original session.
fn session_empty(sid: Pid) -> bool {
    #[cfg(target_os = "linux")]
    let pids = {
        let Ok(entries) = std::fs::read_dir("/proc") else {
            return false;
        };
        let mut pids = vec![];
        for entry in entries {
            let Ok(e) = entry else { return false };
            if let Ok(pid) = e.file_name().to_string_lossy().parse::<i32>() {
                pids.push(pid)
            }
        }
        pids
    };
    #[cfg(not(target_os = "linux"))]
    let pids = {
        let Ok(output) = std::process::Command::new("/bin/ps")
            .args(["-axo", "pid="])
            .output()
        else {
            return false;
        };
        if !output.status.success() {
            return false;
        }
        let Ok(pids) = String::from_utf8_lossy(&output.stdout)
            .split_whitespace()
            .map(str::parse::<i32>)
            .collect::<Result<Vec<_>, _>>()
        else {
            return false;
        };
        pids
    };
    !pids.is_empty()
        && pids
            .into_iter()
            .filter_map(Pid::from_raw)
            .all(|pid| match getsid(Some(pid)) {
                Ok(id) => id != sid,
                Err(e) => e == rustix::io::Errno::SRCH,
            })
}
