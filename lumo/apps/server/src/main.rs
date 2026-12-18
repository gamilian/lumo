mod access;
mod agents;
mod api;
mod attachments;
mod bridge;
mod cleanups;
mod commits;
mod defaults;
mod desktop;
mod feishu;
mod files;
mod host;
mod imports;
mod pushes;
mod setup;
mod skills;
mod stages;
mod tasks;
mod terminals;
mod web;
use access::Access;
use anyhow::{Context, Result};
use api::Failure;
use axum::{
    Router,
    extract::DefaultBodyLimit,
    middleware,
    routing::{get, post},
};
use clap::Parser;
use lumo_app::Tasks;
use lumo_runner::{Codex, Driver};
use lumo_store::Store;
use std::future::IntoFuture;
use std::{
    net::Ipv4Addr,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tokio::{
    net::TcpListener,
    signal::unix::{SignalKind, signal},
    sync::watch,
    time::{Duration, timeout},
};

#[derive(Parser)]
#[command(version, about = "Lumo 本地工作台")]
struct Options {
    #[command(subcommand)]
    maintenance: Option<bridge::Maintenance>,
    /// 本机数据目录，要求当前用户独占
    #[arg(long)]
    data_dir: Option<PathBuf>,
    /// 监听 127.0.0.1。指定 0 由系统分配端口
    #[arg(long, default_value_t = 8765)]
    port: u16,
    /// 允许当前系统用户的 Lumo Desktop 通过本机专用通道配对
    #[arg(long)]
    desktop: bool,
    #[arg(long, hide=true, requires_all=["demo_agent","disable_codex"], conflicts_with_all=["terminal","desktop"])]
    desktop_managed: bool,
    #[command(flatten)]
    replay: feishu::Options,
    /// 飞书长连接组件绝对目录，启用工作台管理，默认不连接
    #[arg(long,requires="feishu_credential",conflicts_with_all=["file","desktop_managed"])]
    feishu_component: Option<PathBuf>,
    /// 主机私有应用凭据文件的绝对路径
    #[arg(long, requires = "feishu_component")]
    feishu_credential: Option<PathBuf>,
    /// 允许管理员核对新收文本并加入独立模拟队列
    #[arg(long,requires_all=["feishu_component","demo_agent","disable_codex"])]
    feishu_review: bool,
    /// 允许新收并按回信模式确认的模拟任务向飞书原消息发送文本回复
    #[arg(long, requires = "feishu_review")]
    feishu_reply: bool,
    /// 允许向原消息发送可停止任务和取消等待项的共享状态卡
    #[arg(long, requires = "feishu_reply")]
    feishu_cards: bool,
    /// 禁用 Codex 登录状态探测
    #[arg(long)]
    disable_codex: bool,
    /// 开启独立模拟进程，演示对话与停止
    #[arg(long)]
    demo_agent: bool,
    /// 允许已配对工作台打开真实交互式 Bash 终端
    #[arg(long)]
    terminal: bool,
    /// 开启 Codex App Server，允许配对用户在此主机执行任务
    #[arg(long,conflicts_with_all=["disable_codex","demo_agent"])]
    codex_agent: bool,
    /// 由主机管理员登记的独立 Agent 实例配置文件
    #[arg(long, conflicts_with = "demo_agent")]
    agents: Option<PathBuf>,
    /// 同时执行的主线任务数，等待审批的任务保留名额
    #[arg(long,default_value_t=4,value_parser=clap::value_parser!(u16).range(1..))]
    max_runs: u16,
    #[arg(long, hide = true)]
    demo_worker: bool,
}
type TaskService = Arc<Tasks<Store, Driver, lumo_runner::SystemGit, lumo_runner::SystemSetup>>;
struct Host {
    cards: bool,
    live_review: bool,
    replies: bool,
    replay: Option<feishu::Replay>,
    connection: Option<feishu::connection::Manager>,
    terminals: Option<terminals::Service>,
    transfers: tokio::sync::Semaphore,
    closing: watch::Sender<bool>,
    port: u16,
    boot_id: String,
    access: Arc<Mutex<Access>>,
    store: Arc<Store>,
    tasks: Option<TaskService>,
    codex: Option<Codex>,
    profiles: lumo_runner::Profiles,
    home: PathBuf,
    disable_codex: bool,
}
type App = Arc<Host>;
#[tokio::main]
async fn main() -> Result<()> {
    let args = Options::parse();
    if let Some(tool) = args.maintenance {
        return tool.run(args.data_dir.context("请明确指定 --data-dir")?);
    }
    if args.demo_worker {
        return Ok(lumo_runner::worker()?);
    }
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    let home = PathBuf::from(std::env::var_os("HOME").context("未设置 HOME")?);
    let root = args.data_dir.unwrap_or_else(|| host::data_root(&home));
    // Resolve a dynamic port before issuing any browser pairing codes.
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, args.port))
        .await
        .context("无法监听本机端口，请检查端口占用或指定 --port")?;
    let desktop = args.desktop || args.desktop_managed;
    anyhow::ensure!(
        !desktop || cfg!(feature = "webui"),
        "桌面接入需要内置 WebUI"
    );
    let store = Arc::new(if args.desktop_managed {
        Store::open_current(&root)?
    } else {
        Store::open(&root)?
    });
    let root = root.canonicalize()?;
    let channel = if desktop {
        Some(desktop::Channel::bind(&root, args.desktop_managed)?)
    } else {
        None
    };
    let codex = if args.codex_agent {
        host::executable().await.ok().map(|executable| Codex {
            executable,
            home: home.clone(),
        })
    } else {
        None
    };
    anyhow::ensure!(
        !args.terminal || args.demo_agent || codex.is_some() || args.agents.is_some(),
        "--terminal 需要启用任务实例"
    );
    let profiles = agents::load(args.agents)?;
    let driver = if !profiles.is_empty() {
        Some(Driver::Profiles(profiles.clone(), codex.clone()))
    } else if args.demo_agent {
        Some(Driver::Demo)
    } else {
        codex.clone().map(Driver::Codex)
    };
    let tasks = driver.map(|driver| {
        Tasks::new(
            store.clone(),
            driver,
            lumo_runner::SystemGit,
            lumo_runner::SystemSetup,
            root,
            store.boot.clone(),
            args.max_runs.into(),
        )
    });
    let port = listener.local_addr()?.port();
    let app = Arc::new(Host {
        live_review: args.feishu_review,
        replies: args.feishu_reply,
        cards: args.feishu_cards,
        connection: args
            .feishu_component
            .zip(args.feishu_credential)
            .map(|(dir, file)| feishu::connection::Manager::new(dir, file)),
        replay: args.replay.file.as_ref().map(|_| feishu::Replay::default()),
        terminals: (args.terminal && tasks.is_some()).then(terminals::Service::default),
        transfers: tokio::sync::Semaphore::new(4),
        closing: watch::channel(false).0,
        port,
        boot_id: store.boot.clone(),
        store,
        tasks,
        codex,
        profiles,
        home,
        access: Arc::default(),
        disable_codex: args.disable_codex,
    });
    let router = Router::new()
        .route("/api/v1/pair", post(access::pair))
        .route("/api/v1/logout", post(access::logout))
        .route("/api/v1/hello", get(api::hello))
        .route("/api/v1/defaults", get(defaults::get).post(defaults::save))
        .route("/api/v1/defaults/{id}", get(defaults::receipt))
        .route(
            "/api/v1/feishu-connection",
            get(feishu::connection::get).post(feishu::connection::update),
        )
        .route(
            "/api/v1/feishu-connection/{id}",
            get(feishu::connection::receipt),
        )
        .route(
            "/api/v1/feishu-inbox",
            get(feishu::live_inbox).post(feishu::live_review),
        )
        .route("/api/v1/feishu-replies", get(feishu::connection::reports))
        .route("/api/v1/feishu-inbox/{id}", get(feishu::live_receipt))
        .route("/api/v1/feishu", get(feishu::inbox).post(feishu::review))
        .route("/api/v1/feishu/{id}", get(feishu::receipt))
        .route("/api/v1/feishu-restart", post(feishu::restart))
        .route(
            "/api/v1/feishu-links",
            get(feishu::links::list).post(feishu::links::update),
        )
        .route("/api/v1/feishu-links/{id}", get(feishu::links::receipt))
        .route("/api/v1/settings", get(api::settings))
        .route("/api/v1/agents", get(agents::list))
        .route("/api/v1/agent-models", post(agents::models))
        .route("/api/v1/handoff", get(tasks::handoff))
        .route(
            "/api/v1/native-history",
            get(imports::list).post(imports::catalog),
        )
        .route("/api/v1/fork", get(tasks::fork))
        .route("/api/v1/recipient", get(api::recipient))
        .route("/api/v1/directories", get(api::directories))
        .route("/api/v1/repositories", get(api::repositories))
        .route("/api/v1/skills", post(skills::browse))
        .route("/api/v1/attachments", post(attachments::upload))
        .route("/api/v1/attachments/preview", post(attachments::preview))
        .route("/api/v1/worktrees", post(cleanups::list))
        .route("/api/v1/cleanups", post(cleanups::submit))
        .route("/api/v1/cleanups/{id}", get(cleanups::receipt))
        .route("/api/v1/files", post(files::read))
        .route("/api/v1/changes", post(files::changes))
        .route("/api/v1/pushes/preview", post(pushes::preview))
        .route("/api/v1/pushes", post(pushes::submit).get(pushes::latest))
        .route("/api/v1/pushes/{id}", get(pushes::receipt))
        .route("/api/v1/stages", post(stages::submit).get(stages::latest))
        .route("/api/v1/stages/{id}", get(stages::receipt))
        .route("/api/v1/commits/preview", post(commits::preview))
        .route(
            "/api/v1/commits",
            post(commits::submit).get(commits::latest),
        )
        .route("/api/v1/commits/{id}", get(commits::receipt))
        .route("/api/v1/setup", get(setup::get).post(setup::save))
        .route("/api/v1/setup/{id}", get(setup::receipt))
        .route("/api/v1/commands", post(api::submit))
        .route("/api/v1/receipts/{id}", get(api::receipt))
        .route("/api/v1/tasks", post(tasks::submit).get(tasks::snapshot))
        .route("/api/v1/tasks/{id}", get(tasks::receipt))
        .route("/api/v1/requests/close", post(tasks::close_request))
        .route(
            "/api/v1/terminals",
            post(terminals::open).get(terminals::latest),
        )
        .route("/api/v1/terminals/end", post(terminals::end))
        .route("/api/v1/terminals/stream", get(terminals::stream))
        .route("/api/v1/events", get(tasks::events))
        .fallback(get(web::page))
        .layer(DefaultBodyLimit::max(64 * 1024))
        .layer(middleware::from_fn_with_state(app.clone(), access::gate))
        .with_state(app.clone());
    let (stop, mut request) = tokio::sync::mpsc::channel(1);
    let replay = app
        .replay
        .as_ref()
        .map(|_| tokio::spawn(feishu::run(app.clone(), args.replay)));
    let local = channel.map(|ch| tokio::spawn(ch.serve(app.clone(), stop.clone())));
    println!("Lumo http://127.0.0.1:{port}/");
    println!(
        "在此终端输入 pair 获取配对码。转发时输入 pair 加浏览器端口，例如 pair 18765。输入 revoke 撤销所有会话。"
    );
    access::terminal(port, app.access.clone(), Arc::downgrade(&app));
    let mut closed = app.closing.subscribe();
    let server = axum::serve(listener, router)
        .with_graceful_shutdown(async move {
            let _ = closed.changed().await;
        })
        .into_future();
    tokio::pin!(server);
    let stopped = tokio::select! {
        Some(())=request.recv()=>None,
        _=interrupt.recv()=>None,
        _=terminate.recv()=>None,
        result=&mut server=>Some(result),
    };
    app.closing.send_replace(true);
    if let Some(manager) = &app.connection {
        manager.shutdown().await;
    }
    if let Some(task) = replay
        && task.await.is_err()
    {
        eprintln!("飞书回放进程异常退出");
    }
    if let Some(task) = local
        && task.await.is_err()
    {
        eprintln!("本机启动通道异常退出");
    }
    let drain = async {
        if let Some(tasks) = &app.tasks {
            timeout(Duration::from_secs(25), tasks.shutdown())
                .await
                .context("执行器收尾超时，请重启后核实未决操作")??;
        }
        Ok::<(), anyhow::Error>(())
    };
    let http = async {
        if let Some(result) = stopped {
            result?;
        } else {
            timeout(Duration::from_secs(5), &mut server)
                .await
                .context("等待 HTTP 连接关闭超时")??;
        }
        Ok::<(), anyhow::Error>(())
    };
    let (workers, listener) = tokio::join!(drain, http);
    if let Some(terminals) = &app.terminals {
        terminals.drain().await?;
    }
    let store = app.store.clone();
    tokio::task::spawn_blocking(move || store.close()).await??;
    workers?;
    listener
}
