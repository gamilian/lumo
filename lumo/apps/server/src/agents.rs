use crate::{App, Failure};
use anyhow::{Result, ensure};
use axum::{Json, extract::State};
use lumo_runner::{Profile, Profiles};
use std::{collections::BTreeSet, io::Read, os::unix::fs::MetadataExt, path::PathBuf};
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    id: String,
    driver: String,
    home: PathBuf,
    executable: PathBuf,
    #[serde(default)]
    args: Vec<String>,
    models: Vec<String>,
}
pub fn load(path: Option<PathBuf>) -> Result<Profiles> {
    let mut result = Profiles::new();
    let Some(path) = path else { return Ok(result) };
    ensure!(path.is_absolute(), "实例配置需使用绝对路径");
    let f = std::fs::File::from(rustix::fs::open(
        path,
        rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK,
        rustix::fs::Mode::empty(),
    )?);
    let meta = f.metadata()?;
    let uid = rustix::process::geteuid().as_raw();
    ensure!(
        meta.is_file() && meta.uid() == uid && meta.mode() & 0o077 == 0 && meta.nlink() == 1,
        "实例配置须为当前用户私有文件"
    );
    let mut raw = vec![];
    f.take(65537).read_to_end(&mut raw)?;
    ensure!(raw.len() <= 65536, "配置过大");
    let entries: Vec<Entry> =
        serde_json::from_slice(&raw).map_err(|_| anyhow::anyhow!("实例配置格式无效"))?;
    ensure!((1..=32).contains(&entries.len()), "实例数量应为 1 至 32");
    let mut homes = BTreeSet::new();
    for e in entries {
        ensure!(
            matches!(
                e.driver.as_str(),
                "claude" | "dsh" | "antigravity" | "pi" | "acp"
            ) && e.id != "codex"
                && (1..=48).contains(&e.id.len())
                && e.id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')),
            "实例标识或驱动无效"
        );
        ensure!(
            e.home.is_absolute()
                && e.executable.is_absolute()
                && !e.models.is_empty()
                && e.models.iter().all(|m| !m.trim().is_empty()
                    && m.len() <= 200
                    && !m.chars().any(char::is_control)),
            "请核对实例路径及模型"
        );
        let home = e.home.canonicalize()?;
        let meta = home.metadata()?;
        ensure!(
            meta.is_dir()
                && meta.uid() == uid
                && meta.mode() & 0o077 == 0
                && homes.insert(home.clone()),
            "请为每个实例提供独立私有目录"
        );
        let p = Profile {
            id: e.id.clone(),
            driver: e.driver,
            home,
            executable: e.executable,
            args: e.args,
            models: e.models,
        };
        ensure!(result.insert(e.id, p).is_none(), "重复的实例名称");
    }
    Ok(result)
}
pub async fn models(
    State(app): State<App>,
    crate::api::Input(q): crate::api::Input<lumo_wire::ModelQuery>,
) -> Result<Json<lumo_wire::ModelList>, Failure> {
    crate::api::verify(&app, &q.boot_id, &q.server_id, &q.epoch)?;
    if app.boot_id != q.boot_id {
        return Err(Failure::Target);
    }
    let tasks = app.tasks.clone().ok_or(Failure::Forbidden)?;
    let instance = q.instance.clone();
    let models = tokio::spawn(async move { tasks.discover_models(&instance).await })
        .await
        .map_err(|_| Failure::Internal)??;
    Ok(Json(lumo_wire::ModelList {
        instance: q.instance,
        models: models
            .into_iter()
            .map(|m| lumo_wire::DiscoveredModel {
                id: m.id,
                name: m.name,
                thinking: m.thinking,
            })
            .collect(),
    }))
}
pub async fn list(State(app): State<App>) -> Result<Json<lumo_wire::AgentList>, Failure> {
    if app.profiles.is_empty() {
        return Err(Failure::Forbidden);
    }
    Ok(Json(lumo_wire::AgentList {
        items: app
            .profiles
            .values()
            .map(|p| lumo_wire::AgentProfile {
                id: p.id.clone(),
                driver: p.driver.clone(),
                models: p.models.clone(),
            })
            .collect(),
    }))
}
