//! Prove Pi kept the imported tree and appended only entries from this process.
use super::*;
use anyhow::{Context, Result, ensure};
use lumo_domain::{Session, Work};

pub(crate) struct Cursor {
    file: SessionFile,
    length: usize,
    leaf: String,
    ids: HashSet<String>,
}

async fn read(home: &Path, expected: &SessionFile) -> Result<(SessionFile, String)> {
    let home = home.to_owned();
    let expected = expected.clone();
    tokio::task::spawn_blocking(move || {
        let root = root(&home)?;
        let relative = expected
            .path
            .strip_prefix(home.join(".pi/agent/sessions"))?;
        let group = relative
            .parent()
            .and_then(Path::to_str)
            .filter(|s| plain(s))
            .context("session group")?;
        let dir = File::from(openat(
            root,
            group,
            FLAGS | OFlags::DIRECTORY,
            Mode::empty(),
        )?);
        let mut budget = LIMIT;
        let (file, body) = read_file(&dir, &expected.path, &mut budget).context("session file")?;
        ensure!(file.device == expected.device && file.inode == expected.inode);
        Ok((file, body))
    })
    .await?
}

impl Cursor {
    pub(crate) async fn open(profile: &Profile, session: &Session, work: &Work) -> Result<Self> {
        let source = session.file.as_deref().context("missing session file")?;
        ensure!(profile.driver == "pi" && work.workspace.git.is_none());
        let (file, body) = read(&profile.home, source).await?;
        ensure!(&file == source && body.ends_with('\n'));
        let mut lines = body.lines().filter(|s| !s.trim().is_empty());
        let header: Value = serde_json::from_str(lines.next().context("session header")?)?;
        ensure!(
            header["id"] == session.thread
                && header["cwd"] == work.workspace.path.to_str().context("cwd")?
        );
        let mut ids = HashSet::new();
        let mut leaf = String::new();
        for line in lines {
            let entry: Value = serde_json::from_str(line)?;
            leaf = entry["id"].as_str().context("id")?.into();
            ensure!(ids.insert(leaf.clone()) && ids.len() <= 8192);
        }
        ensure!(!leaf.is_empty());
        Ok(Self {
            file,
            length: body.len(),
            leaf,
            ids,
        })
    }
    pub(crate) fn path(&self) -> &Path {
        &self.file.path
    }
    pub(crate) fn leaf(&self) -> &str {
        &self.leaf
    }
    pub(crate) async fn check(&self, home: &Path) -> Result<()> {
        ensure!(read(home, &self.file).await?.0 == self.file);
        Ok(())
    }
    // get_entries(since) is taken from the child process's own session manager.
    // Never adopt a disk-only append, a rewritten prefix, or a forked branch.
    pub(crate) async fn advance(&mut self, home: &Path, reported: &Value) -> Result<()> {
        let (file, body) = read(home, &self.file).await?;
        let (prefix, tail) = body
            .split_at_checked(self.length)
            .context("session truncated")?;
        ensure!(
            format!("{:x}", Sha256::digest(prefix)) == self.file.digest && body.ends_with('\n')
        );
        let mut lines = tail.lines();
        for entry in reported["entries"].as_array().context("entries")? {
            let row: Value = serde_json::from_str(lines.next().context("missing entry")?)?;
            ensure!(&row == entry && row["parentId"] == self.leaf);
            let id = row["id"].as_str().filter(|s| plain(s)).context("id")?;
            ensure!(self.ids.insert(id.into()) && self.ids.len() <= 8192);
            self.leaf = id.into();
        }
        ensure!(lines.next().is_none() && reported["leafId"] == self.leaf);
        self.file = file;
        self.length = body.len();
        Ok(())
    }
    pub(crate) fn checkpoint(&self) -> Box<SessionFile> {
        Box::new(self.file.clone())
    }
}
