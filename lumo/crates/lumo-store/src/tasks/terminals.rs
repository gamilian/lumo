use super::*;
fn record(db: &Connection, thread: &ThreadId, id: Option<&str>) -> Db<Option<TerminalRecord>> {
    let row = db
        .query_row(
            "SELECT id,boot,repository,resource,state FROM terminals
         WHERE thread_id=?1 AND (?2 IS NULL OR id=?2) ORDER BY rowid DESC LIMIT 1",
            params![thread.0, id],
            |r| {
                Ok(TerminalRecord {
                    request: TerminalRequest {
                        id: r.get(0)?,
                        boot: r.get(1)?,
                        thread: thread.clone(),
                        repository: r.get(2)?,
                        path: r.get(3)?,
                    },
                    state: r.get(4)?,
                })
            },
        )
        .optional()?;
    Ok(row)
}

fn matches_target(ws: &Workspace, req: &TerminalRequest, root: &Location) -> bool {
    if root.path.to_str() != Some(&req.path) {
        return false;
    }
    match &ws.git {
        Some(g) => g.repositories.iter().any(|r| {
            r.source.path.to_str() == req.repository.as_deref()
                && r.checkout.as_ref().is_some_and(|c| c.directory == *root)
        }),
        None => {
            req.repository.is_none()
                && ws.path == root.path
                && ws.device == root.device
                && ws.inode == root.inode
        }
    }
}

fn at_capacity(db: &Connection, req: &TerminalRequest) -> Db<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM terminals WHERE (thread_id=? OR resource=?)
         AND state IN ('live','unknown')) OR (SELECT COUNT(*) FROM terminals WHERE state='live')>=8",
        params![req.thread.0,req.path], |r|r.get(0),
    )?)
}
impl Store {
    pub async fn terminal(
        &self,
        thread: ThreadId,
        id: Option<String>,
    ) -> Result<Option<TerminalRecord>, Fault> {
        self.call(move |db| record(db, &thread, id.as_deref()))
            .await
            .map_err(fault)
    }
    pub async fn reserve_terminal(
        &self,
        req: TerminalRequest,
        root: Location,
        codex: bool,
    ) -> Result<(), Fault> {
        let boot = self.boot.clone();
        let changes = self.changes.clone();
        self.call(move |db| {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            require_open(&tx, &req.id)?;
            if has_receipt(&tx, &req.id)? || crate::lookup(&tx, &req.id)?.is_some() {
                return Err(Fault::Reused.into());
            }
            let raw: String = tx
                .query_row(
                    "SELECT workspace FROM threads WHERE id=? AND (codex IS NOT NULL)=?",
                    params![req.thread.0, codex],
                    |r| r.get(0),
                )
                .optional()?
                .ok_or(Fault::Workspace)?;
            let ws: Workspace = decode(&raw)?;
            if req.boot != boot || !matches_target(&ws, &req, &root) {
                return Err(Fault::Workspace.into());
            }
            setup::check_access(&tx, &ws)?;
            if at_capacity(&tx, &req)? {
                return Err(Fault::TerminalBusy.into());
            }
            tx.execute(
                "INSERT INTO terminals(id,thread_id,boot,repository,resource,identity,state)
                 VALUES(?,?,?,?,?,?,'live')",
                params![
                    req.id,
                    req.thread.0,
                    req.boot,
                    req.repository,
                    req.path,
                    json(&root)?
                ],
            )?;
            let position = bump(&tx)?;
            tx.commit()?;
            changes.send_replace(position);
            Ok(())
        })
        .await
        .map_err(fault)
    }
    pub async fn finish_terminal(&self, id: String, state: &'static str) -> Result<(), Fault> {
        let boot = self.boot.clone();
        let changes = self.changes.clone();
        self.call(move |db| {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if tx.execute(
                "UPDATE terminals SET state=? WHERE id=? AND boot=? AND state='live'",
                params![state, id, boot],
            )? != 1
            {
                return Err(Fault::Stale.into());
            }
            let position = bump(&tx)?;
            tx.commit()?;
            changes.send_replace(position);
            Ok(())
        })
        .await
        .map_err(fault)
    }
}
