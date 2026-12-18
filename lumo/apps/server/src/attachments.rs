//! Binary upload and preview never pass through the board or task-command body.
use crate::{
    App, Failure,
    access::Identity,
    api::{Input, verify},
    tasks::{references, visible_files},
};
use axum::{
    Extension, Json,
    body::{Body, to_bytes},
    extract::{Query, State},
    http::header,
    response::{IntoResponse, Response},
};
use lumo_app::{Fault, MAX_UPLOAD, ThreadId};
use lumo_wire::{AttachmentPreview, ProjectFile, UploadAttachment};
use tokio::time::{Duration, timeout};
fn active(app: &App, who: &Identity) -> Result<(), Failure> {
    if !app
        .access
        .lock()
        .map_err(|_| Failure::Internal)?
        .active(&who.id)
    {
        return Err(Failure::Unauthorized);
    }
    Ok(())
}
pub async fn upload(
    State(app): State<App>,
    Extension(who): Extension<Identity>,
    query: Result<Query<UploadAttachment>, axum::extract::rejection::QueryRejection>,
    body: Body,
) -> Result<Json<ProjectFile>, Failure> {
    let Query(q) = query.map_err(|_| Failure::Invalid)?;
    verify(&app, &q.thread_id, &q.server_id, &q.epoch)?;
    if q.boot_id != app.boot_id {
        return Err(Failure::Target);
    }
    let tasks = app.tasks.as_ref().ok_or(Failure::Forbidden)?;
    let _permit = app
        .transfers
        .try_acquire()
        .map_err(|_| Fault::TransferBusy)?;
    let size = q.size.parse::<usize>().map_err(|_| Failure::Invalid)?;
    if size == 0 || size > MAX_UPLOAD || size.to_string() != q.size {
        return Err(Failure::Invalid);
    }
    let mut closing = app.closing.subscribe();
    let bytes = tokio::select! {biased;
        _=closing.wait_for(|stop|*stop)=>return Err(Fault::Storage.into()),
        result=timeout(Duration::from_secs(30),to_bytes(body,size))=>result.map_err(|_|Failure::Invalid)?.map_err(|_|Failure::Invalid)?,
    };
    if bytes.len() != size {
        return Err(Failure::Invalid);
    }
    active(&app, &who)?;
    let file = tasks
        .upload(ThreadId(q.thread_id), q.name, q.digest, bytes.to_vec())
        .await?;
    Ok(Json(
        visible_files(true, vec![file])
            .and_then(|mut v| v.pop())
            .ok_or(Failure::Internal)?,
    ))
}
pub async fn preview(
    State(app): State<App>,
    Extension(who): Extension<Identity>,
    Input(q): Input<AttachmentPreview>,
) -> Result<Response, Failure> {
    verify(&app, &q.thread_id, &q.server_id, &q.epoch)?;
    if q.boot_id != app.boot_id {
        return Err(Failure::Target);
    }
    let _permit = app
        .transfers
        .try_acquire()
        .map_err(|_| Fault::TransferBusy)?;
    let file = references(vec![q.file])?.pop().ok_or(Failure::Invalid)?;
    let data = app
        .tasks
        .as_ref()
        .ok_or(Failure::Forbidden)?
        .preview_attachment(ThreadId(q.thread_id), file)
        .await?;
    active(&app, &who)?;
    Ok(([(header::CONTENT_TYPE, data.mime)], data.bytes).into_response())
}
