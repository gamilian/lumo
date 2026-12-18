//! Skill selections are single-use. Consuming one is part of input acceptance.
use super::*;
use control::Intent;

fn scope(db: &Connection, id: &ThreadId) -> Db<(String, i64)> {
    let (config, history): (Option<String>, i64) = db
        .query_row(
            "SELECT codex,history_version FROM threads WHERE id=?",
            [&id.0],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or(Fault::Missing)?;
    Ok((
        decode::<CodexConfig>(&config.ok_or(Fault::Instance)?)?
            .name()
            .to_owned(),
        history,
    ))
}
fn register(db: &Connection, id: &ThreadId, history: i64, file: &ProjectFile) -> Db<()> {
    let s = file.skill().ok_or(Fault::Invalid)?;
    db.execute(
        "INSERT INTO skill_choices(selection,thread_id,history,instance,body) VALUES(?,?,?,?,?)",
        params![s.selection, id.0, history, s.instance, json(file)?],
    )?;
    Ok(())
}
impl Store {
    pub async fn skill_target(&self, id: ThreadId) -> Result<(String, i64, Workspace), Fault> {
        self.call(move |db| {
            let (instance, history) = scope(db, &id)?;
            let raw: String =
                db.query_row("SELECT workspace FROM threads WHERE id=?", [id.0], |r| {
                    r.get(0)
                })?;
            Ok((instance, history, decode(&raw)?))
        })
        .await
        .map_err(fault)
    }
    pub async fn select_skill(
        &self,
        id: ThreadId,
        history: i64,
        file: ProjectFile,
    ) -> Result<(), Fault> {
        self.call(move |db| {
            let s = file.skill().ok_or(Fault::Invalid)?;
            if scope(db, &id)? != (s.instance.clone(), history) {
                return Err(Fault::Stale.into());
            }
            register(db, &id, history, &file)
        })
        .await
        .map_err(fault)
    }
}
pub(super) fn claim(
    db: &Connection,
    id: &ThreadId,
    cmd: &str,
    intent: &Intent,
    q: &Queue,
) -> Db<()> {
    use Operation::*;
    let files = match intent {
        Intent::Control(Handoff(h)) => {
            if h.files
                .iter()
                .filter_map(ProjectFile::skill)
                .any(|s| s.instance != h.target.name())
            {
                return Err(
                    Fault::Attachment("技能属于其他实例，请移除或选择原实例".into()).into(),
                );
            }
            &h.files
        }
        Intent::Send(_, _, files)
        | Intent::Control(
            EnqueueFiles(_, files) | Replace(_, _, _, Replacement::WithFiles(_, files)),
        ) => files,
        Intent::Control(Change(
            sel,
            lumo_domain::Change::EditAttachments(_, files)
            | lumo_domain::Change::EditFiles(_, files)
            | lumo_domain::Change::EditReferences(_, files),
        )) => {
            let original = q.selected_files(sel)?;
            if files
                .iter()
                .any(|f| f.skill().is_some() && !original.contains(f))
            {
                return Err(Fault::Attachment("编辑只能保留或移除原等待项的技能".into()).into());
            }
            return Ok(());
        }
        _ => return Ok(()),
    };
    let mut seen = std::collections::HashSet::new();
    for f in files {
        let Some(s) = f.skill() else { continue };
        let (instance, history) = scope(db, id)?;
        if !seen.insert(&s.source)||db.execute("UPDATE skill_choices SET claimed_by=? WHERE selection=? AND thread_id=? AND history=? AND instance=? AND body=? AND claimed_by IS NULL",params![cmd,s.selection,id.0,history,instance,json(f)?])?!=1{
 return Err(Fault::Attachment(format!("技能 {} 已使用、重复或目标已变化，请移除后重选",s.name)).into())
 }
    }
    Ok(())
}
// Only explicit recovery issues another selection. Never release an old token.
pub(super) fn restore(db: &Connection, id: &ThreadId, files: &mut [ProjectFile]) -> Db<()> {
    for f in files {
        if let Some(s) = f.attachment.as_mut().and_then(|a| a.skill.as_mut()) {
            let (_, history) = scope(db, id)?;
            s.selection = uuid::Uuid::new_v4().to_string();
            register(db, id, history, f)?;
        }
    }
    Ok(())
}
