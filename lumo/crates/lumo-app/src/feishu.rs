use super::*;
impl<J: Journal, A: Agent, G: Git, S: lumo_ports::Initializer> Tasks<J, A, G, S> {
    pub async fn replay_links(&self) -> Result<ReplayLinks, Fault> {
        self.journal.replay_links().await
    }
    pub async fn replay_code(&self, ticket: String) -> Result<String, Fault> {
        self.journal.replay_code(ticket).await
    }
    pub async fn link_receipt(&self, id: String) -> Result<LinkReceipt, Fault> {
        self.journal.link_receipt(id).await
    }
    pub async fn update_link(&self, cmd: LinkCommand) -> Result<LinkReceipt, Fault> {
        if self.agent.codex() {
            return Err(Fault::Instance);
        }
        self.lifecycle.admit()?;
        self.journal.update_link(cmd).await
    }
    pub async fn receive_replay(&self, event: FeishuText) -> Result<Received, Fault> {
        if self.agent.codex() {
            return Err(Fault::Instance);
        }
        self.lifecycle.admit()?;
        self.journal.receive_replay(event).await
    }
    pub async fn click_card(
        self: &Arc<Self>,
        generation: String,
        click: CardClick,
    ) -> Result<(), Fault> {
        let service = self.clone();
        tokio::spawn(async move {
            let controls = service.controls.lock().await;
            service.lifecycle.admit()?;
            if service.agent.codex() {
                return Err(Fault::Instance);
            }
            if let Some(id) = service.journal.click_card(generation, click).await?
                && let Some(c) = controls.get(&id)
            {
                c.stop.send_replace(true);
            }
            service.schedule.notify_one();
            Ok(())
        })
        .await
        .map_err(|_| Fault::Storage)?
    }
    pub async fn inbox(&self, channel: InboxChannel) -> Result<InboxPage, Fault> {
        self.journal.inbox(channel).await
    }
    pub async fn inbox_receipt(
        &self,
        channel: InboxChannel,
        id: String,
    ) -> Result<Reviewed, Fault> {
        self.journal.inbox_receipt(channel, id).await
    }
    pub async fn review_message(self: &Arc<Self>, cmd: ReviewMessage) -> Result<Reviewed, Fault> {
        let service = self.clone();
        tokio::spawn(async move { service.review(cmd).await })
            .await
            .map_err(|_| Fault::Storage)?
    }
    async fn review(&self, cmd: ReviewMessage) -> Result<Reviewed, Fault> {
        if self.agent.codex() {
            return Err(Fault::Instance);
        }
        let create = cmd.enqueue && cmd.target.thread.is_none();
        if create {
            // Recover committed requests without touching the filesystem, even after restart.
            match self
                .journal
                .inbox_receipt(cmd.channel(), cmd.request.clone())
                .await
            {
                Ok(_) => return self.journal.review_message(cmd, None).await,
                Err(Fault::Missing) => {}
                Err(e) => return Err(e),
            }
        }
        if cmd.boot != self.boot {
            return self.journal.review_message(cmd, None).await;
        }
        self.lifecycle.admit()?;
        let creation = if create {
            self.create_workspace(&Action::Create { project: None })
                .await?
        } else {
            None
        };
        let scratch = creation
            .as_ref()
            .map(|(id, ws)| (id.clone(), ws.path.clone()));
        let result = {
            let _guard = self.controls.lock().await;
            match self.lifecycle.admit() {
                Ok(()) => self.journal.review_message(cmd, creation).await,
                Err(e) => Err(e),
            }
        };
        if let Some((id, path)) = scratch
            && !result
                .as_ref()
                .is_ok_and(|r| r.thread.as_ref() == Some(&id))
        {
            let _ = tokio::fs::remove_dir(path).await;
        }
        let receipt = result?;
        if receipt.enqueued {
            self.schedule.notify_one()
        }
        Ok(receipt)
    }
}
