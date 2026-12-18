//! A matching working file may be the only surviving copy. Read each distinct
//! stored blob too. Never ask a promisor remote to supply missing content.
use super::*;
use tokio::io::AsyncWriteExt;

#[derive(Default)]
pub(super) struct Blobs(BTreeMap<String, (u64, [u8; 32])>);
impl Blobs {
    pub(super) fn record(&mut self, oid: &str, size: u64, digest: [u8; 32]) -> Result<(), Fault> {
        if !matches!(oid.len(), 40 | 64) || !oid.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Fault::Git);
        }
        let value = (size, digest);
        if self.0.insert(oid.into(), value).is_some_and(|v| v != value) {
            return Err(Fault::Stale);
        }
        Ok(())
    }
    pub(super) async fn verify(&self, cli: &Cli<'_>) -> bool {
        if self.0.is_empty() {
            return true;
        }
        let Ok(mut child) = cli
            .command()
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_ALLOW_PROTOCOL", "")
            .args(["--no-replace-objects", "cat-file", "--batch", "--buffer"])
            .stdin(Stdio::piped())
            .spawn()
        else {
            return false;
        };
        let (Some(mut input), Some(mut output)) = (child.stdin.take(), child.stdout.take()) else {
            return false;
        };
        let mut request = Vec::new();
        for oid in self.0.keys() {
            request.extend_from_slice(oid.as_bytes());
            request.push(b'\n');
        }
        let send = async move { input.write_all(&request).await };
        let read = async {
            let mut buf = vec![0u8; 65536];
            for (oid, (size, digest)) in &self.0 {
                let header = format!("{oid} blob {size}\n");
                output.read_exact(&mut buf[..header.len()]).await?;
                if &buf[..header.len()] != header.as_bytes() {
                    return Err(std::io::ErrorKind::InvalidData.into());
                }
                let mut hash = Sha256::new().chain_update(format!("blob {size}\0"));
                let mut left = *size;
                while left > 0 {
                    let n = left.min(buf.len() as u64) as usize;
                    output.read_exact(&mut buf[..n]).await?;
                    hash.update(&buf[..n]);
                    left -= n as u64;
                }
                if hash.finalize()[..] != digest[..] || output.read_u8().await? != b'\n' {
                    return Err(std::io::ErrorKind::InvalidData.into());
                }
            }
            Ok::<_, std::io::Error>(output.read(&mut buf[..1]).await? == 0)
        };
        let verify = async {
            let ((), valid) = tokio::try_join!(send, read)?;
            Ok::<_, std::io::Error>(valid && child.wait().await?.success())
        };
        if matches!(timeout(Duration::from_secs(90), verify).await, Ok(Ok(true))) {
            return true;
        }
        let _ = child.kill().await;
        false
    }
}
