use crate::{
    App, Failure,
    api::{Target, verify},
};
use axum::{
    Json,
    extract::{Path, Query, State},
};
use lumo_wire::{SaveSetup, SetupConfigView, SetupReceipt};
use sha2::{Digest, Sha256};
#[derive(serde::Deserialize)]
pub struct Source {
    project: String,
    source: String,
}
pub async fn get(
    State(app): State<App>,
    Query(q): Query<Source>,
) -> Result<Json<SetupConfigView>, Failure> {
    let config = app
        .tasks
        .as_ref()
        .ok_or(Failure::Forbidden)?
        .setup_config(q.project, q.source)
        .await?;
    Ok(Json(SetupConfigView {
        version: config.version.to_string(),
        copy_files: config.files,
        setup_command: config.command,
    }))
}
fn saved(request_id: String, version: i64) -> Json<SetupReceipt> {
    Json(SetupReceipt {
        request_id,
        version: version.to_string(),
    })
}
pub async fn save(
    State(app): State<App>,
    crate::api::Input(cmd): crate::api::Input<SaveSetup>,
) -> Result<Json<SetupReceipt>, Failure> {
    verify(&app, &cmd.request_id, &cmd.server_id, &cmd.epoch)?;
    let digest = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&cmd).map_err(|_| Failure::Invalid)?)
    );
    let id = cmd.request_id;
    let version = app
        .tasks
        .as_ref()
        .ok_or(Failure::Forbidden)?
        .save_setup(lumo_app::SetupChange {
            id: id.clone(),
            digest,
            boot: cmd.boot_id,
            project: cmd.project,
            source: cmd.source,
            version: cmd.config.version,
            files: cmd.config.copy_files,
            command: cmd.config.setup_command,
        })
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
        .tasks
        .as_ref()
        .ok_or(Failure::Forbidden)?
        .setup_receipt(id.clone())
        .await?
        .ok_or(Failure::Missing)?;
    Ok(saved(id, v))
}
