//! An explicit resume must match an existing owner before the driver is
//! invoked. A new native identifier is reserved before configuring its model.
use super::*;

pub(super) fn reserve(db: &Connection, work: &Work, run: &mut Run) -> Db<()> {
    let op = run.opening.as_mut().ok_or(Fault::Stale)?;
    let instance = work.codex.as_ref().ok_or(Fault::Instance)?.name();
    let session = match &op.state {
        OpeningState::Claimed => op.previous.as_ref().ok_or(Fault::Stale)?,
        OpeningState::Replied(id) => id,
        _ => return Err(Fault::Stale.into()),
    };
    let valid = if let Some(previous) = &work.previous {
        previous.thread == *session
            && db.query_row(
                "SELECT EXISTS(SELECT 1 FROM native_sessions
              WHERE instance=? AND session=? AND thread_id=?)",
                params![instance, session, work.thread.0],
                |r| r.get::<_, bool>(0),
            )?
    } else {
        db.execute(
            "INSERT INTO native_sessions(instance,session,thread_id) VALUES(?,?,?)
             ON CONFLICT(instance,session) DO NOTHING",
            params![instance, session, work.thread.0],
        )? == 1
    };
    if !valid {
        op.state = OpeningState::Conflict(session.clone());
        run.preparation_input = true;
    }
    Ok(())
}
