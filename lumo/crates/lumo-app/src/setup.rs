use super::*;
use crate::workspace::{repo, repo_mut};
use lumo_ports::Initializer;
pub struct SetupChange {
    pub id: String,
    pub digest: String,
    pub boot: String,
    pub project: String,
    pub source: String,
    pub version: String,
    pub files: Vec<String>,
    pub command: String,
}

impl<J: Journal, A: Agent, G: Git, S: Initializer> Tasks<J, A, G, S> {
    pub async fn setup_receipt(&self, id: String) -> Result<Option<i64>, Fault> {
        self.journal.setup_receipt(id, None).await
    }
    pub async fn save_setup(&self, change: SetupChange) -> Result<i64, Fault> {
        let SetupChange {
            id,
            digest,
            boot,
            project,
            source,
            version,
            files,
            command,
        } = change;
        if let Some(v) = self
            .journal
            .setup_receipt(id.clone(), Some(digest.clone()))
            .await?
        {
            return Ok(v);
        }
        if boot != self.boot {
            return Err(Fault::Stale);
        }
        self.lifecycle.admit()?;
        let mut cfg = self.setup_config(project.clone(), source).await?;
        cfg.version = version
            .parse::<i64>()
            .ok()
            .filter(|v| *v >= 0 && v.to_string() == version)
            .ok_or(Fault::Invalid)?;
        cfg.files = files;
        cfg.command = command;
        let _guard = self.controls.lock().await;
        self.lifecycle.admit()?;
        self.journal.configure(id, digest, project, cfg).await
    }
    pub async fn setup_config(
        &self,
        project: String,
        source: String,
    ) -> Result<SetupConfig, Fault> {
        if !self.repositories(project.clone()).await?.contains(&source) {
            return Err(Fault::Workspace);
        }
        let root = workspace::location(std::path::Path::new(&source))?;
        let repository = self.git.repository(&root).await?;
        let config = self
            .journal
            .setup_for(project, source)
            .await?
            .unwrap_or_else(|| SetupConfig {
                version: 0,
                source: root.clone(),
                repository: repository.clone(),
                files: vec![],
                command: String::new(),
            });
        if config.source != root || config.repository != repository {
            return Err(Fault::Workspace);
        }
        Ok(config)
    }
    async fn progress(&self, work: &mut Work, i: usize, s: &Setup) -> Result<(), Fault> {
        let mut next = work.workspace.clone();
        repo_mut(&mut next, i)?.setup = Some(s.clone());
        self.save_workspace(work, next).await
    }
    pub(super) async fn initialize(
        &self,
        work: &mut Work,
        i: usize,
        fresh: bool,
        cancel: watch::Receiver<bool>,
    ) -> Result<(), Fault> {
        let r = repo(&work.workspace, i)?;
        let Some(mut s) = r.setup.clone().filter(|s| !s.ready()) else {
            return Ok(());
        };
        if s.state == SetupState::Unknown || s.state == SetupState::Marked {
            return Err(Fault::Unresolved);
        }
        if work
            .workspace
            .git
            .as_ref()
            .is_none_or(|g| g.shared.is_some() && r.generation.is_none())
        {
            return Err(Fault::Workspace);
        }
        if let Some(d) = &work.run.setup_decision {
            if d.token != s.token || !s.actionable() {
                return Err(Fault::Workspace);
            }
            if d.skip {
                s.state = SetupState::Skipped;
                s.message = "已手动跳过初始化".into();
                return self.progress(work, i, &s).await;
            }
        } else if !fresh || s.state != SetupState::Pending {
            return Err(Fault::GitPreparation("请先重试或跳过初始化".into()));
        }
        *work = self
            .journal
            .advance(work.clone(), Step::SetupBusy(true))
            .await?;
        s.owner = Some(work.run.owner);
        s.token = EffectId::fresh();
        s.state = SetupState::Copying;
        s.message = "正在核对文件".into();
        self.progress(work, i, &s).await?;
        let result = self.setup_steps(work, i, &mut s, cancel.clone()).await;
        if let Err(err) = &result {
            if s.state == SetupState::Marked {
                s.state = SetupState::Unknown;
                s.message = "命令执行结果待核实".into();
            } else {
                s.state = SetupState::Failed;
                s.message = if *cancel.borrow() {
                    "初始化已取消".into()
                } else {
                    err.to_string()
                };
            }
        }
        self.progress(work, i, &s).await?;
        *work = self
            .journal
            .advance(work.clone(), Step::SetupBusy(false))
            .await?;
        match s.state {
            SetupState::Ready => Ok(()),
            SetupState::Unknown => Err(Fault::Unresolved),
            _ => Err(Fault::GitPreparation(s.message)),
        }
    }
    async fn setup_steps(
        &self,
        work: &mut Work,
        i: usize,
        s: &mut Setup,
        cancel: watch::Receiver<bool>,
    ) -> Result<(), Fault> {
        s.config.validate()?;
        for (n, path) in s.config.files.iter().enumerate() {
            if *cancel.borrow() {
                return Err(Fault::Stale);
            }
            let r = repo(&work.workspace, i)?;
            self.git.verify(r).await?;
            let hash = self
                .initializer
                .copy(r, path, s.copies.get(n).map(String::as_str))
                .await?;
            if s.copies.len() == n {
                s.copies.push(hash);
                s.message = format!("已复制 {} / {}", n + 1, s.config.files.len());
                self.progress(work, i, s).await?;
                checkpoint("setupCopied").await;
            }
        }
        if *cancel.borrow() {
            return Err(Fault::Stale);
        }
        if s.config.command.trim().is_empty() {
            s.state = SetupState::Ready;
            s.message = "文件已就绪".into();
            return Ok(());
        }
        s.state = SetupState::Claimed;
        s.message = "准备执行初始化命令".into();
        self.progress(work, i, s).await?;
        self.git.verify(repo(&work.workspace, i)?).await?;
        checkpoint("setupClaimed").await;
        // A concurrent stop can reject the mark. Only a committed mark means
        // that a missing command result has to be treated as uncertain.
        let mut marked = s.clone();
        marked.state = SetupState::Marked;
        marked.message = "初始化命令执行中".into();
        self.progress(work, i, &marked).await?;
        *s = marked;
        checkpoint("setupMarked").await;
        let result = if *cancel.borrow() {
            SetupResult::Failed("已取消".into())
        } else {
            self.git.verify(repo(&work.workspace, i)?).await?;
            self.initializer
                .command(repo(&work.workspace, i)?, cancel)
                .await
        };
        checkpoint("setupExited").await;
        (s.state, s.message) = match result {
            SetupResult::Success(msg) => (SetupState::Ready, msg),
            SetupResult::Failed(msg) => (SetupState::Failed, msg),
            SetupResult::Unknown => (SetupState::Unknown, "命令或同组进程的结束状态待核实".into()),
        };
        Ok(())
    }
}
