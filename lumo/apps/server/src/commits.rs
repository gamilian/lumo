use crate::{
    App, Failure,
    api::{Target, verify},
};
use axum::{
    Json,
    extract::{Path, Query, State},
};
use lumo_app::{CommitPlan, CommitRecord, CommitRequest, CommitResult, ThreadId};
use lumo_wire::{CommitPreview, CommitReceipt, ConfirmCommit, LastCommit, PreviewCommit};
use sha2::{Digest, Sha256};

fn view(p: CommitPlan, boot: &str) -> Result<CommitPreview, Failure> {
    let bytes = serde_json::to_vec(&(boot, &p)).map_err(|_| Failure::Internal)?;
    Ok(CommitPreview {
        thread_id: p.thread.0,
        repository: p.repository,
        version: p.version,
        branch: p.branch,
        parent: p.parent,
        tree: p.tree,
        message: p.message,
        sign: p.sign,
        confirmation: format!("{:x}", Sha256::digest(bytes)),
    })
}
fn record(r: CommitRecord) -> Result<CommitReceipt, Failure> {
    let (state, oid, detail) = match r.result {
        CommitResult::Pending => ("pending", None, "已受理，正在核实提交结果".into()),
        CommitResult::Rejected(reason) => ("rejected", None, reason),
        CommitResult::Committed { oid, warning } => (
            "committed",
            Some(oid),
            warning.unwrap_or_else(|| "已在本地提交，未推送".into()),
        ),
        CommitResult::Unknown => (
            "unknown",
            None,
            "提交结果待核实，请检查本地分支、候选提交和钩子，不要重复提交".into(),
        ),
    };
    Ok(CommitReceipt {
        request_id: r.request.id,
        plan: view(r.request.plan, &r.request.boot)?,
        state: state.into(),
        candidate: r.candidate,
        oid,
        detail,
    })
}
pub async fn preview(
    State(app): State<App>,
    crate::api::Input(q): crate::api::Input<PreviewCommit>,
) -> Result<Json<CommitPreview>, Failure> {
    verify(&app, &q.thread_id, &q.server_id, &q.epoch)?;
    if app.boot_id != q.boot_id {
        return Err(Failure::Target);
    }
    let p = app
        .tasks
        .as_ref()
        .ok_or(Failure::Forbidden)?
        .preview_commit(ThreadId(q.thread_id), q.repository, q.version, q.message)
        .await?;
    Ok(Json(view(p, &q.boot_id)?))
}
pub async fn submit(
    State(app): State<App>,
    crate::api::Input(q): crate::api::Input<ConfirmCommit>,
) -> Result<Json<CommitReceipt>, Failure> {
    verify(&app, &q.request_id, &q.server_id, &q.epoch)?;
    let p = q.plan;
    verify(&app, &p.thread_id, &q.server_id, &q.epoch)?;
    let plan = CommitPlan {
        thread: ThreadId(p.thread_id),
        repository: p.repository,
        version: p.version,
        branch: p.branch,
        parent: p.parent,
        tree: p.tree,
        message: p.message,
        sign: p.sign,
    };
    if view(plan.clone(), &q.boot_id)?.confirmation != p.confirmation {
        return Err(Failure::Target);
    }
    let r = app
        .tasks
        .as_ref()
        .ok_or(Failure::Forbidden)?
        .submit_commit(CommitRequest {
            id: q.request_id,
            boot: q.boot_id,
            plan,
        })
        .await?;
    Ok(Json(record(r)?))
}
pub async fn receipt(
    State(app): State<App>,
    Path(id): Path<String>,
    Query(q): Query<Target>,
) -> Result<Json<CommitReceipt>, Failure> {
    verify(&app, &id, &q.server_id, &q.epoch)?;
    let r = app
        .tasks
        .as_ref()
        .ok_or(Failure::Forbidden)?
        .git_receipt(id)
        .await?;
    Ok(Json(record(r)?))
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Lookup {
    pub(crate) server_id: String,
    pub(crate) epoch: String,
    pub(crate) thread_id: String,
    pub(crate) repository: String,
}
pub async fn latest(
    State(app): State<App>,
    Query(q): Query<Lookup>,
) -> Result<Json<LastCommit>, Failure> {
    verify(&app, &q.thread_id, &q.server_id, &q.epoch)?;
    let last = app
        .tasks
        .as_ref()
        .ok_or(Failure::Forbidden)?
        .latest_commit(ThreadId(q.thread_id), q.repository)
        .await?;
    Ok(Json(LastCommit {
        record: last.map(record).transpose()?,
    }))
}
