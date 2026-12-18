use crate::{App, Failure, api::verify};
use axum::{Json, extract::State};
use lumo_app::{FileRequest, ThreadId};
use lumo_wire::{FileEntry, FilePage, ReadFiles};

fn window(q: lumo_wire::PatchWindow) -> Result<lumo_app::PatchWindow, Failure> {
    let page = q.page.parse::<usize>().map_err(|_| Failure::Invalid)?;
    if page.to_string() != q.page
        || (page != 0 && q.digest.is_none())
        || q.digest
            .as_ref()
            .is_some_and(|s| s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err(Failure::Invalid);
    }
    Ok(lumo_app::PatchWindow {
        page,
        digest: q.digest,
    })
}
pub async fn changes(
    State(app): State<App>,
    crate::api::Input(q): crate::api::Input<lumo_wire::ReadChanges>,
) -> Result<Json<lumo_wire::GitChanges>, Failure> {
    use lumo_app::Layer;
    use lumo_wire::GitLayer;
    verify(&app, &q.thread_id, &q.server_id, &q.epoch)?;
    if app.boot_id != q.boot_id {
        return Err(Failure::Target);
    }
    let tasks = app.tasks.as_ref().ok_or(Failure::Forbidden)?;
    let changes = tasks
        .changes(
            ThreadId(q.thread_id),
            q.run_id.map(lumo_app::RunId),
            q.repository,
            q.selection
                .map(|s| -> Result<_, Failure> {
                    Ok(lumo_app::PatchRequest {
                        window: s.window.map(window).transpose()?,
                        key: s.key,
                        version: s.version,
                    })
                })
                .transpose()?,
        )
        .await
        .map_err(|err| match err {
            lumo_app::Fault::Missing => Failure::MissingRound,
            other => other.into(),
        })?;
    Ok(Json(lumo_wire::GitChanges {
        window: changes.window.map(|p| lumo_wire::PatchPage {
            page: p.page.to_string(),
            pages: p.pages.to_string(),
            first_row: p.first_row.to_string(),
            last_row: p.last_row.to_string(),
            total_rows: p.total_rows.to_string(),
            bytes: p.bytes.to_string(),
        }),
        digest: changes.digest,
        lines: changes
            .lines
            .into_iter()
            .map(|b| lumo_wire::ChangedLines {
                row: b.row.to_string(),
                old: b.old,
                start: b.start.to_string(),
                end: b.end.to_string(),
            })
            .collect(),
        branch: changes.branch,
        head: changes.head,
        version: changes.version,
        patch: changes.patch,
        limited: changes.limited,
        entries: changes
            .entries
            .into_iter()
            .map(|e| lumo_wire::GitEntry {
                key: e.key,
                path: e.path,
                previous: e.previous,
                status: e.status,
                submodule: e.submodule,
                layer: match e.layer {
                    Layer::Index => GitLayer::Index,
                    Layer::Worktree => GitLayer::Worktree,
                    Layer::Untracked => GitLayer::Untracked,
                    Layer::Conflict => GitLayer::Conflict,
                    Layer::Committed => GitLayer::Committed,
                },
            })
            .collect(),
    }))
}
pub async fn read(
    State(app): State<App>,
    crate::api::Input(q): crate::api::Input<ReadFiles>,
) -> Result<Json<FilePage>, Failure> {
    verify(&app, &q.thread_id, &q.server_id, &q.epoch)?;
    if q.boot_id != app.boot_id {
        return Err(Failure::Target);
    }
    let tasks = app.tasks.as_ref().ok_or(Failure::Forbidden)?;
    let offset = q.offset.parse::<u64>().map_err(|_| Failure::Invalid)?;
    if offset.to_string() != q.offset
        || q.compare
            .as_ref()
            .is_some_and(|f| f.diff.is_some() || f.attachment.is_some())
    {
        return Err(Failure::Invalid);
    }
    let page = tasks
        .read_files(FileRequest {
            thread: ThreadId(q.thread_id),
            repository: q.repository,
            original: q.original,
            path: q.path,
            offset,
            version: q.version,
            compare: q.compare.map(|f| lumo_app::ProjectFile {
                attachment: None,
                repository: f.repository,
                original: f.original,
                path: f.path,
                version: f.version,
                digest: f.digest,
                diff: None,
            }),
        })
        .await?;
    Ok(Json(FilePage {
        version: page.version,
        digest: page.digest,
        difference: page.difference.map(|v| lumo_wire::FileDifference {
            line: v.line.to_string(),
            original: v.original,
            current: v.current,
        }),
        directory: page.directory,
        omitted: page.omitted,
        entries: page
            .entries
            .into_iter()
            .map(|v| FileEntry {
                name: v.name,
                directory: v.directory,
                available: v.available,
                version: v.version,
            })
            .collect(),
        text: page.text,
        bytes: page.bytes.to_string(),
        next: page.next.map(|v| v.to_string()),
        long_line: page.long_line,
    }))
}
