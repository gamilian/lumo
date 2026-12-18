//! One process owns a single attempt. Only complete native terminal evidence
//! can release the next queued input, even after cancellation.
use super::*;
use lumo_domain::{CompactEvent, CompactState, Delivery, Phase};

#[derive(Default)]
struct Turn {
    bound: bool,
    context: Option<(Option<u64>, Option<u64>)>,
    compactions: u32,
    compacting: bool,
    pending_events: Vec<CompactEvent>,
    accepted: bool,
    started: bool,
    end: Option<String>,
    messages: Vec<(String, String)>,
    tools: Vec<String>,
    dirty: bool,
    permissions: requests::Requests,
}
impl Turn {
    fn output(&self) -> String {
        self.messages
            .iter()
            .map(|(_, s)| s.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }
    fn content(&mut self, key: String, text: &str, append: bool) -> Result<()> {
        if let Some((_, s)) = self.messages.iter_mut().find(|(id, _)| *id == key) {
            if !append {
                s.clear()
            }
            s.push_str(text);
        } else {
            self.messages.push((key, text.into()))
        }
        ensure!(
            self.messages.len() <= 2048
                && self.messages.iter().map(|(_, s)| s.len()).sum::<usize>() <= 2 * 1024 * 1024
        );
        self.dirty = true;
        Ok(())
    }
    fn tool(&mut self, title: Option<&str>) {
        if let Some(s) = title
            && self.tools.len() < 128
        {
            self.tools.push(s.chars().take(500).collect());
            self.dirty = true;
        }
    }
    async fn flush(&mut self, reporter: &impl Reporter) -> Result<()> {
        if let Some((used, window)) = self.context.take() {
            reporter.record(Event::ContextUsage(used, window)).await?;
        }
        for event in self.pending_events.drain(..) {
            reporter.record(Event::Compact(event)).await?;
        }
        if self.dirty {
            reporter
                .record(Event::Progress {
                    output: self.output(),
                    usage: None,
                    commands: vec![],
                    tools: self.tools.clone(),
                })
                .await?;
            self.dirty = false;
        }
        Ok(())
    }
    fn compaction(&mut self, v: &Value) -> Option<CompactState> {
        let start = v["type"] == "compaction_start";
        if !start && v["type"] != "compaction_end" {
            return None;
        }
        if !self.compacting {
            self.compactions = self.compactions.saturating_add(1);
        }
        self.compacting = start;
        let result = &v["result"];
        let state = if start {
            CompactState::Running
        } else if v["aborted"] == true {
            CompactState::Stopped
        } else if v["aborted"] == false && result.is_object() && !v["errorMessage"].is_string() {
            CompactState::Completed
        } else if v["aborted"] == false && v["errorMessage"].is_string() && !result.is_object() {
            CompactState::Failed
        } else {
            CompactState::Unknown
        };
        if self.compactions <= 32 {
            self.pending_events.push(CompactEvent {
                id: self.compactions.to_string(),
                state,
                before: result["tokensBefore"].as_u64(),
                estimated_after: result["estimatedTokensAfter"].as_u64(),
            });
        }
        Some(state)
    }
    fn pi(&mut self, v: &Value) -> Result<()> {
        self.compaction(v);
        match v["type"].as_str() {
            Some("response") if v["id"] == "turn" => {
                ensure!(v["command"] == "prompt" && !self.accepted);
                ensure!(v["success"] == true && v["data"]["disposition"] == "started");
                self.accepted = true;
            }
            Some("agent_start") => {
                self.started = true;
                self.end = None;
            }
            Some("message_end") if v["message"]["role"] == "assistant" => {
                let msg = &v["message"];
                let text = blocks(&msg["content"])?;
                self.content(self.messages.len().to_string(), &text, false)?;
                self.end = msg["stopReason"].as_str().map(str::to_owned);
            }
            Some("tool_execution_start") => self.tool(v["toolName"].as_str()),
            Some("agent_settled") if self.started => {
                self.end = Some(
                    match v["aborted"].as_bool().context("settlement")? {
                        true => "cancelled",
                        false => match self.end.as_deref() {
                            Some("stop") => "end_turn",
                            Some("error" | "length") => "failed",
                            _ => bail!("missing terminal assistant message"),
                        },
                    }
                    .to_owned(),
                );
                self.started = false;
            }
            Some("extension_ui_request") => bail!("unsupported extension"),
            _ => {}
        }
        Ok(())
    }
    fn acp(&mut self, protocol: Protocol, v: &Value, session: &str) -> Result<()> {
        ensure!(v["jsonrpc"] == "2.0");
        if v.get("method").is_none() {
            ensure!(
                v["id"] == 4
                    && !self.accepted
                    && v.get("error").is_none()
                    && v["result"].is_object()
            );
            self.accepted = true;
            if protocol == Protocol::Acp1 {
                self.end = Some(
                    v["result"]["stopReason"]
                        .as_str()
                        .context("stopReason")?
                        .into(),
                );
            }
            return Ok(());
        }
        let p = &v["params"];
        if v["method"] != "session/update" || p["sessionId"] != session {
            return Ok(());
        }
        let u = &p["update"];
        match u["sessionUpdate"].as_str() {
            Some("usage_update") => {
                self.context = Some((u["used"].as_u64(), u["size"].as_u64().filter(|n| *n > 0)))
            }
            Some("agent_message_chunk") if u["content"]["type"] == "text" => {
                self.content(
                    u["messageId"].as_str().unwrap_or("answer").into(),
                    u["content"]["text"].as_str().context("chunk")?,
                    true,
                )?;
            }
            Some("agent_message") if u["content"].is_array() => {
                self.content(identifier(&u["messageId"])?, &blocks(&u["content"])?, false)?
            }
            Some("tool_call" | "tool_call_update") => self.tool(u["title"].as_str()),
            Some("state_update") if protocol == Protocol::Acp2 => match u["state"].as_str() {
                Some("running") => {
                    self.started = true;
                    self.end = None;
                }
                Some("idle") if self.started => {
                    self.end = Some(u["stopReason"].as_str().context("idle reason")?.into());
                    self.started = false;
                }
                _ => {}
            },
            _ => {}
        }
        Ok(())
    }
    fn terminal(&self) -> Option<Outcome> {
        if !self.accepted || self.started {
            return None;
        }
        Some(match self.end.as_deref()? {
            "end_turn" => Outcome::Success(self.output()),
            "cancelled" => Outcome::Stopped,
            "max_tokens" | "max_turn_requests" | "refusal" | "failed" => {
                Outcome::Failed("Agent 未正常完成，请核对原生会话".into())
            }
            _ => Outcome::Unknown,
        })
    }
}
fn blocks(content: &Value) -> Result<String> {
    Ok(content
        .as_array()
        .context("content")?
        .iter()
        .filter(|b| b["type"] == "text")
        .filter_map(|b| b["text"].as_str())
        .collect())
}
impl External {
    async fn bind(&self, turn: &mut Turn, reporter: &impl Reporter) -> Result<()> {
        if !turn.bound {
            reporter
                .record(Event::Started(self.session.clone()))
                .await?;
            turn.bound = true;
        }
        Ok(())
    }
    async fn request(
        &mut self,
        turn: &mut Turn,
        v: Value,
        reporter: &impl Reporter,
        stopping: bool,
    ) -> Result<()> {
        let p = &v["params"];
        let id = &v["id"];
        ensure!(v["jsonrpc"] == "2.0" && (id.is_number() || id.is_string()));
        if !turn.permissions.register(id)? {
            if turn.bound {
                reporter.record(Event::Withdrawn(id.to_string())).await?;
            }
        } else if !stopping
            && p["sessionId"] == self.session.thread
            && (turn.bound || self.protocol == Protocol::Acp1)
            && let Some((req, pending)) =
                turn.permissions.parse(&v, &self.profile.id, self.protocol)
        {
            self.bind(turn, reporter).await?;
            let key = req.key.clone();
            match reporter.record(Event::Ask(req)).await {
                Ok(_) => {
                    turn.permissions.insert(key, pending);
                    return Ok(());
                }
                Err(Fault::Stale) => {}
                Err(e) => return Err(e.into()),
            }
        }
        self.rpc.write(json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Unsupported or inactive request"}})).await
    }
    async fn decide(
        &mut self,
        turn: &mut Turn,
        key: String,
        reporter: &impl Reporter,
    ) -> Result<()> {
        let Some(pending) = turn.permissions.take(&key) else {
            return Ok(());
        };
        self.verify().map_err(|_| Fault::Instance)?;
        for event in [Event::Claim(key.clone()), Event::Mark(key.clone())] {
            let run = match reporter.record(event).await {
                Ok(run) => run,
                Err(Fault::Stale) => return Ok(()),
                Err(e) => return Err(e.into()),
            };
            let req = run
                .requests
                .iter()
                .find(|r| r.key == key)
                .context("request")?;
            if let Delivery::Sending(d) = &req.state {
                let result = pending.result(req, d)?;
                self.rpc
                    .write(json!({"jsonrpc":"2.0","id":pending.id,"result":result}))
                    .await?;
            }
        }
        Ok(())
    }
    async fn manual_compact(
        &mut self,
        mut cancel: watch::Receiver<bool>,
        reporter: &impl Reporter,
    ) -> Result<Outcome> {
        let mut turn = Turn::default();
        let mut stopping = false;
        let mut deadline = Instant::now() + Duration::from_secs(300);
        let mut finish = None;
        loop {
            let frame = tokio::select! {biased;
                _=tokio::time::sleep_until(deadline)=>bail!("compaction timeout"),
                _=cancel.changed(),if !stopping=>{
                    reporter.record(Event::Interrupt).await?;
                    stopping=true;deadline=Instant::now()+Duration::from_secs(10);
                    self.rpc.write(json!({"id":"stop","type":"abort"})).await?;
                    continue;
                }
                frame=self.rpc.next()=>frame?,
            };
            if frame["reason"] == "manual"
                && let Some(state) = turn.compaction(&frame)
            {
                self.bind(&mut turn, reporter).await?;
                turn.flush(reporter).await?;
                if state == CompactState::Stopped {
                    reporter.record(Event::Terminal(Phase::Stopped)).await?;
                    return Ok(Outcome::Stopped);
                }
                if state != CompactState::Running {
                    finish = Some(state)
                }
            }
            if frame["type"] != "response" || frame["id"] != "compact" {
                continue;
            }
            ensure!(frame["command"] == "compact");
            let (phase, result, state) = match frame["success"].as_bool() {
                Some(true)
                    if frame["data"].is_object()
                        && finish.is_none_or(|s| s == CompactState::Completed) =>
                {
                    (
                        Phase::Completed,
                        Outcome::Success(String::new()),
                        CompactState::Completed,
                    )
                }
                Some(false) if finish.is_none_or(|s| s == CompactState::Failed) => (
                    Phase::Failed,
                    Outcome::Failed("压缩失败，请核对原会话后重试".into()),
                    CompactState::Failed,
                ),
                _ => bail!("inconsistent compaction result"),
            };
            self.bind(&mut turn, reporter).await?;
            if finish.is_none() {
                reporter
                    .record(Event::Compact(CompactEvent {
                        id: "1".into(),
                        state,
                        before: frame["data"]["tokensBefore"].as_u64(),
                        estimated_after: frame["data"]["estimatedTokensAfter"].as_u64(),
                    }))
                    .await?;
            }
            reporter.record(Event::Terminal(phase)).await?;
            return Ok(result);
        }
    }
    pub(crate) async fn drive(
        &mut self,
        mut cancel: watch::Receiver<bool>,
        mut signals: mpsc::Receiver<Signal>,
        reporter: &impl Reporter,
    ) -> Result<Outcome> {
        if self.manual {
            return self.manual_compact(cancel, reporter).await;
        }
        let mut turn = Turn::default();
        let mut stopping = false;
        let mut deadline = Instant::now() + Duration::from_secs(30);
        let mut tick = tokio::time::interval(Duration::from_millis(80));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            let v = tokio::select! {biased;
                _=tokio::time::sleep_until(deadline),if stopping||(!turn.accepted&&self.protocol!=Protocol::Acp1)=>bail!("terminal timeout"),
                _=async {let _=cancel.wait_for(|v|*v).await;},if !stopping=>{
                    reporter.record(Event::Interrupt).await?;
                    stopping=true;deadline=Instant::now()+Duration::from_secs(10);
                    self.rpc.write(if self.protocol==Protocol::Pi{json!({"type":"abort","id":"stop"})}else{json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":self.session.thread}})}).await?;
                    continue;
                }
                Some(Signal::Decision(key))=signals.recv(),if !stopping=>{self.decide(&mut turn,key,reporter).await?;continue;}
                _=tick.tick(),if turn.bound=>{turn.flush(reporter).await?;continue;}
                v=self.rpc.next()=>v?,
            };
            if self.protocol == Protocol::Pi {
                turn.pi(&v)?
            } else if v.get("method").is_some() && v.get("id").is_some() {
                self.request(&mut turn, v, reporter, stopping).await?
            } else {
                turn.acp(self.protocol, &v, &self.session.thread)?;
                for id in turn.permissions.observe(&v, &self.session.thread) {
                    reporter.record(Event::Withdrawn(id)).await?;
                }
            }
            // ACP v1 has no early prompt response. A session-scoped assistant
            // message or tool action can prove execution before the final result.
            let executed = match self.protocol {
                Protocol::Acp1 => {
                    turn.dirty
                        || (turn.accepted
                            && turn.end.as_deref().is_some_and(|s| {
                                matches!(
                                    s,
                                    "end_turn" | "max_tokens" | "max_turn_requests" | "refusal"
                                )
                            }))
                }
                Protocol::Acp2 | Protocol::Pi => {
                    turn.accepted && (turn.started || turn.end.is_some())
                }
            };
            if executed {
                self.bind(&mut turn, reporter).await?;
            }
            if let Some(outcome) = turn.terminal() {
                ensure!(turn.bound, "unconfirmed execution");
                turn.flush(reporter).await?;
                let phase = match &outcome {
                    Outcome::Success(_) => Phase::Completed,
                    Outcome::Stopped => Phase::Stopped,
                    Outcome::Failed(_) => Phase::Failed,
                    _ => Phase::Unknown,
                };
                reporter.record(Event::Terminal(phase)).await?;
                return Ok(outcome);
            }
        }
    }
}
