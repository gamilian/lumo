//! Explicit ACP discovery. Never issue a session/open, load, resume or prompt.
use super::*;
use lumo_domain::{ImportedHistory, NativeList, NativeSource};
use std::collections::HashSet;
impl Profile {
    pub(crate) async fn catalog(&self, boot: &str, project: &str) -> Result<NativeList, Fault> {
        let recipient = self.recipient(boot)?;
        let mut rpc =
            Rpc::launch(self.command().current_dir(&self.home)).map_err(|_| Fault::Instance)?;
        let result = timeout(
            Duration::from_secs(15),
            self.pages(&mut rpc, project, &recipient),
        )
        .await;
        if !rpc.close().await || self.recipient(boot)? != recipient {
            return Err(Fault::Instance);
        }
        result
            .map_err(|_| Fault::Instance)?
            .map_err(|_| Fault::Instance)
    }
    async fn pages(
        &self,
        rpc: &mut Rpc,
        project: &str,
        recipient: &Recipient,
    ) -> Result<NativeList> {
        let protocol = self.protocol();
        let init = initialize(rpc, protocol).await?;
        if protocol == Protocol::Acp1 {
            ensure!(init["agentCapabilities"]["sessionCapabilities"]["list"].is_object())
        }
        let mut list = NativeList::default();
        let mut params = json!({"cwd":project});
        let mut seen = HashSet::new();
        let mut cursors = HashSet::new();
        let mut count = 0;
        for id in 2..=17 {
            let page = acp(rpc, id, "session/list", params.clone()).await?;
            let entries = page["sessions"].as_array().context("missing sessions")?;
            count += entries.len();
            ensure!(count <= 4096);
            for entry in entries {
                let session = identifier(&entry["sessionId"])?;
                ensure!(seen.insert(session.clone()));
                if entry["cwd"] != project
                    || entry
                        .get("additionalDirectories")
                        .is_some_and(|v| !v.is_null() && !v.as_array().is_some_and(Vec::is_empty))
                {
                    continue;
                }
                let title = entry["title"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty() && !s.chars().any(char::is_control))
                    .unwrap_or(&session)
                    .chars()
                    .take(100)
                    .collect();
                let timestamp = entry["updatedAt"]
                    .as_str()
                    .filter(|s| s.len() <= 64 && !s.chars().any(char::is_control))
                    .unwrap_or_default()
                    .into();
                let history = ImportedHistory {
                    instance: self.id.clone(),
                    session,
                    title,
                    timestamp,
                    directory: project.into(),
                    messages: vec![],
                    resumable: false,
                    missing: vec!["仅元数据。未加载原会话，请补充背景并确认新建会话。".into()],
                };
                let digest = format!("{:x}", Sha256::digest(serde_json::to_vec(&history)?));
                let preview = format!(
                    "{:x}",
                    Sha256::digest(serde_json::to_vec(&(recipient, &digest))?)
                );
                list.items.push(NativeSource {
                    history,
                    file: None,
                    digest,
                    preview,
                    fingerprint: recipient.fingerprint.clone(),
                    thread: None,
                });
            }
            if page["nextCursor"].is_null() {
                if list.items.len() > 64 {
                    list.items.truncate(64);
                    list.warnings.push("仅显示前 64 条会话".into())
                }
                return Ok(list);
            }
            let cursor = page["nextCursor"].as_str().context("cursor")?;
            ensure!(
                !cursor.is_empty() && cursor.len() <= 4096 && cursors.insert(cursor.to_owned())
            );
            params["cursor"] = json!(cursor);
        }
        bail!("too many pages")
    }
}
