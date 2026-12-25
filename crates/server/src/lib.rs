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

/// 在途请求/投递计数器：优雅退出时等待收口或超时
#[derive(Default)]
pub struct InflightTracker {
    count: Mutex<usize>,
    zero: Condvar,
}

pub struct InflightGuard<'a>(&'a InflightTracker);

impl InflightTracker {
    pub fn enter(&self) -> InflightGuard<'_> {
        let mut n = self.count.lock().unwrap();
        *n += 1;
        InflightGuard(self)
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
        push::drain(&state);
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
            if sessions > 0 || dedups > 0 {
                log::info!("scheduler housekeep: pruned {sessions} sessions, {dedups} dedup keys");
            }
        }
        push::next_due_wait(&state.db, max_wait)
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
        let st = Arc::clone(&state);
        std::thread::spawn(move || {
            let inflight = Arc::clone(&st.inflight);
            let _guard = inflight.enter();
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
    let ctx = http::take_ctx(&mut request);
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

/// 集中路由总入口：公开端点 → 任务/心跳令牌端点 → 会话+CSRF 守卫的管理 API → 内嵌静态前端
pub fn dispatch(ctx: ReqCtx, state: &Arc<AppState>) -> Response<std::io::Cursor<Vec<u8>>> {
    let ReqCtx { method, path, .. } = &ctx;
    let m = method.as_str();

    // ---- 1. 公开端点 ----
    match (m, path.as_str()) {
        ("GET", "/api/health") => return into_response((200, json!({"status": "ok"}), None)),
        ("GET", "/metrics") => return metrics::handle(state, &ctx),
        ("POST", "/api/auth/login") => return into_response(api_auth::login(state, &ctx)),
        ("POST", "/api/auth/logout") => return into_response(api_auth::logout(state, &ctx)),
        _ => {}
    }

    // ---- 2. 外部推送与心跳上报端点（令牌认证，不校验 X-Requested-With） ----
    if (m == "POST" && path == "/api/push") || (m == "GET" && path.starts_with("/push/")) {
        return into_response(if m == "POST" {
            push::api_push(state, &ctx)
        } else {
            push::get_push(state, &ctx)
        });
    }
    if (m == "GET" || m == "POST") && path.starts_with("/hb/") {
        return into_response(heartbeat::ping(state, &ctx));
    }

    // ---- 3. 会话 + CSRF 守卫的管理 API ----
    if path.starts_with("/api/") {
        let Some(session) = api_auth::current_session(state, &ctx.session_token) else {
            return into_response(err(401, "unauthorized"));
        };
        if m != "GET" && m != "HEAD" && !ctx.has_xhr_header {
            return into_response(err(403, "missing X-Requested-With header"));
        }
        if session.must_change_password {
            return into_response(match (m, path.as_str()) {
                ("GET", "/api/auth/me") => api_auth::me(state, &session),
                ("PUT", "/api/auth/password") => api_auth::change_password(state, &session, &ctx),
                _ => err(403, "password_change_required"),
            });
        }
        return admin_dispatch(m, path, &ctx, state, &session);
    }

    // ---- 4. 内嵌静态前端 ----
    if m == "GET" {
        return serve_static(path);
    }
    into_response(err(404, "not found"))
}

fn admin_dispatch(
    m: &str,
    path: &str,
    ctx: &ReqCtx,
    state: &Arc<AppState>,
    session: &api_auth::Session,
) -> Response<std::io::Cursor<Vec<u8>>> {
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
            "GET" => heartbeat::list(state),
            "POST" => heartbeat::create(state, ctx),
            _ => err(405, "method not allowed"),
        }
    } else if let Some((id, action)) = path_id_action(path, "/api/heartbeats/") {
        match (m, action) {
            ("PUT", "") => heartbeat::update(state, id, ctx),
            ("DELETE", "") => heartbeat::delete(state, id),
            ("POST", "token/regenerate") => heartbeat::regenerate_token(state, id),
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
    } else if let Some((id, action)) = path_id_action(path, "/api/messages/") {
        match (m, action) {
            ("GET", "") => api_admin::messages_detail(state, id),
            ("POST", "replay") => api_admin::messages_replay(state, id),
            _ => err(400, "bad path"),
        }
    } else {
        match (m, path) {
            ("GET", "/api/auth/me") => api_auth::me(state, session),
            ("GET", "/api/overview") => api_admin::overview(state),
            ("GET", "/api/messages") => api_admin::messages_list(state, ctx),
            ("GET", "/api/settings") => api_admin::settings_get(state),
            ("PUT", "/api/settings") => api_admin::settings_put(state, ctx),
            _ => err(404, "not found"),
        }
    };
    into_response(resp)
}

fn serve_static(path: &str) -> Response<std::io::Cursor<Vec<u8>>> {
    let rel = path.trim_start_matches('/');
    let file = if rel.is_empty() { "index.html" } else { rel };
    if let Some(embedded) = WebAssets::get(file) {
        return Response::from_data(embedded.data.into_owned())
            .with_header(http::ctype(mime_of(file)));
    }
    match WebAssets::get("index.html") {
        Some(index) => Response::from_data(index.data.into_owned())
            .with_header(http::ctype("text/html; charset=utf-8")),
        None => into_response(err(404, "no embedded frontend")),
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
        _ => "application/octet-stream",
    }
}
