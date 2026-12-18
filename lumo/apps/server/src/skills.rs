//! Discover only the selected instance's skill roots and this thread's workspaces.
use crate::{
    App, Failure,
    api::{Input, verify},
    tasks::visible_files,
};
use axum::{Json, extract::State};
use lumo_app::{Fault, Location, Skill, ThreadId, Workspace};
use lumo_wire::{SkillCatalog, SkillEntry, SkillQuery};
use rustix::fs::{Dir, Mode, OFlags, open, openat};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::File,
    io::Read,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

struct Root {
    base: PathBuf,
    identity: Option<(u64, u64)>,
    label: String,
    dir: String,
}
fn roots(app: &App, instance: &str, ws: Workspace) -> Result<Vec<Root>, Failure> {
    let (driver, home) = if instance == "codex" && app.codex.is_some() {
        ("codex", app.home.clone())
    } else {
        let p = app.profiles.get(instance).ok_or(Fault::Instance)?;
        (p.driver.as_str(), p.home.clone())
    };
    let mut roots = vec![];
    let specific = match driver {
        "claude" => ".claude/skills",
        "pi" => ".pi/skills",
        "codex" => ".codex/skills",
        "dsh" => ".dsh/skills",
        "antigravity" => ".agent/skills",
        _ => "",
    };
    roots.push(Root {
        base: home.clone(),
        identity: None,
        label: format!("实例 {instance}"),
        dir: ".agents/skills".into(),
    });
    if !specific.is_empty() {
        let (base, dir) = match driver {
            "codex" => match std::env::var_os("CODEX_HOME") {
                Some(p) if Path::new(&p).is_absolute() => (PathBuf::from(p), "skills"),
                _ => (home, specific),
            },
            "pi" => (home, ".pi/agent/skills"),
            _ => (home, specific),
        };
        roots.push(Root {
            base,
            identity: None,
            label: format!("实例 {instance}"),
            dir: dir.into(),
        });
    }
    let project = |loc: Location, label: String| {
        [".agents/skills", specific]
            .into_iter()
            .filter(|d| !d.is_empty())
            .map(move |dir| Root {
                base: loc.path.clone(),
                identity: Some((loc.device, loc.inode)),
                label: label.clone(),
                dir: dir.into(),
            })
    };
    if let Some(g) = ws.git {
        for (i, r) in g.repositories.into_iter().enumerate() {
            let (loc, kind) = match r.checkout {
                Some(c) => (c.directory, "工作树"),
                None => (r.source, "原目录"),
            };
            roots.extend(project(loc, format!("{kind} {}", i + 1)));
        }
    } else {
        roots.extend(project(
            Location {
                path: ws.path,
                device: ws.device,
                inode: ws.inode,
            },
            "当前目录".into(),
        ));
    }
    Ok(roots)
}
const FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::CLOEXEC)
    .union(OFlags::NONBLOCK)
    .union(OFlags::NOFOLLOW);
impl Root {
    fn open(&self) -> std::io::Result<File> {
        let mut fd = File::from(open(&self.base, FLAGS | OFlags::DIRECTORY, Mode::empty())?);
        let stat = fd.metadata()?;
        if self
            .identity
            .is_some_and(|id| id != (stat.dev(), stat.ino()))
        {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        for part in self.dir.split('/') {
            fd = File::from(openat(&fd, part, FLAGS | OFlags::DIRECTORY, Mode::empty())?);
        }
        Ok(fd)
    }
}
fn metadata(content: &str, default: &str) -> (String, String) {
    let mut lines = content.lines();
    let mut name = default;
    let mut description = "";
    if lines.next() == Some("---") {
        for line in lines.take_while(|l| *l != "---").take(100) {
            if let Some((k, v)) = line.split_once(':') {
                let v = v.trim().trim_matches(['\'', '"']);
                match k {
                    "name" if !v.is_empty() => name = v,
                    "description" => description = v,
                    _ => {}
                }
            }
        }
    }
    let clean = |s: &str, n| {
        s.chars()
            .filter(|c| !c.is_control())
            .take(n)
            .collect::<String>()
    };
    (clean(name, 80), clean(description, 300))
}
struct Scan {
    items: Vec<SkillEntry>,
    warnings: Vec<String>,
    picked: Option<(Skill, Vec<u8>)>,
    seen: HashSet<(u64, u64)>,
    count: usize,
}
impl Scan {
    fn scan(&mut self, root: Root, instance: &str, wanted: Option<&str>) -> std::io::Result<()> {
        let fd = match root.open() {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        for item in Dir::read_from(&fd)? {
            let item = item?;
            let Ok(name) = item.file_name().to_str() else {
                continue;
            };
            if matches!(name, "." | "..") || name.chars().any(char::is_control) {
                continue;
            }
            self.count += 1;
            if self.count > 1024 {
                break;
            }
            let source = format!("{} · {}/{name}/SKILL.md", root.label, root.dir);
            let dir = match openat(&fd, name, FLAGS | OFlags::DIRECTORY, Mode::empty()) {
                Ok(dir) => dir,
                Err(_) => {
                    if item.file_type() == rustix::fs::FileType::Symlink {
                        self.warnings.push(format!("{source} 为链接，已跳过"))
                    }
                    continue;
                }
            };
            let file = match openat(&dir, "SKILL.md", FLAGS, Mode::empty()) {
                Ok(f) => File::from(f),
                Err(rustix::io::Errno::NOENT) => continue,
                Err(_) => {
                    self.warnings.push(format!("{source} 无法读取或为链接"));
                    continue;
                }
            };
            let meta = file.metadata()?;
            if !meta.is_file() || meta.nlink() != 1 || !(1..=32768).contains(&meta.len()) {
                self.warnings
                    .push(format!("{source} 需要 1 至 32768 字节的独立普通文件"));
                continue;
            }
            if !self.seen.insert((meta.dev(), meta.ino())) {
                continue;
            }
            let mut bytes = vec![];
            file.take(32769).read_to_end(&mut bytes)?;
            let Ok(body) = std::str::from_utf8(&bytes)
                .ok()
                .filter(|s| {
                    !s.trim().is_empty() && !s.contains('\0') && s.len() as u64 == meta.len()
                })
                .ok_or(())
            else {
                self.warnings
                    .push(format!("{source} 内容变化、为空或编码无效"));
                continue;
            };
            let (name, description) = metadata(body, name);
            let key = format!(
                "{:x}",
                Sha256::digest(format!(
                    "{instance}\0{source}\0{}:{}\0{body}",
                    meta.dev(),
                    meta.ino()
                ))
            );
            if wanted == Some(&key) {
                self.picked = Some((
                    Skill {
                        selection: uuid::Uuid::new_v4().to_string(),
                        instance: instance.into(),
                        name: name.clone(),
                        source: source.clone(),
                        key: key.clone(),
                    },
                    bytes,
                ));
            }
            self.items.push(SkillEntry {
                source,
                name,
                key,
                description,
            });
        }
        Ok(())
    }
}
pub async fn browse(
    State(app): State<App>,
    Input(q): Input<SkillQuery>,
) -> Result<Json<SkillCatalog>, Failure> {
    verify(&app, &q.thread_id, &q.server_id, &q.epoch)?;
    if q.boot_id != app.boot_id {
        return Err(Failure::Target);
    }
    let tasks = app.tasks.as_ref().ok_or(Failure::Forbidden)?;
    let _permit = app
        .transfers
        .try_acquire()
        .map_err(|_| Fault::TransferBusy)?;
    let id = ThreadId(q.thread_id);
    let (instance, history, ws) = app.store.skill_target(id.clone()).await?;
    let roots = roots(&app, &instance, ws)?;
    let picking = q.key.is_some();
    let scan = tokio::task::spawn_blocking(move || {
        let mut scan = Scan {
            items: vec![],
            warnings: vec![],
            picked: None,
            seen: HashSet::new(),
            count: 0,
        };
        for root in roots {
            let label = format!("{} · {}", root.label, root.dir);
            if scan.scan(root, &instance, q.key.as_deref()).is_err() {
                scan.warnings.push(format!("{label} 目录不可访问或已变化"))
            }
            if scan.count > 1024 {
                scan.warnings.push("已达到 1024 个目录项的扫描上限".into());
                break;
            }
        }
        scan.items
            .sort_by(|a, b| (&a.name, &a.source).cmp(&(&b.name, &b.source)));
        scan
    })
    .await
    .map_err(|_| Failure::Internal)?;
    let file = if picking {
        let (skill, bytes) = scan
            .picked
            .ok_or_else(|| Fault::Attachment("技能已变化或不可用，请刷新重选".into()))?;
        let name = format!("SKILL-{}.md", &skill.key[..12]);
        let digest = format!("{:x}", Sha256::digest(&bytes));
        let file = tasks
            .snapshot_file(id.clone(), name, digest, bytes, Some(skill))
            .await?;
        app.store.select_skill(id, history, file.clone()).await?;
        visible_files(true, vec![file]).and_then(|mut v| v.pop())
    } else {
        None
    };
    Ok(Json(SkillCatalog {
        items: scan.items,
        warnings: scan.warnings,
        file,
    }))
}
