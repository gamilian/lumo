use crate::{
    App, Failure,
    api::{Target, verify},
};
use axum::{
    Json,
    extract::{Path, Query, State},
};
use lumo_wire::{CodexDefaults, DefaultsList, SaveDefaults, SetupReceipt};
use sha2::{Digest, Sha256};

pub async fn get(State(app): State<App>) -> Result<Json<DefaultsList>, Failure> {
    app.codex.as_ref().ok_or(Failure::Forbidden)?;
    let entries = app
        .store
        .defaults()
        .await?
        .into_iter()
        .map(|v| CodexDefaults {
            project: v.project,
            version: v.version.to_string(),
            model: v.model,
            supervised: v.supervised,
            prefer_queue: v.prefer_queue,
        })
        .collect();
    Ok(Json(DefaultsList { entries }))
}
fn saved(request_id: String, v: i64) -> Json<SetupReceipt> {
    Json(SetupReceipt {
        request_id,
        version: v.to_string(),
    })
}
pub async fn save(
    State(app): State<App>,
    crate::api::Input(cmd): crate::api::Input<SaveDefaults>,
) -> Result<Json<SetupReceipt>, Failure> {
    verify(&app, &cmd.request_id, &cmd.server_id, &cmd.epoch)?;
    let digest = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&cmd).map_err(|_| Failure::Invalid)?)
    );
    let id = cmd.request_id;
    if let Some(v) = app
        .store
        .defaults_receipt(id.clone(), Some(digest.clone()))
        .await?
    {
        return Ok(saved(id, v));
    }
    if cmd.boot_id != app.boot_id {
        return Err(Failure::Target);
    }
    let c = cmd.config;
    let version = c.version.parse::<i64>().map_err(|_| Failure::Invalid)?;
    if version < 0
        || version.to_string() != c.version
        || c.model.trim().is_empty()
        || c.model.len() > 200
    {
        return Err(Failure::Invalid);
    }
    let agent = app.codex.as_ref().ok_or(Failure::Forbidden)?;
    let catalog = agent.probe().await.map_err(|_| lumo_app::Fault::Instance)?;
    if !catalog.ready || !catalog.models.contains(&c.model) {
        return Err(lumo_app::Fault::Instance.into());
    }
    let version = app
        .store
        .save_defaults(
            id.clone(),
            digest,
            lumo_store::Defaults {
                project: c.project,
                version,
                model: c.model,
                supervised: c.supervised,
                prefer_queue: c.prefer_queue,
            },
        )
        .await?;
    Ok(saved(id, version))
}
pub async fn receipt(
    State(app): State<App>,
    Path(id): Path<String>,
    Query(q): Query<Target>,
) -> Result<Json<SetupReceipt>, Failure> {
    verify(&app, &id, &q.server_id, &q.epoch)?;
    let v = app
        .store
        .defaults_receipt(id.clone(), None)
        .await?
        .ok_or(Failure::Missing)?;
    Ok(saved(id, v))
}
