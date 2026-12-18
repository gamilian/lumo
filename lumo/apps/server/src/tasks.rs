use crate::{
    App, Failure,
    access::Identity,
    api::{Target, verify},
};
use axum::{
    Extension, Json,
    extract::{
        Path, Query, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    response::Response,
};
use lumo_app::{Action, CodexConfig, Command, Decision, Delivery, Fault, Phase, RunId, ThreadId};
use lumo_wire::{
    Ack, Board, RunPhase, RunView, TaskAction, TaskCommand, TaskReceipt, ThreadView, Watch,
};
use tokio::time::{Duration, timeout};

impl From<Fault> for Failure {
    fn from(err: Fault) -> Self {
        Self::Storage(err.into())
    }
}
pub(super) fn number(s: String) -> Result<i64, Failure> {
    s.parse::<i64>()
        .ok()
        .filter(|v| *v >= 0 && v.to_string() == s)
        .ok_or(Failure::Invalid)
}
fn selection(i: lumo_wire::ItemRef) -> Result<lumo_app::Selection, Failure> {
    Ok(lumo_app::Selection {
        id: i.id,
        version: number(i.version)?,
        queue: number(i.queue_version)?,
    })
}
pub(crate) fn references(
    files: Vec<lumo_wire::ProjectFile>,
) -> Result<Vec<lumo_app::ProjectFile>, Failure> {
    files
        .into_iter()
        .map(|v| {
            Ok(lumo_app::ProjectFile {
                attachment: v
                    .attachment
                    .map(|a| {
                        Ok::<_, Failure>(lumo_app::Attachment {
                            skill: a.skill.map(|s| lumo_app::Skill {
                                key: s.key,
                                selection: s.selection,
                                instance: s.instance,
                                source: s.source,
                                name: s.name,
                            }),
                            mime: a.mime,
                            size: number(a.size)? as u64,
                        })
                    })
                    .transpose()?,
                diff: v
                    .diff
                    .map(|d| -> Result<_, Failure> {
                        Ok(lumo_app::DiffRange {
                            key: d.key,
                            head: d.head,
                            previous: d.previous,
                            staged: d.staged,
                            old: d.old,
                            start: number(d.start)?.try_into().map_err(|_| Failure::Invalid)?,
                            end: number(d.end)?.try_into().map_err(|_| Failure::Invalid)?,
                        })
                    })
                    .transpose()?,
                repository: v.repository,
                path: v.path,
                original: v.original,
                version: v.version,
                digest: v.digest,
            })
        })
        .collect()
}
pub(crate) fn visible_files(
    enabled: bool,
    files: Vec<lumo_app::ProjectFile>,
) -> Option<Vec<lumo_wire::ProjectFile>> {
    (enabled && !files.is_empty()).then(|| {
        files
            .into_iter()
            .map(|v| lumo_wire::ProjectFile {
                attachment: v.attachment.map(|a| lumo_wire::AttachmentMeta {
                    skill: a.skill.map(|s| lumo_wire::SkillRef {
                        key: s.key,
                        selection: s.selection,
                        instance: s.instance,
                        source: s.source,
                        name: s.name,
                    }),
                    mime: a.mime,
                    size: a.size.to_string(),
                }),
                diff: v.diff.map(|d| lumo_wire::DiffRange {
                    key: d.key,
                    head: d.head,
                    previous: d.previous,
                    staged: d.staged,
                    old: d.old,
                    start: d.start.to_string(),
                    end: d.end.to_string(),
                }),
                repository: v.repository,
                path: v.path,
                original: v.original,
                version: v.version,
                digest: v.digest,
            })
            .collect()
    })
}
fn operation(op: lumo_wire::QueueOperation) -> Result<lumo_app::Operation, Failure> {
    use lumo_app::{Change, Operation as O, Replacement};
    use lumo_wire::QueueOperation as Q;
    Ok(match op {
        Q::ChangeModel {
            version,
            queue_version,
            model,
        } => O::ChangeModel {
            version: number(version)?,
            queue: number(queue_version)?,
            model,
            verified: None,
        },
        Q::Goal { version, objective } => O::Goal {
            version: number(version)?,
            objective,
        },
        Q::Compact { version } => O::Compact(number(version)?),
        Q::Handoff {
            files,
            confirm_files,
            instance,
            model,
            supervised,
            fingerprint,
            boot,
            preview,
            authorize,
            fresh,
            prompt,
        } => O::Handoff(Box::new(lumo_app::Handoff {
            files: references(files.unwrap_or_default())?,
            confirm_files: confirm_files.unwrap_or(false),
            target: CodexConfig {
                instance,
                model,
                supervised,
                recipient: Some(lumo_app::Recipient { fingerprint, boot }),
            },
            preview,
            authorize,
            fresh,
            prompt,
        })),
        Q::Rewind {
            run_id,
            version,
            queue_version,
        } => O::Rewind {
            run: RunId(run_id),
            version: number(version)?,
            queue: number(queue_version)?,
        },
        Q::RevokeHandoff { version, instance } => O::RevokeHandoff {
            instance,
            version: number(version)?,
        },
        Q::Organize {
            revision,
            field,
            value,
        } => O::Organize {
            revision: number(revision)?,
            field,
            value,
        },
        Q::Settle {
            version,
            queue_version,
            revision,
        } => O::Settle {
            version: number(version)?,
            queue: number(queue_version)?,
            revision: number(revision)?,
        },
        Q::ConfirmRecipient {
            fingerprint,
            boot,
            version,
            queue_version,
        } => O::ConfirmRecipient(
            lumo_app::Recipient { fingerprint, boot },
            number(version)?,
            number(queue_version)?,
        ),
        Q::Enqueue { prompt, files } => match files {
            Some(files) if !files.is_empty() => O::EnqueueFiles(prompt, references(files)?),
            _ => O::Enqueue(prompt),
        },
        Q::Edit {
            with_attachments,
            with_diff,
            item,
            prompt,
            files,
        } => O::Change(
            selection(item)?,
            match files {
                Some(files) if with_attachments == Some(true) => {
                    Change::EditAttachments(prompt, references(files)?)
                }
                Some(files) if with_diff == Some(true) => {
                    Change::EditReferences(prompt, references(files)?)
                }
                Some(files) => Change::EditFiles(prompt, references(files)?),
                None => Change::Edit(prompt),
            },
        ),
        Q::Move { item, position } => {
            O::Change(selection(item)?, Change::Move(number(position)? as usize))
        }
        Q::Remove { item } => O::Change(selection(item)?, Change::Remove),
        Q::StartOne { item } => O::Change(selection(item)?, Change::Start),
        Q::Pause { queue_version } => O::Pause(number(queue_version)?),
        Q::Release { queue_version } => O::Release(number(queue_version)?),
        Q::CancelPending { id, queue_version } => O::CancelPending(id, number(queue_version)?),
        Q::Take {
            with_attachments,
            id,
            queue_version,
            with_files,
            with_diff,
        } => {
            if with_attachments == Some(true) {
                O::TakeAttachments(id, number(queue_version)?)
            } else if with_diff == Some(true) {
                O::TakeReferences(id, number(queue_version)?)
            } else if with_files == Some(true) {
                O::TakeFiles(id, number(queue_version)?)
            } else {
                O::Take(id, number(queue_version)?)
            }
        }
        Q::Setup {
            token,
            version,
            skip,
        } => O::Setup(
            lumo_app::SetupDecision {
                token: lumo_app::EffectId(token),
                skip,
            },
            number(version)?,
        ),
        Q::RetryPreparation {
            run_id,
            version,
            queue_version,
            local,
        } => O::RetryPreparation {
            run: RunId(run_id),
            version: number(version)?,
            queue: number(queue_version)?,
            local,
        },
        Q::Resume { run_id, version } => O::Resume(RunId(run_id), number(version)?),
        Q::Steer {
            run_id,
            target,
            prompt,
        } => O::Steer(RunId(run_id), target, prompt),
        Q::StopAndSend { run, prompt, files } => O::Replace(
            RunId(run.run_id),
            run.target,
            number(run.version)?,
            match files {
                Some(files) if !files.is_empty() => {
                    Replacement::WithFiles(prompt, references(files)?)
                }
                _ => Replacement::New(prompt),
            },
        ),
        Q::StopAndStart { run, item } => O::Replace(
            RunId(run.run_id),
            run.target,
            number(run.version)?,
            Replacement::Queued(selection(item)?),
        ),
    })
}
fn item(i: lumo_app::Item, options: SnapshotOptions) -> lumo_wire::QueueItem {
    let files = options.supports(&i.files);
    lumo_wire::QueueItem {
        // The legacy queue only displays plain text. Keep the warning out of
        // persisted prompts and never accept a legacy edit of a referenced item.
        prompt: if !files && !i.files.is_empty() {
            format!(
                "[含 {} 个文件引用，请在新版工作台核对] {}",
                i.files.len(),
                i.prompt
            )
        } else {
            i.prompt
        },
        objective: i.objective.filter(|_| options.goal),
        files: visible_files(files, i.files),
        id: i.id,
        version: i.version.to_string(),
        frozen: i.frozen,
    }
}
fn queue(q: lumo_app::Queue, files: SnapshotOptions) -> lumo_wire::QueueView {
    let item = |v| item(v, files);
    lumo_wire::QueueView {
        version: q.version.to_string(),
        paused: q.paused,
        items: q.items.into_iter().map(item).collect(),
        pending: q.pending.map(|p| item(p.item)),
        drafts: q.drafts.into_iter().map(item).collect(),
    }
}
fn saved(r: lumo_app::Receipt) -> Json<TaskReceipt> {
    Json(TaskReceipt {
        draft_scope: r.draft_scope.map(|s| lumo_wire::DraftScope {
            instance: s.instance,
            model: s.model,
            history: s.history.to_string(),
            goal: s.goal.to_string(),
        }),
        request_id: r.request,
        item_id: r.item,
        draft: r.draft,
        files: visible_files(true, r.files),
        thread_id: r.thread.0,
        run_id: r.run.map(|id| id.0),
        cursor: r.cursor.to_string(),
    })
}
fn validate_instance(
    app: &App,
    instance: Option<&str>,
    model: Option<&str>,
    supervised: bool,
) -> Result<(), Failure> {
    if let Some(id) = instance {
        let p = app.profiles.get(id).ok_or(Failure::Invalid)?;
        if supervised || !p.models.iter().any(|m| Some(m.as_str()) == model) {
            return Err(Failure::Invalid);
        }
    } else if model.is_some() && app.codex.is_none() && !app.profiles.is_empty() {
        return Err(Failure::Invalid);
    }
    Ok(())
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HandoffQuery {
    thread_id: String,
    instance: Option<String>,
    model: String,
    supervised: bool,
    fresh: bool,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForkQuery {
    source: String,
    anchor: String,
    side: bool,
}
pub async fn fork(
    State(app): State<App>,
    Query(q): Query<ForkQuery>,
) -> Result<Json<lumo_wire::ForkPreview>, Failure> {
    let plan = app
        .tasks
        .as_ref()
        .ok_or(Failure::Forbidden)?
        .fork(lumo_app::ForkPoint {
            source: ThreadId(q.source.clone()),
            anchor: RunId(q.anchor.clone()),
            side: q.side,
        })
        .await?;
    let origin = plan.origin;
    Ok(Json(lumo_wire::ForkPreview {
        imports: origin.imports.map(crate::imports::counts),
        source: q.source,
        anchor: q.anchor,
        side: q.side,
        history: plan.history,
        preview: plan.preview,
        partial: origin.partial,
        captured: origin.captured_ms.to_string(),
        included: origin.included.into_iter().map(|r| r.0).collect(),
        omitted: origin.omitted.to_string(),
    }))
}
pub async fn handoff(
    State(app): State<App>,
    Query(q): Query<HandoffQuery>,
) -> Result<Json<lumo_wire::HandoffPreview>, Failure> {
    validate_instance(&app, q.instance.as_deref(), Some(&q.model), q.supervised)?;
    let tasks = app.tasks.as_ref().ok_or(Failure::Forbidden)?;
    let Json(recipient) = crate::api::recipient(
        State(app.clone()),
        Query(crate::api::Destination {
            instance: q.instance.clone(),
        }),
    )
    .await?;
    let target = CodexConfig {
        instance: q.instance,
        model: q.model,
        supervised: q.supervised,
        recipient: Some(lumo_app::Recipient {
            fingerprint: recipient.fingerprint.clone(),
            boot: recipient.boot.clone(),
        }),
    };
    let plan = tasks
        .handoff(ThreadId(q.thread_id.clone()), target, q.fresh)
        .await?;
    Ok(Json(lumo_wire::HandoffPreview {
        imports: plan.record.imports.map(crate::imports::counts),
        thread_id: q.thread_id,
        preview: plan.record.preview,
        objective: plan.objective,
        history: plan.history,
        included: plan.record.included.into_iter().map(|id| id.0).collect(),
        omitted: plan.record.omitted.to_string(),
        resume: plan.record.resume,
        authorized: plan.authorized,
        recipient,
    }))
}
pub async fn submit(
    State(app): State<App>,
    crate::api::Input(cmd): crate::api::Input<TaskCommand>,
) -> Result<Json<TaskReceipt>, Failure> {
    verify(&app, &cmd.request_id, &cmd.server_id, &cmd.epoch)?;
    let tasks = app.tasks.as_ref().ok_or(Failure::Forbidden)?;
    let action = match cmd.action {
        TaskAction::ImportHistory {
            fill_thread,
            project,
            instance,
            session,
            model,
            preview,
        } => {
            if instance == "codex" {
                if app.codex.is_none()
                    || model.trim().is_empty()
                    || model.len() > 200
                    || model.chars().any(char::is_control)
                {
                    return Err(Failure::Invalid);
                }
            } else {
                validate_instance(&app, Some(&instance), Some(&model), false)?;
            }
            Action::ImportHistory(Box::new(lumo_app::ImportRequest {
                fill_thread: fill_thread.map(ThreadId),
                instance,
                model,
                project,
                session,
                preview,
                verified: None,
            }))
        }
        TaskAction::Fork {
            source,
            anchor,
            side,
            preview,
            prompt,
        } => Action::Fork(lumo_app::ForkRequest {
            point: lumo_app::ForkPoint {
                source: ThreadId(source),
                anchor: RunId(anchor),
                side,
            },
            preview,
            prompt,
        }),
        TaskAction::Control {
            thread_id,
            boundary,
            operation: op,
        } => Action::Control {
            thread: ThreadId(thread_id),
            boundary: number(boundary)?,
            operation: operation(op)?,
        },
        TaskAction::CreateGit {
            instance,
            project,
            base,
            model,
            supervised,
            share,
            repositories,
        } => {
            validate_instance(&app, instance.as_deref(), model.as_deref(), supervised)?;
            if model
                .as_ref()
                .is_some_and(|m| m.trim().is_empty() || m.len() > 200)
                || base.as_ref().is_some_and(|b| {
                    b.is_empty()
                        || b.len() > 255
                        || b.starts_with('-')
                        || b.chars().any(char::is_control)
                })
                || (base.is_some() && share.is_some())
            {
                return Err(Failure::Invalid);
            }
            Action::CreateGit {
                project,
                base,
                config: model.map(|model| CodexConfig {
                    instance,
                    model,
                    supervised,
                    recipient: None,
                }),
                share: share.map(ThreadId),
                repositories,
            }
        }
        TaskAction::Create { project } => Action::Create { project },
        TaskAction::CreateCodex {
            instance,
            project,
            model,
            supervised,
        } => {
            validate_instance(&app, instance.as_deref(), Some(&model), supervised)?;
            if model.trim().is_empty() || model.len() > 200 {
                return Err(Failure::Invalid);
            }
            Action::CreateCodex {
                project,
                config: CodexConfig {
                    instance,
                    model,
                    supervised,
                    recipient: None,
                },
            }
        }
        TaskAction::Approve {
            thread_id,
            run_id,
            target,
            key,
            allow,
        } => Action::Decide {
            thread: ThreadId(thread_id),
            run: RunId(run_id),
            target,
            key,
            decision: Decision::Approval(allow),
        },
        TaskAction::Answer {
            thread_id,
            run_id,
            target,
            key,
            answers,
        } => Action::Decide {
            thread: ThreadId(thread_id),
            run: RunId(run_id),
            target,
            key,
            decision: Decision::Answers(answers),
        },
        TaskAction::Send {
            thread_id,
            version,
            boundary,
            prompt,
            files,
        } => Action::Send {
            files: references(files.unwrap_or_default())?,
            thread: ThreadId(thread_id),
            version: number(version)?,
            boundary: number(boundary)?,
            prompt,
        },
        TaskAction::Stop {
            thread_id,
            version,
            boundary,
            run_id,
            target,
        } => Action::Stop {
            thread: ThreadId(thread_id),
            version: number(version)?,
            boundary: number(boundary)?,
            run: RunId(run_id),
            target,
        },
    };
    Ok(saved(
        tasks
            .submit(Command {
                goal_version: cmd.goal_version.map(number).transpose()?,
                id: cmd.request_id,
                boot: cmd.boot_id,
                action,
            })
            .await?,
    ))
}
pub async fn close_request(
    State(app): State<App>,
    crate::api::Input(q): crate::api::Input<lumo_wire::CloseRequest>,
) -> Result<Json<lumo_wire::RequestStatus>, Failure> {
    verify(&app, &q.request_id, &q.server_id, &q.epoch)?;
    let closed = if let Some(tasks) = app.tasks.as_ref() {
        tasks.close_request(q.request_id.clone(), q.boot_id).await?
    } else if app.connection.is_some() && !*app.closing.borrow() {
        app.store
            .close_connection_request(q.request_id.clone(), q.boot_id)
            .await?
    } else {
        return Err(Failure::Forbidden);
    };
    Ok(Json(lumo_wire::RequestStatus {
        request_id: q.request_id,
        closed,
    }))
}
pub async fn receipt(
    State(app): State<App>,
    Path(id): Path<String>,
    Query(q): Query<Target>,
) -> Result<Json<TaskReceipt>, Failure> {
    verify(&app, &id, &q.server_id, &q.epoch)?;
    Ok(saved(
        app.tasks
            .as_ref()
            .ok_or(Failure::Forbidden)?
            .receipt(id)
            .await?,
    ))
}
fn phase(p: Phase) -> RunPhase {
    match p {
        Phase::Preparing => RunPhase::Preparing,
        Phase::Prepared => RunPhase::Prepared,
        Phase::Claimed => RunPhase::Claimed,
        Phase::Marked => RunPhase::Marked,
        Phase::Running => RunPhase::Running,
        Phase::Stopping => RunPhase::Stopping,
        Phase::Stopped => RunPhase::Stopped,
        Phase::Completed => RunPhase::Completed,
        Phase::Failed => RunPhase::Failed,
        Phase::Interrupted => RunPhase::Interrupted,
        Phase::Unknown => RunPhase::Unknown,
    }
}
// Older clients validate closed schemas. Only include negotiated extensions.
#[derive(serde::Deserialize, Clone, Copy)]
pub struct SnapshotOptions {
    #[serde(default)]
    imports: bool,
    #[serde(default)]
    instances: bool,
    #[serde(default)]
    handoff: bool,
    #[serde(default)]
    rewind: bool,
    #[serde(default)]
    forks: bool,
    #[serde(default)]
    context: bool,
    #[serde(default)]
    goal: bool,
    #[serde(default)]
    library: bool,
    #[serde(default)]
    replay: bool,
    #[serde(default)]
    live: bool,
    #[serde(default)]
    usage: bool,
    #[serde(default)]
    cleanup: bool,
    #[serde(default)]
    settlement: bool,
    #[serde(default)]
    skills: bool,
    #[serde(default)]
    attachments: bool,
    #[serde(default)]
    files: bool,
    #[serde(default)]
    diff: bool,
    #[serde(default)]
    commands: bool,
    #[serde(default)]
    decisions: bool,
    #[serde(default)]
    recipient: bool,
    #[serde(default)]
    rounds: bool,
}
fn decision_view(q: &lumo_app::Request, active: bool) -> Option<lumo_wire::DecisionEvidence> {
    use lumo_wire::{DecisionChoice as C, DecisionDelivery as D};
    let choice = q.choice.clone().or_else(|| match &q.state {
        Delivery::Decided(d) | Delivery::Claimed(d) | Delivery::Sending(d) => Some(d.into()),
        _ => None,
    });
    let delivery = match q.state {
        Delivery::Pending => return None,
        Delivery::Decided(_) => D::Decided,
        Delivery::Claimed(_) => D::Claimed,
        Delivery::Sending(_) if active => D::Sending,
        Delivery::Sending(_) => D::Unconfirmed,
        Delivery::Resolved if q.marked => D::Resolved,
        Delivery::Resolved => D::Closed,
        Delivery::Expired => D::Expired,
    };
    let decision = match choice {
        Some(lumo_app::Choice::Allowed) => C::Allowed,
        Some(lumo_app::Choice::Denied) => C::Denied,
        Some(lumo_app::Choice::Answered) => C::Answered,
        None => C::Unrecorded,
    };
    Some(lumo_wire::DecisionEvidence {
        key: q.key.clone(),
        title: q.title.clone(),
        decision,
        delivery,
    })
}
fn round_view(report: lumo_app::Round) -> lumo_wire::RoundView {
    let point = |p: lumo_app::GitPoint| lumo_wire::RoundPoint {
        branch: p.branch,
        head: p.head,
        index: p.index,
        dirty: p.dirty,
        tree: p.tree,
    };
    lumo_wire::RoundView {
        repository: report.repository,
        before: report.before.map(point),
        after: report.after.map(point),
        commits: report.commits,
        net_count: report.net.as_ref().map(|v| v.len().to_string()),
        net: report.net.map(|v| {
            v.into_iter()
                .take(128)
                .map(|n| lumo_wire::NetChange {
                    path: n.path,
                    status: n.status,
                })
                .collect()
        }),
    }
}
impl SnapshotOptions {
    fn supports(self, files: &[lumo_app::ProjectFile]) -> bool {
        self.files
            && (self.skills || !files.iter().any(|f| f.skill().is_some()))
            && (self.attachments || !files.iter().any(|f| f.attachment.is_some()))
            && (self.diff || !files.iter().any(|f| f.diff.is_some()))
    }
}
pub async fn snapshot(
    State(app): State<App>,
    Query(options): Query<SnapshotOptions>,
) -> Result<Json<Board>, Failure> {
    let snap = app
        .tasks
        .as_ref()
        .ok_or(Failure::Forbidden)?
        .snapshot()
        .await?;
    let threads = snap
        .threads
        .into_iter()
        .map(|t| ThreadView {
            imported: t
                .imported
                .filter(|_| options.imports)
                .map(crate::imports::view),
            goal: options.goal.then(|| lumo_wire::GoalView {
                version: t.goal_version.to_string(),
                objective: t.objective,
            }),
            can_compact: options.context.then_some(t.can_compact),
            fork: t
                .fork
                .filter(|_| options.forks)
                .map(|f| lumo_wire::ForkView {
                    imports: f
                        .imports
                        .filter(|_| options.imports)
                        .map(crate::imports::counts),
                    source: f.point.source.0,
                    anchor: f.point.anchor.0,
                    side: f.point.side,
                    history_version: f.history_version.to_string(),
                    partial: f.partial,
                    captured: f.captured_ms.to_string(),
                    included: f.included.into_iter().map(|r| r.0).collect(),
                    omitted: f.omitted.to_string(),
                }),
            history: options.rewind.then(|| lumo_wire::HistoryView {
                version: t.history_version.to_string(),
                needs_session: t.needs_session,
            }),
            grants: options.handoff.then(|| {
                t.grants
                    .into_iter()
                    .filter_map(|cfg| {
                        let instance = cfg.name().to_owned();
                        let r = cfg.recipient?;
                        Some(lumo_wire::HandoffGrant {
                            instance,
                            model: cfg.model,
                            supervised: cfg.supervised,
                            current: r.valid_for(&app.boot_id),
                            fingerprint: r.fingerprint,
                        })
                    })
                    .collect()
            }),
            instance: t
                .codex
                .as_ref()
                .filter(|_| options.instances)
                .and_then(|c| c.instance.clone()),
            library: options.library.then(|| lumo_wire::LibraryView {
                title: t.title,
                pinned: t.pinned,
                archived: t.archived,
                revision: t.library_version.to_string(),
            }),
            live_scope: options.live.then_some(t.live_scope).flatten(),
            replay_scope: options.replay.then_some(t.replay_scope).flatten(),
            settlement: options.settlement.then(|| lumo_wire::SettlementView {
                revision: t.settlement.revision.to_string(),
                last_activity: t.settlement.last_ms.to_string(),
                settled_at: t.settlement.settled_ms.map(|ts| ts.to_string()),
                blocked: t.settlement.blocked,
            }),
            id: t.id.0,
            workspace: t.workspace.path.to_string_lossy().into_owned(),
            workspace_restricted: t.workspace_restricted,
            shared_from: t
                .workspace
                .git
                .as_ref()
                .and_then(|g| g.shared.as_ref().map(|id| id.0.clone())),
            requested_base: t.workspace.git.as_ref().and_then(|g| g.requested.clone()),
            repositories: t
                .workspace
                .git
                .as_ref()
                .map(|git| {
                    git.repositories
                        .iter()
                        .map(|r| lumo_wire::RepositoryView {
                            removed_head: options.cleanup.then(|| r.removed_head.clone()).flatten(),
                            checked_out: options.files.then_some(r.checkout.is_some()),
                            source: r.source.path.to_string_lossy().into_owned(),
                            path: r.path.to_string_lossy().into_owned(),
                            branch: r.branch.clone(),
                            origin: r.base.as_ref().map(|b| b.origin.clone()),
                            comparison: r.base.as_ref().map(|b| b.comparison.clone()),
                            omitted: r
                                .base
                                .as_ref()
                                .map(|b| b.omitted.clone())
                                .unwrap_or_default(),
                            failure: r.failure.clone(),
                            local_commit: r.local_choice.as_ref().map(|b| b.commit.clone()),
                            local_origin: r.local_choice.as_ref().map(|b| b.origin.clone()),
                            base: r.base.as_ref().map(|b| b.commit.clone()),
                            setup: r.setup.as_ref().map(|s| lumo_wire::SetupView {
                                version: s.config.version.to_string(),
                                token: s.token.0.clone(),
                                state: format!("{:?}", s.state),
                                copied: s.copies.len().to_string(),
                                total: s.config.files.len().to_string(),
                                message: s.message.clone(),
                                actionable: s.actionable(),
                            }),
                            ready: r.checkout.is_some()
                                && r.failure.is_none()
                                && r.setup.as_ref().is_none_or(|s| s.ready()),
                        })
                        .collect()
                })
                .unwrap_or_default(),
            queue: queue(t.queue, options),
            project: t.project,
            supervised: t.codex.as_ref().is_some_and(|c| c.supervised),
            recipient: t
                .codex
                .as_ref()
                .filter(|_| options.recipient)
                .and_then(|c| c.recipient.as_ref().map(|r| r.fingerprint.clone())),
            confirmed: t.codex.as_ref().filter(|_| options.recipient).map(|c| {
                c.recipient
                    .as_ref()
                    .is_some_and(|r| r.valid_for(&app.boot_id))
            }),
            model: t.codex.map(|c| c.model),
            boundary: t.boundary.to_string(),
            version: t.version.to_string(),
            runs: t
                .runs
                .into_iter()
                .map(|r| RunView {
                    context: options.context.then(|| lumo_wire::ContextView {
                        manual: r.context.manual,
                        scheduled: r.context.scheduled.is_some(),
                        used: r.context.used.map(|v| v.to_string()),
                        window: r.context.window.map(|v| v.to_string()),
                        events: r
                            .context
                            .events
                            .iter()
                            .map(|e| lumo_wire::CompactView {
                                state: format!("{:?}", e.state).to_ascii_lowercase(),
                                before: e.before.map(|v| v.to_string()),
                                estimated_after: e.estimated_after.map(|v| v.to_string()),
                            })
                            .collect(),
                    }),
                    rewindable: options
                        .rewind
                        .then_some(r.delivered && !r.repair_only && !r.phase.blocks()),
                    handoff: r.handoff.as_ref().filter(|_| options.handoff).map(|h| {
                        lumo_wire::HandoffView {
                            imports: h
                                .imports
                                .filter(|_| options.imports)
                                .map(crate::imports::counts),
                            from: h.from.clone(),
                            to: h.to.clone(),
                            included: h.included.iter().map(|id| id.0.clone()).collect(),
                            omitted: h.omitted.to_string(),
                            resume: h.resume,
                            delivered: r.delivered,
                        }
                    }),
                    usage: r
                        .usage
                        .filter(|_| options.usage)
                        .map(|u| lumo_wire::UsageView {
                            total: u.total.map(|n| n.to_string()),
                            last: u.last.map(|n| n.to_string()),
                            input: u.input.map(|n| n.to_string()),
                            output: u.output.map(|n| n.to_string()),
                            window: u.window.map(|n| n.to_string()),
                        }),
                    target: r.target().to_owned(),
                    steerable: r.steerable(),
                    resumable: r.resumable,
                    repair_only: r.repair_only,
                    setup_busy: r.setup_busy,
                    setup_action: r.setup_decision.is_some(),
                    preparation_input: r.preparation_input,
                    retryable: r.retryable,
                    queued: r.source.is_some(),
                    terminal: r.terminal.map(phase),
                    steers: r
                        .steers
                        .into_iter()
                        .map(|s| lumo_wire::SteerView {
                            id: s.item.id,
                            prompt: s.item.prompt,
                            status: format!("{:?}", s.state),
                        })
                        .collect(),
                    id: r.id.0,
                    phase: phase(r.phase),
                    prompt: if !options.supports(&r.files)
                        && r.files.iter().any(|f| f.attachment.is_some())
                    {
                        format!("[含附件，请使用新版工作台] {}", r.prompt)
                    } else {
                        r.prompt
                    },
                    objective: r.objective.filter(|_| options.goal),
                    files: visible_files(options.supports(&r.files), r.files),
                    output: r.output,
                    tools: r.tools,
                    rounds: (options.rounds && !r.rounds.is_empty())
                        .then(|| r.rounds.into_iter().map(round_view).collect()),
                    commands: (options.commands && r.native.is_some()).then(|| {
                        r.commands
                            .into_iter()
                            .map(|c| lumo_wire::CommandEvidence {
                                tool: c.tool.to_string(),
                                command: c.command,
                                cwd: c.cwd,
                                status: c.status,
                                exit_code: c.exit_code.map(|v| v.to_string()),
                                duration_ms: c.duration_ms.map(|v| v.to_string()),
                            })
                            .collect()
                    }),
                    native_thread: r.native.as_ref().map(|s| s.thread.clone()),
                    native_turn: r.native.map(|s| s.turn),
                    decisions: (options.decisions && !r.requests.is_empty()).then(|| {
                        r.requests
                            .iter()
                            .filter_map(|q| {
                                decision_view(q, r.phase.active() && r.terminal.is_none())
                            })
                            .collect()
                    }),
                    requests: r
                        .requests
                        .into_iter()
                        .filter(|q| matches!(q.state, Delivery::Pending))
                        .map(|q| lumo_wire::RequestView {
                            key: q.key,
                            title: q.title,
                            detail: q.detail,
                            questions: q
                                .questions
                                .into_iter()
                                .map(|a| lumo_wire::QuestionView {
                                    text: a.text,
                                    options: a.options,
                                    custom: a.custom,
                                })
                                .collect(),
                        })
                        .collect(),
                })
                .collect(),
        })
        .collect();
    Ok(Json(Board {
        server_id: app.store.server_id.clone(),
        epoch: app.store.epoch.clone(),
        boot_id: app.boot_id.clone(),
        cursor: snap.cursor.to_string(),
        threads,
    }))
}
pub async fn events(
    State(app): State<App>,
    Extension(who): Extension<Identity>,
    Query(options): Query<SnapshotOptions>,
    ws: WebSocketUpgrade,
) -> Result<Response, Failure> {
    if app.tasks.is_none() {
        return Err(Failure::Forbidden);
    }
    Ok(ws
        .max_message_size(2048)
        .max_frame_size(2048)
        .on_upgrade(move |socket| async move {
            let mut closing = app.closing.subscribe();
            tokio::select! {
                _=closing.wait_for(|closed| *closed)=>{},
                _=stream(app,who,socket,options)=>{},
            }
        }))
}
async fn read<T: serde::de::DeserializeOwned>(ws: &mut WebSocket) -> Option<T> {
    let Message::Text(s) = timeout(Duration::from_secs(10), ws.recv())
        .await
        .ok()??
        .ok()?
    else {
        return None;
    };
    serde_json::from_str(&s).ok()
}
fn split_snapshot(data: &str) -> (&str, &str) {
    data.split_at(data.floor_char_boundary(128 * 1024))
}
#[test]
fn large_snapshot_keeps_unicode_intact() {
    let original = "你好🌙".repeat(450000);
    let mut rest = original.as_str();
    let mut assembled = String::new();
    while !rest.is_empty() {
        let (chunk, tail) = split_snapshot(rest);
        assert!(!chunk.is_empty() && chunk.len() <= 128 * 1024);
        assembled.push_str(chunk);
        rest = tail;
    }
    assert_eq!(assembled, original);
}
async fn stream(
    app: App,
    who: Identity,
    mut ws: WebSocket,
    options: SnapshotOptions,
) -> Option<()> {
    let q: Watch = read(&mut ws).await?;
    if q.server_id != app.store.server_id || q.epoch != app.store.epoch || q.boot_id != app.boot_id
    {
        return None;
    }
    let active = || app.access.lock().is_ok_and(|a| a.active(&who.id));
    let mut changes = app.tasks.as_ref()?.subscribe();
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    loop {
        // Subscribe before reading. A concurrent commit is either in this snapshot or wakes us again.
        changes.borrow_and_update();
        let Json(board) = snapshot(State(app.clone()), Query(options)).await.ok()?;
        let data = serde_json::to_string(&board).ok()?;
        let mut rest = data.as_str();
        for part in 0usize.. {
            if !active() {
                return None;
            }
            let (chunk, tail) = split_snapshot(rest);
            let frame = lumo_wire::SnapshotPart {
                cursor: board.cursor.clone(),
                part: part.to_string(),
                last: tail.is_empty(),
                data: chunk.to_owned(),
            };
            let encoded = serde_json::to_string(&frame).ok()?;
            timeout(
                Duration::from_secs(5),
                ws.send(Message::Text(encoded.into())),
            )
            .await
            .ok()?
            .ok()?;
            let ack: Ack = read(&mut ws).await?;
            if ack.cursor != board.cursor || ack.part != frame.part {
                return None;
            }
            if tail.is_empty() {
                break;
            }
            rest = tail;
        }
        loop {
            tokio::select! {
            changed=changes.changed()=>{changed.ok()?;break},
            _=ws.recv()=>return None,
            _=tick.tick()=>if !active(){return None},
            }
        }
    }
}
