//! File traversal is relative to verified, open directory descriptors.
use lumo_domain::{Fault, GitWorkspace, Location, SetupResult};
use lumo_ports::Initializer;
use rustix::{
    fs::{Mode, OFlags, mkdirat, open, openat},
    io::Errno,
    process::{Pid, Signal, kill_process_group, test_kill_process_group},
};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Write},
    os::unix::fs::MetadataExt,
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::Command,
    sync::watch,
    time::timeout,
};

// Keep only counters and known diagnostic categories. Never put arbitrary bytes
// from a subprocess (including split lines and escape sequences) on the board.
#[derive(Default)]
struct Summary {
    bytes: u64,
    hint: Option<&'static str>,
}
async fn drain(mut pipe: impl AsyncRead + Unpin) -> std::io::Result<Summary> {
    let mut summary = Summary::default();
    let mut buf = [0u8; 8192];
    let mut window = Vec::with_capacity(buf.len() + 64);
    loop {
        let n = pipe.read(&mut buf).await?;
        if n == 0 {
            return Ok(summary);
        }
        summary.bytes = summary.bytes.saturating_add(n as u64);
        if summary.hint.is_some() {
            continue;
        }
        window.extend_from_slice(&buf[..n]);
        window.make_ascii_lowercase();
        let text = String::from_utf8_lossy(&window);
        summary.hint = [
            ("permission denied", "权限不足"),
            ("no space left on device", "磁盘空间不足"),
            ("no such file or directory", "文件或目录不存在"),
            ("not found", "未找到命令或资源"),
            ("timed out", "连接超时"),
            ("connection refused", "连接被拒绝"),
        ]
        .into_iter()
        .find_map(|(pattern, hint)| text.contains(pattern).then_some(hint));
        window.drain(..window.len().saturating_sub(64));
    }
}

fn command_limit() -> Duration {
    #[cfg(feature = "test-hooks")]
    if std::env::var_os("LUMO_TEST_SETUP_SHORT_TIMEOUT").is_some() {
        return Duration::from_millis(500);
    }
    Duration::from_secs(300)
}
pub struct SystemSetup;
fn failure(reason: &str) -> Fault {
    Fault::GitPreparation(reason.to_owned())
}
const LIMIT: u64 = 16 * 1024 * 1024;
fn directory(root: &Location, parts: &[&str], create: bool) -> Result<File, Fault> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::NOFOLLOW;
    let mut dir = File::from(open(&root.path, flags, Mode::empty()).map_err(|_| Fault::Workspace)?);
    let meta = dir.metadata().map_err(|_| Fault::Workspace)?;
    if (meta.dev(), meta.ino()) != (root.device, root.inode) {
        return Err(Fault::Workspace);
    }
    for &p in parts {
        if create
            && let Err(err) = mkdirat(&dir, p, Mode::from_raw_mode(0o700))
            && err != Errno::EXIST
        {
            return Err(failure("无法创建初始化目录"));
        }
        dir = File::from(
            openat(&dir, p, flags, Mode::empty()).map_err(|_| failure("目录不存在或包含链接"))?,
        );
    }
    Ok(dir)
}
fn read(root: &Location, parts: &[&str], name: &str) -> Result<Vec<u8>, Fault> {
    let parent = directory(root, parts, false)?;
    let file = File::from(
        openat(
            parent,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK,
            Mode::empty(),
        )
        .map_err(|_| failure("文件不存在、不可读或为链接"))?,
    );
    let meta = file.metadata().map_err(|_| Fault::Workspace)?;
    if !meta.is_file() || meta.nlink() != 1 || meta.len() > LIMIT {
        return Err(failure("请指定单一普通文件，最大 16 MiB"));
    }
    let mut data = Vec::new();
    file.take(LIMIT + 1)
        .read_to_end(&mut data)
        .map_err(|_| Fault::Workspace)?;
    if data.len() as u64 != meta.len() {
        return Err(failure("复制期间文件大小已变化"));
    }
    Ok(data)
}
fn copy_file(
    source: &Location,
    dest: &Location,
    path: &str,
    previous: Option<&str>,
) -> Result<String, Fault> {
    let mut parts: Vec<_> = path.split('/').collect();
    if parts
        .iter()
        .any(|v| matches!(*v, "" | "." | "..") || v.eq_ignore_ascii_case(".git"))
    {
        return Err(Fault::Invalid);
    }
    let name = parts.pop().ok_or(Fault::Invalid)?;
    let data = read(source, &parts, name)?;
    let hash = format!("{:x}", Sha256::digest(&data));
    if let Some(saved) = previous {
        if saved != hash || read(dest, &parts, name)? != data {
            return Err(failure("已复制文件或来源有变化，请手动核对"));
        }
        return Ok(hash);
    }
    let parent = directory(dest, &parts, true)?;
    let mut output = File::from(
        openat(
            &parent,
            name,
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o600),
        )
        .map_err(|_| failure("目标已存在或不可写，未覆盖"))?,
    );
    output
        .write_all(&data)
        .and_then(|_| output.sync_all())
        .map_err(|_| failure("写入未完成，请检查目标文件"))?;
    if read(dest, &parts, name)? != data {
        return Err(failure("无法复核目标文件"));
    }
    Ok(hash)
}
impl Initializer for SystemSetup {
    async fn copy(
        &self,
        r: &GitWorkspace,
        path: &str,
        previous: Option<&str>,
    ) -> Result<String, Fault> {
        let src = r.source.clone();
        let dest = r
            .checkout
            .as_ref()
            .ok_or(Fault::Workspace)?
            .directory
            .clone();
        let name = path.to_string();
        let last = previous.map(str::to_owned);
        tokio::task::spawn_blocking(move || copy_file(&src, &dest, &name, last.as_deref()))
            .await
            .map_err(|_| Fault::Workspace)?
    }
    async fn command(&self, r: &GitWorkspace, mut cancel: watch::Receiver<bool>) -> SetupResult {
        let Some(setup) = &r.setup else {
            return SetupResult::Unknown;
        };
        let stopped = || SetupResult::Failed("初始化已取消，检查现场后可重试或跳过".into());
        if *cancel.borrow() {
            return stopped();
        }
        // Never persist arbitrary stdout/stderr, including output split over frames.
        let mut cmd = Command::new("/bin/sh");
        for (key, _) in std::env::vars_os() {
            if key.as_encoded_bytes().starts_with(b"GIT_") {
                cmd.env_remove(key);
            }
        }
        let Ok(mut child) = cmd
            .arg("-c")
            .arg(&setup.config.command)
            .current_dir(&r.path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .kill_on_drop(true)
            .spawn()
        else {
            return SetupResult::Failed("无法启动初始化命令".into());
        };
        let Some(pid) = child.id().and_then(|p| Pid::from_raw(p as i32)) else {
            return SetupResult::Unknown;
        };
        let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
            return SetupResult::Unknown;
        };
        let drains = async { tokio::try_join!(drain(stdout), drain(stderr)) };
        let wait = async {
            let outcome = tokio::select! {biased;
                _=cancel.changed()=>None,
                res=timeout(command_limit(),child.wait())=>Some(res),
            };
            match outcome {
                Some(Ok(Ok(status))) => Some(Ok(status)),
                Some(Ok(Err(_))) => None,
                _ => {
                    let _ = kill_process_group(pid, Signal::KILL);
                    if !matches!(
                        timeout(Duration::from_secs(5), child.wait()).await,
                        Ok(Ok(_))
                    ) {
                        return None;
                    }
                    Some(Err(if outcome.is_none() {
                        "初始化已取消"
                    } else {
                        "初始化命令超时"
                    }))
                }
            }
        };
        tokio::pin!(drains);
        // Reap the direct child, then bound the wait for inherited streams.
        // A descendant still holding either pipe prevents automatic reuse.
        tokio::pin!(wait);
        let (status, output) = tokio::select! {
            result=&mut wait=>(result,timeout(Duration::from_millis(750), &mut drains).await.ok()),
            streams=&mut drains=>(wait.await,Some(streams)),
        };
        let (Some(status), Some(Ok((out, err)))) = (status, output) else {
            return SetupResult::Unknown;
        };
        if test_kill_process_group(pid) != Err(Errno::SRCH) {
            return SetupResult::Unknown;
        }
        let mut details = format!("标准输出 {} 字节，标准错误 {} 字节", out.bytes, err.bytes);
        if let Some(hint) = err.hint.or(out.hint) {
            details.push('，');
            details.push_str(hint);
        }
        match status {
            Ok(s) if s.success() => {
                SetupResult::Success(format!("命令执行完成，退出码 0。{details}"))
            }
            Ok(s) => SetupResult::Failed(format!("初始化命令失败（{s}）。{details}")),
            Err(reason) => SetupResult::Failed(format!("{reason}。{details}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn recognizes_errors_split_across_buffers_without_echoing_data() {
        let mut message = vec![b'a'; 8190];
        message.extend_from_slice(b"Permission Denied\n");
        let result = drain(message.as_slice()).await.unwrap();
        assert_eq!(result.hint, Some("权限不足"));
        assert_eq!(result.bytes, message.len() as u64);
    }
}
