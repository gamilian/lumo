use crate::{
    App, Failure,
    api::{Input, Target, verify},
    commits::Lookup,
};
use axum::{
    Json,
    extract::{Path, Query, State},
};
use lumo_app::{EditRecord, EditRequest, EditResult, ThreadId};
use lumo_wire::{LastStage, StageChange, StageReceipt};

fn view(record: EditRecord) -> Result<StageReceipt, Failure> {
    let p = record.request;
    let lumo_app::EditAction::Stage {
        key,
        version,
        unstage,
    } = p.action
    else {
        return Err(Failure::Missing);
    };
    let code = match &record.result {
        EditResult::Failed(code, _) => Some(code.clone()),
        EditResult::Rejected(_) => Some("rejected".into()),
        _ => None,
    };
    let (state, detail) = match record.result {
        EditResult::Pending => ("pending", "已受理，正在核对暂存区".into()),
        EditResult::Applied => (
            "applied",
            if unstage {
                "已取消暂存"
            } else {
                "已暂存"
            }
            .into(),
        ),
        EditResult::Rejected(reason) | EditResult::Failed(_, reason) => ("rejected", reason),
        EditResult::Unknown => (
            "unknown",
            "暂存结果待核实，已限制写入。请保留工作树并核对索引和锁，不要重复操作。".into(),
        ),
    };
    Ok(StageReceipt {
        code,
        request_id: p.id,
        thread_id: p.thread.0,
        repository: p.repository,
        version,
        branch: p.branch,
        head: p.head,
        key,
        unstage,
        path: record.path,
        state: state.into(),
        detail,
    })
}
pub async fn submit(
    State(app): State<App>,
    Input(q): Input<StageChange>,
) -> Result<Json<StageReceipt>, Failure> {
    verify(&app, &q.request_id, &q.server_id, &q.epoch)?;
    verify(&app, &q.thread_id, &q.server_id, &q.epoch)?;
    let req = EditRequest {
        id: q.request_id,
        thread: ThreadId(q.thread_id),
        boot: q.boot_id,
        repository: q.repository,

        head: q.head,
        branch: q.branch,
        action: lumo_app::EditAction::Stage {
            version: q.version,
            key: q.key,
            unstage: q.unstage,
        },
    };
    Ok(Json(view(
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
) -> Result<Json<StageReceipt>, Failure> {
    verify(&app, &id, &q.server_id, &q.epoch)?;
    Ok(Json(view(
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
) -> Result<Json<LastStage>, Failure> {
    verify(&app, &q.thread_id, &q.server_id, &q.epoch)?;
    let latest = app
        .tasks
        .as_ref()
        .ok_or(Failure::Forbidden)?
        .latest_edit("stage", ThreadId(q.thread_id), q.repository)
        .await?;
    Ok(Json(LastStage {
        record: latest.map(view).transpose()?,
    }))
}
