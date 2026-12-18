use super::*;
// M0 has no branch executor. Simulate the version change made by a branch
// joining or leaving the stop scope, using the real command transaction.
#[test]
fn stop_confirmation_expires_even_when_the_scope_returns_to_its_old_members() {
    let tmp = tempfile::tempdir().unwrap();
    let mut db = Connection::open(tmp.path().join("db")).unwrap();
    crate::migrate(&mut db).unwrap();
    let id = ThreadId::fresh();
    let ws = Workspace {
        path: tmp.path().into(),
        device: 0,
        inode: 0,
        git: None,
    };
    let apply = |db: &mut Connection, action, creation| {
        accept(
            db,
            Command {
                goal_version: None,
                id: uuid::Uuid::new_v4().to_string(),
                boot: "a".into(),
                action,
            },
            "a",
            creation,
            false,
        )
    };
    let created = apply(
        &mut db,
        Action::Create { project: None },
        Some((id.clone(), ws)),
    )
    .unwrap();
    let work = apply(
        &mut db,
        Action::Send {
            thread: id.clone(),
            version: created.receipt.cursor,
            boundary: 0,
            prompt: "hello".into(),
            files: vec![],
        },
        None,
    )
    .unwrap()
    .work
    .unwrap();
    let scope = || Action::Stop {
        thread: id.clone(),
        run: work.run.id.clone(),
        version: work.run.owner,
        target: work.run.prep.clone(),
        boundary: 0,
    };
    for _ in ["join", "leave"] {
        let version = bump(&db).unwrap();
        db.execute(
            "UPDATE threads SET version=? WHERE id=?",
            params![version, id.0],
        )
        .unwrap();
        assert!(matches!(
            apply(&mut db, scope(), None),
            Err(Error::Task(Fault::Stale))
        ));
        assert_eq!(current(&db, &id).unwrap().unwrap().phase, Phase::Preparing);
    }
}
