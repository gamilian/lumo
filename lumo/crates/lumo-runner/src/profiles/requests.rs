//! Only expose operations we can describe and answer without widening authority.
use super::*;
use lumo_domain::{Decision, Question, Request};
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct Requests {
    tools: BTreeMap<String, Option<String>>,
    pending: BTreeMap<String, Pending>,
    ids: BTreeSet<String>,
}
pub(super) struct Pending {
    pub id: Value,
    tool: Option<String>,
    reply: Reply,
}
enum Reply {
    Approval { allow: String, deny: String },
    Form,
}
impl Pending {
    pub fn result(&self, request: &Request, decision: &Decision) -> Result<Value> {
        match (&self.reply, decision) {
            (Reply::Approval { allow, deny }, Decision::Approval(yes)) => {
                Ok(json!({"outcome":{"outcome":"selected","optionId":if *yes{allow}else{deny}}}))
            }
            (Reply::Form, Decision::Answers(values)) if request.questions.len() == values.len() => {
                let content: BTreeMap<_, _> = request
                    .questions
                    .iter()
                    .zip(values)
                    .map(|(q, v)| (&q.id, v))
                    .collect();
                Ok(json!({"action":"accept","content":content}))
            }
            _ => bail!("答复类型不匹配"),
        }
    }
}
fn field(v: &Value, limit: usize) -> Option<&str> {
    v.as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= limit && !s.contains('\0'))
}
fn options(p: &Value) -> Option<Reply> {
    let mut ids = BTreeSet::new();
    let (mut allow, mut deny) = (None, None);
    let choices = p["options"].as_array()?;
    if choices.len() > 64 {
        return None;
    }
    for o in choices {
        let id = field(&o["optionId"], 256)?;
        if !ids.insert(id) {
            return None;
        }
        match o["kind"].as_str()? {
            "allow_once" => {
                if allow.replace(id.to_owned()).is_some() {
                    return None;
                }
            }
            "reject_once" => {
                if deny.replace(id.to_owned()).is_some() {
                    return None;
                }
            }
            _ => {}
        }
    }
    Some(Reply::Approval {
        allow: allow?,
        deny: deny?,
    })
}
fn command(v: &Value) -> Option<String> {
    let cwd = field(&v["cwd"], 4096)?;
    if !std::path::Path::new(cwd).is_absolute() {
        return None;
    }
    Some(format!(
        "工作目录 {}\n命令 {}",
        json!(cwd),
        json!(field(&v["command"], 8192)?)
    ))
}
fn tool_summary(v: &Value) -> Option<String> {
    let title = field(&v["title"], 256)?;
    let input = &v["rawInput"];
    let detail = match title.to_ascii_lowercase().as_str() {
        "write" | "edit" | "read" | "write_file" | "edit_file" | "read_file" => {
            let path = field(&input["path"], 4096).or_else(|| field(&input["file_path"], 4096))?;
            if input.get("path").is_some() && input.get("file_path").is_some() {
                return None;
            }
            format!("文件 {}（未展示文件正文）", json!(path))
        }
        "bash" | "shell" | "run_command" => command(input)?,
        _ => return None,
    };
    Some(format!("工具 {title}\n{detail}"))
}
fn form(p: &Value) -> Option<Vec<Question>> {
    if p["mode"] != "form" || p.get("requestId").is_some() {
        return None;
    }
    let schema = &p["requestedSchema"];
    let props = schema["properties"].as_object()?;
    let required = schema["required"].as_array()?;
    if schema.get("type").is_some_and(|t| t != "object")
        || !(1..=12).contains(&props.len())
        || required.len() != props.len()
    {
        return None;
    }
    let mut fields = BTreeSet::new();
    let mut result = vec![];
    for key in required {
        let id = field(key, 128)?;
        if !fields.insert(id) || id.chars().any(char::is_control) {
            return None;
        }
        let v = props.get(id)?;
        if v["type"] != "string"
            || v.as_object()?.iter().any(|(key, v)| {
                !v.is_null()
                    && !matches!(
                        key.as_str(),
                        "title" | "description" | "enum" | "type" | "_meta"
                    )
            })
        {
            return None;
        }
        let label = field(&v["title"], 256).unwrap_or(id);
        let desc = field(&v["description"], 1024).unwrap_or("");
        let options = if v["enum"].is_null() {
            vec![]
        } else {
            let values = v["enum"].as_array()?;
            if !(1..=32).contains(&values.len()) {
                return None;
            }
            values
                .iter()
                .map(|o| Some(field(o, 512)?.to_owned()))
                .collect::<Option<Vec<_>>>()?
        };
        result.push(Question {
            id: id.into(),
            text: format!("{label} ({id}) {desc}"),
            custom: options.is_empty(),
            options,
        });
    }
    Some(result)
}
impl Requests {
    // JSON-RPC responses carry only the id, so reuse is ambiguous across
    // methods and sessions on this stream, including unsupported requests.
    pub fn register(&mut self, id: &Value) -> Result<bool> {
        ensure!(
            id.is_i64() || field(id, 256).is_some(),
            "invalid request id"
        );
        let key = id.to_string();
        if self.ids.contains(&key) {
            self.pending.retain(|_, pending| pending.id != *id);
            return Ok(false);
        }
        ensure!(self.ids.len() < 128, "too many requests");
        self.ids.insert(key);
        Ok(true)
    }
    pub fn parse(
        &self,
        v: &Value,
        profile: &str,
        protocol: Protocol,
    ) -> Option<(Request, Pending)> {
        let id = &v["id"];
        let p = &v["params"];
        let (title, detail, questions, tool, reply) = match v["method"].as_str()? {
            "session/request_permission" => {
                let reply = options(p)?;
                let (detail, tool) =
                    if protocol == Protocol::Acp2 && p["subject"]["type"] == "command" {
                        let s = &p["subject"];
                        (command(s)?, field(&s["toolCallId"], 256).map(str::to_owned))
                    } else {
                        let call = if protocol == Protocol::Acp1 {
                            &p["toolCall"]
                        } else if p["subject"]["type"] == "tool_call" {
                            &p["subject"]["toolCall"]
                        } else {
                            return None;
                        };
                        let key = field(&call["toolCallId"], 256)?;
                        let detail = match self.tools.get(key) {
                            Some(saved) => {
                                let old = saved.as_ref()?;
                                if call.get("rawInput").is_some() && tool_summary(call)?.ne(old) {
                                    return None;
                                }
                                old.clone()
                            }
                            None => tool_summary(call)?,
                        };
                        (detail, Some(key.into()))
                    };
                let description = if p["description"].is_null() {
                    ""
                } else {
                    field(&p["description"], 4096)?
                };
                (
                    field(&p["title"], 256).unwrap_or("工具审批"),
                    format!("{detail}\n{description}\n仅限本次操作"),
                    vec![],
                    tool,
                    reply,
                )
            }
            "elicitation/create" if protocol == Protocol::Acp2 => (
                "回答问题",
                field(&p["message"], 4096)?.into(),
                form(p)?,
                field(&p["toolCallId"], 256).map(str::to_owned),
                Reply::Form,
            ),
            _ => return None,
        };
        if detail.len() > 16384 || serde_json::to_vec(&questions).ok()?.len() > 16384 {
            return None;
        }
        Some((
            Request::new(
                id.to_string(),
                format!("{profile} · {title}"),
                detail,
                questions,
            ),
            Pending {
                id: id.clone(),
                tool,
                reply,
            },
        ))
    }
    pub fn insert(&mut self, key: String, p: Pending) {
        self.pending.insert(key, p);
    }
    pub fn take(&mut self, key: &str) -> Option<Pending> {
        self.pending.remove(key)
    }
    pub fn observe(&mut self, v: &Value, session: &str) -> Vec<String> {
        let p = &v["params"];
        let u = &p["update"];
        let cancelled = if v["method"] == "$/cancel_request" {
            Some(&p["requestId"])
        } else {
            None
        };
        let mut changed = None;
        if v["method"] == "session/update"
            && p["sessionId"] == session
            && let Some(key) = field(&u["toolCallId"], 256)
        {
            match u["sessionUpdate"].as_str() {
                Some("tool_call") if self.tools.len() < 256 || self.tools.contains_key(key) => {
                    let summary = tool_summary(u);
                    if self.tools.insert(key.into(), summary).is_some() {
                        self.tools.insert(key.into(), None);
                        changed = Some(key)
                    }
                }
                Some("tool_call_update")
                    if u.get("rawInput").is_some()
                        || u.get("title").is_some()
                        || matches!(
                            u["status"].as_str(),
                            Some("completed" | "failed" | "cancelled")
                        ) =>
                {
                    self.tools.remove(key);
                    changed = Some(key)
                }
                _ => {}
            }
        }
        let mut expired = vec![];
        self.pending.retain(|_, req| {
            if cancelled == Some(&req.id) || changed.is_some() && changed == req.tool.as_deref() {
                expired.push(req.id.to_string());
                false
            } else {
                true
            }
        });
        expired
    }
}
