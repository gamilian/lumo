//! One bounded, ordered JSONL transport per native attempt.
use anyhow::{Context, Result, bail, ensure};
use rustix::{
    io::Errno,
    process::{Pid, Signal, kill_process_group, test_kill_process_group},
};
use serde_json::{Value, json};
use std::{collections::VecDeque, path::Path, process::Stdio, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, Command},
    sync::{OwnedSemaphorePermit, Semaphore, mpsc},
    time::timeout,
};

const FRAME: usize = 8 * 1024 * 1024;
struct Frame {
    value: Value,
    _permit: OwnedSemaphorePermit,
}
pub enum StartReply {
    Started(Value),
    Refused(i64),
}
pub struct Rpc {
    child: Child,
    input: Option<ChildStdin>,
    frames: mpsc::Receiver<Frame>,
    early: VecDeque<Frame>,
    seq: u64,
    closed: Option<bool>,
    reader: tokio::task::JoinHandle<bool>,
}
async fn line(reader: &mut (impl AsyncBufRead + Unpin)) -> Result<Vec<u8>> {
    let mut line = vec![];
    loop {
        let bytes = reader.fill_buf().await?;
        ensure!(!bytes.is_empty(), "Codex 连接关闭或帧不完整");
        let end = bytes.iter().position(|b| *b == b'\n');
        let n = end.map_or(bytes.len(), |i| i + 1);
        ensure!(line.len() + n <= FRAME, "Codex 帧过大");
        line.extend_from_slice(&bytes[..n]);
        reader.consume(n);
        if end.is_some() {
            return Ok(line);
        }
    }
}
impl Rpc {
    pub fn spawn(exe: &Path, home: &Path) -> Result<Self> {
        Self::launch(
            Command::new(exe)
                .args(["app-server", "--listen", "stdio://"])
                .current_dir(home),
        )
    }
    pub(crate) fn launch(cmd: &mut Command) -> Result<Self> {
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .process_group(0)
            .spawn()?;
        let mut stdout = BufReader::new(child.stdout.take().context("stdout")?);
        let (tx, frames) = mpsc::channel(256);
        let bytes = Arc::new(Semaphore::new(16 * 1024 * 1024));
        let reader = tokio::spawn(async move {
            loop {
                // Only EOF between complete frames proves that the stream closed.
                match stdout.fill_buf().await {
                    Ok([]) => return true,
                    Err(_) => return false,
                    _ => {}
                }
                let Ok(raw) = line(&mut stdout).await else {
                    return false;
                };
                let Ok(permit) = bytes.clone().try_acquire_many_owned(raw.len() as u32) else {
                    break;
                };
                let Ok(value) = serde_json::from_slice::<Value>(&raw) else {
                    break;
                };
                if !value.is_object()
                    || tx
                        .try_send(Frame {
                            value,
                            _permit: permit,
                        })
                        .is_err()
                {
                    break;
                }
            }
            false
        });
        Ok(Self {
            input: child.stdin.take(),
            child,
            frames,
            early: VecDeque::new(),
            seq: 0,
            closed: None,
            reader,
        })
    }
    pub async fn write(&mut self, value: Value) -> Result<()> {
        let mut data = serde_json::to_vec(&value)?;
        data.push(b'\n');
        timeout(
            Duration::from_secs(5),
            self.input.as_mut().context("stdin")?.write_all(&data),
        )
        .await??;
        Ok(())
    }
    pub async fn send(&mut self, method: &str, params: Value) -> Result<u64> {
        self.seq += 1;
        let id = self.seq;
        self.write(json!({"id":id,"method":method,"params":params}))
            .await?;
        Ok(id)
    }
    pub async fn next(&mut self) -> Result<Value> {
        if let Some(f) = self.early.pop_front() {
            return Ok(f.value);
        }
        Ok(self.frames.recv().await.context("Codex 流中断")?.value)
    }
    pub async fn start(&mut self, method: &str, params: Value) -> Result<StartReply> {
        let id = self.send(method, params).await?;
        self.start_reply(id, false).await
    }
    pub async fn acp_open(&mut self, method: &str, params: Value) -> Result<StartReply> {
        self.write(json!({"jsonrpc":"2.0","id":2,"method":method,"params":params}))
            .await?;
        self.start_reply(2, true).await
    }
    async fn start_reply(&mut self, id: u64, acp: bool) -> Result<StartReply> {
        let response = timeout(Duration::from_secs(15), async {
            loop {
                let frame = self.frames.recv().await.context("会话未响应")?;
                if acp {
                    ensure!(
                        frame.value["jsonrpc"] == "2.0"
                            && (frame.value.get("method").is_none()
                                || frame.value.get("id").is_none()),
                        "会话回执有歧义"
                    );
                }
                if frame.value.get("method").is_none() {
                    ensure!(frame.value["id"] == id, "轮次回执不匹配");
                    return Ok::<_, anyhow::Error>(frame.value);
                }
                ensure!(self.early.len() < 256, "事件积压");
                self.early.push_back(frame);
            }
        })
        .await??;
        if response.get("error").is_none() {
            return Ok(StartReply::Started(
                response.get("result").context("缺少轮次结果")?.clone(),
            ));
        }
        // A protocol rejection is only conclusive on an otherwise quiet stream.
        // Drain to EOF before deciding: contradictory notifications may follow it.
        let error = &response["error"];
        let code = match (error["code"].as_i64(), error["message"].as_str()) {
            (Some(-32601), Some("Method not found")) => -32601,
            (Some(-32602), Some("Invalid params")) => -32602,
            _ => bail!("未核实的轮次错误"),
        };
        ensure!(
            response.get("result").is_none()
                && response
                    .as_object()
                    .is_some_and(|fields| fields.len() == 2 + usize::from(acp))
                && error.as_object().is_some_and(|fields| fields.len() == 2)
                && self.early.is_empty(),
            "轮次回执有歧义"
        );
        ensure!(
            self.close().await && self.frames.is_empty(),
            "轮次收尾未核实"
        );
        Ok(StartReply::Refused(code))
    }
    pub async fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.send(method, params).await?;
        timeout(Duration::from_secs(15), async {
            loop {
                let frame = self.frames.recv().await.context("Codex 未响应")?;
                let v = &frame.value;
                if v.get("method").is_none() && v["id"] == id {
                    if v.get("error").is_none()
                        && let Some(value) = v.get("result")
                    {
                        return Ok(value.clone());
                    }
                    bail!("Codex 拒绝请求 {method}")
                }
                if v.get("id").is_some() {
                    bail!("初始化时收到不支持的请求")
                }
            }
        })
        .await?
    }
    /// A terminal frame describes the turn, not the lifetime of inherited writers.
    pub async fn close(&mut self) -> bool {
        if let Some(result) = self.closed {
            return result;
        }
        // Cancellation can interrupt a refusal drain inside prepare(). A second
        // caller must not poll the same JoinHandle twice or treat it as clean.
        self.closed = Some(false);
        let result = self.drain().await;
        self.closed = Some(result);
        result
    }
    async fn drain(&mut self) -> bool {
        let Some(group) = self.child.id().and_then(|n| Pid::from_raw(n as i32)) else {
            return false;
        };
        self.input.take();
        match timeout(Duration::from_secs(2), self.child.wait()).await {
            Ok(Ok(_)) => {}
            Ok(Err(_)) => return false,
            Err(_) => {
                // Signal only while this connection's unreaped leader owns the PID.
                if self.child.id().is_some() {
                    let _ = kill_process_group(group, Signal::KILL);
                    let _ = timeout(Duration::from_secs(2), self.child.kill()).await;
                }
                return false;
            }
        }
        // Codex can leave brief Git helpers after the protocol stream closes.
        // Keep the lease while they drain; elapsed time alone never frees it.
        timeout(Duration::from_secs(3), async {
            if !matches!((&mut self.reader).await, Ok(true)) {
                return false;
            }
            loop {
                match test_kill_process_group(group) {
                    Err(Errno::SRCH) => return true,
                    Ok(()) => tokio::time::sleep(Duration::from_millis(25)).await,
                    Err(_) => return false,
                }
            }
        })
        .await
        .unwrap_or(false)
    }
}
impl Drop for Rpc {
    fn drop(&mut self) {
        self.reader.abort()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn jsonl_does_not_accept_partial_or_oversized_frames() {
        let mut r = BufReader::with_capacity(2, "你好\n{}".as_bytes());
        assert_eq!(line(&mut r).await.unwrap(), "你好\n".as_bytes());
        assert!(line(&mut r).await.is_err());
        let data = vec![0; FRAME + 1];
        assert!(line(&mut data.as_slice()).await.is_err());
    }
}
