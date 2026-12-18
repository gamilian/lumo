use crate::{App, Failure};
use axum::{
    Json,
    extract::{Query, State},
};
use lumo_wire::{ImportedHistory, NativeEntry, NativeList, NativeMessage};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    instance: String,
    project: String,
}

pub fn counts(c: lumo_app::ImportCounts) -> lumo_wire::ImportCounts {
    lumo_wire::ImportCounts {
        included: c.included.to_string(),
        omitted: c.omitted.to_string(),
    }
}
pub fn view(h: lumo_app::ImportedHistory) -> ImportedHistory {
    ImportedHistory {
        instance: h.instance,
        session: h.session,
        directory: h.directory,
        title: h.title,
        timestamp: h.timestamp,
        resumable: h.resumable,
        missing: h.missing,
        messages: h
            .messages
            .into_iter()
            .map(|m| NativeMessage {
                role: m.role,
                text: m.text,
            })
            .collect(),
    }
}
pub async fn list(
    State(app): State<App>,
    Query(q): Query<Source>,
) -> Result<Json<NativeList>, Failure> {
    if q.instance != "codex"
        && !app
            .profiles
            .get(&q.instance)
            .is_some_and(|p| matches!(p.driver.as_str(), "pi" | "claude"))
    {
        return Err(Failure::Invalid);
    }
    collect(app, q).await
}
pub async fn catalog(
    State(app): State<App>,
    crate::api::Input(q): crate::api::Input<lumo_wire::NativeQuery>,
) -> Result<Json<NativeList>, Failure> {
    crate::api::verify(&app, &q.boot_id, &q.server_id, &q.epoch)?;
    if app.boot_id != q.boot_id {
        return Err(Failure::Target);
    }
    if !app
        .profiles
        .get(&q.instance)
        .is_some_and(|p| matches!(p.driver.as_str(), "dsh" | "antigravity" | "acp"))
    {
        return Err(Failure::Invalid);
    }
    tokio::spawn(collect(
        app,
        Source {
            instance: q.instance,
            project: q.project,
        },
    ))
    .await
    .map_err(|_| Failure::Internal)?
}
async fn collect(app: App, q: Source) -> Result<Json<NativeList>, Failure> {
    let tasks = app.tasks.as_ref().ok_or(Failure::Forbidden)?;
    let list = tasks.native_history(&q.instance, &q.project).await?;
    let items = list
        .items
        .into_iter()
        .map(|s| {
            let h = view(s.history);
            NativeEntry {
                instance: h.instance,
                session: h.session,
                directory: h.directory,
                title: h.title,
                timestamp: h.timestamp,
                messages: h.messages,
                missing: h.missing,
                resumable: h.resumable,
                preview: s.preview,
                thread_id: s.thread.map(|id| id.0),
            }
        })
        .collect();
    Ok(Json(NativeList {
        items,
        warnings: list.warnings,
    }))
}
