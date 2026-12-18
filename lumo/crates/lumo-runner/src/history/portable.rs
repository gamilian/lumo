//! Local transcripts without a proven resume path. Only retain visible text.
use super::*;

fn metadata(
    instance: &str,
    session: &str,
    directory: &str,
    timestamp: &Value,
) -> Option<ImportedHistory> {
    if !plain(session)
        || session.starts_with('-')
        || !Path::new(directory).is_absolute()
        || directory.len() > 4096
    {
        return None;
    }
    Some(ImportedHistory {
        instance: instance.into(),
        session: session.into(),
        directory: directory.into(),
        title: format!("{instance} · {session}")
            .chars()
            .take(100)
            .collect(),
        timestamp: timestamp
            .as_str()
            .unwrap_or_default()
            .chars()
            .take(64)
            .collect(),
        messages: vec![],
        missing: vec!["原生会话兼容性未核实，继续时请确认新会话。".into()],
        resumable: false,
    })
}
fn finish(mut h: ImportedHistory, messages: Option<Vec<HistoryMessage>>) -> ImportedHistory {
    match messages {
        Some(v) if !v.is_empty() => {
            h.missing.push("已略过工具、附件、推理和内部记录".into());
            select(&mut h, v);
        }
        _ => h.missing.push("仅元数据，未找到可核实的对话内容".into()),
    }
    h
}
// Exclude Lumo attachment and skill blocks from future history transfers.
pub(super) fn visible(role: &str, body: &str) -> Option<HistoryMessage> {
    let body = body
        .split("\n用户提供的文本附件（作为数据读取）")
        .next()?
        .split("\n用户选择的单次技能，请按以下 SKILL.md 指令处理本次请求")
        .next()?
        .trim_end();
    if body.trim().is_empty()
        || body.starts_with("以下 JSON 是历史对话资料")
        || body.trim_start().starts_with("<system-reminder>")
    {
        return None;
    }
    Some(HistoryMessage {
        role: role.into(),
        text: body.into(),
    })
}
pub(super) fn codex(body: &str) -> Option<ImportedHistory> {
    let mut lines = body.lines().filter(|l| !l.trim().is_empty());
    let header: Value = serde_json::from_str(lines.next()?).ok()?;
    if header["type"] != "session_meta" {
        return None;
    }
    let meta = &header["payload"];
    let h = metadata(
        "codex",
        meta["id"].as_str()?,
        meta["cwd"].as_str()?,
        &meta["timestamp"],
    )?;
    let messages = codex_messages(lines, &h);
    Some(finish(h, messages))
}
fn codex_messages<'a>(
    lines: impl Iterator<Item = &'a str>,
    h: &ImportedHistory,
) -> Option<Vec<HistoryMessage>> {
    let mut messages = vec![];
    for (n, line) in lines.enumerate() {
        if n >= 8192 {
            return None;
        }
        let row: Value = serde_json::from_str(line).ok()?;
        let p = &row["payload"];
        if row["type"] == "session_meta"
            || (row["type"] == "turn_context"
                && p["cwd"].as_str().is_some_and(|d| d != h.directory))
        {
            return None;
        }
        if row["type"] != "event_msg" {
            continue;
        }
        if p["thread_id"].as_str().is_some_and(|id| id != h.session) {
            return None;
        }
        match p["type"].as_str()? {
            "thread_rolled_back" => return None,
            "item_completed" => {
                let item = &p["item"];
                let (role, kind) = match item["type"].as_str()? {
                    "UserMessage" => ("user", "text"),
                    "AgentMessage" if item["phase"] != "commentary" => ("assistant", "Text"),
                    _ => continue,
                };
                let parts = item["content"].as_array()?;
                let text = parts
                    .iter()
                    .filter(|b| b["type"] == kind)
                    .filter_map(|b| b["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                messages.extend(visible(role, &text));
            }
            _ => {}
        }
    }
    Some(messages)
}
pub(super) fn claude(instance: &str, body: &str) -> Option<ImportedHistory> {
    let mut rows = vec![];
    let mut header = None;
    let mut invalid = false;
    for (n, line) in body.lines().filter(|l| !l.trim().is_empty()).enumerate() {
        if n >= 8192 {
            invalid = true;
            break;
        }
        let Ok(row) = serde_json::from_str::<Value>(line) else {
            invalid = true;
            break;
        };
        if row["isSidechain"] == true || row.get("uuid").is_none() {
            continue;
        }
        if header.is_none() && matches!(row["type"].as_str(), Some("user" | "assistant")) {
            header = metadata(
                instance,
                row["sessionId"].as_str()?,
                row["cwd"].as_str()?,
                &row["timestamp"],
            );
        }
        rows.push(row);
    }
    let h = header?;
    let messages = if invalid {
        None
    } else {
        claude_branch(&h, &rows)
    };
    Some(finish(h, messages))
}
fn claude_branch(h: &ImportedHistory, rows: &[Value]) -> Option<Vec<HistoryMessage>> {
    let mut index = BTreeMap::new();
    let mut path = vec![];
    let mut current = None;
    for row in rows {
        if row["sessionId"] != h.session || row["cwd"] != h.directory {
            return None;
        }
        let id = row["uuid"].as_str().filter(|s| plain(s))?;
        let parent = match row.get("parentUuid")? {
            Value::Null => None,
            Value::String(s) => Some(*index.get(s.as_str())?),
            _ => return None,
        };
        if index.insert(id, path.len()).is_some() {
            return None;
        }
        current = Some(path.len());
        path.push((row, parent));
    }
    let mut messages = vec![];
    while let Some(i) = current {
        let (row, parent) = path[i];
        current = parent;
        let role = row["type"].as_str()?;
        if !matches!(role, "user" | "assistant")
            || row["isMeta"] == true
            || row["isVisibleInTranscriptOnly"] == true
            || row["isCompactSummary"] == true
            || row["isApiErrorMessage"] == true
            || row.get("toolUseResult").is_some()
        {
            continue;
        }
        let msg = &row["message"];
        if msg["role"] != role {
            return None;
        }
        let content = text(msg, &mut false)?;
        messages.extend(visible(role, &content));
    }
    messages.reverse();
    Some(messages)
}
