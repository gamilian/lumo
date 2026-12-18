//! Explicitly registered native processes. One JSONL stream per attempt.
use super::rpc::{Rpc, StartReply};
use crate::history::continuity::Cursor;
use anyhow::{Context, Result, bail, ensure};
use lumo_domain::{
    AttachmentInput, Completion, Fault, NativeEvent as Event, Outcome, Recipient, Session, Signal,
    Work,
};
use lumo_ports::Reporter;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, os::unix::fs::MetadataExt, path::PathBuf, time::Duration};
use tokio::{
    process::Command,
    sync::{mpsc, watch},
    time::{Instant, timeout},
};
mod catalog;
mod models;
mod requests;
mod stream;
pub type Profiles = BTreeMap<String, Profile>;
#[derive(Clone)]
pub struct Profile {
    pub id: String,
    pub driver: String,
    pub home: PathBuf,
    pub executable: PathBuf,
    pub args: Vec<String>,
    pub models: Vec<String>,
}
#[derive(Clone, Copy, PartialEq)]
enum Protocol {
    Pi,
    Acp1,
    Acp2,
}
pub struct External {
    pub(crate) rpc: Rpc,
    profile: Profile,
    recipient: Recipient,
    session: Session,
    cursor: Option<Cursor>,
    protocol: Protocol,
    manual: bool,
    boot: String,
}
impl Profile {
    pub fn recipient(&self, boot: &str) -> Result<Recipient, Fault> {
        let exe = self.executable.metadata().map_err(|_| Fault::Instance)?;
        let home = self.home.metadata().map_err(|_| Fault::Instance)?;
        if !exe.is_file()
            || exe.mode() & 0o111 == 0
            || !home.is_dir()
            || home.mode() & 0o077 != 0
            || home.uid() != rustix::process::geteuid().as_raw()
        {
            return Err(Fault::Instance);
        }
        let data = json!([
            self.id,
            self.driver,
            self.home,
            home.dev(),
            home.ino(),
            self.executable,
            exe.dev(),
            exe.ino(),
            exe.mtime(),
            exe.mtime_nsec(),
            exe.size(),
            self.args,
            self.models
        ]);
        Ok(Recipient {
            fingerprint: format!("profile-{:x}:{}", Sha256::digest(data.to_string()), self.id),
            boot: Some(boot.into()),
        })
    }
    fn command(&self) -> Command {
        let mut cmd = Command::new(&self.executable);
        cmd.env_clear()
            .env("HOME", &self.home)
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("LANG", "en_US.UTF-8")
            .args(&self.args);
        cmd
    }
    fn spawn(&self, work: &Work) -> Result<Rpc> {
        let mut cmd = self.command();
        cmd.current_dir(&work.workspace.path);
        if self.driver == "pi" {
            cmd.args(["--mode", "rpc", "--no-extensions"]);
            if let Some(prev) = &work.previous {
                if let Some(file) = &prev.file {
                    cmd.arg("--session").arg(&file.path);
                } else {
                    cmd.arg("--session").arg(&prev.thread);
                }
            }
        }
        Rpc::launch(&mut cmd)
    }
    pub(super) async fn prepare(
        &self,
        work: &Work,
        reporter: &impl Reporter,
        mut cancel: watch::Receiver<bool>,
    ) -> Result<External, Completion> {
        let fail = || {
            Completion::from(Outcome::Failed(
                "实例身份、模型或权限已变化，请核对后重新发送".into(),
            ))
        };
        let cfg = work.codex.as_ref().ok_or_else(fail)?;
        let recipient = self.recipient(&work.run.boot).map_err(|_| fail())?;
        let provider = format!("lumo-external:{}", self.id);
        if cfg.supervised
            || cfg.recipient.as_ref() != Some(&recipient)
            || !self.models.contains(&cfg.model)
            || work
                .previous
                .as_ref()
                .is_some_and(|s| s.provider != provider || s.home != recipient.fingerprint)
        {
            return Err(fail());
        }
        let mut cursor = match work.previous.as_ref().filter(|s| s.file.is_some()) {
            Some(prev) => Some(Cursor::open(self, prev, work).await.map_err(|_| {
                Outcome::Failed("导入记录或目录已变化，输入未发送，请核对新会话".into())
            })?),
            None => None,
        };
        let claim = reporter
            .record(Event::ClaimOpening(
                work.previous.as_ref().map(|s| s.thread.clone()),
            ))
            .await
            .map_err(|_| fail())?;
        let effect = claim.opening.ok_or_else(fail)?.effect;
        let mut rpc = self.spawn(work).map_err(|_| fail())?;
        let opened = tokio::select! {biased;
               _=cancel.wait_for(|s|*s)=>Err(Outcome::Stopped),
               result=timeout(Duration::from_secs(20),async {
               let protocol=self.protocol();
               if protocol!=Protocol::Pi {
               let init=initialize(&mut rpc,protocol).await?;
               if protocol==Protocol::Acp1 && work.previous.is_some(){ensure!(init["agentCapabilities"]["sessionCapabilities"]["resume"].is_object(),"实例不支持会话恢复")}
               }
               reporter.record(Event::MarkOpening(effect.clone())).await?;
               let thread=if protocol==Protocol::Pi {
               let (provider,model)=cfg.model.split_once('/').context("Pi 模型需包含提供方")?;
               let state=pi(&mut rpc,"state","get_state",json!({})).await?;
               ensure!(state["isStreaming"]==false,"Pi 会话正在运行");
               let id=identifier(&state["sessionId"])?;
               if let Some(prev)=&work.previous {ensure!(id==prev.thread,"Pi 返回了其他会话")}
               reporter.record(Event::Opened(effect,id.clone())).await?;
               if let Some(cursor)=&mut cursor {
                   ensure!(state["sessionFile"]==json!(cursor.path()) && state["isCompacting"]!=true);
                   check_model(&mut rpc,cursor,self,provider,model).await?;
               }
               let chosen=pi(&mut rpc,"model","set_model",json!({"provider":provider,"modelId":model})).await?;
               ensure!(chosen["provider"]==provider&&chosen["id"]==model,"Pi 模型不一致");
               if let Some(cursor)=&mut cursor {check_model(&mut rpc,cursor,self,provider,model).await?;}
               id
               }else{
               let mut params=json!({"cwd":work.workspace.path,"mcpServers":[]});
               let method=if let Some(prev)=&work.previous{params["sessionId"]=json!(prev.thread);"session/resume"}else{"session/new"};
               let opened=match rpc.acp_open(method,params).await?{
        StartReply::Started(value)=>value,
        StartReply::Refused(code)=>{reporter.record(Event::OpeningRefused(effect,code)).await?;bail!("实例拒绝会话操作")}
        };
               let id=if let Some(prev)=&work.previous{ensure!(opened.get("sessionId").is_none_or(|s|s==&prev.thread),"会话已变化");prev.thread.clone()}else{identifier(&opened["sessionId"])?};
               reporter.record(Event::Opened(effect,id.clone())).await?;
               let option=model_option(&opened);
               if option.is_some_and(|v|v["currentValue"]!=cfg.model){
               let option=option.context("缺少模型选择")?;
               let config_id=option.get("configId").or_else(||option.get("id")).context("模型选项标识缺失")?;
               let mut args=json!({"sessionId":id,"configId":config_id,"value":cfg.model});if protocol==Protocol::Acp2{args["type"]=json!("id")}
               let changed=acp(&mut rpc,3,"session/set_config_option",args).await?;
               ensure!(model_option(&changed).is_some_and(|v|v["currentValue"]==cfg.model),"无法核实模型");
               }else if option.is_none(){ensure!(cfg.model=="default"||opened["models"]["currentModelId"]==cfg.model,"实例未确认指定模型");}id
               };

               Ok::<_,anyhow::Error>((protocol,thread))
               })=>match result {Ok(Ok(v))=>Ok(v),Ok(Err(_))=>Err(Outcome::Failed("无法核实实例协议、模型或原会话，输入未派发".into())),Err(_)=>Err(Outcome::Failed("实例准备超时，输入未派发".into()))}
               };
        match opened {
            Ok((protocol, thread)) => Ok(External {
                rpc,
                cursor,
                manual: work.run.context.manual,
                profile: self.clone(),
                session: Session {
                    file: work.previous.as_ref().and_then(|s| s.file.clone()),
                    can_compact: protocol == Protocol::Pi,
                    thread,
                    provider,
                    home: recipient.fingerprint.clone(),
                    turn: work.run.target().to_owned(),
                },
                recipient,
                protocol,
                boot: work.run.boot.clone(),
            }),
            Err(outcome) => Err(Completion {
                checkpoint: None,
                outcome,
                writers_uncertain: !rpc.close().await,
            }),
        }
    }
}
async fn appended(rpc: &mut Rpc, cursor: &Cursor) -> Result<Value> {
    pi(
        rpc,
        "entries",
        "get_entries",
        json!({"since":cursor.leaf()}),
    )
    .await
}
async fn check_model(
    rpc: &mut Rpc,
    cursor: &mut Cursor,
    profile: &Profile,
    provider: &str,
    model: &str,
) -> Result<()> {
    let result = appended(rpc, cursor).await?;
    for row in result["entries"].as_array().context("entries")? {
        ensure!(match row["type"].as_str() {
            Some("model_change") => row["provider"] == provider && row["modelId"] == model,
            Some("thinking_level_change") => row["thinkingLevel"].is_string(),
            _ => false,
        });
    }
    cursor.advance(&profile.home, &result).await
}
fn identifier(v: &Value) -> Result<String> {
    let id = v.as_str().context("missing session")?;
    ensure!(
        !id.is_empty()
            && id.len() <= 512
            && !id.chars().any(char::is_control)
            && !id.starts_with('-')
            && !id.contains('/')
    );
    Ok(id.into())
}
fn model_option(v: &Value) -> Option<&Value> {
    v["configOptions"]
        .as_array()?
        .iter()
        .find(|v| v["category"] == "model")
}
impl Profile {
    fn protocol(&self) -> Protocol {
        match self.driver.as_str() {
            "pi" => Protocol::Pi,
            "dsh" | "antigravity" => Protocol::Acp1,
            _ => Protocol::Acp2,
        }
    }
}
async fn initialize(rpc: &mut Rpc, protocol: Protocol) -> Result<Value> {
    let info = json!({"name":"lumo","version":env!("CARGO_PKG_VERSION")});
    let version = if protocol == Protocol::Acp2 { 2 } else { 1 };
    let params = if version == 2 {
        json!({"protocolVersion":2,"info":info,"capabilities":{"elicitation":{"form":{}}}})
    } else {
        json!({"protocolVersion":1,"clientInfo":info,"clientCapabilities":{}})
    };
    let init = acp(rpc, 1, "initialize", params).await?;
    ensure!(init["protocolVersion"] == version, "协议版本不匹配");
    Ok(init)
}
async fn acp(rpc: &mut Rpc, id: u32, method: &str, params: Value) -> Result<Value> {
    rpc.write(json!({"jsonrpc":"2.0","method":method,"params":params,"id":id}))
        .await?;
    loop {
        let v = rpc.next().await?;
        ensure!(v["jsonrpc"] == "2.0");
        if v.get("id").is_none() {
            continue;
        }
        ensure!(
            v["id"] == id
                && v.get("method").is_none()
                && v.get("error").is_none()
                && v["result"].is_object()
        );
        return Ok(v["result"].clone());
    }
}
async fn pi(rpc: &mut Rpc, id: &str, command: &str, mut params: Value) -> Result<Value> {
    params["type"] = json!(command);
    params["id"] = json!(id);
    rpc.write(params).await?;
    loop {
        let v = rpc.next().await?;
        if v["type"] == "response" {
            ensure!(v["success"] == true && v["id"] == id && v["command"] == command);
            return Ok(v["data"].clone());
        }
        if v["type"] == "agent_start" {
            bail!("unexpected run")
        }
    }
}
impl External {
    async fn checkpoint_turn(&mut self) -> Result<Box<lumo_domain::SessionFile>> {
        let cursor = self.cursor.as_mut().context("no cursor")?;
        let result = appended(&mut self.rpc, cursor).await?;
        let rows = result["entries"].as_array().context("entries")?;
        if self.manual {
            ensure!(rows.len() == 1 && rows[0]["type"] == "compaction");
        } else {
            let mut user = false;
            let mut settled = false;
            for row in rows {
                match row["type"].as_str() {
                    Some("message") => {
                        let message = &row["message"];
                        match message["role"].as_str() {
                            Some("system") if !user => {}
                            Some("user") if !user => user = true,
                            Some("assistant" | "toolResult") if user => {}
                            _ => bail!("unexpected session message"),
                        }
                        settled = message["role"] == "assistant" && message["stopReason"] == "stop";
                    }
                    Some("compaction" | "usage") => {}
                    _ => bail!("unexpected session entry"),
                }
            }
            ensure!(user && settled);
        }
        cursor.advance(&self.profile.home, &result).await?;
        Ok(cursor.checkpoint())
    }
    pub(super) async fn complete(&mut self, outcome: Outcome) -> Completion {
        let mut checkpoint = None;
        if self.cursor.is_some() && matches!(outcome, Outcome::Success(_)) {
            checkpoint = timeout(Duration::from_secs(5), self.checkpoint_turn())
                .await
                .ok()
                .and_then(Result::ok);
        }
        let writers_uncertain = !self.rpc.close().await;
        if checkpoint.is_some()
            && (writers_uncertain
                || self
                    .cursor
                    .as_ref()
                    .expect("checked")
                    .check(&self.profile.home)
                    .await
                    .is_err())
        {
            checkpoint = None;
        }
        Completion {
            outcome,
            writers_uncertain,
            checkpoint,
        }
    }
    pub(super) fn verify(&self) -> Result<(), Outcome> {
        if self.profile.recipient(&self.boot).as_ref() == Ok(&self.recipient) {
            Ok(())
        } else {
            Err(Outcome::Failed("实例已变化，未发送".into()))
        }
    }
    pub(super) async fn start(
        &mut self,
        work: &Work,
        files: Vec<AttachmentInput>,
    ) -> Result<Session, Outcome> {
        self.verify()?;
        if let Some(cursor) = &self.cursor {
            cursor
                .check(&self.profile.home)
                .await
                .map_err(|_| Outcome::Failed("派发前导入记录已变化，输入未发送".into()))?;
        }
        if self.manual {
            if self.protocol != Protocol::Pi || work.previous.is_none() {
                return Err(Outcome::Failed("当前会话不支持手动压缩".into()));
            }
            self.rpc
                .write(json!({"type":"compact","id":"compact"}))
                .await
                .map_err(|_| Outcome::Unknown)?;
            return Ok(self.session.clone());
        }
        let mut prompt = super::prompt(work)?;
        for file in files {
            if file.mime != "text/plain" {
                return Err(Outcome::Failed("当前实例未声明图片能力".into()));
            }
            prompt.push_str(&super::text_input(file)?);
        }
        let req = if self.protocol == Protocol::Pi {
            json!({"type":"prompt","id":"turn","message":prompt})
        } else {
            json!({"jsonrpc":"2.0","id":4,"method":"session/prompt","params":{"sessionId":self.session.thread,"prompt":[{"type":"text","text":prompt}]}})
        };
        self.rpc.write(req).await.map_err(|_| Outcome::Unknown)?;
        Ok(self.session.clone())
    }
}
