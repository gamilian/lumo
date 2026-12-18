//! Only linked in the dedicated hidden WKWebView test build.
use super::*;
use std::time::{Duration, Instant};
fn wait(w: &WebviewWindow, what: &str, expr: &str) -> Result<()> {
    let start = Instant::now();
    loop {
        let (tx, rx) = std::sync::mpsc::channel();
        w.eval_with_callback(format!("Boolean((()=>{{{expr}}})())"), move |s| {
            let _ = tx.send(s);
        })?;
        if rx.recv_timeout(Duration::from_secs(2))? == "true" {
            return Ok(());
        }
        ensure!(start.elapsed().as_secs() < 12, "timeout at {what}");
        thread::sleep(Duration::from_millis(100));
    }
}
fn check(w: &WebviewWindow) -> Result<()> {
    wait(w, "pair", "return document.querySelector('#directory')")?;
    let panel = w
        .app_handle()
        .get_webview_window("launcher")
        .context("panel")?;
    wait(
        &panel,
        "launcher",
        "return document.querySelector('#state').innerText.includes('已连接')",
    )?;
    let action = std::env::var("LUMO_PROBE").unwrap_or_default();
    if action == "connection" {
        wait(
            w,
            "connected and received",
            r#"const p=document.querySelector('[aria-label="飞书长连接"]');return p && p.innerText.includes('长连接已建立') && p.textContent.includes('桌面收件验证')"#,
        )?;
        wait(
            w,
            "stop connection",
            r#"const b=[...document.querySelectorAll('button')].find(b=>b.innerText.trim()==='停用长连接');if(b&&!b.disabled){b.click();return true}"#,
        )?;
        wait(
            w,
            "stopped",
            r#"return document.querySelector('[aria-label="飞书长连接"]').innerText.includes('已停用')"#,
        )?;
        println!("desktop connection stopped");
    } else if matches!(action.as_str(), "inbox" | "live-inbox") {
        let title = if action == "inbox" {
            "飞书离线回放"
        } else {
            "飞书长连接收件"
        };
        wait(
            w,
            "inbox",
            &format!(
                r#"const d=[...document.querySelectorAll('summary')].find(x=>x.innerText.includes('{title}'));if(d){{d.parentNode.open=true;return true}}"#
            ),
        )?;
        wait(
            w,
            "refresh replay",
            r#"const b=[...document.querySelectorAll('button')].find(x=>x.innerText.trim()==='刷新收件箱');if(b&&!b.disabled){b.click();return true}"#,
        )?;
        for label in ["核对入队", "确认原文入队"] {
            wait(
                w,
                "shared topic",
                &format!(
                    r#"const b=[...document.querySelectorAll('[aria-label="收件 om_c"] button')].find(x=>x.innerText.trim()==='{label}');if(b&&!b.disabled){{b.click();return true}}"#
                ),
            )?;
        }
        wait(
            w,
            "confirmed replay",
            "return document.body.innerText.includes('已确认入队')",
        )?;
        println!("desktop topic received");
    } else if action == "offline" {
        wait(
            w,
            "synced",
            "return document.body.innerText.includes('已同步')",
        )?;
        println!("watching host");
        wait(
            &panel,
            "offline panel",
            "return document.querySelector('#state').innerText.includes('离线') && document.querySelector('#pair').hidden && document.querySelector('#shutdown').hidden",
        )?;
        wait(
            w,
            "offline workspace",
            "return document.body.innerText.includes('上次同步')",
        )?;
    } else if action == "windows" {
        panel.eval("document.querySelector('a[href=\"/open\"]').click()")?;
        let start = Instant::now();
        let other = loop {
            if let Some(other) = w.app_handle().get_webview_window("work-1") {
                break other;
            }
            ensure!(start.elapsed().as_secs() < 8, "second window missing");
            thread::sleep(Duration::from_millis(100));
        };
        wait(
            &other,
            "second window",
            "return document.querySelector('#directory')",
        )?;
        wait(
            w,
            "logout",
            r#"const b=[...document.querySelectorAll('button')].find(b=>b.innerText.trim()==='退出登录');if(b&&!b.disabled){b.click();return true}"#,
        )?;
        wait(
            w,
            "signed out",
            "return !document.querySelector('#directory')",
        )?;
        w.close()?;
        other.eval("document.querySelector('#directory').dataset.before='true'")?;
        other.reload()?;
        wait(
            &other,
            "reload after peer logout",
            "const d=document.querySelector('#directory');return d && !d.dataset.before",
        )?;
        println!("independent windows");
    } else if action == "send" {
        wait(
            w,
            "create",
            r#"const b=[...document.querySelectorAll('button')].find(b=>b.innerText.trim()==='新建对话');if(b&&!b.disabled){b.click();return true}"#,
        )?;
        wait(
            w,
            "compose",
            r#"const p=document.querySelector('#prompt');if(p&&!p.disabled){p.value='桌面联测';p.dispatchEvent(new Event('input',{bubbles:true}));return true}"#,
        )?;
        wait(
            w,
            "submit",
            r#"const b=[...document.querySelectorAll('button')].find(b=>b.innerText.trim()==='发送任务');if(b&&!b.disabled){b.click();return true}"#,
        )?;
        wait(
            w,
            "running",
            "return document.body.innerText.includes('运行中')",
        )?;
        println!("desktop submitted");
    } else if action == "resume" {
        wait(
            w,
            "completed",
            "return document.body.innerText.includes('模拟回复 · 桌面联测')",
        )?;
        println!("desktop restored");
    } else if action == "panel" {
        panel.eval("document.querySelector('#pair').click()")?;
        wait(
            &panel,
            "pair button",
            "return !document.querySelector('#ticket').hidden",
        )?;
        panel.eval(
            "document.querySelector('details').open=true;document.querySelector('.danger').click()",
        )?;
        wait(
            &panel,
            "stop button",
            "return document.querySelector('#state').innerText.includes('试用主机已停止')",
        )?;
        println!("desktop stopped");
    }
    println!("desktop ready");
    Ok(())
}
pub(super) fn loaded(w: WebviewWindow) {
    if w.label() != "work-0" {
        return;
    }
    thread::spawn(move || match check(&w) {
        Ok(()) => w.app_handle().exit(0),
        Err(e) => {
            eprintln!("desktop-probe failed: {e}");
            w.app_handle().exit(2)
        }
    });
}
