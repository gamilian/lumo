use crate::{
    App, Failure,
    api::{Input, Target, verify},
};
use axum::{
    Json,
    extract::{Path, Query, State},
};
use lumo_app::{CleanupRecord, CleanupRequest, ThreadId, TreePreview};
use lumo_wire::{CleanupReceipt, ConfirmCleanup, TreeEntry, TreeList, TreeMember, TreeQuery};
fn entry(p: TreePreview) -> TreeEntry {
    let tree = p.tree;
    let thread_id = tree.owner().map(|u| u.thread.0.clone()).unwrap_or_default();
    let r = tree.repo;
    let state = if r.removed_head.is_some() {
        "removed"
    } else {
        "present"
    };
    TreeEntry {
        generation: r.generation,
        thread_id,
        project: tree.project,
        repository: r.source.path.to_string_lossy().into_owned(),
        path: r.path.to_string_lossy().into_owned(),
        branch: r.branch,
        actual_branch: p.files.branch,
        head: p.files.head,
        bytes: p.files.bytes.to_string(),
        users: tree
            .users
            .into_iter()
            .map(|u| TreeMember {
                thread_id: u.thread.0,
                settled: u.settled.is_some(),
                last_activity: u.last.to_string(),
                blocked: u.blocked,
            })
            .collect(),
        changes: p.files.changes,
        ignored: p.files.ignored,
        blockers: tree.blockers,
        confirmation: p.confirmation,
        state: state.into(),
        last_request: tree.last_request,
    }
}
pub async fn list(
    State(app): State<App>,
    Input(q): Input<TreeQuery>,
) -> Result<Json<TreeList>, Failure> {
    if q.server_id != app.store.server_id || q.epoch != app.store.epoch || q.boot_id != app.boot_id
    {
        return Err(Failure::Target);
    }
    let trees = app
        .tasks
        .as_ref()
        .ok_or(Failure::Forbidden)?
        .worktrees()
        .await?;
    Ok(Json(TreeList {
        server_id: q.server_id,
        boot_id: q.boot_id,
        epoch: q.epoch,
        entries: trees.into_iter().map(entry).collect(),
    }))
}
fn view(r: CleanupRecord) -> Json<CleanupReceipt> {
    let q = r.request;
    let state = match r.phase.as_str() {
        "accepted" | "claimed" | "marked" => "pending",
        v => v,
    };
    Json(CleanupReceipt {
        request_id: q.id,
        thread_id: q.thread.0,
        repository: q.repository,
        path: q.path,
        branch: q.branch,
        head: q.head,
        state: state.into(),
        detail: r.detail,
    })
}
pub async fn submit(
    State(app): State<App>,
    Input(q): Input<ConfirmCleanup>,
) -> Result<Json<CleanupReceipt>, Failure> {
    verify(&app, &q.request_id, &q.server_id, &q.epoch)?;
    verify(&app, &q.thread_id, &q.server_id, &q.epoch)?;
    let req = CleanupRequest {
        id: q.request_id,
        thread: ThreadId(q.thread_id),
        boot: q.boot_id,
        repository: q.repository,
        path: q.path,
        branch: q.branch,
        head: q.head,
        confirmation: q.confirmation,
    };
    Ok(view(
        app.tasks
            .as_ref()
            .ok_or(Failure::Forbidden)?
            .cleanup(req)
            .await?,
    ))
}
pub async fn receipt(
    State(app): State<App>,
    Path(id): Path<String>,
    Query(q): Query<Target>,
) -> Result<Json<CleanupReceipt>, Failure> {
    verify(&app, &id, &q.server_id, &q.epoch)?;
    Ok(view(
        app.tasks
            .as_ref()
            .ok_or(Failure::Forbidden)?
            .cleanup_receipt(id)
            .await?,
    ))
}
