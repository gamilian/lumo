//! Git owns both reference locks until the verify-only transaction aborts.
use super::*;
use tokio::{
    io::AsyncWriteExt,
    process::{Child, ChildStdin},
};
pub(super) struct Pin {
    child: Child,
    input: ChildStdin,
    _output: tokio::process::ChildStdout,
}
impl Pin {
    pub(super) async fn acquire(cli: &Cli<'_>, head: &str) -> Result<Self, Fault> {
        let unsupported = || fail("无法锁定原分支，请刷新后核实");
        // A verify-only transaction pins HEAD and the resolved branch without a reflog update.
        let mut refs = cli
            .command()
            .args(["-c", "core.hooksPath=/dev/null", "update-ref", "--stdin"])
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|_| unsupported())?;
        let mut input = refs.stdin.take().ok_or_else(unsupported)?;
        let mut output = refs.stdout.take().ok_or_else(unsupported)?;
        let pinned = timeout(Duration::from_secs(10), async {
            input
                .write_all(format!("start\nverify HEAD {}\nprepare\n", head).as_bytes())
                .await?;
            let mut bytes = [0; b"start: ok\nprepare: ok\n".len()];
            output.read_exact(&mut bytes).await?;
            Ok::<_, std::io::Error>(bytes == *b"start: ok\nprepare: ok\n")
        })
        .await;

        let pin = Self {
            child: refs,
            input,
            _output: output,
        };
        if !matches!(pinned, Ok(Ok(true))) {
            pin.release().await;
            return Err(unsupported());
        }
        Ok(pin)
    }
    pub(super) fn valid(&mut self, r: &GitWorkspace) -> bool {
        r.checkout
            .as_ref()
            .is_some_and(|c| c.git_dir.path.join("HEAD.lock").is_file())
            && r.repository
                .path
                .join(format!("refs/heads/{}.lock", r.branch))
                .is_file()
            && matches!(self.child.try_wait(), Ok(None))
    }
    pub(super) async fn release(mut self) -> bool {
        let _ = self.input.write_all(b"abort\n").await;
        drop(self.input);
        if let Ok(Ok(s)) = timeout(Duration::from_secs(3), self.child.wait()).await {
            return s.success();
        }
        let _ = self.child.kill().await;
        false
    }
}
