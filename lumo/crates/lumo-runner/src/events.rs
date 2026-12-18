use crate::codex::Native;
use anyhow::{Context, Result, bail, ensure};
use lumo_domain::{CommandEvidence, Phase, Signal, SteerState};
use lumo_domain::{Decision, Delivery, Fault, NativeEvent as Event, Outcome, Question, Request};
use lumo_ports::Reporter;
use serde_json::{Value, json};
use std::collections::HashMap;
use tokio::{
    sync::{mpsc, watch},
    time::{Duration, Instant, interval, sleep_until},
};

#[cfg(not(feature = "test-hooks"))]
const HEALTH_INTERVAL: Duration = Duration::from_secs(30);
#[cfg(not(feature = "test-hooks"))]
const HEALTH_TIMEOUT: Duration = Duration::from_secs(10);
#[cfg(feature = "test-hooks")]
const HEALTH_INTERVAL: Duration = Duration::from_secs(1);
#[cfg(feature = "test-hooks")]
const HEALTH_TIMEOUT: Duration = Duration::from_secs(1);
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn parse_request(
    method: &str,
    id: &Value,
    p: &Value,
    tools: &[(String, String)],
) -> Option<Request> {
    let mut questions = vec![];
    let reason = text(&p["reason"]);
    let (title, detail) = match method {
        "item/commandExecution/requestApproval" => {
            if !matches!(p["kind"].as_str(), None | Some("command"))
                || !p["networkApprovalContext"].is_null()
            {
                return None;
            }
            let command = p["command"].as_str()?;
            (
                "执行命令",
                format!("{}\n{}\n{}", text(&p["cwd"]), command, reason),
            )
        }
        "item/fileChange/requestApproval" => {
            let item = tools.iter().find(|(i, _)| i == text(&p["itemId"]))?;
            (
                "更改文件",
                format!("{}\n{}\n{}", item.1, text(&p["grantRoot"]), reason),
            )
        }
        "item/tool/requestUserInput" => {
            for q in p["questions"].as_array()? {
                if q["isSecret"] == true {
                    return None;
                }
                let options: Vec<_> = q["options"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|v| text(&v["label"]).to_string())
                    .collect();
                questions.push(Question {
                    id: q["id"].as_str()?.into(),
                    text: q["question"].as_str()?.into(),
                    custom: q["isOther"] == true || options.is_empty(),
                    options,
                });
            }
            if questions.is_empty() {
                return None;
            }
            ("需要回答", String::new())
        }
        _ => return None,
    };
    Some(Request::new(
        id.to_string(),
        title.into(),
        detail,
        questions,
    ))
}
fn answer(q: &Request, d: &Decision) -> Result<Value> {
    let result = match d {
        Decision::Approval(allow) => json!({"decision":if *allow{"accept"}else{"decline"}}),
        Decision::Answers(values) => {
            let mut answers = json!({});
            for (spec, value) in q.questions.iter().zip(values) {
                answers[&spec.id] = json!({"answers":[value]})
            }
            json!({"answers":answers})
        }
    };
    let id: Value = serde_json::from_str(&q.native_id)?;
    Ok(json!({"id":id,"result":result}))
}
#[derive(Default)]
struct View {
    usage: Option<lumo_domain::TokenUsage>,
    messages: Vec<(String, String)>,
    tools: Vec<(String, String)>,
    commands: std::collections::BTreeMap<usize, CommandEvidence>,
    dirty: bool,
}
fn slot<'a>(items: &'a mut Vec<(String, String)>, id: &str) -> &'a mut String {
    if let Some(idx) = items.iter().position(|(key, _)| key == id) {
        return &mut items[idx].1;
    }
    items.push((id.into(), String::new()));
    &mut items.last_mut().unwrap().1
}
impl View {
    fn command(&mut self, item: &Value, done: bool) {
        let id = text(&item["id"]);
        if id.is_empty() {
            return;
        }
        let pos = self
            .tools
            .iter()
            .position(|(k, _)| k == id)
            .unwrap_or(self.tools.len());
        let status = match (done, text(&item["status"])) {
            (true, s @ ("completed" | "failed" | "declined")) => s,
            _ => "unconfirmed",
        };
        // One final result per native item. A repeated turn summary or late
        // output cannot replace an exit code that has already been observed.
        if self
            .commands
            .get(&pos)
            .is_some_and(|prev| prev.status != "unconfirmed")
        {
            return;
        }
        let code = if matches!(status, "completed" | "failed") {
            item["exitCode"].as_i64().and_then(|v| v.try_into().ok())
        } else {
            None
        };
        let prior = self.commands.get(&pos);
        let command = item["command"]
            .as_str()
            .or_else(|| prior.map(|p| p.command.as_str()))
            .unwrap_or_default();
        let cwd = item["cwd"]
            .as_str()
            .or_else(|| prior.map(|p| p.cwd.as_str()))
            .unwrap_or_default();
        let evidence = CommandEvidence {
            tool: pos,
            command: command.into(),
            cwd: cwd.into(),
            status: status.into(),
            exit_code: code,
            duration_ms: done.then(|| item["durationMs"].as_u64()).flatten(),
        };
        let out = slot(&mut self.tools, id);
        if let Some(output) = item["aggregatedOutput"].as_str().filter(|s| !s.is_empty()) {
            *out = output.to_owned();
        }
        self.commands.insert(pos, evidence);
        self.dirty = true;
    }
    fn command_delta(&mut self, id: &str, delta: &str) {
        if id.is_empty() {
            return;
        }
        if let Some(pos) = self.tools.iter().position(|(key, _)| key == id)
            && self
                .commands
                .get(&pos)
                .is_none_or(|c| c.status != "unconfirmed")
        {
            return;
        }
        slot(&mut self.tools, id).push_str(delta);
        self.dirty = true;
    }
    fn item(&mut self, item: &Value, done: bool) {
        let id = text(&item["id"]);
        let status = text(&item["status"]);
        let label = match text(&item["type"]) {
            "agentMessage" => {
                if done {
                    *slot(&mut self.messages, id) = text(&item["text"]).into();
                    self.dirty = true
                }
                return;
            }
            "commandExecution" => return self.command(item, done),
            "fileChange" => format!("文件 · {status}\n{}", item["changes"]),
            "mcpToolCall" => format!(
                "MCP · {status} · {} / {}",
                text(&item["server"]),
                text(&item["tool"])
            ),
            "webSearch" => format!("搜索 · {}", text(&item["query"])),
            _ => return,
        };
        *slot(&mut self.tools, id) = label;
        self.dirty = true;
    }
    fn output(&self) -> String {
        self.messages
            .iter()
            .map(|(_, s)| s.as_str())
            .collect::<Vec<_>>()
            .join("\n\n")
    }
    async fn flush(&mut self, reporter: &impl Reporter) -> Result<()> {
        if self.dirty {
            reporter
                .record(Event::Progress {
                    usage: self.usage,
                    output: self.output(),
                    tools: self
                        .tools
                        .iter()
                        .enumerate()
                        .map(|(i, (_, s))| match self.commands.get(&i) {
                            Some(c) => format!("命令 · {}\n{}\n{}", c.status, c.command, s),
                            None => s.clone(),
                        })
                        .collect(),
                    commands: self.commands.values().cloned().collect(),
                })
                .await?;
            self.dirty = false
        }
        Ok(())
    }
}
fn steer_deadline() -> Instant {
    #[cfg(feature = "test-hooks")]
    if std::env::var_os("LUMO_TEST_STEPS").is_some_and(|dir| {
        std::path::PathBuf::from(dir)
            .join("short-steer-timeout")
            .exists()
    }) {
        return Instant::now() + Duration::from_millis(100);
    }
    Instant::now() + Duration::from_secs(15)
}
enum Check {
    Account,
    Provider,
}
struct Checking {
    id: u64,
    signal: Signal,
    step: Check,
    deadline: Instant,
}
impl Native {
    async fn reply(&mut self, key: String, reporter: &impl Reporter) -> Result<()> {
        for event in [Event::Claim(key.clone()), Event::Mark(key.clone())] {
            let run = match reporter.record(event).await {
                Ok(run) => run,
                Err(Fault::Stale) => return Ok(()),
                Err(e) => return Err(e.into()),
            };
            let q = run
                .requests
                .iter()
                .find(|q| q.key == key)
                .context("missing decision")?;
            if let Delivery::Sending(d) = &q.state {
                self.rpc.write(answer(q, d)?).await?
            }
        }
        Ok(())
    }
    async fn steer(&mut self, key: String, reporter: &impl Reporter) -> Result<Option<u64>> {
        for state in [SteerState::Claimed, SteerState::Sending] {
            let run = match reporter.record(Event::Steer(key.clone(), state)).await {
                Ok(run) => run,
                Err(Fault::Stale | Fault::Restricted) => {
                    reporter
                        .record(Event::Steer(key, SteerState::Queued))
                        .await?;
                    return Ok(None);
                }
                Err(e) => return Err(e.into()),
            };
            if state == SteerState::Sending {
                let input = run
                    .steers
                    .iter()
                    .find(|s| s.item.id == key)
                    .context("追加记录缺失")?;
                let params = json!({"threadId":self.session.thread,"expectedTurnId":self.session.turn,
                    "clientUserMessageId":key,"input":[{"type":"text","text":super::with_goal(&input.item.prompt,input.item.objective.as_deref()),"text_elements":[]}]});
                return self.rpc.send("turn/steer", params).await.map(Some);
            }
        }
        Ok(None)
    }
    async fn compaction_event(item: &Value, done: bool, reporter: &impl Reporter) -> Result<bool> {
        if item["type"] != "contextCompaction" {
            return Ok(false);
        }
        let id = text(&item["id"]);
        ensure!(!id.is_empty());
        reporter
            .record(Event::Compact(lumo_domain::CompactEvent {
                id: id.to_owned(),
                state: if done {
                    lumo_domain::CompactState::Completed
                } else {
                    lumo_domain::CompactState::Running
                },
                before: None,
                estimated_after: None,
            }))
            .await?;
        Ok(true)
    }
    pub async fn drive(
        &mut self,
        mut cancel: watch::Receiver<bool>,
        mut replies: mpsc::Receiver<Signal>,
        reporter: &impl Reporter,
    ) -> Result<Outcome> {
        let mut view = View::default();
        let mut compact_done = false;
        let mut inflight = HashMap::<u64, (String, Instant)>::new();
        // Timeouts revoke automatic handoff immediately. Keep only the original RPC
        // correlation while this turn is still emitting frames.
        let mut late = HashMap::new();
        let mut drain_until = None;
        let mut terminal = None;
        let mut flush = interval(Duration::from_millis(75));
        flush.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut stopping = false;
        let mut stop_deadline = Instant::now();
        let mut ping = None;
        // Keep reading native events while checking the recipient of each new input.
        let mut checking: Option<Checking> = None;
        let mut next_check = Instant::now() + HEALTH_INTERVAL;
        loop {
            if terminal.is_some() && inflight.is_empty() {
                // A timeout cancels the handoff, but a matching reply can still
                // follow the terminal frame. Never extend this budget on traffic.
                if late.is_empty() {
                    return terminal.context("缺少终态");
                }
                drain_until.get_or_insert_with(|| Instant::now() + Duration::from_secs(2));
            }
            let expiry = inflight.values().map(|(_, t)| *t).min();
            let frame = tokio::select! {
                biased;
                _ = sleep_until(expiry.unwrap_or(next_check)),if expiry.is_some()=>{
                    let expired:Vec<_>=inflight.iter().filter(|(_,(_,t))|*t<=Instant::now()).map(|(id,_)|*id).collect();
                    for id in expired {
                        if let Some((key,_))=inflight.remove(&id){
                            late.insert(id,key.clone());
                            reporter.record(Event::Steer(key,SteerState::Unknown)).await?;
                        }
                    }
                    continue
                },
                _ = sleep_until(checking.as_ref().map_or(next_check,|x|x.deadline)), if checking.is_some()=>bail!("无法确认接收方"),
                _ = sleep_until(drain_until.unwrap_or(next_check)), if drain_until.is_some()=>return terminal.context("缺少终态"),
                _ = sleep_until(stop_deadline), if stopping && terminal.is_none() => bail!("停止未确认"),
                _ = cancel.changed(), if !stopping && terminal.is_none() => {
                    reporter.record(Event::Interrupt).await?;
                    self.rpc.send("turn/interrupt",json!({
                        "threadId":self.session.thread, "turnId":self.session.turn
                    })).await?;
                    checking=None;
                    stopping=true;
                    stop_deadline=Instant::now()+Duration::from_secs(15);
                    continue
                },
                _ = sleep_until(next_check),if !stopping && terminal.is_none() => {
                    ensure!(ping.is_none(),"连接未响应");
                    ping=Some(self.rpc.send("thread/loaded/list",json!({})).await?);
                    next_check=Instant::now()+HEALTH_TIMEOUT;
                    continue
                },
                _ = flush.tick() => {view.flush(reporter).await?;continue},
                Some(signal) = replies.recv(), if !stopping && terminal.is_none() && checking.is_none() => {
                    let id=self.rpc.send("account/read",json!({"refreshToken":false})).await?;
                    checking=Some(Checking{id,signal,step:Check::Account,deadline:Instant::now()+Duration::from_secs(10)});
                    continue
                },
                frame=self.rpc.next()=>frame?
            };
            if frame.get("method").is_none()
                && let Some(id) = frame["id"].as_u64()
                && let Some(key) = inflight
                    .remove(&id)
                    .map(|(key, _)| key)
                    .or_else(|| late.remove(&id))
            {
                let state = if frame.get("result").is_some() && frame.get("error").is_some() {
                    SteerState::Unknown
                } else if frame["result"]["turnId"] == self.session.turn {
                    SteerState::Accepted
                } else if frame["error"]["code"] == -32601
                    || (frame["error"]["code"] == -32600
                        && text(&frame["error"]["message"]).contains("no active turn"))
                {
                    SteerState::Queued
                } else if frame["error"]["code"] == -32602 {
                    SteerState::Rejected
                } else {
                    SteerState::Unknown
                };
                reporter.record(Event::Steer(key, state)).await?;
                continue;
            }
            if frame["method"] == "serverRequest/resolved" && frame.get("id").is_none() {
                let p = &frame["params"];
                if p["threadId"] == self.session.thread
                    && p.get("turnId").is_none_or(|id| *id == self.session.turn)
                {
                    reporter
                        .record(Event::Resolved(p["requestId"].to_string()))
                        .await?;
                }
                continue;
            }
            if terminal.is_some() {
                continue;
            }
            if frame.get("method").is_none()
                && checking
                    .as_ref()
                    .is_some_and(|check| frame["id"] == check.id)
            {
                let mut check = checking.take().context("缺少接收方检查")?;
                ensure!(frame.get("error").is_none(), "无法确认接收方");
                match check.step {
                    Check::Account => {
                        ensure!(self.matches_account(&frame["result"]), "Codex 账号已变化");
                        check.id = self
                            .rpc
                            .send("config/read", json!({"includeLayers":false,"cwd":self.cwd}))
                            .await?;
                        check.step = Check::Provider;
                        checking = Some(check);
                        continue;
                    }
                    Check::Provider => ensure!(
                        self.matches_provider(&frame["result"]),
                        "Codex 服务商已变化"
                    ),
                }
                match check.signal {
                    Signal::Decision(key) => self.reply(key, reporter).await?,
                    Signal::Steer(key) => {
                        if let Some(id) = self.steer(key.clone(), reporter).await? {
                            inflight.insert(id, (key, steer_deadline()));
                        }
                    }
                }
                continue;
            }
            if frame.get("method").is_none() && ping.is_some_and(|id| frame["id"] == id) {
                ensure!(
                    frame["result"]["data"]
                        .as_array()
                        .is_some_and(|ids| ids.iter().any(|id| id == &self.session.thread)),
                    "目标会话失联"
                );
                ping = None;
                next_check = Instant::now() + HEALTH_INTERVAL;
                continue;
            }
            let Some(method) = frame["method"].as_str() else {
                continue;
            };
            let p = &frame["params"];
            let same = p["threadId"] == self.session.thread;
            if let Some(id) = frame.get("id") {
                ensure!(id.is_string() || id.is_number());
                let request = parse_request(method, id, p, &view.tools);
                if same
                    && !self.manual
                    && p["turnId"] == self.session.turn
                    && !stopping
                    && let Some(request) = request
                {
                    view.flush(reporter).await?;
                    match reporter.record(Event::Ask(request)).await {
                        Ok(_) => {}
                        Err(Fault::Stale) if *cancel.borrow() => {}
                        Err(e) => return Err(e.into()),
                    }
                } else {
                    self.rpc.write(json!({"id":id,"error":{"code":-32601,"message":"Unsupported or inactive request"}})).await?
                }
                continue;
            }
            if !same {
                continue;
            }
            if method == "turn/completed" && p["turn"]["id"] == self.session.turn {
                let turn = &p["turn"];
                for item in turn["items"].as_array().into_iter().flatten() {
                    if turn["status"] == "completed" {
                        compact_done |= Self::compaction_event(item, true, reporter).await?;
                    }
                    if !self.manual {
                        view.item(item, true)
                    }
                }
                view.flush(reporter).await?;
                let result = match text(&turn["status"]) {
                    "completed" if self.manual && !compact_done => Outcome::Unknown,
                    "completed" => Outcome::Success(view.output()),
                    "interrupted" => Outcome::Stopped,
                    "failed" if self.manual => {
                        Outcome::Failed("Codex 压缩失败，请核对原会话".into())
                    }
                    "failed" => Outcome::Failed(format!(
                        "{}\nCodex 执行失败。{}",
                        view.output(),
                        text(&turn["error"]["message"])
                    )),
                    _ => Outcome::Unknown,
                };
                let phase = match result {
                    Outcome::Prepared => unreachable!("Git preparation never invokes Codex"),
                    Outcome::Success(_) => Phase::Completed,
                    Outcome::Failed(_) => Phase::Failed,
                    Outcome::Stopped => Phase::Stopped,
                    Outcome::Unknown => Phase::Unknown,
                };
                reporter.record(Event::Terminal(phase)).await?;
                checking = None;
                terminal = Some(result);
                continue;
            }
            if p["turnId"] != self.session.turn {
                continue;
            }
            match method {
                "thread/tokenUsage/updated" if p["tokenUsage"].is_object() => {
                    let usage = &p["tokenUsage"];
                    let last = &usage["last"];
                    view.usage = Some(lumo_domain::TokenUsage {
                        total: usage["total"]["totalTokens"].as_u64(),
                        last: last["totalTokens"].as_u64(),
                        input: last["inputTokens"].as_u64(),
                        output: last["outputTokens"].as_u64(),
                        window: usage["modelContextWindow"].as_u64().filter(|n| *n > 0),
                    });
                    view.dirty = true;
                }
                "item/agentMessage/delta" if !self.manual => {
                    slot(&mut view.messages, text(&p["itemId"])).push_str(text(&p["delta"]));
                    view.dirty = true
                }
                "item/commandExecution/outputDelta" => {
                    view.command_delta(text(&p["itemId"]), text(&p["delta"]));
                }
                "item/started" | "item/completed" => {
                    if Self::compaction_event(&p["item"], method == "item/completed", reporter)
                        .await?
                    {
                        compact_done |= method == "item/completed";
                        continue;
                    }
                    if self.manual {
                        continue;
                    }
                    view.item(&p["item"], method == "item/completed");
                    if method == "item/completed" && p["item"]["type"] == "commandExecution" {
                        view.flush(reporter).await?;
                    }
                }
                _ => {}
            }
        }
    }
}
