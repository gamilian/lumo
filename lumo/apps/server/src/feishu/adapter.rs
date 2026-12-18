use super::{App, Options};
use anyhow::{Context, Result, ensure};
use lumo_app::{FeishuText, Received};
use serde::{Deserialize, Serialize};
use std::process::Stdio;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdin, ChildStdout, Command},
    time::{Duration, timeout},
};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Source {
    app_id: String,
    tenant: String,
    bot: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Frame {
    seq: u32,
    event: Option<FeishuText>,
}
async fn pump(app: &App, opts: &Options, mut send: ChildStdin, out: ChildStdout) -> Result<()> {
    let file = opts.file.as_ref().context("file")?;
    ensure!(tokio::fs::metadata(file).await?.is_file(), "file");
    let mut input = Vec::new();
    tokio::fs::File::open(file)
        .await?
        .take(4194305)
        .read_to_end(&mut input)
        .await?;
    ensure!(input.len() <= 4194304, "size");
    let mut lines = std::str::from_utf8(&input)?.lines();
    let src: Source = serde_json::from_str(lines.next().context("source")?)?;
    let tasks = app.tasks.as_ref().context("tasks")?;
    let replay = app.replay.as_ref().context("adapter")?;
    let mut output = BufReader::new(out);
    let mut ack = "ready";
    for (index, line) in lines.enumerate() {
        let seq = u32::try_from(index)?;
        ensure!(seq < 4096 && line.len() <= 65536, "batch");
        let data =
            serde_json::json!({"protocol":1,"seq":seq,"source":src,"previous":ack,"raw":line});
        send.write_all(format!("{data}\n").as_bytes()).await?;
        let mut response = String::new();
        (&mut output).take(65537).read_line(&mut response).await?;
        ensure!(response.len() <= 65536 && response.ends_with('\n'), "frame");
        let frame: Frame = serde_json::from_str(&response)?;
        ensure!(seq == frame.seq, "order");
        let status = if let Some(event) = frame.event {
            ensure!(
                event.app_id == src.app_id && event.tenant == src.tenant && event.actor != src.bot,
                "source"
            );
            Some(tasks.receive_replay(event).await?)
        } else {
            None
        };
        let mut p = replay.0.lock().map_err(|_| anyhow::anyhow!("progress"))?;
        ack = match status {
            Some(Received::Stored) => {
                p.stored += 1;
                "stored"
            }
            Some(Received::Duplicate) => {
                p.duplicates += 1;
                "duplicate"
            }
            Some(Received::Conflict) => {
                p.conflicts += 1;
                "conflict"
            }
            None => {
                p.ignored += 1;
                "ignored"
            }
        };
    }
    send.write_all(format!("{{\"protocol\":1,\"end\":true,\"previous\":\"{ack}\"}}\n").as_bytes())
        .await?;
    drop(send);
    ensure!(output.read(&mut [0; 1]).await? == 0, "trailing frame");
    Ok(())
}
async fn start(app: &App, opts: &Options) -> Result<()> {
    let node = opts.feishu_node.as_ref().context("node")?;
    let entry = opts.feishu_entry.as_ref().context("entry")?;
    ensure!(node.is_absolute() && entry.is_absolute(), "paths");
    let mut closing = app.closing.subscribe();
    let mut child = Command::new(node)
        .arg(entry)
        .env_clear()
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let input = child.stdin.take().context("stdin")?;
    let output = child.stdout.take().context("stdout")?;
    let done = tokio::select! {biased;
    _=closing.wait_for(|v|*v)=>false,
    r=timeout(Duration::from_secs(30),pump(app,opts,input,output))=>matches!(r,Ok(Ok(()))),
    };
    if done && let Ok(exit) = timeout(Duration::from_secs(1), child.wait()).await {
        ensure!(exit?.success(), "exit");
        return Ok(());
    }
    child.kill().await?;
    anyhow::bail!("replay interrupted")
}
pub async fn run(app: App, opts: Options) {
    let Some(replay) = &app.replay else { return };
    let mut closing = app.closing.subscribe();
    loop {
        let state = if start(&app, &opts).await.is_ok() {
            "finished"
        } else {
            "failed"
        };
        if let Ok(mut p) = replay.0.lock() {
            p.state = Some(state);
        }
        tokio::select! {biased;_=closing.wait_for(|v|*v)=>return,_=replay.1.notified()=>{}}
    }
}
