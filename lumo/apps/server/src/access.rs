use crate::{App, Failure};
use axum::{
    extract::{Request, State},
    http::{HeaderMap, Method, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use std::{
    collections::HashMap,
    io::{self, BufRead},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use uuid::Uuid;

const PAIR_TTL: Duration = Duration::from_secs(120);
const SESSION_TTL: Duration = Duration::from_secs(8 * 3600);

struct Ticket {
    code: String,
    authority: String,
    until: Instant,
}
struct Session {
    authority: String,
    csrf: String,
    until: Instant,
}
#[derive(Default)]
pub struct Access {
    ticket: Option<Ticket>,
    desktop: HashMap<String, Instant>,
    sessions: HashMap<String, Session>,
}

fn token() -> String {
    Uuid::new_v4().simple().to_string()
}
fn authority(port: u16) -> String {
    if port == 80 {
        "127.0.0.1".into()
    } else {
        format!("127.0.0.1:{port}")
    }
}
fn cookie_name(port: u16) -> String {
    format!("lumo_{port}")
}
impl Access {
    pub fn active(&self, id: &str) -> bool {
        self.sessions
            .get(id)
            .is_some_and(|s| s.until > Instant::now())
    }
    fn issue(&mut self, port: u16, now: Instant) -> String {
        let code = token();
        self.ticket = Some(Ticket {
            code: code.clone(),
            authority: authority(port),
            until: now + PAIR_TTL,
        });
        code
    }
    pub(super) fn desktop_code(&mut self) -> Option<String> {
        let now = Instant::now();
        self.desktop.retain(|_, until| *until > now);
        if self.desktop.len() >= 32 {
            return None;
        }
        let code = token();
        self.desktop.insert(code.clone(), now + PAIR_TTL);
        Some(code)
    }
    fn redeem(&mut self, host: &str, code: &str, now: Instant, port: u16) -> Option<String> {
        if host == authority(port) && self.desktop.remove(code).is_some_and(|until| until > now) {
            return Some(self.session(host, now));
        }
        let ticket = self.ticket.as_ref()?;
        if ticket.until <= now || ticket.authority != host || ticket.code != code {
            return None;
        }
        self.ticket = None;
        Some(self.session(host, now))
    }
    fn session(&mut self, host: &str, now: Instant) -> String {
        let id = token();
        self.sessions.insert(
            id.clone(),
            Session {
                authority: host.into(),
                csrf: token(),
                until: now + SESSION_TTL,
            },
        );
        id
    }
    fn allows(&mut self, host: &str, port: u16, now: Instant) -> bool {
        self.sessions.retain(|_, s| s.until > now);
        host == authority(port)
            || self
                .ticket
                .as_ref()
                .is_some_and(|t| t.authority == host && t.until > now)
            || self.sessions.values().any(|s| s.authority == host)
    }
}

// Terminal pairing stays independent of opted-in local desktop windows.
pub fn terminal(port: u16, access: Arc<Mutex<Access>>, host: std::sync::Weak<crate::Host>) {
    let runtime = tokio::runtime::Handle::current();
    std::thread::spawn(move || {
        for line in io::stdin().lock().lines().map_while(Result::ok) {
            let mut parts = line.split_whitespace();
            match (parts.next(), parts.next(), parts.next()) {
                (Some("pair"), arg, None) => {
                    let Some(p) = arg
                        .map_or(Some(port), |n| n.parse::<u16>().ok())
                        .filter(|p| *p != 0)
                    else {
                        eprintln!("请输入有效端口");
                        continue;
                    };
                    let code = access.lock().expect("access lock").issue(p, Instant::now());
                    println!("http://{}/  配对码（120 秒有效） {code}", authority(p));
                }
                (Some("replay"), None, None) => {
                    if host.upgrade().is_some_and(|app| {
                        app.replay
                            .as_ref()
                            .is_some_and(|s| s.restart(None).is_some())
                    }) {
                        println!("开始回放")
                    } else {
                        println!("回放正在进行或未启用")
                    }
                }
                (Some("link"), Some(ticket), None) => {
                    let code = runtime.block_on(async {
                        let app = host.upgrade()?;
                        app.replay.as_ref()?;
                        app.tasks
                            .as_ref()?
                            .replay_code(ticket.to_owned())
                            .await
                            .ok()
                    });
                    match code {
                        Some(code) => println!("离线单聊核对码 {code}"),
                        None => println!("请求无效或已过期"),
                    }
                }
                (Some("revoke"), None, None) => {
                    *access.lock().expect("access lock") = Access::default();
                    println!("已撤销全部工作台会话和配对码")
                }
                _ => eprintln!("可用命令 pair [浏览器端口]、revoke"),
            }
        }
    });
}

#[derive(Clone)]
pub struct Identity {
    pub id: String,
    pub csrf: String,
}
fn cookie(headers: &HeaderMap, port: u16) -> Option<&str> {
    let name = cookie_name(port);
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|s| s.to_str().ok())
        .flat_map(|s| s.split(';'))
        .filter_map(|c| c.trim().split_once('='))
        .find_map(|(k, v)| (k == name).then_some(v))
}
fn authorize(app: &App, req: &mut Request) -> Result<(), Failure> {
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .ok_or(Failure::Forbidden)?;
    let now = Instant::now();
    let mut access = app.access.lock().map_err(|_| Failure::Internal)?;
    if !access.allows(host, app.port, now) {
        return Err(Failure::Forbidden);
    }
    let write = req.method() != Method::GET && req.method() != Method::HEAD;
    let origin = req.headers().get(header::ORIGIN);
    if (write
        || matches!(
            req.uri().path(),
            "/api/v1/events" | "/api/v1/terminals/stream"
        )
        || origin.is_some())
        && origin.and_then(|v| v.to_str().ok()) != Some(&format!("http://{host}"))
    {
        return Err(Failure::Forbidden);
    }
    if !req.uri().path().starts_with("/api/") || req.uri().path() == "/api/v1/pair" {
        return Ok(());
    }
    let id = cookie(req.headers(), app.port).ok_or(Failure::Unauthorized)?;
    let session = access
        .sessions
        .get(id)
        .filter(|s| s.authority == host)
        .ok_or(Failure::Unauthorized)?;
    if write
        && req
            .headers()
            .get("x-lumo-csrf")
            .and_then(|v| v.to_str().ok())
            != Some(&session.csrf)
    {
        return Err(Failure::Forbidden);
    }
    let who = Identity {
        id: id.into(),
        csrf: session.csrf.clone(),
    };
    req.extensions_mut().insert(who);
    Ok(())
}

pub async fn gate(State(app): State<App>, mut req: Request, next: Next) -> Response {
    let mut response = match authorize(&app, &mut req) {
        Ok(()) => next.run(req).await,
        Err(e) => e.into_response(),
    };
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        // xterm builds a dynamic stylesheet for the active cell dimensions and colors.
        if app.terminals.is_some(){"default-src 'self'; style-src-elem 'self' 'unsafe-inline'; img-src 'self' blob:; frame-ancestors 'none'; base-uri 'none'; object-src 'none'"}else{"default-src 'self'; img-src 'self' blob:; frame-ancestors 'none'; base-uri 'none'; object-src 'none'"}
            .parse()
            .unwrap(),
    );
    response
}
fn session_cookie(port: u16, value: &str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    let expire = if value.is_empty() { "; Max-Age=0" } else { "" };
    headers.insert(
        header::SET_COOKIE,
        format!(
            "{}={value}; HttpOnly; SameSite=Strict; Path=/api/v1{expire}",
            cookie_name(port)
        )
        .parse()
        .expect("ASCII cookie"),
    );
    headers
}
pub async fn pair(
    State(app): State<App>,
    headers: HeaderMap,
    crate::api::Input(body): crate::api::Input<lumo_wire::Pair>,
) -> Result<HeaderMap, Failure> {
    let host = headers[header::HOST]
        .to_str()
        .map_err(|_| Failure::Forbidden)?;
    let id = app
        .access
        .lock()
        .map_err(|_| Failure::Internal)?
        .redeem(host, &body.code, Instant::now(), app.port)
        .ok_or(Failure::BadCode)?;
    Ok(session_cookie(app.port, &id))
}
pub async fn logout(
    State(app): State<App>,
    axum::Extension(who): axum::Extension<Identity>,
) -> Result<HeaderMap, Failure> {
    app.access
        .lock()
        .map_err(|_| Failure::Internal)?
        .sessions
        .remove(&who.id);
    Ok(session_cookie(app.port, ""))
}
#[test]
fn pairing_lifetime_and_browser_origin() {
    let now = Instant::now();
    let mut a = Access::default();
    let code = a.issue(8080, now);
    assert!(a.redeem(&authority(9090), &code, now, 8080).is_none());
    assert!(
        a.redeem(&authority(8080), &code, now + PAIR_TTL, 8080)
            .is_none()
    );
    let new = a.issue(8080, now);
    assert!(a.redeem(&authority(8080), &code, now, 8080).is_none());
    assert!(a.redeem(&authority(8080), &new, now, 8080).is_some());
    assert!(a.redeem(&authority(8080), &new, now, 8080).is_none());
    assert!(!a.allows(&authority(8080), 9090, now + SESSION_TTL));
}
