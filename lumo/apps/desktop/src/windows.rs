use crate::launch::Launch;
use anyhow::{Context, Result, ensure};
use lumo_wire::DesktopHost;
use std::{
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
};
use tauri::{
    AppHandle, Manager, RunEvent, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent,
    menu::{Menu, MenuItemBuilder, SubmenuBuilder},
    webview::{NewWindowResponse, PageLoadEvent},
};

struct Controller {
    launch: Launch,
    current: Mutex<Option<DesktopHost>>,
    busy: AtomicBool,
    windows: AtomicUsize,
}
#[derive(Clone, Copy)]
enum Action {
    Open,
    Pair,
    Stop,
}
fn present(w: &WebviewWindow) {
    if !cfg!(feature = "desktop-probe") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}
fn status(w: &WebviewWindow, title: &str, detail: &str, connected: bool, stop: bool) {
    let data = serde_json::json!([title, detail, connected, stop]);
    let _ = w.eval(format!("window.renderHost(...{data})"));
}
fn workbench(app: &AppHandle, host: &DesktopHost, code: &str) -> Result<()> {
    let index = app
        .state::<Controller>()
        .windows
        .fetch_add(1, Ordering::Relaxed);
    let url = tauri::Url::parse(&format!("http://127.0.0.1:{}/", host.port))?;
    let target = serde_json::json!({"serverId":host.server_id,"epoch":host.epoch,"bootId":host.boot_id,"mode":host.mode,"terminal":host.terminal});
    let expected = url.clone();
    let ticket = Mutex::new(Some(serde_json::to_string(code)?));
    let window = WebviewWindowBuilder::new(
        app,
        format!("work-{index}"),
        WebviewUrl::External(url.clone()),
    )
    .title(format!("Lumo · {} · {}", mode(host), host.port))
    .inner_size(1150., 820.)
    .min_inner_size(480., 480.)
    .visible(false)
    .incognito(true)
    .devtools(false)
    .disable_drag_drop_handler()
    .on_navigation(move |dest| *dest == expected)
    .on_new_window(|_, _| NewWindowResponse::Deny)
    .on_download(|_, _| false)
    .initialization_script(format!(
        "Object.defineProperty(window,'__lumoDesktop',{{value:Object.freeze({target})}})"
    ))
    .on_page_load(move |w, page| {
        if page.event() == PageLoadEvent::Finished
            && page.url() == &url
            && let Some(code) = ticket.lock().ok().and_then(|mut v| v.take())
        {
            let _ = w.eval(format!(
                "window.dispatchEvent(new CustomEvent('lumo-pair',{{detail:{code}}}))"
            ));
            #[cfg(feature = "desktop-probe")]
            probe::loaded(w);
        }
    })
    .build()?;
    present(&window);
    Ok(())
}
fn mode(h: &DesktopHost) -> &'static str {
    match h.mode.as_str() {
        "instances" => "多 Agent",
        "codex" => "Codex",
        "demo" => "模拟 Agent",
        _ => "仅设置",
    }
}
fn monitor(panel: WebviewWindow) {
    let state = panel.app_handle().state::<Controller>();
    loop {
        thread::sleep(std::time::Duration::from_secs(2));
        let Some(boot) = state
            .current
            .lock()
            .ok()
            .and_then(|h| h.as_ref().map(|h| h.boot_id.clone()))
        else {
            continue;
        };
        let observed = state.launch.host(false);
        if let Ok(mut current) = state.current.lock()
            && !state.busy.load(Ordering::Acquire)
            && let Some(h) = current.as_ref()
            && h.boot_id == boot
            && observed.as_ref().ok() != Some(h)
        {
            *current = None;
            drop(current);
            status(
                &panel,
                "本机服务离线或已更换",
                "请核对主机状态，重新打开工作台。旧窗口中的草稿请先另行保存。",
                false,
                false,
            );
        }
    }
}
fn perform(app: &AppHandle, panel: &WebviewWindow, action: Action) -> Result<()> {
    let state = app.state::<Controller>();
    let launch = &state.launch;
    let current = || {
        state
            .current
            .lock()
            .map_err(|_| anyhow::anyhow!("本机连接状态不可用"))
    };
    if matches!(action, Action::Stop) {
        let boot = current()?
            .as_ref()
            .context("请先连接试用主机")?
            .boot_id
            .clone();
        launch.stop(&boot)?;
        *current()? = None;
        status(
            panel,
            "已请求停机",
            "主机正在结束运行和保存记录。请稍后再连接。",
            false,
            false,
        );
        if launch.wait_stopped() {
            status(
                panel,
                "试用主机已停止",
                "数据目录已解除占用。打开工作台可重新启动。",
                false,
                false,
            );
        } else {
            status(
                panel,
                "无法确认停机完成",
                "请核对数据目录的占用情况。",
                false,
                false,
            );
        }
        return Ok(());
    }
    if matches!(action, Action::Open) {
        status(
            panel,
            "正在核对本机服务…",
            "若主机正在启动，工作台会等待就绪。",
            false,
            false,
        );
        *current()? = Some(launch.discover()?);
    }
    let mut host = launch.host(true)?;
    let code = host.code.take().context("配对暂不可用")?;
    let verified = current()?.as_ref().is_some_and(|h| {
        h.boot_id == host.boot_id
            && h.port == host.port
            && h.server_id == host.server_id
            && h.epoch == host.epoch
            && h.mode == host.mode
            && h.terminal == host.terminal
    });
    ensure!(verified, "主机已更换，请重新连接");
    if matches!(action, Action::Pair) {
        panel.eval(format!(
            "window.showTicket({})",
            serde_json::to_string(&code)?
        ))?;
    } else {
        let detail = format!(
            "http://127.0.0.1:{}/ · {}{}\n服务标识 {}\n数据目录 {}",
            host.port,
            mode(&host),
            if host.terminal {
                " · 已启用真实终端"
            } else {
                ""
            },
            host.server_id,
            launch.root.display()
        );
        workbench(app, &host, &code)?;
        status(
            panel,
            "已连接本机服务",
            &detail,
            true,
            launch.start && host.managed,
        );
    }
    Ok(())
}
fn dispatch(app: &AppHandle, action: Action) {
    let Some(panel) = app.get_webview_window("launcher") else {
        return;
    };
    let controller = app.state::<Controller>();
    if controller.busy.swap(true, Ordering::AcqRel) {
        return;
    }
    let app = app.clone();
    thread::spawn(move || {
        if let Err(e) = perform(&app, &panel, action) {
            status(&panel, "连接未完成", &e.to_string(), false, false);
            present(&panel);
            #[cfg(feature = "desktop-probe")]
            {
                eprintln!("desktop error: {e}");
                app.exit(1);
            }
        }
        app.state::<Controller>()
            .busy
            .store(false, Ordering::Release);
    });
}
fn panel(app: &AppHandle) -> tauri::Result<()> {
    let handle = app.clone();
    let w = WebviewWindowBuilder::new(app, "launcher", WebviewUrl::App("index.html".into()))
        .inner_size(560., 590.)
        .min_inner_size(430., 480.)
        .title("Lumo · 本机服务")
        .incognito(true)
        .devtools(false)
        .visible(!cfg!(feature = "desktop-probe"))
        .on_navigation(move |dest| {
            if dest.scheme() != "tauri" || dest.host_str() != Some("localhost") {
                return false;
            }
            match dest.path() {
                "" | "/" => return true,
                "/open" => dispatch(&handle, Action::Open),
                "/pair" => dispatch(&handle, Action::Pair),
                "/stop" => dispatch(&handle, Action::Stop),
                _ => {}
            }
            false
        })
        .on_new_window(|_, _| NewWindowResponse::Deny)
        .on_download(|_, _| false)
        .on_page_load(|w, p| {
            if p.event() == PageLoadEvent::Finished {
                dispatch(w.app_handle(), Action::Open)
            }
        })
        .build()?;
    let observer = w.clone();
    thread::spawn(move || monitor(observer));
    let panel = w.clone();
    w.on_window_event(move |event| {
        if let WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            let _ = panel.hide();
        }
    });
    Ok(())
}
pub fn run() -> Result<()> {
    let launch = Launch::options()?;
    let app = tauri::Builder::default()
        .manage(Controller {
            launch,
            current: Mutex::default(),
            busy: AtomicBool::new(false),
            windows: AtomicUsize::new(0),
        })
        .menu(|app| {
            let menu = Menu::default(app)?;
            let new = MenuItemBuilder::with_id("new-work", "新建工作台窗口")
                .accelerator("Cmd+N")
                .build(app)?;
            let actions = SubmenuBuilder::new(app, "工作台")
                .item(&new)
                .text("host", "本机服务与配对")
                .build()?;
            menu.insert(&actions, 1)?;
            Ok(menu)
        })
        .on_menu_event(|app, event| match event.id().as_ref() {
            "new-work" => dispatch(app, Action::Open),
            "host" => {
                if let Some(w) = app.get_webview_window("launcher") {
                    present(&w)
                }
            }
            _ => {}
        })
        .setup(|app| {
            panel(app.handle())?;
            Ok(())
        })
        .build(tauri::generate_context!())?;
    app.run(|app, event| {
        if let RunEvent::Reopen {
            has_visible_windows: false,
            ..
        } = event
            && let Some(w) = app.get_webview_window("launcher")
        {
            present(&w)
        }
    });
    Ok(())
}
#[cfg(feature = "desktop-probe")]
mod probe;
