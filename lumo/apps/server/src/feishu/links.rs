//! Administrator-only controls for the local direct-chat simulator.
use super::*;
use lumo_app::{LinkAction, LinkCommand, LinkReceipt};
use lumo_wire::{ReplayDirect, ReplayLinkReceipt, ReplayLinks, UpdateReplayLink};

pub async fn list(State(app): State<App>) -> Result<Json<ReplayLinks>, Failure> {
    app.replay.as_ref().ok_or(Failure::Forbidden)?;
    let data = app
        .tasks
        .as_ref()
        .ok_or(Failure::Forbidden)?
        .replay_links()
        .await?;
    Ok(Json(ReplayLinks {
        server_id: app.store.server_id.clone(),
        epoch: app.store.epoch.clone(),
        boot_id: app.boot_id.clone(),
        version: data.version.to_string(),
        active: data.active,
        chats: data
            .chats
            .into_iter()
            .map(|d| ReplayDirect {
                scope: d.scope,
                app_id: d.app,
                tenant: d.tenant,
                chat: d.chat,
                actor: d.actor,
                binding: d.binding.to_string(),
                selected: d.selected.map(|t| t.0),
                sessions: d.sessions.into_iter().map(|t| t.0).collect(),
                ticket: d.ticket,
                expires: d.expires.map(|v| v.to_string()),
            })
            .collect(),
    }))
}
fn saved(r: LinkReceipt) -> Json<ReplayLinkReceipt> {
    Json(ReplayLinkReceipt {
        request_id: r.request,
        version: r.version.to_string(),
        scope: r.scope,
        operation: r.operation,
    })
}
pub async fn update(
    State(app): State<App>,
    crate::api::Input(c): crate::api::Input<UpdateReplayLink>,
) -> Result<Json<ReplayLinkReceipt>, Failure> {
    app.replay.as_ref().ok_or(Failure::Forbidden)?;
    verify(&app, &c.request_id, &c.server_id, &c.epoch)?;
    let action = match (c.operation.as_str(), c.ticket, c.code, c.thread_id) {
        ("confirm", Some(ticket), Some(code), None)
            if code.len() == 16 && code.bytes().all(|v| v.is_ascii_hexdigit()) =>
        {
            LinkAction::Confirm { ticket, code }
        }
        ("cancel", Some(ticket), None, None) => LinkAction::Cancel { ticket },
        ("revoke", None, None, None) => LinkAction::Revoke,
        ("select", None, None, target) => LinkAction::Select(target.map(ThreadId)),
        _ => return Err(Failure::Invalid),
    };
    let cmd = LinkCommand {
        request: c.request_id,
        boot: c.boot_id,
        scope: c.scope,
        previous: c.previous,
        version: number(c.version)?,
        binding: number(c.binding)?,
        action,
    };
    Ok(saved(
        app.tasks
            .as_ref()
            .ok_or(Failure::Forbidden)?
            .update_link(cmd)
            .await?,
    ))
}
pub async fn receipt(
    State(app): State<App>,
    Path(id): Path<String>,
    Query(q): Query<Target>,
) -> Result<Json<ReplayLinkReceipt>, Failure> {
    app.replay.as_ref().ok_or(Failure::Forbidden)?;
    verify(&app, &id, &q.server_id, &q.epoch)?;
    Ok(saved(
        app.tasks
            .as_ref()
            .ok_or(Failure::Forbidden)?
            .link_receipt(id)
            .await?,
    ))
}
