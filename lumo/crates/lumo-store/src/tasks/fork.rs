//! The parent is read only. The new thread owns its checkout, run and queue.
use super::*;

pub(super) fn plan(db: &Connection, point: ForkPoint, boot: &str) -> Db<ForkPlan> {
    let (seq,state,version,history_version,project,ws,cfg,captured_ms)=db.query_row(
 "SELECT r.seq,r.state,t.version,t.history_version,t.project,t.workspace,t.codex,CAST(unixepoch('subsec')*1000 AS INTEGER)
 FROM threads t JOIN runs r ON r.thread_id=t.id WHERE t.id=? AND r.id=? AND r.removed_in IS NULL AND t.needs_session=0",
 params![point.source.0,point.anchor.0],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,i64>(2)?,r.get::<_,i64>(3)?,r.get::<_,Option<String>>(4)?,r.get::<_,String>(5)?,r.get::<_,Option<String>>(6)?,r.get::<_,i64>(7)?))).optional()?.ok_or(Fault::Stale)?;
    let run: Run = decode(&state)?;
    let partial = run.phase == Phase::Running;
    if !run.delivered
        || run.repair_only
        || !(matches!(run.phase, Phase::Completed | Phase::Stopped) || point.side && partial)
    {
        return Err(Fault::Stale.into());
    }
    if point.side
        && db.query_row(
            "SELECT EXISTS(SELECT 1 FROM runs WHERE thread_id=? AND removed_in IS NULL AND seq>?)",
            params![point.source.0, seq],
            |r| r.get::<_, bool>(0),
        )?
    {
        return Err(Fault::Stale.into());
    }
    let config = cfg.as_deref().map(decode::<CodexConfig>).transpose()?;
    if config
        .as_ref()
        .is_some_and(|c| !c.recipient.as_ref().is_some_and(|r| r.valid_for(boot)))
    {
        return Err(Fault::Instance.into());
    }
    let handoff::History {
        body: history,
        included,
        omitted,
        imports,
    } = handoff::history(db, &point.source, 0, seq, partial)?;
    let preview = format!(
        "{:x}",
        Sha256::digest(json(&(
            boot,
            &point,
            version,
            history_version,
            &ws,
            &config,
            &history,
            &included,
            omitted,
            partial
        ))?)
    );
    let origin = ForkOrigin {
        imports,
        point,
        history_version,
        captured_ms,
        partial,
        included,
        omitted,
    };
    Ok(ForkPlan {
        origin,
        history,
        preview,
        workspace: decode(&ws)?,
        project,
        config,
    })
}

pub(super) fn same_sources(parent: &Workspace, child: &Workspace, scratch: bool) -> bool {
    match (&parent.git, &child.git) {
        (Some(a), Some(b)) => {
            b.shared.is_none()
                && a.source == b.source
                && a.requested == b.requested
                && a.repositories
                    .iter()
                    .map(|r| (&r.source, &r.repository))
                    .eq(b.repositories.iter().map(|r| (&r.source, &r.repository)))
        }
        (None, None) if scratch => parent.path != child.path,
        (None, None) => parent == child,
        _ => false,
    }
}

pub(super) fn accept(
    db: &Connection,
    id: &ThreadId,
    ws: Workspace,
    request: ForkRequest,
    boot: &str,
    codex: bool,
) -> Db<Option<Work>> {
    let p = plan(db, request.point, boot)?;
    if p.preview != request.preview || p.config.is_some() != codex {
        return Err(Fault::Stale.into());
    }
    if !same_sources(&p.workspace, &ws, p.project.is_none()) {
        return Err(Fault::Workspace.into());
    }
    setup::check_access(db, &ws)?;
    let title = if p.origin.point.side {
        "旁路"
    } else {
        "独立分支"
    };
    db.execute(
        "INSERT INTO threads(id,project,workspace,version,codex,title) VALUES(?,?,?,?,?,?)",
        params![
            id.0,
            p.project,
            json(&ws)?,
            bump(db)?,
            p.config.as_ref().map(json).transpose()?,
            title
        ],
    )?;
    db.execute(
        "INSERT INTO forks(thread_id,parent,origin,history) VALUES(?,?,?,?)",
        params![id.0, p.origin.point.source.0, json(&p.origin)?, p.history],
    )?;
    match (p.origin.point.side, request.prompt) {
        (true, Some(prompt)) => {
            let item = Item::new(id.0.clone(), prompt)?;
            Ok(Some(control::launch(
                db,
                id,
                Run::new(boot.into(), item.prompt),
            )?))
        }
        (false, None) => Ok(None),
        _ => Err(Fault::Invalid.into()),
    }
}

pub(super) fn initial(db: &Connection, id: &ThreadId) -> Db<String> {
    Ok(db.query_row("SELECT f.history FROM forks f JOIN threads t ON t.id=f.thread_id WHERE t.id=? AND t.history_version=0 AND NOT EXISTS(SELECT 1 FROM runs WHERE thread_id=t.id AND json_extract(state,'$.delivered')=1)", [&id.0],|r|r.get(0)).optional()?.unwrap_or_default())
}
