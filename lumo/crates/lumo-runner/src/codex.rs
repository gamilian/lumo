use crate::rpc::{Rpc, StartReply};
use anyhow::{Context, Result, ensure};
use lumo_domain::{Completion, Recipient};
use lumo_domain::{NativeEvent, Outcome, Session, Work};
use lumo_ports::Reporter;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use tokio::sync::watch;
use tokio::time::{Duration, timeout};

#[derive(Clone)]
pub struct Codex {
    pub executable: PathBuf,
    pub home: PathBuf,
}
pub struct Catalog {
    pub version: String,
    pub ready: bool,
    pub models: Vec<String>,
    pub(crate) images: Vec<String>,
    pub default_model: Option<String>,
    pub label: String,
    identity: Identity,
}
#[derive(Clone, PartialEq, Eq)]
struct Provider {
    name: String,
    route: String,
}
impl Provider {
    fn parse(reply: &Value) -> Result<Self> {
        let cfg = reply["config"].as_object().context("缺少模型服务配置")?;
        let name = match cfg.get("model_provider") {
            Some(Value::Null) => "openai".to_owned(),
            Some(v) => string(v)?,
            None => anyhow::bail!("未报告模型服务商"),
        };
        ensure!(
            name.len() <= 128 && !name.chars().any(char::is_control),
            "无效模型服务商"
        );
        let selected = &reply["config"]["model_providers"][&name];
        let endpoint = json!([
            name,
            selected["base_url"],
            selected["wire_api"],
            selected["project_id"],
            selected["location"],
            cfg.get("openai_base_url")
        ]);
        Ok(Self {
            name,
            route: format!("{:x}", Sha256::digest(endpoint.to_string())),
        })
    }
    async fn read(rpc: &mut Rpc, cwd: Option<&std::path::Path>) -> Result<Self> {
        Self::parse(
            &rpc.call("config/read", json!({"includeLayers":false,"cwd":cwd}))
                .await?,
        )
    }
}
struct Identity {
    provider: Provider,
    fingerprint: String,
    stable: bool,
}
impl Identity {
    fn read(exe: &std::path::Path, home: &str, response: &Value, provider: Provider) -> Self {
        let account = &response["account"];
        let kind = account["type"].as_str().unwrap_or("configured");
        let user = response["userId"]
            .as_str()
            .filter(|s| !s.trim().is_empty() && kind == "chatgpt");
        // A changed hint must stop delivery even when the CLI cannot identify the user.
        let hint = user.is_none().then_some(&account["email"]);
        let key = json!([
            exe,
            home,
            kind,
            user,
            hint,
            account["workspaceName"],
            response["requiresOpenaiAuth"]
        ]);
        let account_hash = format!("{:x}", Sha256::digest(key.to_string()));
        Self {
            fingerprint: format!(
                "{:x}:{}",
                Sha256::digest(format!("{}:{}", account_hash, provider.route)),
                account_hash
            ),
            provider,
            stable: user.is_some(),
        }
    }
    fn recipient(&self, boot: &str) -> Recipient {
        Recipient {
            fingerprint: self.fingerprint.clone(),
            boot: (!self.stable).then(|| boot.to_owned()),
        }
    }
}
impl Catalog {
    pub fn recipient(&self, boot: &str) -> Option<Recipient> {
        self.ready.then(|| self.identity.recipient(boot))
    }
}
pub struct Native {
    pub(crate) manual: bool,
    pub(crate) cwd: PathBuf,
    pub(crate) rpc: Rpc,
    pub(crate) session: Session,
    executable: PathBuf,
    identity: Identity,
}
fn string(value: &Value) -> Result<String> {
    Ok(value
        .as_str()
        .filter(|s| !s.is_empty())
        .context("字段缺失")?
        .into())
}
impl Codex {
    async fn inspect(&self, rpc: &mut Rpc) -> Result<(String, Catalog)> {
        let client = json!({"name":"lumo","title":"Lumo","version":env!("CARGO_PKG_VERSION")});
        let hello = rpc
            .call(
                "initialize",
                json!({
                    "clientInfo": client,
                    "capabilities":{"experimentalApi":true}
                }),
            )
            .await?;
        let version = string(&hello["userAgent"])?
            .split_whitespace()
            .next()
            .and_then(|s| s.split_once('/'))
            .context("版本缺失")?
            .1
            .to_string();
        let home = string(&hello["codexHome"])?;
        rpc.write(json!({"method":"initialized"})).await?;
        let account = rpc
            .call("account/read", json!({"refreshToken":false}))
            .await?;
        let ready = account["account"].is_object() || account["requiresOpenaiAuth"] == false;
        let provider = Provider::read(rpc, None).await?;
        let identity = Identity::read(&self.executable, &home, &account, provider);
        let a = &account["account"];
        let label = [
            identity.provider.name.as_str(),
            a["type"].as_str().unwrap_or("主机配置的模型服务"),
            a["email"].as_str().unwrap_or(""),
            a["workspaceName"].as_str().unwrap_or(""),
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
        let mut models = vec![];
        let mut images = vec![];
        let mut default_model = None;
        let mut cursor = Value::Null;
        for _ in 0..16 {
            let page = rpc
                .call(
                    "model/list",
                    json!({"cursor":cursor,"limit":100,"modelProvider":identity.provider.name}),
                )
                .await?;
            for entry in page["data"].as_array().context("模型列表缺失")? {
                if entry["hidden"] == true {
                    continue;
                }
                let name = string(&entry["model"])?;
                if entry["isDefault"] == true {
                    default_model = Some(name.clone())
                }
                if entry["inputModalities"]
                    .as_array()
                    .is_some_and(|m| m.iter().any(|v| v == "image"))
                {
                    images.push(name.clone());
                }
                if !models.contains(&name) {
                    models.push(name)
                }
            }
            cursor = page["nextCursor"].clone();
            if cursor.is_null() {
                break;
            }
        }
        Ok((
            home,
            Catalog {
                version,
                ready,
                models,
                images,
                default_model,
                identity,
                label,
            },
        ))
    }
    pub async fn probe(&self) -> Result<Catalog> {
        let mut rpc = Rpc::spawn(&self.executable, &self.home)?;
        let result = timeout(Duration::from_secs(8), self.inspect(&mut rpc)).await;
        rpc.close().await;
        Ok(result??.1)
    }
    async fn connect(
        &self,
        rpc: &mut Rpc,
        work: &Work,
        reporter: &impl Reporter,
        effect: lumo_domain::EffectId,
    ) -> Result<(Identity, Session)> {
        let config = work.codex.as_ref().context("缺少模型")?;
        let (home, catalog) = self.inspect(rpc).await?;
        ensure!(catalog.ready, "Codex 尚未登录");
        ensure!(
            config.recipient.is_some() && config.recipient == catalog.recipient(&work.run.boot),
            "Codex 接收方未确认或已变化，请核对原账号与工作区"
        );
        ensure!(catalog.models.contains(&config.model), "模型已不可用");
        if let Some(file) = work.run.files.iter().find(|f| {
            f.attachment
                .as_ref()
                .is_some_and(|a| a.mime.starts_with("image/"))
        }) {
            ensure!(
                catalog.images.contains(&config.model),
                "附件 {} 当前模型不支持图片，输入未交付",
                file.path
            );
        }
        let (mode, sandbox, approval) = if config.supervised {
            ("read-only", "readOnly", "untrusted")
        } else {
            ("danger-full-access", "dangerFullAccess", "never")
        };
        let cwd = &work.workspace.path;
        let pin = &catalog.identity.provider;
        ensure!(
            Provider::read(rpc, Some(cwd)).await? == *pin,
            "项目模型服务配置与确认不符"
        );
        let mut params = json!({"cwd":cwd,"modelProvider":pin.name,"model":config.model,"approvalPolicy":approval,"sandbox":mode,"approvalsReviewer":"user"});
        let method = if let Some(prev) = &work.previous {
            ensure!(
                prev.home == home && prev.provider == pin.name,
                "实例目录或服务商已变更"
            );
            params["threadId"] = json!(prev.thread);
            params["excludeTurns"] = json!(true);
            "thread/resume"
        } else {
            "thread/start"
        };
        reporter
            .record(NativeEvent::MarkOpening(effect.clone()))
            .await?;
        let response = match rpc.start(method, params).await? {
            StartReply::Started(response) => response,
            StartReply::Refused(code) => {
                reporter
                    .record(NativeEvent::OpeningRefused(effect, code))
                    .await?;
                anyhow::bail!("Codex 拒绝会话操作（{code}），输入未交付")
            }
        };
        let thread = string(&response["thread"]["id"])?;
        reporter
            .record(NativeEvent::Opened(effect, thread.clone()))
            .await?;
        let provider = string(&response["modelProvider"])?;
        ensure!(provider == pin.name, "实际模型服务商与确认不符");
        ensure!(
            response["cwd"] == json!(cwd)
                && response["thread"]["cwd"] == json!(cwd)
                && response["model"] == config.model,
            "目录或模型不一致"
        );
        ensure!(
            response["approvalPolicy"] == approval
                && response["sandbox"]["type"] == sandbox
                && response["approvalsReviewer"] == "user",
            "权限模式不一致"
        );
        if let Some(prev) = &work.previous {
            ensure!(
                thread == prev.thread && provider == prev.provider,
                "会话不一致"
            );
            let recent = rpc
                .call(
                    "thread/turns/list",
                    json!({"threadId":thread,"limit":1,"sortDirection":"desc"}),
                )
                .await?;
            let last = &recent["data"][0];
            ensure!(
                last["id"] == prev.turn
                    && matches!(
                        last["status"].as_str(),
                        Some("completed" | "interrupted" | "failed")
                    ),
                "原生历史已变更或未结束"
            );
        }
        Ok((
            catalog.identity,
            Session {
                file: None,
                can_compact: true,
                home,
                provider,
                thread,
                turn: String::new(),
            },
        ))
    }
    pub(crate) async fn prepare(
        &self,
        work: &Work,
        reporter: &impl Reporter,
        mut cancel: watch::Receiver<bool>,
    ) -> Result<Native, Completion> {
        let fail = |reason: &str| Outcome::Failed(format!("Codex 准备失败，{reason}"));
        // Pin the owner before spawning: even a stop during initialization must drain.
        let claim = reporter
            .record(NativeEvent::ClaimOpening(
                work.previous.as_ref().map(|s| s.thread.clone()),
            ))
            .await
            .map_err(|e| Completion::from(fail(&e.to_string())))?;
        let effect = claim
            .opening
            .ok_or_else(|| Completion::from(fail("缺少会话操作记录")))?
            .effect;
        let mut rpc = Rpc::spawn(&self.executable, &self.home)
            .map_err(|_| Completion::from(fail("无法启动 Codex")))?;
        let outcome = tokio::select! {biased;
            _=cancel.wait_for(|stopped|*stopped)=>Outcome::Stopped,
            result=self.connect(&mut rpc,work,reporter,effect)=>match result{
              Ok((identity,session))=>return Ok(Native{manual:work.run.context.manual,rpc,cwd:work.workspace.path.clone(),executable:self.executable.clone(),identity,session}),
              Err(e)=>fail(&e.to_string())
            }
        };
        Err(Completion {
            checkpoint: None,
            outcome,
            writers_uncertain: !rpc.close().await,
        })
    }
}
impl Native {
    pub(crate) fn matches_provider(&self, reply: &Value) -> bool {
        Provider::parse(reply).is_ok_and(|p| p == self.identity.provider)
    }
    pub(crate) fn matches_account(&self, account: &Value) -> bool {
        (account["account"].is_object() || account["requiresOpenaiAuth"] == false)
            && Identity::read(
                &self.executable,
                &self.session.home,
                account,
                self.identity.provider.clone(),
            )
            .fingerprint
                == self.identity.fingerprint
    }
    pub(crate) async fn verify_recipient(&mut self) -> Result<(), Outcome> {
        let account = self
            .rpc
            .call("account/read", json!({"refreshToken":false}))
            .await
            .map_err(|_| Outcome::Failed("派发前无法核对 Codex 账号，输入未交付".into()))?;
        if !self.matches_account(&account)
            || !Provider::read(&mut self.rpc, Some(&self.cwd))
                .await
                .is_ok_and(|p| p == self.identity.provider)
        {
            return Err(Outcome::Failed(
                "派发前 Codex 账号或模型服务变化，输入未交付".into(),
            ));
        }
        Ok(())
    }
    pub(crate) async fn start(
        &mut self,
        work: &Work,
        attachments: Vec<lumo_domain::AttachmentInput>,
    ) -> Result<Session, Outcome> {
        use base64::{Engine, engine::general_purpose::STANDARD};
        if self.manual {
            let previous = work
                .previous
                .as_ref()
                .ok_or_else(|| Outcome::Failed("压缩需要已确认的原会话".into()))?;
            match self
                .rpc
                .start(
                    "thread/compact/start",
                    json!({"threadId":self.session.thread}),
                )
                .await
            {
                Ok(StartReply::Started(v)) if v.is_object() => {}
                Ok(StartReply::Refused(_)) => {
                    return Err(Outcome::Failed("当前会话拒绝了压缩请求".into()));
                }
                _ => return Err(Outcome::Unknown),
            }
            // The empty response acknowledges the RPC only. Wait for the new
            // turn in this session, preserving notifications queued before it.
            let turn = timeout(Duration::from_secs(15), async {
                loop {
                    let frame = self.rpc.next().await?;
                    ensure!(frame.get("id").is_none());
                    let p = &frame["params"];
                    if p["threadId"] != self.session.thread {
                        continue;
                    }
                    if frame["method"] == "turn/started" {
                        let id = string(&p["turn"]["id"])?;
                        ensure!(id != previous.turn);
                        return Ok::<_, anyhow::Error>(id);
                    }
                }
            })
            .await;
            self.session.turn = turn.ok().and_then(Result::ok).ok_or(Outcome::Unknown)?;
            return Ok(self.session.clone());
        }
        let prompt = super::prompt(work)?;
        let mut input = Vec::new();
        if !prompt.is_empty() {
            input.push(json!({"type":"text","text":prompt,"text_elements":[]}))
        }
        for file in attachments {
            if file.mime == "text/plain" {
                input.push(
                    json!({"type":"text","text":super::text_input(file)?,"text_elements":[]}),
                );
            } else {
                let url = format!("data:{};base64,{}", file.mime, STANDARD.encode(file.bytes));
                input.push(json!({"type":"image","url":url}));
            }
        }
        let params = json!({
            "threadId":self.session.thread,
            "input":input
        });
        let data = match self.rpc.start("turn/start", params).await {
            Ok(StartReply::Started(value)) => value,
            Ok(StartReply::Refused(code)) => {
                return Err(Outcome::Failed(format!(
                    "Codex 拒绝启动轮次（{code}），输入未交付。请检查版本和参数。"
                )));
            }
            Err(_) => return Err(Outcome::Unknown),
        };
        self.session.turn = string(&data["turn"]["id"]).map_err(|_| Outcome::Unknown)?;
        Ok(self.session.clone())
    }
}
