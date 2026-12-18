use crate::{
    App, Failure,
    api::{Input, Target, verify},
    commits::Lookup,
};
use axum::{
    Json,
    extract::{Path, Query, State},
};
use lumo_app::{EditAction, EditRecord, EditRequest, EditResult, PushTarget, ThreadId};
use lumo_wire::{ConfirmPush, LastPush, PreviewPush, PushPreview, PushReceipt};
use sha2::{Digest, Sha256};
fn view(p: EditRequest) -> Result<PushPreview, Failure> {
    let EditAction::Push(target) = p.action else {
        return Err(Failure::Missing);
    };
    let bytes = serde_json::to_vec(&(
        &p.boot,
        &p.thread,
        &p.repository,
        &p.branch,
        &p.head,
        &target,
    ))
    .map_err(|_| Failure::Internal)?;
    Ok(PushPreview {
        thread_id: p.thread.0,
        repository: p.repository,
        branch: p.branch,
        head: p.head,
        remote: target.remote,
        endpoint: target.endpoint,
        identity: target.identity,
        confirmation: format!("{:x}", Sha256::digest(bytes)),
    })
}
fn record(r: EditRecord) -> Result<PushReceipt, Failure> {
    let (state, code, detail) = match r.result {
        EditResult::Pending => (
            "pending",
            "pending".into(),
            "已受理，正在核对推送目标".into(),
        ),
        EditResult::Applied => ("pushed", "ok".into(), "远端已接受该提交或已是此版本".into()),
        EditResult::Rejected(reason) => ("rejected", "rejected".into(), reason),
        EditResult::Failed(code, reason) => ("rejected", code, reason),
        EditResult::Unknown => (
            "unknown",
            "unknown".into(),
            "推送结果待核实，已限制写入。请核对远端分支、提交和钩子进程，勿重复推送。".into(),
        ),
    };
    Ok(PushReceipt {
        request_id: r.request.id.clone(),
        plan: view(r.request)?,
        state: state.into(),
        code,
        detail,
    })
}
pub async fn preview(
    State(app): State<App>,
    Input(q): Input<PreviewPush>,
) -> Result<Json<PushPreview>, Failure> {
    verify(&app, &q.thread_id, &q.server_id, &q.epoch)?;
    if app.boot_id != q.boot_id {
        return Err(Failure::Target);
    }
    let thread = ThreadId(q.thread_id);
    let (branch, head, target) = app
        .tasks
        .as_ref()
        .ok_or(Failure::Forbidden)?
        .preview_push(thread.clone(), &q.repository, &q.remote)
        .await?;
    Ok(Json(view(EditRequest {
        id: String::new(),
        boot: q.boot_id,
        thread,
        repository: q.repository,
        branch,
        head,
        action: EditAction::Push(target),
    })?))
}
pub async fn submit(
    State(app): State<App>,
    Input(q): Input<ConfirmPush>,
) -> Result<Json<PushReceipt>, Failure> {
    verify(&app, &q.request_id, &q.server_id, &q.epoch)?;
    let p = q.plan;
    verify(&app, &p.thread_id, &q.server_id, &q.epoch)?;
    let req = EditRequest {
        id: q.request_id,
        boot: q.boot_id,
        thread: ThreadId(p.thread_id),
        repository: p.repository,
        branch: p.branch,
        head: p.head,
        action: EditAction::Push(PushTarget {
            remote: p.remote,
            endpoint: p.endpoint,
            identity: p.identity,
        }),
    };
    if view(req.clone())?.confirmation != p.confirmation {
        return Err(Failure::Target);
    }
    Ok(Json(record(
        app.tasks
            .as_ref()
            .ok_or(Failure::Forbidden)?
            .submit_edit(req)
            .await?,
    )?))
}
pub async fn receipt(
    State(app): State<App>,
    Path(id): Path<String>,
    Query(q): Query<Target>,
) -> Result<Json<PushReceipt>, Failure> {
    verify(&app, &id, &q.server_id, &q.epoch)?;
    Ok(Json(record(
        app.tasks
            .as_ref()
            .ok_or(Failure::Forbidden)?
            .edit_receipt(id)
            .await?,
    )?))
}
pub async fn latest(
    State(app): State<App>,
    Query(q): Query<Lookup>,
) -> Result<Json<LastPush>, Failure> {
    verify(&app, &q.thread_id, &q.server_id, &q.epoch)?;
    let r = app
        .tasks
        .as_ref()
        .ok_or(Failure::Forbidden)?
        .latest_edit("push", ThreadId(q.thread_id), q.repository)
        .await?;
    Ok(Json(LastPush {
        record: r.map(record).transpose()?,
    }))
}
