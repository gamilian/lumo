//! Read local history without starting a session.
mod portable;
use crate::Profile;
pub(crate) mod continuity;
use lumo_domain::{Fault, HistoryMessage, ImportedHistory, NativeList, NativeSource, SessionFile};
use rustix::fs::{Dir, Mode, OFlags, open, openat};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fs::File,
    io::Read,
    os::unix::fs::MetadataExt,
    path::Path,
};

const LIMIT: usize = 4 * 1024 * 1024;
const FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC)
    .union(OFlags::NONBLOCK);
fn root(home: &Path) -> std::io::Result<File> {
    directory(home, &[".pi", "agent", "sessions"])
}
fn directory(home: &Path, parts: &[&str]) -> std::io::Result<File> {
    let flags = FLAGS | OFlags::DIRECTORY;
    let mut fd = open(home, flags, Mode::empty())?;
    for &dir in parts {
        fd = openat(&fd, dir, flags, Mode::empty())?;
    }
    Ok(fd.into())
}
fn plain(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 256
        && !s.chars().any(char::is_control)
        && !matches!(s, "." | "..")
        && !s.contains('/')
}
fn read_file(dir: &File, path: &Path, budget: &mut usize) -> Option<(SessionFile, String)> {
    let file = File::from(openat(dir, path.file_name()?, FLAGS, Mode::empty()).ok()?);
    let m = file.metadata().ok()?;
    if !m.is_file()
        || m.nlink() != 1
        || m.uid() != rustix::process::geteuid().as_raw()
        || m.len() > LIMIT.min(*budget) as u64
    {
        return None;
    }
    *budget -= m.len() as usize;
    let mut body = String::new();
    file.take(m.len() + 1).read_to_string(&mut body).ok()?;
    if body.len() as u64 != m.len() {
        return None;
    }
    Some((
        SessionFile {
            path: path.into(),
            digest: format!("{:x}", Sha256::digest(&body)),
            inode: m.ino(),
            device: m.dev(),
        },
        body,
    ))
}
fn text(msg: &Value, omitted: &mut bool) -> Option<String> {
    let body = &msg["content"];
    if let Some(s) = body.as_str() {
        return Some(s.into());
    }
    let mut out = vec![];
    for block in body.as_array()? {
        if block["type"] == "text" {
            out.push(block["text"].as_str()?)
        } else {
            *omitted = true
        }
    }
    Some(out.join("\n"))
}
fn branch<'a>(lines: impl Iterator<Item = &'a str>, history: &mut ImportedHistory) -> Option<()> {
    let mut entries = vec![];
    let mut index = BTreeMap::new();
    for line in lines.filter(|l| !l.trim().is_empty()) {
        if entries.len() >= 8192 {
            return None;
        }
        let row: Value = serde_json::from_str(line).ok()?;
        let id = row["id"].as_str().filter(|s| plain(s))?.to_owned();
        let parent = match row.get("parentId")? {
            Value::Null => None,
            Value::String(key) => Some(*index.get(key)?),
            _ => return None,
        };
        if row["type"] == "session" || index.insert(id, entries.len()).is_some() {
            return None;
        }
        entries.push((row, parent));
    }
    let mut current = entries.len().checked_sub(1);
    let mut path = vec![];
    while let Some(i) = current {
        path.push(&entries[i].0);
        current = entries[i].1;
    }
    if path.len() != entries.len() {
        history
            .missing
            .push("仅显示当前分支，已略过其他分支".into())
    }
    let mut omitted = false;
    let mut messages = vec![];
    let mut settled = false;
    for row in path.into_iter().rev() {
        match row["type"].as_str()? {
            "session_info" => {
                if let Some(name) = row["name"].as_str().filter(|s| plain(s)) {
                    history.title = name.chars().take(100).collect()
                }
            }
            "message" => {
                let msg = &row["message"];
                let role = msg["role"].as_str()?;
                if !matches!(role, "user" | "assistant") {
                    omitted = true;
                    if role != "system" && role != "toolResult" {
                        history.resumable = false;
                    }
                    settled = false;
                    continue;
                }
                settled = role == "assistant" && msg["stopReason"] == "stop";
                let body = text(msg, &mut omitted)?;
                if let Some(m) =
                    portable::visible(role, &body).filter(|m| m.text == body.trim_end())
                {
                    messages.push(m)
                } else {
                    omitted = true;
                    history.resumable = false;
                }
            }
            "context_edit" => return None,
            "model_change" | "thinking_level_change" | "label" | "usage" => {}
            _ => {
                omitted = true;
                history.resumable = false;
            }
        }
    }
    if omitted {
        history
            .missing
            .push("未导入系统内容、推理、工具记录或非文字内容".into())
    }
    if !settled || messages.is_empty() {
        history.resumable = false;
        history.missing.push("未确认最后一轮已正常结束".into())
    }
    select(history, messages);
    Some(())
}
fn select(history: &mut ImportedHistory, mut messages: Vec<HistoryMessage>) {
    let mut space = 32768;
    let count = messages.len();
    let preserve_first = messages.first().is_some_and(|m| m.text.len() <= space);
    if preserve_first {
        messages[1..].reverse()
    } else {
        messages.reverse()
    }
    let mut selected = 0;
    messages.retain(|m| {
        if selected >= 100 || m.text.len() > space {
            return false;
        }
        space -= m.text.len();
        selected += 1;
        true
    });
    if preserve_first {
        messages[1..].reverse()
    } else {
        messages.reverse()
    }
    if selected < count {
        history
            .missing
            .push(format!("容量限制省略 {} 条消息", count - selected));
        history.resumable = false;
    }
    history.messages = messages;
}
fn parse(instance: &str, body: &str) -> Option<ImportedHistory> {
    let mut lines = body.lines();
    let header: Value = serde_json::from_str(lines.next()?).ok()?;
    if header["type"] != "session" {
        return None;
    }
    let id = header["id"]
        .as_str()
        .filter(|s| plain(s) && !s.starts_with('-'))?;
    let directory = header["cwd"]
        .as_str()
        .filter(|s| s.len() <= 4096 && Path::new(s).is_absolute())?;
    let mut history = ImportedHistory {
        instance: instance.into(),
        session: id.into(),
        directory: directory.into(),
        title: format!("Pi · {id}").chars().take(100).collect(),
        timestamp: header["timestamp"]
            .as_str()
            .unwrap_or_default()
            .chars()
            .take(64)
            .collect(),
        messages: vec![],
        missing: vec![],
        resumable: true,
    };
    if header["version"] != 3 || branch(lines, &mut history).is_none() {
        history.messages.clear();
        history.resumable = false;
        history.missing = vec!["仅元数据，版本或当前分支无法核实".into()]
    }
    Some(history)
}
fn visit(
    dir: &File,
    path: &Path,
    levels: usize,
    count: &mut usize,
    copy: &mut impl FnMut(&File, &Path) -> Result<(), Fault>,
) -> Result<(), Fault> {
    for entry in Dir::read_from(dir).map_err(|_| Fault::Workspace)? {
        let entry = entry.map_err(|_| Fault::Workspace)?;
        *count += 1;
        if *count > 4096 {
            return Err(Fault::Workspace);
        }
        let Ok(name) = entry.file_name().to_str() else {
            continue;
        };
        if !plain(name) {
            continue;
        }
        let next = path.join(name);
        if levels == 0 {
            if name.ends_with(".jsonl") {
                copy(dir, &next)?
            }
        } else if let Ok(sub) = openat(dir, name, FLAGS | OFlags::DIRECTORY, Mode::empty()) {
            visit(&File::from(sub), &next, levels - 1, count, copy)?;
        }
    }
    Ok(())
}
struct Source {
    instance: String,
    driver: String,
    home: std::path::PathBuf,
    fingerprint: String,
}
fn scan(source: Source, boot: String, project: String) -> Result<NativeList, Fault> {
    let Source {
        instance,
        driver,
        home,
        fingerprint,
    } = source;
    let (parts, levels): (&[&str], usize) = match driver.as_str() {
        "pi" => (&[".pi", "agent", "sessions"], 1),
        "claude" => (&[".claude", "projects"], 1),
        "codex" => (&["sessions"], 3),
        _ => return Err(Fault::Instance),
    };
    let mut result = NativeList::default();
    let root = match directory(&home, parts) {
        Ok(dir) => dir,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(result),
        Err(_) => return Err(Fault::Workspace),
    };
    let path = home.join(parts.join("/"));
    let mut budget = 64 * 1024 * 1024;
    let mut seen = HashSet::new();
    let mut duplicates = HashSet::new();
    let mut count = 0;
    let mut skipped = 0;
    visit(&root, &path, levels, &mut count, &mut |dir, path| {
        let Some((file, body)) = read_file(dir, path, &mut budget) else {
            skipped += 1;
            return Ok(());
        };
        let history = match driver.as_str() {
            "claude" => portable::claude(&instance, &body),
            "codex" => portable::codex(&body),
            _ => parse(&instance, &body),
        };
        let Some(history) = history else {
            skipped += 1;
            return Ok(());
        };
        if !seen.insert(history.session.clone()) {
            duplicates.insert(history.session.clone());
        }
        if history.directory != project {
            return Ok(());
        }
        let preview = format!(
            "{:x}",
            Sha256::digest(
                serde_json::to_vec(&(&boot, &fingerprint, &file, &history))
                    .map_err(|_| Fault::Invalid)?
            )
        );
        result.items.push(NativeSource {
            digest: file.digest.clone(),
            file: Some(file),
            history,
            preview,
            fingerprint: fingerprint.clone(),
            thread: None,
        });
        Ok(())
    })?;
    if !duplicates.is_empty() {
        result
            .items
            .retain(|s| !duplicates.contains(&s.history.session));
        result
            .warnings
            .push("存在重复的原生编号，已排除有冲突的记录".into())
    }
    if skipped > 0 {
        result.warnings.push(format!(
            "跳过 {skipped} 份不可读、链接、超限或格式未知的记录"
        ))
    }
    result.items.sort_by(|a, b| {
        b.history
            .timestamp
            .cmp(&a.history.timestamp)
            .then(a.history.session.cmp(&b.history.session))
    });
    if result.items.len() > 64 {
        result.items.truncate(64);
        result.warnings.push("仅显示最近 64 条".into())
    }
    Ok(result)
}
pub async fn list(profile: Profile, boot: &str, project: &str) -> Result<NativeList, Fault> {
    if matches!(profile.driver.as_str(), "dsh" | "antigravity" | "acp") {
        return profile.catalog(boot, project).await;
    }
    let fingerprint = profile.recipient(boot)?.fingerprint;
    let source = Source {
        instance: profile.id,
        driver: profile.driver,
        home: profile.home,
        fingerprint,
    };
    collect(source, boot, project).await
}
pub async fn codex(cli: &crate::Codex, boot: &str, project: &str) -> Result<NativeList, Fault> {
    let home = std::env::var_os("CODEX_HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| cli.home.join(".codex"));
    if !home.is_absolute() || home.canonicalize().ok().as_ref() != Some(&home) {
        return Err(Fault::Workspace);
    }
    let meta = home.metadata().map_err(|_| Fault::Workspace)?;
    if meta.uid() != rustix::process::geteuid().as_raw() {
        return Err(Fault::Workspace);
    }
    let fingerprint = format!("codex:{}:{}:{}", home.display(), meta.dev(), meta.ino());
    collect(
        Source {
            instance: "codex".into(),
            driver: "codex".into(),
            home,
            fingerprint,
        },
        boot,
        project,
    )
    .await
}
async fn collect(source: Source, boot: &str, project: &str) -> Result<NativeList, Fault> {
    let boot = boot.to_owned();
    let project = project.to_owned();
    tokio::task::spawn_blocking(move || scan(source, boot, project))
        .await
        .map_err(|_| Fault::Storage)?
}
