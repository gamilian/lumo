use super::*;
use std::time::Duration;

/// A live receiver pins each accepted writer until its final transaction. New
/// writers register under `controls`, the same lock used to close admission.
pub(super) struct Lifecycle {
    pub(super) shutdown: watch::Sender<bool>,
    failed_writes: watch::Sender<()>,
}
impl Lifecycle {
    pub(super) fn new() -> Self {
        Self {
            shutdown: watch::channel(false).0,
            failed_writes: watch::channel(()).0,
        }
    }
    pub(super) fn stopping(&self) -> bool {
        *self.shutdown.borrow()
    }
    pub(super) fn admit(&self) -> Result<(), Fault> {
        if self.stopping() || self.failed_writes.receiver_count() != 0 {
            Err(Fault::Storage)
        } else {
            Ok(())
        }
    }
}

impl<J: Journal, A: Agent, G: Git, S: lumo_ports::Initializer> Tasks<J, A, G, S> {
    pub async fn shutdown(&self) -> Result<(), Fault> {
        {
            let controls = self.controls.lock().await;
            self.lifecycle.shutdown.send_replace(true);
            self.persist("shutdownWriteFailed", || self.journal.quiesce())
                .await?;
            for control in controls.values() {
                control.stop.send_replace(true);
            }
        }
        checkpoint("shutdownPaused").await;
        self.lifecycle.shutdown.closed().await;
        Ok(())
    }

    /// Retry only a conditional database finalization. Never wrap an external
    /// operation, a dispatch mark or a user command in this loop.
    pub(super) async fn persist<T, F: Future<Output = Result<T, Fault>>>(
        &self,
        point: &str,
        mut write: impl FnMut() -> F,
    ) -> Result<T, Fault> {
        let mut delay = Duration::from_millis(100);
        let mut blocked = None;
        loop {
            match write().await {
                Err(Fault::Storage) => {
                    if blocked.is_none() {
                        blocked = Some(self.lifecycle.failed_writes.subscribe());
                        eprintln!("{point}: 状态保存失败，暂停新任务，等待存储恢复");
                        checkpoint(point).await;
                    }
                    tokio::time::sleep(delay).await;
                    delay = (delay * 2).min(Duration::from_secs(2));
                }
                result => {
                    if blocked.take().is_some() {
                        self.schedule.notify_one();
                    }
                    return result;
                }
            }
        }
    }
}
