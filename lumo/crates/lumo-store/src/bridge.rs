//! Offline maintenance. No runtime registration, recipient grants or message replay.
use super::*;
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
};

#[derive(Serialize)]
struct Entry {
    key: String,
    kind: &'static str,
    content: Value,
    status: &'static str,
}
#[derive(Serialize)]
pub struct Report {
    preview: String,
    entries: Vec<Entry>,
    backup: Option<String>,
    imported: usize,
    warnings: Vec<&'static str>,
}
pub fn list(root: &Path) -> Result<Vec<Value>> {
    let root = root.canonicalize()?;
    let _lock = acquire(&root)?;
    let db = Connection::open_with_flags(
        root.join("lumo.sqlite3"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    let mut stmt =
        db.prepare("SELECT key,kind,content,batch FROM bridge_imports ORDER BY rowid")?;
    let mut rows = stmt.query([])?;
    let mut entries = vec![];
    while let Some(row) = rows.next()? {
        let content: Value = serde_json::from_str(&row.get::<_, String>(2)?)?;
        entries.push(json!({"key":row.get::<_,String>(0)?,"kind":row.get::<_,String>(1)?,"content":content,"batch":row.get::<_,String>(3)?}));
    }
    Ok(entries)
}
fn hash(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn read(path: &Path) -> Result<(String, Value)> {
    let meta = fs::symlink_metadata(path)?;
    ensure!(
        meta.is_file()
            && meta.nlink() == 1
            && meta.uid() == rustix::process::geteuid().as_raw()
            && meta.mode() & 0o077 == 0,
        "请使用仅当前用户可读的普通文件副本"
    );
    let file = File::open(path)?;
    let opened = file.metadata()?;
    ensure!(
        (meta.dev(), meta.ino()) == (opened.dev(), opened.ino()),
        "副本已变更"
    );
    let mut bytes = vec![];
    file.take(4194305).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 4194304, "单份配置或绑定副本不能超过 4 MiB");
    let value: Value =
        serde_json::from_slice(&bytes).map_err(|_| anyhow::anyhow!("副本 JSON 无效"))?;
    ensure!(value.is_object(), "副本格式无效");
    Ok((hash(bytes), value))
}
fn directory(raw: &str) -> Option<String> {
    let p = Path::new(raw);
    if !p.is_absolute() {
        return None;
    }
    let canonical = p.canonicalize().ok()?;
    fs::read_dir(&canonical).ok()?;
    canonical.to_str().map(str::to_owned)
}
fn field<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k)?.as_str().filter(|s| !s.is_empty())
}
fn preview(source: &Path, root: &Path, identity: &str) -> Result<(String, Vec<Entry>)> {
    let (config_hash, c) = read(&source.join("config.json"))?;
    let (session_hash, s) = read(&source.join("sessions.json"))?;
    let mut entries = vec![];
    let app = field(&c, "appId").context("副本缺少应用标识，无法区分绑定来源")?;
    let namespace = hash(app);
    let mut projects = BTreeMap::new();
    let mut project = |raw: &str| -> Result<&'static str> {
        let Some(path) = directory(raw) else {
            return Ok("missing");
        };
        let dir = Path::new(&path);
        if dir.starts_with(root)
            || root.starts_with(dir)
            || dir.starts_with(source)
            || source.starts_with(dir)
        {
            return Ok("private");
        }
        let m = fs::metadata(dir)?;
        projects.insert(path, (m.dev(), m.ino()));
        Ok("available")
    };
    let workspace = field(&c, "workspace");
    let state = workspace.map(&mut project).transpose()?;
    entries.push(Entry{key:hash(format!("settings:{namespace}")),kind:"settings",content:json!({"workspace":workspace,"directory":state,"agent":field(&c,"defaultAgent"),"active":false}),status:"new"});
    for (key, v) in s.as_object().context("绑定格式不受支持")? {
        ensure!(v.is_object() && key.len() <= 512, "存在无效绑定");
        let cwd = field(v, "cwd").or(workspace);
        let state = cwd.map(&mut project).transpose()?.unwrap_or("missing");
        let scope = match key.split_once(':') {
            Some((chat, topic))
                if !chat.is_empty()
                    && topic != "main"
                    && !topic.is_empty()
                    && !topic.contains(':') =>
            {
                "topic"
            }
            _ => "unassigned",
        };
        let skills: Vec<_> = v["skills"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let agent = field(v, "agent");
        entries.push(Entry{key:hash(format!("binding:{namespace}:{key}")),kind:"binding",content:json!({"binding":key,"scope":scope,"title":field(v,"title"),"agent":agent,"agentStatus":if agent==Some("codex"){"unverified"}else{"unavailable"},"sessionId":field(v,"sessionId"),"model":field(v,"model"),"cwd":cwd,"directory":state,"skills":skills,"goal":field(v,"goal"),"history":"unverified","active":false}),status:"new"});
    }
    for (path, (device, inode)) in projects {
        entries.push(Entry {
            key: hash(format!("project:{path}")),
            kind: "project",
            content: json!({"path":path,"device":device,"inode":inode}),
            status: "new",
        });
    }
    ensure!(entries.len() <= 4096, "请分批迁移");
    let token = hash(serde_json::to_vec(&(
        identity,
        source,
        config_hash,
        session_hash,
        &entries,
    ))?);
    Ok((token, entries))
}
fn backup(db: &Connection, root: &Path, batch: &str) -> Result<String> {
    let name = format!("before-bridge-{batch}.sqlite3");
    let path = root.join(&name);
    let f = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&path)?;
    db.execute("VACUUM INTO ?", [path.to_str().context("备份路径无效")?])?;
    f.sync_all()?;
    File::open(root)?.sync_all()?;
    let copy = Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    ensure!(
        copy.query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0))? == "ok",
        "备份校验失败"
    );
    Ok(name)
}
pub fn import(
    root: &Path,
    source: &Path,
    apply: Option<&str>,
    selected: &[String],
) -> Result<Report> {
    let meta = fs::symlink_metadata(source)?;
    ensure!(
        meta.is_dir()
            && meta.uid() == rustix::process::geteuid().as_raw()
            && meta.mode() & 0o077 == 0,
        "请使用私有副本目录"
    );
    let root = root.canonicalize()?;
    let source = source.canonicalize()?;
    ensure!(
        !root.starts_with(&source) && !source.starts_with(&root),
        "副本和主机目录须相互独立"
    );
    let _lock = acquire(&root)?;
    let path = root.join("lumo.sqlite3");
    ensure!(fs::symlink_metadata(&path)?.is_file(), "请先初始化目标主机");
    let mut db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    ensure!(
        db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? == CURRENT_VERSION,
        "请先备份并使用当前版本完成数据库升级"
    );
    let identity: String =
        db.query_row("SELECT server_id||':'||epoch FROM host", [], |r| r.get(0))?;
    let (token, mut entries) = preview(&source, &root, &identity)?;
    let mut requested: BTreeSet<_> = selected.iter().map(String::as_str).collect();
    ensure!(
        requested.len() == selected.len() && apply.is_some() != requested.is_empty(),
        "请选择预览中的条目"
    );
    if let Some(value) = apply {
        ensure!(value == token, "来源、目录或目标已变更，请重新预览")
    }
    let mut pending = vec![];
    for (n, e) in entries.iter_mut().enumerate() {
        let old: Option<String> = db
            .query_row(
                "SELECT content FROM bridge_imports WHERE key=?",
                [&e.key],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(saved) = old {
            e.status = if saved == serde_json::to_string(&e.content)? {
                "imported"
            } else {
                "conflict"
            };
        } else if e.kind == "project"
            && db.query_row(
                "SELECT EXISTS(SELECT 1 FROM projects WHERE path=?)",
                [e.content["path"].as_str()],
                |r| r.get::<_, bool>(0),
            )?
        {
            e.status = "existing";
        }
        if requested.remove(e.key.as_str()) && e.status == "new" {
            pending.push(n)
        }
    }
    ensure!(requested.is_empty(), "选择包含未知条目");
    let batch = Uuid::new_v4().to_string();
    let snapshot = if pending.is_empty() {
        None
    } else {
        let saved = backup(&db, &root, &batch)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        ensure!(
            preview(&source, &root, &identity)?.0 == token,
            "数据已变化，请重新预览"
        );
        for &n in &pending {
            let e = &mut entries[n];
            if e.kind == "project" {
                tx.execute("UPDATE host SET version=version+1 WHERE singleton=1", [])?;
                tx.execute(
                    "INSERT INTO projects(path,version) SELECT ?,version FROM host",
                    [e.content["path"].as_str()],
                )?;
            }
            tx.execute(
                "INSERT INTO bridge_imports VALUES(?,?,?,?)",
                params![e.key, e.kind, serde_json::to_string(&e.content)?, batch],
            )?;
            e.status = "imported";
        }
        tx.commit()?;
        Some(saved)
    };
    Ok(Report {
        preview: token,
        entries,
        backup: snapshot,
        imported: pending.len(),
        warnings: vec![
            "仅登记所选项目目录。配置、目标、待用技能和历史绑定作为离线资料保留，未验证原生正文和恢复能力。",
            "旧白名单不会生效。核对机器人所在群、应用开放范围及部署隔离。旧非话题绑定保持未分配。",
            "未启用收件。切换或退回前请停用原消费者，未核实重投和迟到首投前暂停自动执行。",
        ],
    })
}
