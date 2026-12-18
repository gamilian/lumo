//! A button refers to an immutable view. Only the Server resolves the position
//! back to a queue item or a running attempt. No task input leaves this module.
use super::*;
use serde::Serialize;
use uuid::Uuid;

pub(super) fn migrate(db: &Connection) -> anyhow::Result<()> {
    const SQL: &str = include_str!("../../migrations/025.sql");
    let hash = format!("{:x}", Sha256::digest(SQL));
    if db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? == 24 {
        db.execute_batch(SQL)?;
        db.execute("UPDATE task_meta SET cards_hash=?", [&hash])?;
    }
    let saved: String = db.query_row("SELECT cards_hash FROM task_meta", [], |r| r.get(0))?;
    anyhow::ensure!(hash == saved, "飞书任务卡迁移校验失败");
    crate::replies::interrupt(db)?;
    Ok(())
}
const SCOPE:&str=" FROM feishu_cards k JOIN feishu_pending i USING(seq)
 JOIN feishu_received r USING(seq) JOIN feishu_scopes s ON s.scope=i.scope AND s.thread_id=k.thread_id
 JOIN feishu_connection c ON c.app=i.app AND c.tenant=i.tenant AND c.bot=i.bot
 JOIN threads t ON t.id=k.thread_id
 WHERE c.generation=?1 AND c.cards=1 AND c.replies=1 AND c.review=1
 AND i.card_allowed=1 AND i.reply_admitted=1 AND t.project IS NULL AND t.codex IS NULL";
const PAGE: usize = 5;
pub struct CardCheck {
    pub id: String,
    pub event: FeishuText,
    pub remote: Option<String>,
}
#[derive(Serialize)]
pub struct CardWrite {
    pub revision: String,
    pub title: String,
    pub lines: Vec<String>,
    pub buttons: Vec<String>,
    pub remote: Option<String>,
}
struct Card {
    id: String,
    thread: ThreadId,
    origin: FeishuText,
    source: String,
    remote: Option<String>,
    page: usize,
    version: i64,
    boundary: i64,
}
fn load(db: &Connection, generation: &str, filter: &str, key: &str) -> Db<Card> {
    let query = format!(
        "SELECT k.id,k.thread_id,r.event,i.request_id,k.remote,k.page,t.version,t.boundary{SCOPE} AND {filter}"
    );
    let mut stmt = db.prepare(&query)?;
    let mut rows = stmt.query(params![generation, key])?;
    let r = rows.next()?.ok_or(Fault::Stale)?;
    Ok(Card {
        id: r.get(0)?,
        thread: ThreadId(r.get(1)?),
        origin: decode(&r.get::<_, String>(2)?)?,
        source: r.get(3)?,
        remote: r.get(4)?,
        page: r.get::<_, u32>(5)? as usize,
        version: r.get(6)?,
        boundary: r.get(7)?,
    })
}
#[derive(Serialize)]
enum Button {
    Stop(RunId, String),
    Remove(Selection),
    Page(usize),
}
struct View {
    write: CardWrite,
    actions: Vec<Button>,
    digest: String,
    done: bool,
}
impl Card {
    fn view(&self, db: &Connection) -> Db<View> {
        let q = control::load(db, &self.thread)?;
        let run:Option<Run>=db.query_row("SELECT state FROM runs WHERE thread_id=? AND json_extract(state,'$.source')=? ORDER BY seq DESC LIMIT 1",params![self.thread.0,self.source],|r|r.get::<_,String>(0)).optional()?.as_deref().map(decode).transpose()?;
        let mut buttons = vec![];
        let mut actions = vec![];
        let mut add = |label: String, button| {
            buttons.push(label);
            actions.push(button)
        };
        let position = q.items.iter().position(|i| i.id == self.source);
        let active = run.as_ref().is_some_and(|r| r.phase.active());
        let done = !active && position.is_none();
        let title = if !active && let Some(i) = position {
            format!("等待执行 · 第 {} 项", i + 1)
        } else if let Some(r) = &run {
            if active && r.phase != Phase::Stopping && r.terminal.is_none() {
                add(
                    "停止本次任务".into(),
                    Button::Stop(r.id.clone(), r.target().into()),
                );
            }
            match r.phase {
                Phase::Running => "正在执行",
                Phase::Stopping => "正在停止",
                Phase::Completed => "任务已完成",
                Phase::Stopped => "已停止",
                Phase::Failed => "任务失败，请在工作台查看",
                Phase::Unknown => "结果待核实",
                Phase::Interrupted => "任务中断",
                _ => "正在准备",
            }
            .into()
        } else {
            "等待项已移除".into()
        };
        let mut lines = vec![
            if self.origin.topic.is_some() {
                "共享话题 · 参与者可操作"
            } else if self.origin.group {
                "群内个人 · 仅原发送者可操作"
            } else {
                "单聊 · 仅原发送者可操作"
            }
            .to_owned(),
        ];
        if !done {
            let count = q.items.len();
            let paused = match q.paused.as_deref() {
                None => "自动排队",
                Some("手动暂停") => "手动暂停",
                Some("主机已重启") => "重启后暂停",
                Some("已请求停止" | "任务已停止") => "停止后暂停",
                Some(_) => "暂停，请在工作台核实",
            };
            lines.push(format!("队列 · {paused} · {count} 项"));
            let page = self.page.min(count.saturating_sub(1) / PAGE);
            for (index, item) in q.items.iter().enumerate().skip(page * PAGE).take(PAGE) {
                let number = index + 1;
                let label = if item.frozen {
                    "已锁定"
                } else {
                    "等待中"
                };
                let who = if item.id == self.source {
                    "本条发送者"
                } else {
                    "参与者"
                };
                // Request IDs can be supplied by clients. Never display their text.
                let reference = format!("{:x}", Sha256::digest(json(&(&self.thread, &item.id))?));
                lines.push(format!(
                    "{number}. 来源 #{} · {who} · {label}",
                    &reference[..8]
                ));
                if !item.frozen {
                    add(
                        format!("取消第 {number} 项"),
                        Button::Remove(Selection {
                            id: item.id.clone(),
                            version: item.version,
                            queue: q.version,
                        }),
                    );
                }
            }
            if page > 0 {
                add("上一页".into(), Button::Page(page - 1));
            }
            if (page + 1) * PAGE < count {
                add("下一页".into(), Button::Page(page + 1));
            }
        }
        let digest = format!(
            "{:x}",
            Sha256::digest(json(&(
                &self.id,
                self.version,
                self.boundary,
                q.version,
                &actions,
                &title,
                &lines
            ))?)
        );
        Ok(View {
            write: CardWrite {
                revision: Uuid::new_v4().to_string(),
                title,
                lines,
                buttons,
                remote: self.remote.clone(),
            },
            actions,
            digest,
            done,
        })
    }
}
impl Store {
    pub async fn next_card(&self, generation: String) -> Db<Option<CardCheck>> {
        self.call(move|db| {
            let query=format!("SELECT k.id,r.event,k.remote{SCOPE} AND (k.state='pending' OR (k.state='active' AND (k.modified=0 OR k.generation<>?1))) ORDER BY k.seq LIMIT 1");
            let mut stmt=db.prepare(&query)?;
            let mut rows=stmt.query([generation])?;
            rows.next()?.map(|r| Ok(CardCheck{id:r.get(0)?,event:decode(&r.get::<_,String>(1)?)?,remote:r.get(2)?})).transpose()
        }).await
    }
    pub async fn mark_card(
        &self,
        generation: String,
        id: String,
        valid: bool,
    ) -> Db<Option<CardWrite>> {
        let ready = self.ready_connection.clone();
        self.call(move|db| {
            let tx=db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if ready.borrow().as_ref()!=Some(&generation){return Err(Fault::Stale.into())}
            let card=load(&tx,&generation,"k.id=?2 AND k.state IN ('pending','active')",&id)?;
            if !valid {
                tx.execute("UPDATE feishu_cards SET state='blocked' WHERE id=?",[id])?;
                tx.commit()?;return Ok(None)
            }
            let view=card.view(&tx)?;
            tx.execute("UPDATE feishu_cards SET state='sending',generation=?,revision=?,snapshot=?,modified=1,terminal=? WHERE id=?",params![generation,view.write.revision,view.digest,view.done,id])?;
            tx.commit()?;Ok(Some(view.write))
        }).await
    }
    pub async fn finish_card(
        &self,
        generation: String,
        id: String,
        state: String,
        remote: Option<String>,
    ) -> Db<()> {
        if !matches!(state.as_str(), "sent" | "unknown" | "rejected")
            || (state == "sent") != remote.is_some()
        {
            return Err(Fault::Invalid.into());
        }
        self.call(move|db|{
            let changed=db.execute("UPDATE feishu_cards SET state=CASE WHEN ?1!='sent' THEN ?1 WHEN terminal THEN 'closed' ELSE 'active' END,remote=coalesce(remote,?2)
                WHERE id=?3 AND generation=?4 AND state='sending' AND (?2 IS NULL OR remote IS NULL OR remote=?2)
                AND EXISTS(SELECT 1 FROM feishu_connection WHERE generation=?4 AND cards=1)",params![state,remote,id,generation])?;
            if changed!=1{return Err(Fault::Stale.into())} Ok(())
        }).await
    }
}
pub(super) fn click(
    db: &mut Connection,
    generation: &str,
    click: CardClick,
    boot: &str,
    changes: &watch::Sender<i64>,
    ready: &watch::Sender<Option<String>>,
) -> Db<Option<RunId>> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if ready.borrow().as_deref() != Some(generation) {
        return Err(Fault::Stale.into());
    }
    let digest = format!("{:x}", Sha256::digest(json(&click)?));
    let saved:Option<String>=tx.query_row("SELECT digest FROM feishu_clicks JOIN feishu_connection USING(app,tenant) WHERE generation=? AND event=?",params![generation,click.event],|r|r.get(0)).optional()?;
    if let Some(old) = saved {
        return if old == digest {
            Ok(None)
        } else {
            Err(Fault::Stale.into())
        };
    }
    let card = load(
        &tx,
        generation,
        "k.state='active' AND k.generation=?1 AND k.revision=?2",
        &click.revision,
    )?;
    let e = &card.origin;
    if card.remote.as_ref() != Some(&click.message)
        || e.chat != click.chat
        || (e.topic.is_none() && e.actor != click.actor)
    {
        return Err(Fault::Stale.into());
    }
    let view = card.view(&tx)?;
    let saved: String = tx.query_row(
        "SELECT snapshot FROM feishu_cards WHERE id=?",
        [&card.id],
        |r| r.get(0),
    )?;
    if view.digest != saved {
        return Err(Fault::Stale.into());
    }
    let action = view
        .actions
        .into_iter()
        .nth(click.button as usize)
        .ok_or(Fault::Stale)?;
    let (kind, intent) = match action {
        Button::Page(page) => {
            tx.execute(
                "UPDATE feishu_cards SET page=?,modified=0,revision=NULL WHERE id=?",
                params![u32::try_from(page).map_err(|_| Fault::Invalid)?, card.id],
            )?;
            ("page", None)
        }
        Button::Remove(sel) => (
            "remove",
            Some(control::Intent::Control(Operation::Change(
                sel,
                Change::Remove,
            ))),
        ),
        Button::Stop(run, target) => (
            "stop",
            Some(control::Intent::Stop(card.version, run, target)),
        ),
    };
    let mut stop = None;
    if let Some(intent) = intent {
        let accepted = control::apply(
            &tx,
            card.thread,
            card.boundary,
            &Uuid::new_v4().to_string(),
            boot,
            false,
            intent,
        )?;
        if accepted.work.is_some() {
            return Err(Fault::Stale.into());
        }
        stop = accepted.receipt.run;
    }
    tx.execute(
        "INSERT INTO feishu_clicks VALUES(?,?,?,?,?,?,?)",
        params![
            e.app_id,
            e.tenant,
            click.event,
            digest,
            card.id,
            click.actor,
            kind
        ],
    )?;
    let next = cursor(&tx)?;
    tx.commit()?;
    changes.send_if_modified(|v| {
        if *v < next {
            *v = next;
            true
        } else {
            false
        }
    });
    Ok(stop)
}
