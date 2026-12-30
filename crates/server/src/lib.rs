// 蜂鸟（Hummingbird）库入口：导出服务装配、统一路由 dispatch 与优雅退出循环。
// 同步技术栈：tiny_http + std 线程 + 最多 1 条 Condvar 单定时线程，无 async 运行时（设计 §2）。

pub mod api_admin;
pub mod api_auth;
pub mod auth;
pub mod channels;
pub mod config;
pub mod db;
pub mod delivery;
pub mod heartbeat;
pub mod http;
pub mod metrics;
pub mod noise;
pub mod push;
pub mod push_log;
pub mod queue;
pub mod retry;
pub mod scheduler;
pub mod task;
pub mod tmpl;

use crate::api_auth::{err, into_response};
use crate::config::Config;
use crate::db::Db;
use crate::http::ReqCtx;
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use tiny_http::{Request, Response};

/// 统一装箱响应类型：支持普通内存 JSON 与 O(1) 堆内存的文件流式响应
pub type ResponseBox = Response<Box<dyn std::io::Read + Send>>;

pub fn box_resp<R: std::io::Read + Send + 'static>(resp: Response<R>) -> ResponseBox {
    let status = resp.status_code();
    let headers = resp.headers().to_vec();
    let len = resp.data_length();
    Response::new(status, headers, Box::new(resp.into_reader()), len, None)
}

/// 在途请求/投递计数器：兼顾并发硬上限与优雅退出收口
#[derive(Default)]
pub struct InflightTracker {
    count: Mutex<usize>,
    zero: Condvar,
}

pub struct InflightGuard<'a>(&'a InflightTracker);
pub struct OwnedInflightGuard(Arc<InflightTracker>);

impl InflightTracker {
    pub fn enter(&self) -> InflightGuard<'_> {
        let mut n = self.count.lock().unwrap();
        *n += 1;
        InflightGuard(self)
    }

    /// 原子占位（用于 accept 主线程并发护栏）：达到 limit 立即返回 None，不派生线程
    pub fn try_enter(self: &Arc<Self>, limit: usize) -> Option<OwnedInflightGuard> {
        let mut n = self.count.lock().unwrap();
        if *n >= limit {
            return None;
        }
        *n += 1;
        Some(OwnedInflightGuard(Arc::clone(self)))
    }

    pub fn active(&self) -> usize {
        *self.count.lock().unwrap()
    }

    pub fn wait_idle(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut n = self.count.lock().unwrap();
        while *n > 0 {
            let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            let (guard, res) = self.zero.wait_timeout(n, rem).unwrap();
            n = guard;
            if res.timed_out() && *n > 0 {
                return false;
            }
        }
        true
    }
}

impl Drop for InflightGuard<'_> {
    fn drop(&mut self) {
        let mut n = self.0.count.lock().unwrap();
        *n = n.saturating_sub(1);
        if *n == 0 {
            self.0.zero.notify_all();
        }
    }
}

impl Drop for OwnedInflightGuard {
    fn drop(&mut self) {
        let mut n = self.0.count.lock().unwrap();
        *n = n.saturating_sub(1);
        if *n == 0 {
            self.0.zero.notify_all();
        }
    }
}

pub struct AppState {
    pub db: Db,
    pub lockout: auth::Lockout,
    pub cfg: Config,
    pub sender: Arc<dyn delivery::ChannelSender>,
    pub dedup: noise::DedupCache,
    pub rate_limiter: delivery::ChannelRateLimiter,
    pub scheduler: Arc<scheduler::SchedulerControl>,
    pub drain_inflight: AtomicBool,
    pub inflight: Arc<InflightTracker>,
    pub started_at: Instant,
    pub metrics_token: Option<String>,
}

impl AppState {
    pub fn new(db: Db, cfg: Config, sender: Arc<dyn delivery::ChannelSender>) -> Arc<Self> {
        let metrics_token = cfg.metrics_token.clone();
        Arc::new(Self {
            db,
            lockout: auth::Lockout::default(),
            cfg,
            sender,
            dedup: noise::DedupCache::new(),
            rate_limiter: delivery::ChannelRateLimiter::new(),
            scheduler: Arc::new(scheduler::SchedulerControl::new()),
            drain_inflight: AtomicBool::new(false),
            inflight: Arc::new(InflightTracker::default()),
            started_at: Instant::now(),
            metrics_token,
        })
    }
}

/// 前端构建产物内嵌进二进制（交付物 = 单个可执行文件，设计 §10）
#[derive(rust_embed::RustEmbed)]
#[folder = "../../web/dist"]
struct WebAssets;

pub fn run_cli() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    match std::env::args().nth(1).as_deref() {
        None => serve(),
        Some("reset-password") => reset_password(),
        Some(other) => {
            eprintln!("unknown subcommand: {other}\n\n用法:\n  hummingbird                 # 前台启动服务\n  hummingbird reset-password  # 重置 admin 密码");
            std::process::exit(2);
        }
    }
}

fn serve() {
    let cfg = Config::from_env();
    let state = AppState::new(
        db::init(&cfg.db_path),
        cfg.clone(),
        Arc::new(delivery::RealChannelSender),
    );
    let server = Arc::new(tiny_http::Server::http(&cfg.bind_addr).expect("bind listen addr"));
    let shutdown = Arc::new(AtomicBool::new(false));
    let shutdown_sig = Arc::clone(&shutdown);
    let server_sig = Arc::clone(&server);
    let sched_sig = Arc::clone(&state.scheduler);
    let _ = ctrlc::set_handler(move || {
        log::info!("shutdown signal received, draining inflight work...");
        shutdown_sig.store(true, Ordering::SeqCst);
        sched_sig.stop();
        server_sig.unblock();
    });
    log::info!("hummingbird listening on http://{}", cfg.bind_addr);
    serve_listener(server, state, shutdown, Duration::from_secs(30));
    log::info!("hummingbird stopped cleanly");
}

/// 启动唯一单定时线程：周期执行队列 drain、心跳失联扫描、日志/会话/内存去重清扫
pub fn spawn_scheduler(state: Arc<AppState>, max_wait: Duration) -> scheduler::SchedulerHandle {
    let ctrl = Arc::clone(&state.scheduler);
    let last_housekeep = Mutex::new(Instant::now() - Duration::from_secs(3600));
    scheduler::spawn(ctrl, max_wait, move || {
        queue::drain(&state);
        heartbeat::scan_overdue(&state);
        let should_clean = {
            let mut last = last_housekeep.lock().unwrap();
            if last.elapsed() >= Duration::from_secs(3600) {
                *last = Instant::now();
                true
            } else {
                false
            }
        };
        if should_clean {
            push_log::maybe_cleanup(&state.db);
            let sessions = state.db.prune_expired_sessions();
            let dedups = state.dedup.prune_expired();
            let lockouts = state.lockout.prune_expired();
            if sessions > 0 || dedups > 0 || lockouts > 0 {
                log::info!(
                    "scheduler housekeep: pruned {sessions} sessions, {dedups} dedup keys, {lockouts} lockouts"
                );
            }
        }
        queue::next_due_wait(&state.db, max_wait)
    })
}

/// 监听主循环（供生产与跨平台 HTTP 集成测试复用）
pub fn serve_listener(
    server: Arc<tiny_http::Server>,
    state: Arc<AppState>,
    shutdown: Arc<AtomicBool>,
    scheduler_max_wait: Duration,
) {
    let sched_handle = spawn_scheduler(Arc::clone(&state), scheduler_max_wait);
    for request in server.incoming_requests() {
        if shutdown.load(Ordering::SeqCst) {
            break;
        }
        // 并发护栏：超限直接在 accept 主线程快返 503，不继续派生处理线程
        let Some(guard) = state.inflight.try_enter(state.cfg.max_concurrency) else {
            let _ = request.respond(into_response(err(503, "server busy")));
            continue;
        };
        let st = Arc::clone(&state);
        std::thread::spawn(move || {
            let _guard = guard;
            route(request, st);
        });
    }
    sched_handle.stop_and_join();
    if !state.inflight.wait_idle(Duration::from_secs(10)) {
        log::warn!("shutdown timed out with {} inflight tasks", state.inflight.active());
    }
}

/// 防爆破的 admin 密码重置（设计 §10）：新随机密码打印到 stdout，旧密码即刻失效
fn reset_password() {
    let cfg = Config::from_env();
    let db = db::init(&cfg.db_path);
    let password = auth::gen_random_string(16);
    let hash = auth::hash_password(&password);
    let n = db.with_conn(|conn| {
        let updated = conn
            .execute(
                "UPDATE users SET password_hash = ?1, must_change_password = 1 WHERE username = 'admin'",
                [&hash],
            )
            .expect("reset admin password");
        if updated > 0 {
            conn.execute("DELETE FROM sessions", [])
                .expect("purge sessions on password reset");
        }
        updated
    });
    if n == 0 {
        eprintln!("no admin user found; run serve once to bootstrap");
        std::process::exit(1);
    }
    println!("admin password reset to: {password}");
}

fn route(mut request: Request, state: Arc<AppState>) {
    let ctx = http::take_ctx(&mut request, state.cfg.trust_proxy);
    let method = ctx.method.clone();
    let path = ctx.path.clone();
    let started = Instant::now();
    let resp = dispatch(ctx, &state);
    log::info!(
        "{} {} -> {:?} ({}ms)",
        method,
        path,
        resp.status_code(),
        started.elapsed().as_millis()
    );
    let _ = request.respond(resp);
}

/// 路径形如 /api/channels/12/test → 提取 (资源 id, 尾部动作)；动作可空
fn path_id_action<'a>(path: &'a str, prefix: &str) -> Option<(i64, &'a str)> {
    let rest = path.strip_prefix(prefix)?;
    match rest.split_once('/') {
        Some((id, action)) => Some((id.parse().ok()?, action)),
        None => Some((rest.parse().ok()?, "")),
    }
}

/// 集中路由总入口：体校验 → 公开端点 → 任务/心跳令牌端点 → 会话+CSRF 守卫的管理 API → 内嵌静态前端
pub fn dispatch(ctx: ReqCtx, state: &Arc<AppState>) -> ResponseBox {
    let ReqCtx { method, path, .. } = &ctx;
    let m = method.as_str();

    // ---- 0. 请求体上限与 JSON 语法显式拦截（豁免空体与 /hb/*） ----
    if !path.starts_with("/hb/") {
        if ctx.body_state == http::BodyState::TooLarge {
            return box_resp(into_response(err(413, "payload too large")));
        }
        if (path.starts_with("/api/") || (m == "POST" && path.starts_with("/push/")))
            && ctx.body_state == http::BodyState::InvalidJson
        {
            return box_resp(into_response(err(400, "invalid json body")));
        }
    }

    // ---- 1. 公开端点 ----
    match (m, path.as_str()) {
        ("GET", "/api/health") => return box_resp(into_response((200, json!({"status": "ok"}), None))),
        ("GET", "/api/site") => return box_resp(into_response(api_admin::site_public_get(state))),
        ("GET", "/metrics") => return box_resp(metrics::handle(state, &ctx)),
        ("POST", "/api/auth/login") => return box_resp(into_response(api_auth::login(state, &ctx))),
        ("POST", "/api/auth/logout") => return box_resp(into_response(api_auth::logout(state, &ctx))),
        _ => {}
    }

    // ---- 2. 外部推送与心跳上报端点（令牌认证，不校验 X-Requested-With） ----
    if m == "POST" && path == "/api/push" {
        return box_resp(into_response(push::api_push(state, &ctx)));
    }
    if (m == "GET" || m == "POST") && path.starts_with("/push/") {
        return box_resp(into_response(if m == "POST" {
            push::post_push_by_token(state, &ctx)
        } else {
            push::get_push(state, &ctx)
        }));
    }
    if (m == "GET" || m == "POST") && path.starts_with("/hb/") {
        return box_resp(into_response(heartbeat::ping(state, &ctx)));
    }

    // ---- 3. 会话 + CSRF 守卫的管理 API ----
    if path.starts_with("/api/") {
        let Some(session) = api_auth::current_session(state, &ctx.session_token) else {
            return box_resp(into_response(err(401, "unauthorized")));
        };
        if m != "GET" && m != "HEAD" && !ctx.has_xhr_header {
            return box_resp(into_response(err(403, "missing X-Requested-With header")));
        }
        if session.must_change_password {
            return box_resp(into_response(match (m, path.as_str()) {
                ("GET", "/api/auth/me") => api_auth::me(state, &session),
                ("PUT", "/api/auth/password") => api_auth::change_password(state, &session, &ctx),
                _ => err(403, "password_change_required"),
            }));
        }
        return admin_dispatch(m, path, &ctx, state, &session);
    }

    // ---- 4. 内嵌静态前端 ----
    if m == "GET" {
        return serve_static(path);
    }
    box_resp(into_response(err(404, "not found")))
}

fn admin_dispatch(
    m: &str,
    path: &str,
    ctx: &ReqCtx,
    state: &Arc<AppState>,
    session: &api_auth::Session,
) -> ResponseBox {
    if (m, path) == ("GET", "/api/settings/backup") {
        return api_admin::settings_backup(state);
    }

    let resp = if path == "/api/channels" {
        match m {
            "GET" => api_admin::channels_list(state),
            "POST" => api_admin::channels_create(state, ctx),
            _ => err(405, "method not allowed"),
        }
    } else if let Some((id, action)) = path_id_action(path, "/api/channels/") {
        match (m, action) {
            ("PUT", "") => api_admin::channels_update(state, id, ctx),
            ("DELETE", "") => api_admin::channels_delete(state, id),
            ("POST", "test") => api_admin::channels_test(state, id),
            _ => err(400, "bad path"),
        }
    } else if path == "/api/templates" {
        match m {
            "GET" => api_admin::templates_list(state),
            "POST" => api_admin::templates_create(state, ctx),
            _ => err(405, "method not allowed"),
        }
    } else if let Some((id, action)) = path_id_action(path, "/api/templates/") {
        match (m, action) {
            ("PUT", "") => api_admin::templates_update(state, id, ctx),
            ("DELETE", "") => api_admin::templates_delete(state, id),
            ("POST", "render") => api_admin::templates_render(state, id, ctx),
            _ => err(400, "bad path"),
        }
    } else if path == "/api/tasks" {
        match m {
            "GET" => api_admin::tasks_list(state),
            "POST" => api_admin::tasks_create(state, ctx),
            _ => err(405, "method not allowed"),
        }
    } else if let Some((id, action)) = path_id_action(path, "/api/tasks/") {
        match (m, action) {
            ("PUT", "") => api_admin::tasks_update(state, id, ctx),
            ("DELETE", "") => api_admin::tasks_delete(state, id),
            ("POST", "test") => api_admin::tasks_test(state, id, ctx),
            ("POST", "token/regenerate") => api_admin::tasks_regenerate(state, id),
            _ => err(400, "bad path"),
        }
    } else if path == "/api/heartbeats" {
        match m {
            "GET" => api_admin::heartbeats_list(state),
            "POST" => api_admin::heartbeats_create(state, ctx),
            _ => err(405, "method not allowed"),
        }
    } else if let Some((id, action)) = path_id_action(path, "/api/heartbeats/") {
        match (m, action) {
            ("PUT", "") => api_admin::heartbeats_update(state, id, ctx),
            ("DELETE", "") => api_admin::heartbeats_delete(state, id),
            ("POST", "test") => api_admin::heartbeats_test(state, id, ctx),
            ("POST", "token/regenerate") => api_admin::heartbeats_regenerate(state, id),
            _ => err(400, "bad path"),
        }
    } else if path == "/api/queue" {
        match m {
            "GET" => api_admin::queue_list(state),
            _ => err(405, "method not allowed"),
        }
    } else if path == "/api/queue/drain" {
        match m {
            "POST" => api_admin::queue_drain(state),
            _ => err(405, "method not allowed"),
        }
    } else if let Some((id, "")) = path_id_action(path, "/api/queue/") {
        match m {
            "DELETE" => api_admin::queue_delete(state, id),
            _ => err(405, "method not allowed"),
        }
    } else if let Some((id, "")) = path_id_action(path, "/api/auth/sessions/") {
        match m {
            "DELETE" => api_auth::sessions_delete(state, session, ctx, id),
            _ => err(405, "method not allowed"),
        }
    } else if let Some((id, action)) = path_id_action(path, "/api/messages/") {
        match (m, action) {
            ("GET", "") => api_admin::messages_detail(state, id),
            ("POST", "replay") => api_admin::messages_replay(state, id),
            _ => err(400, "bad path"),
        }
    } else {
        match (m, path) {
            ("GET", "/api/auth/me") => api_auth::me(state, session),
            ("PUT", "/api/auth/password") => api_auth::change_password(state, session, ctx),
            ("GET", "/api/auth/sessions") => api_auth::sessions_list(state, session, ctx),
            ("DELETE", "/api/auth/sessions/others") => {
                api_auth::sessions_delete_others(state, session, ctx)
            }
            ("POST", "/api/templates/preview") => api_admin::templates_preview(ctx),
            ("GET", "/api/overview") => api_admin::overview(state),
            ("GET", "/api/messages") => api_admin::messages_list(state, ctx),
            ("GET", "/api/settings") => api_admin::settings_get(state),
            ("PUT", "/api/settings") => api_admin::settings_put(state, ctx),
            ("GET", "/api/settings/export") => api_admin::settings_export(state, ctx),
            ("POST", "/api/settings/import") => api_admin::settings_import(state, ctx),
            _ => err(404, "not found"),
        }
    };
    box_resp(into_response(resp))
}

fn serve_static(path: &str) -> ResponseBox {
    let rel = path.trim_start_matches('/');
    let file = if rel.is_empty() { "index.html" } else { rel };
    if let Some(embedded) = WebAssets::get(file) {
        return box_resp(
            Response::from_data(embedded.data.into_owned())
                .with_header(http::ctype(mime_of(file))),
        );
    }
    match WebAssets::get("index.html") {
        Some(index) => box_resp(
            Response::from_data(index.data.into_owned())
                .with_header(http::ctype("text/html; charset=utf-8")),
        ),
        None => box_resp(into_response(err(404, "no embedded frontend"))),
    }
}

fn mime_of(file: &str) -> &'static str {
    match file.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" => "application/javascript",
        "css" => "text/css",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "json" => "application/json",
        "woff2" => "font/woff2",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mime_of_serves_fonts_and_license_text() {
        assert_eq!(mime_of("fonts/instrument-sans/latin.woff2"), "font/woff2");
        assert_eq!(
            mime_of("fonts/instrument-sans/OFL.txt"),
            "text/plain; charset=utf-8"
        );
    }

    #[test]
    fn dispatch_exposes_public_site_and_normal_session_password_change() {
        let tmp = std::env::temp_dir().join(format!(
            "hb-lib-dispatch-{}.db",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&tmp);
        let db = db::init(tmp.to_str().unwrap());
        let pw_hash = auth::hash_password("PassInit123!");
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE users SET password_hash = ?1, must_change_password = 0 WHERE username = 'admin'",
                [&pw_hash],
            )
            .unwrap();
        });
        let state = AppState::new(
            db,
            Config {
                db_path: tmp.to_str().unwrap().to_string(),
                bind_addr: String::new(),
                ..Default::default()
            },
            Arc::new(delivery::RealChannelSender),
        );

        // 未登录 GET /api/site -> 200
        let site_resp = dispatch(
            ReqCtx {
                method: "GET".into(),
                path: "/api/site".into(),
                query: String::new(),
                body: serde_json::Value::Null,
                body_state: http::BodyState::Empty,
                ip: String::new(),
                user_agent: String::new(),
                session_token: None,
                bearer_token: None,
                has_xhr_header: false,
            },
            &state,
        );
        assert_eq!(site_resp.status_code(), tiny_http::StatusCode(200));

        // 登录后常态会话（must_change_password = 0）改密：缺 X-Requested-With -> 403，带头 -> 200
        let raw_sess = auth::gen_random_string(24);
        let sess_hash = auth::sha256_hex(&raw_sess);
        state.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO sessions (token_hash, user_id, expires_at)
                 VALUES (?1, 1, datetime('now', '+1 day'))",
                [&sess_hash],
            )
            .unwrap();
        });
        let no_xhr = dispatch(
            ReqCtx {
                method: "PUT".into(),
                path: "/api/auth/password".into(),
                query: String::new(),
                body: json!({"old_password": "PassInit123!", "new_password": "PassNext456!"}),
                body_state: http::BodyState::Json,
                ip: String::new(),
                user_agent: String::new(),
                session_token: Some(raw_sess.clone()),
                bearer_token: None,
                has_xhr_header: false,
            },
            &state,
        );
        assert_eq!(no_xhr.status_code(), tiny_http::StatusCode(403));

        let with_xhr = dispatch(
            ReqCtx {
                method: "PUT".into(),
                path: "/api/auth/password".into(),
                query: String::new(),
                body: json!({"old_password": "PassInit123!", "new_password": "PassNext456!"}),
                body_state: http::BodyState::Json,
                ip: String::new(),
                user_agent: String::new(),
                session_token: Some(raw_sess),
                bearer_token: None,
                has_xhr_header: true,
            },
            &state,
        );
        assert_eq!(with_xhr.status_code(), tiny_http::StatusCode(200));

        let _ = std::fs::remove_file(&tmp);
        let _ = std::fs::remove_file(format!("{}-wal", tmp.display()));
        let _ = std::fs::remove_file(format!("{}-shm", tmp.display()));
    }
}
