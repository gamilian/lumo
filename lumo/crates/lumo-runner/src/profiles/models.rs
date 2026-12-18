//! Explicit discovery, with no prompt and no persistent probe session.
use super::*;
use lumo_domain::DiscoveredModel;
use std::collections::HashSet;

impl Profile {
    pub(crate) fn compatible_model(&self, current: &str, next: &str) -> bool {
        if !self.models.iter().any(|m| m == next) {
            return false;
        }
        let provider = |s: &str| match self.driver.as_str() {
            "pi" => s
                .split_once('/')
                .filter(|(_, model)| !model.is_empty())
                .map(|(p, _)| p.to_owned()),
            "dsh" => serde_json::from_str::<[String; 2]>(s)
                .ok()
                .filter(|[_, m]| !m.is_empty())
                .map(|[p, _]| p),
            _ => None,
        };
        provider(current).is_some_and(|p| !p.is_empty() && Some(p) == provider(next))
    }
    pub(crate) async fn discover(&self, boot: &str) -> Result<Vec<DiscoveredModel>, Fault> {
        let recipient = self.recipient(boot)?;
        let tmp = tempfile::Builder::new()
            .prefix("lumo-models-")
            .tempdir()
            .map_err(|_| Fault::Storage)?;
        let cwd = tmp.path().canonicalize().map_err(|_| Fault::Storage)?;
        let mut command = self.command();
        command.current_dir(&cwd);
        match self.driver.as_str() {
            "pi" => {
                command.args([
                    "--mode",
                    "rpc",
                    "--no-session",
                    "--offline",
                    "--no-extensions",
                    "--no-skills",
                    "--no-tools",
                    "--no-prompt-templates",
                ]);
            }
            "dsh" if self.args == ["--profile", "acp"] || self.args == ["acp"] => {
                let patch = cwd.join("probe.yml");
                let overlay = json!([{"id":"session-persistence-jsonl","config":{"root":cwd.join("sessions")}},{"id":"session-projection-cache","disabled":true}]);
                std::fs::write(&patch, overlay.to_string()).map_err(|_| Fault::Storage)?;
                command
                    .env("DSH_TELEMETRY_DISABLED", "1")
                    .arg("--patch")
                    .arg(patch);
            }
            _ => return Err(Fault::Instance),
        }
        let mut rpc = Rpc::launch(&mut command).map_err(|_| Fault::Instance)?;
        let result = timeout(Duration::from_secs(15), async {
            let mut found = if self.driver == "pi" {
                pi_models(pi(&mut rpc, "models", "get_available_models", json!({})).await?)?
            } else {
                initialize(&mut rpc, Protocol::Acp1).await?;
                let opened = acp(
                    &mut rpc,
                    2,
                    "session/new",
                    json!({"cwd":cwd,"mcpServers":[]}),
                )
                .await?;
                identifier(&opened["sessionId"])?;
                acp_models(&opened)?
            };
            found.retain(|m| self.models.contains(&m.id));
            let mut seen = HashSet::new();
            ensure!(found.iter().all(|m| seen.insert(&m.id)), "duplicate model");
            Ok::<_, anyhow::Error>(found)
        })
        .await;
        if !rpc.close().await {
            let _ = tmp.keep();
            return Err(Fault::Instance);
        }
        tmp.close().map_err(|_| Fault::Storage)?;
        if self.recipient(boot)? != recipient {
            return Err(Fault::Instance);
        }
        result
            .map_err(|_| Fault::Instance)?
            .map_err(|_| Fault::Instance)
    }
}
fn field(v: &Value) -> Option<&str> {
    v.as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= 200 && !s.chars().any(char::is_control))
}
fn pi_models(data: Value) -> Result<Vec<DiscoveredModel>> {
    let models = data["models"].as_array().context("models")?;
    ensure!(models.len() <= 4096);
    let mut result = vec![];
    for m in models {
        let provider = field(&m["provider"])
            .filter(|p| !p.contains('/'))
            .context("provider")?;
        let key = field(&m["id"]).context("id")?;
        result.push(DiscoveredModel {
            id: format!("{provider}/{key}"),
            name: field(&m["name"]).unwrap_or(key).into(),
            thinking: vec![],
        });
    }
    Ok(result)
}
fn acp_models(data: &Value) -> Result<Vec<DiscoveredModel>> {
    let model = model_option(data).context("model")?;
    let current = field(&model["currentValue"]).context("current")?;
    let mut thinking = vec![];
    if let Some(option) = data["configOptions"]
        .as_array()
        .context("options")?
        .iter()
        .find(|v| v["category"] == "thought_level")
    {
        for choice in option["options"].as_array().context("choices")? {
            ensure!(thinking.len() < 32);
            thinking.push(field(&choice["value"]).context("value")?.to_owned());
        }
    }
    let mut result = vec![];
    for group in model["options"].as_array().context("groups")? {
        let items = group["options"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_else(|| std::slice::from_ref(group));
        for m in items {
            ensure!(result.len() < 4096);
            let key = field(&m["value"]).context("value")?;
            result.push(DiscoveredModel {
                id: key.into(),
                name: field(&m["name"]).unwrap_or(key).into(),
                thinking: if key == current {
                    thinking.clone()
                } else {
                    vec![]
                },
            });
        }
    }
    Ok(result)
}
