use crate::{App, access::Identity, host};
use axum::{
    Extension, Json,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use lumo_store::{Error, ProjectReceipt};
use lumo_wire::{AddProject, Directories, Hello, Problem, Receipt, Settings};
use serde::Deserialize;
use uuid::Uuid;

/// Reject a malformed command before admission, with a typed public problem.
pub struct Input<T>(pub T);
impl<S: Send + Sync, T: serde::de::DeserializeOwned> axum::extract::FromRequest<S> for Input<T> {
    type Rejection = Failure;
    async fn from_request(req: axum::extract::Request, state: &S) -> Result<Self, Self::Rejection> {
        Json::<T>::from_request(req, state)
            .await
            .map(|Json(value)| Self(value))
            .map_err(|_| Failure::Invalid)
    }
}
pub enum Failure {
    Unauthorized,
    Forbidden,
    BadCode,
    Invalid,
    Target,
    Missing,
    MissingRound,
    Internal,
    Storage(Error),
}
impl From<Error> for Failure {
    fn from(err: Error) -> Self {
        Self::Storage(err)
    }
}
impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        use StatusCode as S;
        let (status, code, message) = match self {
            Self::Unauthorized => (S::UNAUTHORIZED, "session", "请重新配对"),
            Self::Forbidden => (
                S::FORBIDDEN,
                "origin",
                "访问位置或会话不匹配，请核对浏览器地址并重新配对",
            ),
            Self::BadCode => (
                S::UNAUTHORIZED,
                "pair",
                "配对码无效或已过期，请在主机终端重新输入 pair",
            ),
            Self::Invalid => (
                S::BAD_REQUEST,
                "invalid",
                "请输入可访问的主机绝对路径和有效的请求参数",
            ),
            Self::MissingRound => (
                S::NOT_FOUND,
                "missingRound",
                "当前对话中没有该轮次的已结算记录",
            ),
            Self::Missing => (S::NOT_FOUND, "missing", "尚未查到保存回执，请稍后再次核实"),
            Self::Target => (S::CONFLICT, "target", "主机或数据代次已变化，请重新连接"),
            Self::Storage(Error::Conflict) => {
                (S::CONFLICT, "version", "项目列表已更新，请刷新后确认")
            }
            Self::Storage(Error::Duplicate) => (S::CONFLICT, "duplicate", "此目录已登记"),
            Self::Storage(Error::Reused) => (S::CONFLICT, "reused", "请求编号已用于其他操作"),
            Self::Storage(Error::InvalidPath) => (S::BAD_REQUEST, "path", "项目目录无效或无法访问"),
            Self::Storage(Error::Unavailable) => (S::SERVICE_UNAVAILABLE, "busy", "存储暂时不可用"),
            Self::Storage(Error::Task(err)) => {
                use lumo_app::Fault::*;
                let (status, code) = match err {
                    SetupVersion => (S::CONFLICT, "version"),
                    Storage => (S::SERVICE_UNAVAILABLE, "busy"),
                    Instance | CompactUnsupported => (S::CONFLICT, "instance"),
                    Invalid => (S::BAD_REQUEST, "invalid"),
                    Missing => return Self::Missing.into_response(),
                    Reused => (S::CONFLICT, "reused"),
                    Closed => (S::CONFLICT, "closed"),
                    TerminalBusy => (S::CONFLICT, "terminalBusy"),
                    TransferBusy => (S::TOO_MANY_REQUESTS, "transferBusy"),
                    Attachment(_) => (S::CONFLICT, "attachment"),
                    Commit(_) => (S::CONFLICT, "commit"),
                    Git | GitPreparation(_) | Workspace | Restricted | FileChanged(_) => {
                        (S::CONFLICT, "workspace")
                    }
                    Stale | Busy | SettlementBlocked | Unresolved => (S::CONFLICT, "conflict"),
                };
                return (
                    status,
                    Json(Problem {
                        code: code.into(),
                        message: err.to_string(),
                    }),
                )
                    .into_response();
            }
            Self::Internal | Self::Storage(Error::Database(_)) => {
                (S::INTERNAL_SERVER_ERROR, "internal", "主机操作失败")
            }
        };
        (
            status,
            Json(Problem {
                code: code.into(),
                message: message.into(),
            }),
        )
            .into_response()
    }
}
pub async fn hello(State(app): State<App>, Extension(who): Extension<Identity>) -> Json<Hello> {
    let mut hello = Hello {
        protocol: 1,
        server_id: app.store.server_id.clone(),
        epoch: app.store.epoch.clone(),
        boot_id: app.boot_id.clone(),
        csrf: who.csrf,
        capabilities: if app.codex.is_some() || !app.profiles.is_empty() {
            vec![
                "projects.add".into(),
                "tasks.codex".into(),
                "codex.usage".into(),
                "codex.defaults".into(),
                "attachments".into(),
                "codex.recipient".into(),
                "git.push".into(),
                "git.stage".into(),
                "requests.close".into(),
                "git.commit".into(),
                "git.pages".into(),
                "git.history".into(),
                "git.rounds".into(),
                "commands.evidence".into(),
                "decisions.evidence".into(),
                "git.reference".into(),
                "git.changes".into(),
                "files.reference".into(),
                "files.read".into(),
                "git.setup".into(),
                "git.prepare".into(),
            ]
        } else if app.tasks.is_some() {
            vec![
                "projects.add".into(),
                "tasks.demo".into(),
                "attachments".into(),
                "git.push".into(),
                "git.stage".into(),
                "requests.close".into(),
                "git.commit".into(),
                "git.pages".into(),
                "git.history".into(),
                "git.rounds".into(),
                "git.reference".into(),
                "git.changes".into(),
                "files.reference".into(),
                "files.read".into(),
                "git.setup".into(),
                "git.prepare".into(),
            ]
        } else {
            vec!["projects.add".into()]
        },
    };
    if !app.profiles.is_empty() {
        hello.capabilities.push("tasks.instances".into());
        hello.capabilities.push("tasks.models".into());

        if app.codex.is_none() {
            hello.capabilities.retain(|v| {
                !matches!(v.as_str(), "tasks.codex" | "codex.defaults" | "codex.usage")
            });
        }
    }
    if app.codex.is_some() || !app.profiles.is_empty() {
        hello.capabilities.push("tasks.imports".into());
        hello.capabilities.push("tasks.changeModel".into());
        hello.capabilities.push("tasks.handoff".into());
        hello.capabilities.push("tasks.context".into());
        hello.capabilities.push("tasks.skills".into());
        hello.capabilities.push("tasks.goal".into());
    }
    if app.tasks.is_some() {
        hello.capabilities.push("thread.rewind".into());
        hello.capabilities.push("thread.fork".into());
        hello.capabilities.push("thread.library".into());
        hello.capabilities.push("thread.settle".into());
        hello.capabilities.push("git.cleanup".into());
    }
    if app.cards {
        hello.capabilities.push("feishu.cards".into());
    }
    if app.replies {
        hello.capabilities.push("feishu.reply".into());
    }
    if app.live_review {
        hello.capabilities.push("feishu.review".into());
    }
    if app.connection.is_some() {
        hello.capabilities.push("feishu.connection".into());
        if app.tasks.is_none() {
            hello.capabilities.push("requests.close".into());
        }
    }
    if app.replay.is_some() {
        hello.capabilities.push("feishu.replay".into());
        hello.capabilities.push("feishu.links".into());
    }
    if app.terminals.is_some() {
        hello.capabilities.push("terminal".into());
    }
    Json(hello)
}
#[derive(Deserialize)]
pub struct Destination {
    pub(crate) instance: Option<String>,
}
pub async fn recipient(
    State(app): State<App>,
    Query(q): Query<Destination>,
) -> Result<Json<lumo_wire::RecipientView>, Failure> {
    if let Some(id) = q.instance {
        let p = app.profiles.get(&id).ok_or(Failure::Invalid)?;
        let r = p
            .recipient(&app.boot_id)
            .map_err(|_| lumo_app::Fault::Instance)?;
        return Ok(Json(lumo_wire::RecipientView {
            fingerprint: r.fingerprint,
            boot: r.boot,
            label: format!("{} · {} · {}", p.id, p.driver, p.home.display()),
        }));
    }
    let catalog = app
        .codex
        .as_ref()
        .ok_or(Failure::Forbidden)?
        .probe()
        .await
        .map_err(|_| lumo_app::Fault::Instance)?;
    let r = catalog
        .recipient(&app.boot_id)
        .ok_or(lumo_app::Fault::Instance)?;
    Ok(Json(lumo_wire::RecipientView {
        fingerprint: r.fingerprint,
        boot: r.boot,
        label: catalog.label,
    }))
}
pub async fn settings(State(app): State<App>) -> Result<Json<Settings>, Failure> {
    let view = app.store.settings().await?;
    let (codex, instance) = if let Some(agent) = &app.codex {
        use lumo_wire::AgentStatus::*;
        match agent.probe().await {
            Ok(c) => (
                if c.ready { Ready } else { SignedOut },
                Some(lumo_wire::CodexInstance {
                    version: c.version,
                    models: c.models,
                    default_model: c.default_model,
                }),
            ),
            Err(_) => (Unavailable, None),
        }
    } else {
        (host::codex(app.disable_codex, &app.home).await, None)
    };
    Ok(Json(Settings {
        version: view.version.to_string(),
        projects: view.projects,
        platform: format!("{} / {}", std::env::consts::OS, std::env::consts::ARCH),
        home: app.home.to_string_lossy().into_owned(),
        codex,
        instance,
    }))
}
#[derive(Deserialize)]
pub struct Location {
    path: String,
}
pub async fn repositories(
    State(app): State<App>,
    Query(query): Query<Location>,
) -> Result<Json<lumo_wire::RepositoryList>, Failure> {
    let tasks = app.tasks.as_ref().ok_or(Failure::Forbidden)?;
    Ok(Json(lumo_wire::RepositoryList {
        paths: tasks.repositories(query.path).await?,
    }))
}
pub async fn directories(Query(query): Query<Location>) -> Result<Json<Directories>, Failure> {
    tokio::task::spawn_blocking(move || host::list(query.path))
        .await
        .map_err(|_| Failure::Internal)?
        .map(Json)
        .map_err(|_| Failure::Invalid)
}
pub(crate) fn verify(app: &App, id: &str, server: &str, epoch: &str) -> Result<(), Failure> {
    if app.store.server_id != server || app.store.epoch != epoch {
        return Err(Failure::Target);
    }
    if Uuid::parse_str(id).is_err() {
        return Err(Failure::Invalid);
    }
    Ok(())
}
fn saved(request_id: String, r: ProjectReceipt) -> Json<Receipt> {
    Json(Receipt {
        request_id,
        path: r.path,
        version: r.version.to_string(),
    })
}
pub async fn submit(
    State(app): State<App>,
    crate::api::Input(cmd): crate::api::Input<AddProject>,
) -> Result<Json<Receipt>, Failure> {
    verify(&app, &cmd.request_id, &cmd.server_id, &cmd.epoch)?;
    let v = cmd
        .expected_version
        .parse::<i64>()
        .map_err(|_| Failure::Invalid)?;
    if v < 0 || v.to_string() != cmd.expected_version {
        return Err(Failure::Invalid);
    }
    let result = app.store.add(cmd.request_id.clone(), v, cmd.path).await?;
    Ok(saved(cmd.request_id, result))
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Target {
    pub server_id: String,
    pub epoch: String,
}
pub async fn receipt(
    State(app): State<App>,
    Path(id): Path<String>,
    Query(q): Query<Target>,
) -> Result<Json<Receipt>, Failure> {
    verify(&app, &id, &q.server_id, &q.epoch)?;
    let r = app
        .store
        .receipt(id.clone())
        .await?
        .ok_or(Failure::Missing)?;
    Ok(saved(id, r))
}
