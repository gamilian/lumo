//! Resolve sources on the host only, after checking the project registry.
use super::*;
use sha2::{Digest, Sha256};

impl<J: Journal, A: Agent, G: Git, S: lumo_ports::Initializer> Tasks<J, A, G, S> {
    pub async fn native_history(&self, instance: &str, project: &str) -> Result<NativeList, Fault> {
        let _running = self.lifecycle.shutdown.subscribe();
        self.lifecycle.admit()?;
        let _permit = self.scans.try_acquire().map_err(|_| Fault::Busy)?;
        let repositories = self.repositories(project.into()).await?;
        let location = workspace::location(project.as_ref())?;
        let mut list = self
            .agent
            .native_history(instance, &self.boot, project)
            .await?;
        if workspace::location(project.as_ref())? != location {
            return Err(Fault::Workspace);
        }
        let owners: HashMap<_, _> = self
            .journal
            .native_owners(instance.into())
            .await?
            .into_iter()
            .collect();
        list.items
            .retain_mut(|source| match owners.get(&source.history.session) {
                Some(None) => {
                    list.warnings.push("原生会话归属冲突，无法导入".into());
                    false
                }
                Some(Some(id)) => {
                    source.thread = Some(id.clone());
                    true
                }
                None => true,
            });
        for source in &mut list.items {
            if !repositories.is_empty() {
                source.history.resumable = false;
                source
                    .history
                    .missing
                    .push("Git 项目将使用独立工作树，首次发送需确认新建会话".into());
            }
            source.preview = format!(
                "{:x}",
                Sha256::digest(
                    serde_json::to_vec(&(&source.preview, &location, &repositories))
                        .map_err(|_| Fault::Invalid)?
                )
            );
        }
        Ok(list)
    }
    pub(super) async fn verify_import(
        &self,
        req: &mut ImportRequest,
        ws: &Workspace,
    ) -> Result<(), Fault> {
        if req.preview.len() != 64 || !req.preview.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Fault::Stale);
        }
        let mut source = self
            .native_history(&req.instance, &req.project)
            .await?
            .items
            .into_iter()
            .find(|s| s.history.session == req.session && s.preview == req.preview)
            .ok_or(Fault::Stale)?;
        let location = workspace::location(req.project.as_ref())?;
        let expected = match &ws.git {
            Some(g) => g.source.clone(),
            None => Location {
                path: ws.path.clone(),
                device: ws.device,
                inode: ws.inode,
            },
        };
        if location != expected || ws.git.is_some() && source.history.resumable {
            return Err(Fault::Workspace);
        }
        source.thread = None;
        req.verified = Some(source);
        Ok(())
    }
}
