//! Observations describe a time interval. They never establish who made a change.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitPoint {
    pub branch: Option<String>,
    pub head: String,
    pub index: String,
    pub dirty: bool,
    pub tree: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileStamp {
    pub digest: [u8; 32],
    pub executable: bool,
}
pub struct Sample {
    // Ephemeral presence only. Never hash ignored contents or persist their paths.
    pub ignored: Option<BTreeSet<String>>,
    pub point: GitPoint,
    pub files: Option<BTreeMap<String, FileStamp>>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Round {
    pub repository: String,
    pub before: Option<GitPoint>,
    pub after: Option<GitPoint>,
    pub commits: Option<Vec<String>>,
    pub net: Option<Vec<NetChange>>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetChange {
    pub path: String,
    pub status: String,
}
impl Round {
    pub fn start(repository: String, sample: Option<&Sample>) -> Self {
        Self {
            repository,
            before: sample.map(|s| s.point.clone()),
            after: None,
            commits: None,
            net: None,
        }
    }
    pub fn compare(&mut self, before: Option<&Sample>, after: &Sample) {
        self.after = Some(after.point.clone());
        let Some(old) = before.filter(|s| Some(&s.point) == self.before.as_ref()) else {
            return;
        };
        let (Some(a), Some(b)) = (&old.files, &after.files) else {
            return;
        };
        let mut changes = vec![];
        for path in a.keys().chain(b.keys()).collect::<BTreeSet<_>>() {
            let status = match (a.get(path), b.get(path)) {
                (None, Some(_)) => {
                    let Some(hidden) = &old.ignored else { return };
                    if hidden.contains(path)
                        || path
                            .match_indices('/')
                            .any(|(pos, _)| hidden.contains(&path[..=pos]))
                    {
                        return;
                    }
                    "added"
                }
                (Some(_), None) => "deleted",
                (Some(x), Some(y)) if x.digest != y.digest => "modified",
                (Some(x), Some(y)) if x.executable != y.executable => "mode",
                _ => continue,
            };
            changes.push(NetChange {
                path: path.clone(),
                status: status.into(),
            });
        }
        self.net = Some(changes);
    }
}
