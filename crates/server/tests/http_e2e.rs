// 跨平台端到端 HTTP 集成测试（openspec expand-gateway-capabilities P2-8）：
// 在 Windows / macOS / Linux 直接通过 `cargo test --test http_e2e` 运行，无需 bash/lsof/python3。
// 启动本地随机端口 mock webhook 接收器与真实 hummingbird 服务（50ms 调度周期）。

use hummingbird::{auth, config::Config, db, delivery, serve_listener, AppState};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

struct TempDbPath(PathBuf);

impl TempDbPath {
    fn new(tag: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "hb-http-e2e-{tag}-{}-{}.db",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        cleanup(&p);
        Self(p)
    }

    fn as_str(&self) -> &str {
        self.0.to_str().unwrap()
    }
}

impl Drop for TempDbPath {
    fn drop(&mut self) {
        cleanup(&self.0);
    }
}

fn cleanup(path: &std::path::Path) {
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(format!("{}-wal", path.display()));
    let _ = std::fs::remove_file(format!("{}-shm", path.display()));
}

struct MockHook {
    addr: String,
    received: Arc<Mutex<Vec<(String, String, HashMap<String, String>)>>>,
    hold_started: Arc<(Mutex<bool>, std::sync::Condvar)>,
    hold_release: Arc<(Mutex<bool>, std::sync::Condvar)>,
    shutdown: Arc<AtomicBool>,
    server: Arc<tiny_http::Server>,
    thread: Option<thread::JoinHandle<()>>,
}

impl MockHook {
    fn start() -> Self {
        let server = Arc::new(tiny_http::Server::http("127.0.0.1:0").expect("bind mock hook"));
        let addr = server.server_addr().to_ip().unwrap().to_string();
        let received = Arc::new(Mutex::new(Vec::new()));
        let hold_started = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
        let hold_release = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
        let shutdown = Arc::new(AtomicBool::new(false));
        let counts: Arc<Mutex<HashMap<String, usize>>> = Arc::new(Mutex::new(HashMap::new()));

        let srv = Arc::clone(&server);
        let rec = Arc::clone(&received);
        let hs = Arc::clone(&hold_started);
        let hr = Arc::clone(&hold_release);
        let sd = Arc::clone(&shutdown);
        let cnt = Arc::clone(&counts);
        let thread = thread::spawn(move || {
            for mut req in srv.incoming_requests() {
                if sd.load(Ordering::SeqCst) {
                    break;
                }
                let path = req.url().to_string();
                let headers: HashMap<String, String> = req
                    .headers()
                    .iter()
                    .map(|h| (h.field.as_str().as_str().to_ascii_lowercase(), h.value.as_str().to_string()))
                    .collect();
                let mut body = String::new();
                let _ = req.as_reader().read_to_string(&mut body);
                rec.lock().unwrap().push((path.clone(), body, headers));

                if path.starts_with("/hold") {
                    {
                        let (lock, cvar) = &*hs;
                        let mut started = lock.lock().unwrap();
                        *started = true;
                        cvar.notify_all();
                    }
                    let (lock, cvar) = &*hr;
                    let mut rel = lock.lock().unwrap();
                    while !*rel && !sd.load(Ordering::SeqCst) {
                        rel = cvar.wait(rel).unwrap();
                    }
                    let _ = req.respond(
                        tiny_http::Response::from_string(r#"{"code":0,"ok":true}"#)
                            .with_status_code(200),
                    );
                    continue;
                }
                if path.starts_with("/always-fail") {
                    let _ = req.respond(
                        tiny_http::Response::from_string(r#"{"code":1}"#).with_status_code(500),
                    );
                    continue;
                }
                if let Some(rest) = path.strip_prefix("/flaky/") {
                    let parts: Vec<&str> = rest.split('/').collect();
                    if parts.len() == 2 {
                        let fail_n: usize = parts[1].parse().unwrap_or(0);
                        let mut m = cnt.lock().unwrap();
                        let c = m.entry(path.clone()).or_insert(0);
                        *c += 1;
                        if *c <= fail_n {
                            let _ = req.respond(
                                tiny_http::Response::from_string(r#"{"code":1}"#)
                                    .with_status_code(500),
                            );
                            continue;
                        }
                    }
                }
                let _ = req.respond(
                    tiny_http::Response::from_string(r#"{"code":0,"ok":true}"#)
                        .with_status_code(200),
                );
            }
        });

        Self {
            addr,
            received,
            hold_started,
            hold_release,
            shutdown,
            server,
            thread: Some(thread),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{}", self.addr, path)
    }

    fn stop(mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        self.server.unblock();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct Client {
    base: String,
    agent: ureq::Agent,
    cookie: Option<String>,
}

impl Client {
    fn new(base: String) -> Self {
        Self {
            base,
            agent: ureq::AgentBuilder::new()
                .timeout(Duration::from_secs(5))
                .build(),
            cookie: None,
        }
    }

    fn req(
        &mut self,
        method: &str,
        path: &str,
        xhr: bool,
        bearer: Option<&str>,
        body: Option<Value>,
    ) -> (u16, String, Vec<u8>, Option<String>) {
        let url = format!("{}{}", self.base, path);
        let mut r = self.agent.request(method, &url);
        if let Some(ck) = &self.cookie {
            r = r.set("Cookie", ck);
        }
        if xhr {
            r = r.set("X-Requested-With", "XMLHttpRequest");
        }
        if let Some(tok) = bearer {
            r = r.set("Authorization", &format!("Bearer {tok}"));
        }
        let resp = match body {
            Some(v) => r.set("Content-Type", "application/json").send_json(v),
            None => r.call(),
        };
        let resp = match resp {
            Ok(ok) => ok,
            Err(ureq::Error::Status(_, err_resp)) => err_resp,
            Err(e) => panic!("{method} {path} transport error: {e}"),
        };
        let status = resp.status();
        let set_cookie = resp.header("Set-Cookie").map(|s| s.to_string());
        if let Some(sc) = &set_cookie {
            if let Some(kv) = sc.split(';').next() {
                if kv.starts_with("hb_session=") {
                    self.cookie = Some(kv.to_string());
                }
            }
        }
        let ctype = resp.header("Content-Type").unwrap_or("").to_string();
        let mut bytes = Vec::new();
        let _ = resp.into_reader().read_to_end(&mut bytes);
        let text = if ctype.contains("octet-stream") {
            String::new()
        } else {
            String::from_utf8_lossy(&bytes).to_string()
        };
        (status, text, bytes, set_cookie)
    }

    fn raw_req(
        &mut self,
        method: &str,
        path: &str,
        xhr: bool,
        bearer: Option<&str>,
        raw_body: &str,
    ) -> (u16, String) {
        let url = format!("{}{}", self.base, path);
        let mut r = self.agent.request(method, &url);
        if let Some(ck) = &self.cookie {
            r = r.set("Cookie", ck);
        }
        if xhr {
            r = r.set("X-Requested-With", "XMLHttpRequest");
        }
        if let Some(tok) = bearer {
            r = r.set("Authorization", &format!("Bearer {tok}"));
        }
        let resp = match r.set("Content-Type", "application/json").send_string(raw_body) {
            Ok(ok) => ok,
            Err(ureq::Error::Status(_, err_resp)) => err_resp,
            Err(e) => panic!("{method} {path} transport error: {e}"),
        };
        let status = resp.status();
        let mut bytes = Vec::new();
        let _ = resp.into_reader().read_to_end(&mut bytes);
        (status, String::from_utf8_lossy(&bytes).to_string())
    }

    fn json_req(&mut self, method: &str, path: &str, xhr: bool, body: Option<Value>) -> (u16, Value) {
        let (st, txt, _, _) = self.req(method, path, xhr, None, body);
        let v = serde_json::from_str(&txt).unwrap_or_else(|_| json!({"raw": txt}));
        (st, v)
    }
}

#[test]
fn full_gateway_http_e2e() {
    let hook = MockHook::start();
    let db_tmp = TempDbPath::new("main");
    let db = db::init(db_tmp.as_str());
    // 设置已知初始密码（保留 must_change_password = 1 验证首登强改密流程）
    let init_hash = auth::hash_password("InitPass123!");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE users SET password_hash = ?1, must_change_password = 1 WHERE username = 'admin'",
            [&init_hash],
        )
        .unwrap();
    });

    let cfg = Config {
        db_path: db_tmp.as_str().to_string(),
        bind_addr: "127.0.0.1:0".into(),
        ..Default::default()
    };
    let state = AppState::new(db, cfg, Arc::new(delivery::RealChannelSender));
    let server = Arc::new(tiny_http::Server::http("127.0.0.1:0").expect("bind server"));
    let srv_addr = server.server_addr().to_ip().unwrap().to_string();
    let shutdown = Arc::new(AtomicBool::new(false));

    let srv_bg = Arc::clone(&server);
    let st_bg = Arc::clone(&state);
    let sd_bg = Arc::clone(&shutdown);
    let srv_thread = thread::spawn(move || {
        serve_listener(srv_bg, st_bg, sd_bg, Duration::from_millis(50));
    });

    let mut cli = Client::new(format!("http://{srv_addr}"));

    // 1. Health, schema v4 ui_theme row, public /api/site, font MIME, login & CSRF & forced password change
    state.db.with_conn(|conn| {
        let ver: i32 = conn.pragma_query_value(None, "user_version", |r| r.get(0)).unwrap();
        assert_eq!(ver, 4);
        let theme: String = conn
            .query_row("SELECT value FROM settings WHERE key = 'ui_theme'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(theme, "studio");
    });

    let (st, site_pub) = cli.json_req("GET", "/api/site", false, None);
    assert_eq!(st, 200);
    let site_obj = site_pub.as_object().unwrap();
    assert_eq!(site_obj.len(), 5);
    assert_eq!(site_obj["ui_theme"], "studio");
    assert_eq!(site_obj["theme_color"], "#10b981");
    assert!(!site_obj.contains_key("log_retention_days"));
    assert!(!site_obj.contains_key("maintenance_mode"));
    assert!(!site_obj.contains_key("display_tz_offset_min"));

    let font_resp = ureq::get(&format!("http://{srv_addr}/fonts/instrument-sans/latin.woff2"))
        .call()
        .expect("font woff2 served");
    assert_eq!(font_resp.status(), 200);
    assert_eq!(font_resp.header("Content-Type"), Some("font/woff2"));
    let ofl_resp = ureq::get(&format!("http://{srv_addr}/fonts/instrument-sans/OFL.txt"))
        .call()
        .expect("OFL.txt served");
    assert_eq!(ofl_resp.status(), 200);
    assert_eq!(ofl_resp.header("Content-Type"), Some("text/plain; charset=utf-8"));

    let (st, hb) = cli.json_req("GET", "/api/health", false, None);
    assert_eq!(st, 200);
    assert_eq!(hb["status"], "ok");

    let (st, login_res) = cli.json_req(
        "POST",
        "/api/auth/login",
        false,
        Some(json!({"username": "admin", "password": "InitPass123!"})),
    );
    assert_eq!(st, 200);
    assert_eq!(login_res["must_change_password"], true);

    assert_eq!(cli.json_req("GET", "/api/channels", false, None).0, 403);
    // 缺 X-Requested-With 被 CSRF 拦截
    assert_eq!(
        cli.json_req(
            "PUT",
            "/api/auth/password",
            false,
            Some(json!({"old_password": "InitPass123!", "new_password": "NewPassword123!"})),
        )
        .0,
        403
    );
    assert_eq!(
        cli.json_req(
            "PUT",
            "/api/auth/password",
            true,
            Some(json!({"old_password": "InitPass123!", "new_password": "NewPassword123!"})),
        )
        .0,
        200
    );
    // 常态已登录会话（must_change_password = false）改密：缺 X-Requested-With -> 403，携带 -> 200
    assert_eq!(
        cli.json_req(
            "PUT",
            "/api/auth/password",
            false,
            Some(json!({"old_password": "NewPassword123!", "new_password": "RotatedPass456!"})),
        )
        .0,
        403
    );
    assert_eq!(
        cli.json_req(
            "PUT",
            "/api/auth/password",
            true,
            Some(json!({"old_password": "NewPassword123!", "new_password": "RotatedPass456!"})),
        )
        .0,
        200
    );
    // 改回 NewPassword123! 供后续 cli2 登录断言复用
    assert_eq!(
        cli.json_req(
            "PUT",
            "/api/auth/password",
            true,
            Some(json!({"old_password": "RotatedPass456!", "new_password": "NewPassword123!"})),
        )
        .0,
        200
    );

    // 主题切换联动公开 /api/site，非法主题 400 原子回滚
    assert_eq!(
        cli.json_req(
            "PUT",
            "/api/settings",
            true,
            Some(json!({"ui_theme": "matrix", "theme_color": "#1b60cc"})),
        )
        .0,
        200
    );
    let mut anon = Client::new(format!("http://{srv_addr}"));
    let (_, site_m) = anon.json_req("GET", "/api/site", false, None);
    assert_eq!(site_m["ui_theme"], "matrix");
    assert_eq!(site_m["theme_color"], "#1b60cc");
    assert_eq!(
        cli.json_req(
            "PUT",
            "/api/settings",
            true,
            Some(json!({"site_title": "ShouldRollback", "ui_theme": "neon"})),
        )
        .0,
        400
    );
    let (_, st_after_bad) = cli.json_req("GET", "/api/settings", false, None);
    assert_eq!(st_after_bad["settings"]["site_title"], "蜂鸟 Hummingbird");
    assert_eq!(st_after_bad["settings"]["ui_theme"], "matrix");

    // 2. Channels CRUD + CSRF + masking round-trip
    assert_eq!(
        cli.json_req("POST", "/api/channels", false, Some(json!({"type": "webhook", "name": "x"}))).0,
        403
    );
    let ch_ok = cli
        .json_req(
            "POST",
            "/api/channels",
            true,
            Some(json!({"type": "webhook", "name": "hook-ok", "config": {"url": hook.url("/hook")}})),
        )
        .1["id"]
        .as_i64()
        .unwrap();
    let ch_flaky2 = cli
        .json_req(
            "POST",
            "/api/channels",
            true,
            Some(json!({"type": "webhook", "name": "flaky2", "config": {"url": hook.url("/flaky/s/2")}})),
        )
        .1["id"]
        .as_i64()
        .unwrap();
    let ch_flaky1 = cli
        .json_req(
            "POST",
            "/api/channels",
            true,
            Some(json!({"type": "webhook", "name": "flaky1", "config": {"url": hook.url("/flaky/a/1")}})),
        )
        .1["id"]
        .as_i64()
        .unwrap();
    let ch_fail = cli
        .json_req(
            "POST",
            "/api/channels",
            true,
            Some(json!({"type": "webhook", "name": "always-fail", "config": {"url": hook.url("/always-fail")}})),
        )
        .1["id"]
        .as_i64()
        .unwrap();
    let ch_feishu = cli
        .json_req(
            "POST",
            "/api/channels",
            true,
            Some(json!({
                "type": "feishu_bot",
                "name": "fs-mask",
                "config": {"webhook": format!("{}?key=realkey", hook.url("/hook")), "secret": "real-sec"}
            })),
        )
        .1["id"]
        .as_i64()
        .unwrap();
    let (_, ch_list) = cli.json_req("GET", "/api/channels", false, None);
    let fs_masked = ch_list["channels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == ch_feishu)
        .unwrap()["config"]
        .clone();
    assert_eq!(fs_masked["secret"], "***");
    assert!(fs_masked["webhook"].as_str().unwrap().ends_with("?***"));
    assert_eq!(
        cli.json_req("PUT", &format!("/api/channels/{ch_feishu}"), true, Some(json!({"config": fs_masked}))).0,
        200
    );
    state.db.with_conn(|conn| {
        let raw: String = conn
            .query_row("SELECT config_json FROM channels WHERE id = ?1", [ch_feishu], |r| r.get(0))
            .unwrap();
        assert!(raw.contains("real-sec"));
        assert!(raw.contains("?key=realkey"));
    });

    // 3. Templates: minijinja + syntax validation + format
    assert_eq!(
        cli.json_req(
            "POST",
            "/api/templates",
            true,
            Some(json!({"name": "bad", "body_tpl": "{% if x %}"})),
        )
        .0,
        400
    );
    let tpl_alert = cli
        .json_req(
            "POST",
            "/api/templates",
            true,
            Some(json!({
                "name": "alert",
                "format": "markdown",
                "title_tpl": "告警:{{ status }}",
                "body_tpl": "{% for a in alerts %}[{{ a.labels.sev }}] {{ a.labels.name }}{% endfor %} {{ msg }}"
            })),
        )
        .1["id"]
        .as_i64()
        .unwrap();
    let tpl_hb = cli
        .json_req(
            "POST",
            "/api/templates",
            true,
            Some(json!({
                "name": "hb",
                "title_tpl": "HB:{{ heartbeat }}",
                "body_tpl": "{{ status }}"
            })),
        )
        .1["id"]
        .as_i64()
        .unwrap();
    let _tpl_orphan = cli
        .json_req(
            "POST",
            "/api/templates",
            true,
            Some(json!({"name": "orphan", "title_tpl": "x", "body_tpl": "y"})),
        )
        .1["id"]
        .as_i64()
        .unwrap();

    // 4. Tasks: dedup, quiet drop/defer, sync retry, fallback, async timer drain
    let tok_main = cli
        .json_req(
            "POST",
            "/api/tasks",
            true,
            Some(json!({
                "name": "main-task",
                "policy": {"cooldown_secs": 60, "quiet_hours": null},
                "retry": {"enabled": false, "max": 0, "mode": "sync", "base_ms": 100},
                "bindings": [
                    {"template_id": tpl_alert, "channel_ids": [ch_ok]},
                    {"template_id": tpl_hb, "channel_ids": [ch_ok]}
                ]
            })),
        )
        .1["token"]
        .as_str()
        .unwrap()
        .to_string();

    let (st, p1, _, _) = cli.req(
        "POST",
        "/api/push",
        false,
        Some(&tok_main),
        Some(json!({
            "template": "alert",
            "dedup_key": "k1",
            "alerts": [{"labels": {"sev": "P1", "name": "DiskFull"}}],
            "status": "firing",
            "msg": "L".repeat(120)
        })),
    );
    assert_eq!(st, 200);
    let p1v: Value = serde_json::from_str(&p1).unwrap();
    assert_eq!(p1v["results"][0]["status"], "ok");
    let first_log_id = p1v["batch_id"].as_i64().unwrap();

    // Duplicate dedup_key suppressed
    let (_, p2, _, _) = cli.req(
        "POST",
        "/api/push",
        false,
        Some(&tok_main),
        Some(json!({"template": "alert", "dedup_key": "k1", "alerts": [], "status": "firing", "msg": "dup"})),
    );
    assert_eq!(serde_json::from_str::<Value>(&p2).unwrap()["results"][0]["status"], "deduped");

    // Log detail > 80 chars + replay
    let (st, detail) = cli.json_req("GET", &format!("/api/messages/{first_log_id}"), false, None);
    assert_eq!(st, 200);
    let content = detail["message"]["content"].as_str().unwrap();
    assert!(content.contains("[P1] DiskFull") && content.len() > 100);
    let (st, rep) = cli.json_req("POST", &format!("/api/messages/{first_log_id}/replay"), true, None);
    assert_eq!(st, 200);
    assert_eq!(rep["ok"], true);
    assert!(rep["log_id"].as_i64().unwrap() > first_log_id);

    // Quiet hours defer + queue list & delete
    let now_h = chrono::Utc::now().format("%H").to_string().parse::<i32>().unwrap();
    let tok_defer = cli
        .json_req(
            "POST",
            "/api/tasks",
            true,
            Some(json!({
                "name": "defer-task",
                "policy": {
                    "cooldown_secs": 0,
                    "quiet_hours": {
                        "start": format!("{:02}:00", (now_h + 23) % 24),
                        "end": format!("{:02}:00", (now_h + 2) % 24),
                        "tz_offset_min": 0,
                        "action": "defer"
                    }
                },
                "bindings": [{"template_id": tpl_alert, "channel_ids": [ch_ok]}]
            })),
        )
        .1["token"]
        .as_str()
        .unwrap()
        .to_string();
    let (_, pd, _, _) = cli.req(
        "POST",
        "/api/push",
        false,
        Some(&tok_defer),
        Some(json!({"template": "alert", "alerts": [], "status": "firing", "msg": "later"})),
    );
    assert_eq!(serde_json::from_str::<Value>(&pd).unwrap()["results"][0]["status"], "deferred");
    let (_, q) = cli.json_req("GET", "/api/queue", false, None);
    assert_eq!(q["total"], 1);
    assert_eq!(q["paused"], false);
    assert!(q["items"][0]["body"].as_str().unwrap().contains("later"));
    let qid = q["items"][0]["id"].as_i64().unwrap();
    assert_eq!(cli.json_req("DELETE", &format!("/api/queue/{qid}"), true, None).0, 200);
    let (drain_st, drain_body) = cli.json_req("POST", "/api/queue/drain", true, None);
    assert_eq!(drain_st, 200);
    assert!(drain_body["processed"].is_number());

    // Sync retry flaky2
    let tok_sync = cli
        .json_req(
            "POST",
            "/api/tasks",
            true,
            Some(json!({
                "name": "sync-task",
                "retry": {"enabled": true, "max": 3, "mode": "sync", "base_ms": 100},
                "bindings": [{"template_id": tpl_alert, "channel_ids": [ch_flaky2]}]
            })),
        )
        .1["token"]
        .as_str()
        .unwrap()
        .to_string();
    let (_, ps, _, _) = cli.req(
        "POST",
        "/api/push",
        false,
        Some(&tok_sync),
        Some(json!({"template": "alert", "alerts": [], "status": "ok", "msg": "sync"})),
    );
    let psv: Value = serde_json::from_str(&ps).unwrap();
    assert_eq!(psv["results"][0]["status"], "ok");
    assert_eq!(psv["results"][0]["retries"], 2);

    // Fallback: primary always fails -> backup webhook succeeds
    let tok_fb = cli
        .json_req(
            "POST",
            "/api/tasks",
            true,
            Some(json!({
                "name": "fb-task",
                "retry": {"enabled": false, "max": 0, "mode": "sync", "base_ms": 100},
                "bindings": [{"template_id": tpl_alert, "channel_ids": [ch_fail], "fallback_channel_ids": [ch_ok]}]
            })),
        )
        .1["token"]
        .as_str()
        .unwrap()
        .to_string();
    let (_, pfb, _, _) = cli.req(
        "POST",
        "/api/push",
        false,
        Some(&tok_fb),
        Some(json!({"template": "alert", "alerts": [], "status": "firing", "msg": "fb"})),
    );
    let pfbv: Value = serde_json::from_str(&pfb).unwrap();
    assert_eq!(pfbv["results"][0]["status"], "failed");
    assert_eq!(pfbv["results"][1]["status"], "ok");
    assert_eq!(pfbv["results"][1]["fallback"], true);

    // 验证 /api/messages 聚合指标与 is_fallback / task_id / channel_id 及 replay 保留
    let (_, msgs_all) = cli.json_req("GET", "/api/messages", false, None);
    assert!(msgs_all["ok_count"].as_i64().unwrap() >= 1);
    assert!(msgs_all["avg_cost_ms"].is_number());
    let fb_row = msgs_all["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["is_fallback"] == true && m["status"] == "ok")
        .expect("fallback ok log row present")
        .clone();
    assert!(fb_row["task_id"].is_number());
    assert!(fb_row["channel_id"].is_number());
    let fb_log_id = fb_row["id"].as_i64().unwrap();
    assert_eq!(
        cli.json_req("GET", &format!("/api/messages/{fb_log_id}"), false, None).1["message"]["is_fallback"],
        true
    );
    let (_, fb_rep) = cli.json_req("POST", &format!("/api/messages/{fb_log_id}/replay"), true, None);
    let fb_rep_id = fb_rep["log_id"].as_i64().unwrap();
    assert_eq!(
        cli.json_req("GET", &format!("/api/messages/{fb_rep_id}"), false, None).1["message"]["is_fallback"],
        true
    );

    // 验证 /api/overview runtime（含当前 OS 非零 rss_bytes）、/api/channels 与 /api/tasks 近 7 日统计
    let (_, ov) = cli.json_req("GET", "/api/overview", false, None);
    assert!(ov["templates"].as_i64().unwrap() >= 3);
    assert!(ov["logs_total"].as_i64().unwrap() > 0);
    assert_eq!(ov["runtime"]["schema_version"], 4);
    assert_eq!(ov["runtime"]["rss_budget_bytes"], 16_777_216);
    assert!(ov["runtime"]["binary_bytes"].as_u64().unwrap() > 0);
    assert!(ov["runtime"]["db_bytes"].as_u64().unwrap() > 0);
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    assert!(ov["runtime"]["rss_bytes"].as_u64().unwrap() > 0);

    let (_, chs_stat) = cli.json_req("GET", "/api/channels", false, None);
    let ch_ok_stat = chs_stat["channels"].as_array().unwrap().iter().find(|c| c["id"] == ch_ok).unwrap();
    assert!(ch_ok_stat["ok_7d"].as_i64().unwrap() >= 1);
    assert!(ch_ok_stat["last_ok_at"].is_string());
    let ch_fail_stat = chs_stat["channels"].as_array().unwrap().iter().find(|c| c["id"] == ch_fail).unwrap();
    assert!(ch_fail_stat["failed_7d"].as_i64().unwrap() >= 1);

    let (_, tks_stat) = cli.json_req("GET", "/api/tasks", false, None);
    let main_tk_stat = tks_stat["tasks"].as_array().unwrap().iter().find(|t| t["name"] == "main-task").unwrap();
    assert!(main_tk_stat["total_7d"].as_i64().unwrap() >= 1);
    assert!(main_tk_stat["ok_7d"].as_i64().unwrap() >= 1);

    // Async retry: scheduler drains autonomously with NO follow-up HTTP polling on /api/messages
    let tok_async = cli
        .json_req(
            "POST",
            "/api/tasks",
            true,
            Some(json!({
                "name": "async-task",
                "retry": {"enabled": true, "max": 2, "mode": "async", "base_ms": 100},
                "bindings": [{"template_id": tpl_alert, "channel_ids": [ch_flaky1]}]
            })),
        )
        .1["token"]
        .as_str()
        .unwrap()
        .to_string();
    let (_, pa, _, _) = cli.req(
        "POST",
        "/api/push",
        false,
        Some(&tok_async),
        Some(json!({"template": "alert", "alerts": [], "status": "firing", "msg": "async"})),
    );
    assert_eq!(serde_json::from_str::<Value>(&pa).unwrap()["results"][0]["status"], "retrying");
    let async_wait = Instant::now();
    loop {
        let qn: i64 = state.db.with_conn(|c| {
            c.query_row("SELECT COUNT(*) FROM retry_queue", [], |r| r.get(0)).unwrap()
        });
        if qn == 0 {
            break;
        }
        assert!(async_wait.elapsed() < Duration::from_secs(5), "scheduler did not drain async retry");
        thread::sleep(Duration::from_millis(50));
    }

    // 5. Heartbeat: 独立主/备渠道配置、空/非法校验、单次测试通知、display_tz_offset_min、内置与自定义通知、引用保护解耦
    let main_task_id = cli.json_req("GET", "/api/tasks", false, None).1["tasks"][0]["id"]
        .as_i64()
        .unwrap();
    // 空主渠道与不存在模板均返回 400
    assert_eq!(
        cli.json_req(
            "POST",
            "/api/heartbeats",
            true,
            Some(json!({"name": "bad-hb-empty", "channel_ids": [], "interval_secs": 1, "grace_secs": 0})),
        )
        .0,
        400
    );
    assert_eq!(
        cli.json_req(
            "POST",
            "/api/heartbeats",
            true,
            Some(json!({"name": "bad-hb-tpl", "channel_ids": [ch_ok], "template_id": 9999, "interval_secs": 1, "grace_secs": 0})),
        )
        .0,
        400
    );
    // display_tz_offset_min 校验、原子回滚与不泄露至公开 /api/site
    assert_eq!(
        cli.json_req("PUT", "/api/settings", true, Some(json!({"site_title": "Nope", "display_tz_offset_min": "999"}))).0,
        400
    );
    let (_, cur_set) = cli.json_req("GET", "/api/settings", false, None);
    assert_eq!(cur_set["settings"]["display_tz_offset_min"], "480");
    assert!(cli.json_req("GET", "/api/site", false, None).1.get("display_tz_offset_min").is_none());

    // 创建默认内置卡片心跳（不传 template_id）+ 自定义模板心跳（引用 tpl_hb）
    let hb_builtin_res = cli
        .json_req(
            "POST",
            "/api/heartbeats",
            true,
            Some(json!({"name": "nightly", "channel_ids": [ch_ok], "interval_secs": 1, "grace_secs": 0})),
        )
        .1;
    let hb_builtin_id = hb_builtin_res["id"].as_i64().unwrap();
    let hb_tok = hb_builtin_res["token"].as_str().unwrap().to_string();
    let hb_custom_res = cli
        .json_req(
            "POST",
            "/api/heartbeats",
            true,
            Some(json!({"name": "nightly-custom", "channel_ids": [ch_ok], "fallback_channel_ids": [ch_feishu], "template_id": tpl_hb, "interval_secs": 300, "grace_secs": 60})),
        )
        .1;
    let hb_custom_id = hb_custom_res["id"].as_i64().unwrap();

    // 一键单次测试通知：不改变 pending/up 状态，不写 push_logs
    let logs_before_hb_test = cli.json_req("GET", "/api/messages", false, None).1["total"].as_i64().unwrap();
    let (ht_st, ht_body) = cli.json_req(
        "POST",
        &format!("/api/heartbeats/{hb_builtin_id}/test"),
        true,
        Some(json!({"kind": "down"})),
    );
    assert_eq!(ht_st, 200);
    assert_eq!(ht_body["title"], "🔴【失联告警】nightly 超时未上报");
    assert_eq!(cli.json_req("GET", "/api/messages", false, None).1["total"].as_i64().unwrap(), logs_before_hb_test);

    assert_eq!(cli.req("GET", "/hb/invalid-tok", false, None, None).0, 401);
    assert_eq!(cli.req("GET", &format!("/hb/{hb_tok}"), false, None, None).0, 200);

    // Wait for scheduler to detect overdue (> 1s)
    let hb_wait = Instant::now();
    loop {
        let st_str: String = state.db.with_conn(|c| {
            c.query_row("SELECT status FROM heartbeats WHERE name = 'nightly'", [], |r| r.get(0))
                .unwrap()
        });
        if st_str == "down" {
            break;
        }
        assert!(hb_wait.elapsed() < Duration::from_secs(5), "heartbeat never turned down");
        thread::sleep(Duration::from_millis(100));
    }
    // 心跳 down 期间 overdue_secs 为非负整数；被心跳引用的渠道/模板禁删（409），但任务解绑与独立临时任务删除不再受阻（200）
    let (_, hbs_down) = cli.json_req("GET", "/api/heartbeats", false, None);
    let hb_down_row = hbs_down["heartbeats"].as_array().unwrap().iter().find(|h| h["name"] == "nightly").unwrap();
    assert_eq!(hb_down_row["status"], "down");
    assert!(hb_down_row["overdue_secs"].as_i64().unwrap() >= 0);
    assert!(hb_down_row["template_id"].is_null());

    // 测试任务与心跳彻底解耦：临时任务创建后可直接删除（200）
    let _tmp_tok = cli
        .json_req(
            "POST",
            "/api/tasks",
            true,
            Some(json!({"name": "ephemeral", "bindings": [{"template_id": tpl_alert, "channel_ids": [ch_ok]}]})),
        )
        .1;
    let tmp_task_id = cli
        .json_req("GET", "/api/tasks", false, None)
        .1["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "ephemeral")
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    assert_eq!(cli.json_req("DELETE", &format!("/api/tasks/{tmp_task_id}"), true, None).0, 200);

    let (st, rec_txt, _, _) = cli.req("POST", &format!("/hb/{hb_tok}"), false, None, None);
    assert_eq!(st, 200);
    assert_eq!(serde_json::from_str::<Value>(&rec_txt).unwrap()["recovered"], true);
    let (_, hbs_up) = cli.json_req("GET", "/api/heartbeats", false, None);
    let hb_up_row = hbs_up["heartbeats"].as_array().unwrap().iter().find(|h| h["name"] == "nightly").unwrap();
    assert!(hb_up_row["overdue_secs"].is_null());

    // Verify webhook received built-in down and recovered cards, and push_logs recorded task_id: null
    let hook_bodies = hook.received.lock().unwrap().clone();
    assert!(hook_bodies.iter().any(|(_, b, _)| b.contains("失联告警") && b.contains("UTC+8")));
    assert!(hook_bodies.iter().any(|(_, b, _)| b.contains("恢复通知") && b.contains("UTC+8")));
    let hb_null_task_log = cli
        .json_req("GET", "/api/messages", false, None)
        .1["messages"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["task_id"].is_null() && m["title"].as_str().is_some_and(|t| t.contains("失联告警")));
    assert!(hb_null_task_log, "expected heartbeat push_log with task_id = null");

    // 额外核验自定义模板心跳测试通知携带完整变量
    let (hct_st, hct_body) = cli.json_req(
        "POST",
        &format!("/api/heartbeats/{hb_custom_id}/test"),
        true,
        Some(json!({"kind": "recovered"})),
    );
    assert_eq!(hct_st, 200);
    assert!(hct_body["title"].as_str().unwrap().contains("nightly-custom"));
    // 停用 1s 周期的 nightly，避免后续维护期测试期间后台调度器异步补写 down 日志
    assert_eq!(
        cli.json_req(
            "PUT",
            &format!("/api/heartbeats/{hb_builtin_id}"),
            true,
            Some(json!({"enabled": false})),
        )
        .0,
        200
    );

    // 5.5 v0.3.0: 400 invalid JSON, 413 >2MB, POST /push/<token> + query precedence,
    // webhook custom headers + HMAC signature, draft preview, log q search,
    // maintenance mode drop/defer + release, active sessions, 409 ref integrity, config export/import
    assert_eq!(cli.raw_req("POST", "/api/templates", true, None, "{bad-json").0, 400);
    assert_eq!(cli.raw_req("POST", &format!("/push/{tok_main}"), false, None, "{bad-json").0, 400);
    let big_body = format!("{{\"x\":\"{}\"}}", "a".repeat(2 * 1024 * 1024 + 128));
    assert_eq!(cli.raw_req("POST", "/api/templates", true, None, &big_body).0, 413);

    // Draft preview (no DB write)
    let (st, pv) = cli.json_req(
        "POST",
        "/api/templates/preview",
        true,
        Some(json!({
            "format": "markdown",
            "title_tpl": "Pre:{{host}}",
            "body_tpl": "**{{msg}}**",
            "sample_vars": {"host": "pi", "msg": "hi"}
        })),
    );
    assert_eq!(st, 200);
    assert_eq!(pv["title"], "Pre:pi");
    assert_eq!(pv["body"], "**hi**");

    // Webhook custom headers + X-Hummingbird-Signature verification
    let ch_sig = cli
        .json_req(
            "POST",
            "/api/channels",
            true,
            Some(json!({
                "type": "webhook",
                "name": "hook-sig",
                "config": {
                    "url": hook.url("/signed"),
                    "secret": "e2e-wh-sec",
                    "headers": {"Authorization": "Bearer e2e-tok", "X-Env": "staging"}
                }
            })),
        )
        .1["id"]
        .as_i64()
        .unwrap();
    let tok_sig = cli
        .json_req(
            "POST",
            "/api/tasks",
            true,
            Some(json!({
                "name": "sig-task",
                "bindings": [
                    {"template_id": tpl_alert, "channel_ids": [ch_sig]},
                    {"template_id": tpl_hb, "channel_ids": [ch_sig]}
                ]
            })),
        )
        .1["token"]
        .as_str()
        .unwrap()
        .to_string();
    // Query template=hb overrides body template=alert
    let (st, qres, _, _) = cli.req(
        "POST",
        "/api/push?template=hb&dedup_key=qd1",
        false,
        Some(&tok_sig),
        Some(json!({"template": "alert", "heartbeat": "sig-check", "status": "ok"})),
    );
    assert_eq!(st, 200);
    assert_eq!(serde_json::from_str::<Value>(&qres).unwrap()["results"][0]["template"], "hb");
    // Symmetric POST /push/<token>?template=alert
    let (st, pres, _, _) = cli.req(
        "POST",
        &format!("/push/{tok_sig}?template=alert"),
        false,
        None,
        Some(json!({"alerts": [], "status": "firing", "msg": "path-direct-xyz"})),
    );
    assert_eq!(st, 200);
    assert_eq!(serde_json::from_str::<Value>(&pres).unwrap()["results"][0]["status"], "ok");
    let signed_req = hook
        .received
        .lock()
        .unwrap()
        .iter()
        .find(|(p, b, _)| p == "/signed" && b.contains("path-direct-xyz"))
        .cloned()
        .expect("signed webhook request received");
    assert_eq!(signed_req.2.get("x-env").map(String::as_str), Some("staging"));
    assert_eq!(signed_req.2.get("authorization").map(String::as_str), Some("Bearer e2e-tok"));
    let expected_sig = format!("sha256={}", hummingbird::channels::hmac_sha256_hex("e2e-wh-sec", &signed_req.1));
    assert_eq!(
        signed_req.2.get("x-hummingbird-signature").map(String::as_str),
        Some(expected_sig.as_str())
    );

    // Log keyword search ?q=
    let (st, qlogs) = cli.json_req("GET", "/api/messages?q=path-direct-xyz", false, None);
    assert_eq!(st, 200);
    assert_eq!(qlogs["total"], 1);

    // Reference integrity 409 on deleting referenced channel & hb-referenced custom template;
    // task unbinding is now decoupled from heartbeats and returns 200.
    assert_eq!(cli.json_req("DELETE", &format!("/api/channels/{ch_ok}"), true, None).0, 409);
    assert_eq!(cli.json_req("DELETE", &format!("/api/channels/{ch_feishu}"), true, None).0, 409);
    assert_eq!(cli.json_req("DELETE", &format!("/api/templates/{tpl_hb}"), true, None).0, 409);
    assert_eq!(
        cli.json_req(
            "PUT",
            &format!("/api/tasks/{main_task_id}"),
            true,
            Some(json!({"bindings": [{"template_id": tpl_alert, "channel_ids": [ch_ok]}]})),
        )
        .0,
        200
    );

    // Maintenance mode drop & defer -> turn off releases queue
    assert_eq!(
        cli.json_req("PUT", "/api/settings", true, Some(json!({"maintenance_mode": "drop"}))).0,
        200
    );
    assert_eq!(
        cli.json_req("GET", "/api/settings", false, None).1["maintenance_active"],
        true
    );
    let (_, md, _, _) = cli.req(
        "POST",
        &format!("/push/{tok_sig}?template=alert"),
        false,
        None,
        Some(json!({"alerts": [], "status": "firing", "msg": "dropped"})),
    );
    assert_eq!(serde_json::from_str::<Value>(&md).unwrap()["results"][0]["status"], "silenced");
    // 维护期任务测试：绕过 drop 拦截、主败后单次测备用并附带 title/fallback，且不写入 push_logs
    let fb_task_id = cli.json_req("GET", "/api/tasks", false, None).1["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "fb-task")
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    let logs_before_test = cli.json_req("GET", "/api/overview", false, None).1["logs_total"].as_i64().unwrap();
    let (tt_st, tt_body) = cli.json_req(
        "POST",
        &format!("/api/tasks/{fb_task_id}/test"),
        true,
        Some(json!({"variables": {"alerts": [], "status": "firing", "msg": "test-under-maint"}})),
    );
    assert_eq!(tt_st, 200);
    let tt_res = tt_body["results"].as_array().unwrap();
    assert_eq!(tt_res.len(), 2);
    assert_eq!(tt_res[0]["fallback"], false);
    assert_eq!(tt_res[0]["status"], "failed");
    assert_eq!(tt_res[1]["fallback"], true);
    assert_eq!(tt_res[1]["status"], "ok");
    assert_eq!(tt_res[1]["title"], "告警:firing");
    assert_eq!(
        cli.json_req("GET", "/api/overview", false, None).1["logs_total"].as_i64().unwrap(),
        logs_before_test
    );

    assert_eq!(
        cli.json_req(
            "PUT",
            "/api/settings",
            true,
            Some(json!({"maintenance_mode": "defer", "maintenance_until": "2030-01-01 00:00:00"})),
        )
        .0,
        200
    );
    assert_eq!(cli.json_req("GET", "/api/queue", false, None).1["paused"], true);
    let (_, mdef, _, _) = cli.req(
        "POST",
        &format!("/push/{tok_sig}?template=alert"),
        false,
        None,
        Some(json!({"alerts": [], "status": "firing", "msg": "maint-deferred-1"})),
    );
    assert_eq!(serde_json::from_str::<Value>(&mdef).unwrap()["results"][0]["status"], "deferred");
    assert_eq!(
        cli.json_req("PUT", "/api/settings", true, Some(json!({"maintenance_mode": "off", "maintenance_until": ""}))).0,
        200
    );
    assert_eq!(
        cli.json_req("GET", "/api/settings", false, None).1["maintenance_active"],
        false
    );
    let maint_wait = Instant::now();
    loop {
        if cli.json_req("GET", "/api/messages?q=maint-deferred-1", false, None).1["total"] == 1 {
            break;
        }
        assert!(maint_wait.elapsed() < Duration::from_secs(5), "maintenance deferred row never flushed");
        thread::sleep(Duration::from_millis(50));
    }

    // Active sessions: login second client, list, block self-revoke (400), revoke other -> 401
    let mut cli2 = Client::new(format!("http://{srv_addr}"));
    assert_eq!(
        cli2.json_req(
            "POST",
            "/api/auth/login",
            false,
            Some(json!({"username": "admin", "password": "NewPassword123!"})),
        )
        .0,
        200
    );
    let (st, sres) = cli.json_req("GET", "/api/auth/sessions", false, None);
    assert_eq!(st, 200);
    let slist = sres["sessions"].as_array().unwrap();
    assert_eq!(slist.len(), 2);
    let cur_sid = slist.iter().find(|s| s["is_current"] == true).unwrap()["id"].as_i64().unwrap();
    let other_sid = slist.iter().find(|s| s["is_current"] == false).unwrap()["id"].as_i64().unwrap();
    assert_eq!(cli.json_req("DELETE", &format!("/api/auth/sessions/{cur_sid}"), true, None).0, 400);
    assert_eq!(cli.json_req("DELETE", &format!("/api/auth/sessions/{other_sid}"), true, None).0, 200);
    assert_eq!(cli2.json_req("GET", "/api/auth/me", false, None).0, 401);

    // Config JSON export (default masked + include_secrets=1)
    let (st, exp_masked) = cli.json_req("GET", "/api/settings/export", false, None);
    assert_eq!(st, 200);
    assert!(!exp_masked.to_string().contains("e2e-wh-sec"));
    assert!(!exp_masked.to_string().contains("e2e-tok"));
    let (st, exp_full) = cli.json_req("GET", "/api/settings/export?include_secrets=1", false, None);
    assert_eq!(st, 200);
    assert_eq!(exp_full["settings"]["ui_theme"], "matrix");
    assert!(exp_full.to_string().contains("e2e-wh-sec"));
    // 导入非法 ui_theme 返回 400 并回滚
    let mut bad_exp = exp_full.clone();
    bad_exp["settings"]["ui_theme"] = json!("invalid");
    assert_eq!(cli.json_req("POST", "/api/settings/import", true, Some(bad_exp)).0, 400);
    assert_eq!(
        cli.json_req("GET", "/api/settings", false, None).1["settings"]["ui_theme"],
        "matrix"
    );
    // Import back in skip mode succeeds idempotently
    let (st, imp_res) = cli.json_req("POST", "/api/settings/import", true, Some(exp_full));
    assert_eq!(st, 200);
    assert_eq!(imp_res["skipped"]["channels"], 6);

    // 6. Settings validation & hot backup & /metrics
    assert_eq!(
        cli.json_req(
            "PUT",
            "/api/settings",
            true,
            Some(json!({"site_title": "ShouldNotStick", "log_retention_days": "abc"})),
        )
        .0,
        400
    );
    assert_eq!(
        cli.json_req("GET", "/api/settings", false, None).1["settings"]["site_title"],
        "蜂鸟 Hummingbird"
    );

    let (st, _, backup_bytes, _) = cli.req("GET", "/api/settings/backup", false, None, None);
    assert_eq!(st, 200);
    assert!(!backup_bytes.is_empty());
    assert!(backup_bytes.starts_with(b"SQLite format 3\0"));
    // Also confirm Content-Length header on streaming backup directly via ureq
    let b_resp = ureq::get(&format!("http://{srv_addr}/api/settings/backup"))
        .set("Cookie", cli.cookie.as_deref().unwrap())
        .call()
        .unwrap();
    let cl: usize = b_resp.header("Content-Length").expect("streaming backup Content-Length").parse().unwrap();
    let mut b2 = Vec::new();
    b_resp.into_reader().read_to_end(&mut b2).unwrap();
    assert_eq!(b2.len(), cl);
    let verify_path = TempDbPath::new("backup-verify");
    std::fs::write(&verify_path.0, &backup_bytes).unwrap();
    let vconn = rusqlite::Connection::open(verify_path.as_str()).unwrap();
    let users_cnt: i64 = vconn
        .query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))
        .unwrap();
    assert_eq!(users_cnt, 1);
    drop(vconn);

    let (st, metrics_txt, _, _) = cli.req("GET", "/metrics", false, None, None);
    assert_eq!(st, 200);
    assert!(metrics_txt.contains("hummingbird_up 1"));
    assert!(metrics_txt.contains("hummingbird_push_total"));
    assert!(!metrics_txt.contains("real-sec"));
    assert!(!metrics_txt.contains("DiskFull"));

    // 7. Graceful shutdown
    let sd_start = Instant::now();
    shutdown.store(true, Ordering::SeqCst);
    state.scheduler.stop();
    server.unblock();
    srv_thread.join().expect("server thread exited cleanly");
    assert!(sd_start.elapsed() < Duration::from_secs(2));
    hook.stop();
}

#[test]
fn concurrency_cap_returns_503_without_spawning() {
    let hook = MockHook::start();
    let db_tmp = TempDbPath::new("conc");
    let db = db::init(db_tmp.as_str());
    let cfg = Config {
        db_path: db_tmp.as_str().to_string(),
        bind_addr: "127.0.0.1:0".into(),
        max_concurrency: 1,
        ..Default::default()
    };
    let state = AppState::new(db, cfg, Arc::new(delivery::RealChannelSender));
    let ch_id = state.db.with_conn(|c| {
        c.execute(
            "INSERT INTO channels (user_id, type, name, config_json, enabled) VALUES (1, 'webhook', 'h', ?1, 1)",
            [json!({"url": hook.url("/hold")}).to_string()],
        )
        .unwrap();
        c.last_insert_rowid()
    });
    let tpl_id = state.db.with_conn(|c| {
        c.execute(
            "INSERT INTO templates (user_id, name, title_tpl, body_tpl, variables_json) VALUES (1, 't', 'T', 'B', '[]')",
            [],
        )
        .unwrap();
        c.last_insert_rowid()
    });
    let tok = hummingbird::task::create(
        &state.db,
        "hold-task",
        &[hummingbird::task::BindingInput {
            template_id: tpl_id,
            channel_ids: vec![ch_id],
            fallback_channel_ids: vec![],
        }],
        None,
        None,
    )
    .unwrap();

    let server = Arc::new(tiny_http::Server::http("127.0.0.1:0").expect("bind server"));
    let srv_addr = server.server_addr().to_ip().unwrap().to_string();
    let shutdown = Arc::new(AtomicBool::new(false));
    let srv_bg = Arc::clone(&server);
    let st_bg = Arc::clone(&state);
    let sd_bg = Arc::clone(&shutdown);
    let srv_thread = thread::spawn(move || {
        serve_listener(srv_bg, st_bg, sd_bg, Duration::from_secs(5));
    });

    // Request 1 occupies the single slot and blocks in /hold
    let base = format!("http://{srv_addr}");
    let tok_c = tok.clone();
    let req1 = thread::spawn(move || {
        let mut c = Client::new(base);
        c.req("POST", &format!("/push/{tok_c}"), false, None, Some(json!({}))).0
    });
    {
        let (lock, cvar) = &*hook.hold_started;
        let mut started = lock.lock().unwrap();
        while !*started {
            started = cvar.wait(started).unwrap();
        }
    }
    // Request 2 hits max_concurrency=1 and gets 503 immediately
    let mut cli2 = Client::new(format!("http://{srv_addr}"));
    let (st2, _) = cli2.json_req("GET", "/api/health", false, None);
    assert_eq!(st2, 503);

    // Release request 1
    {
        let (lock, cvar) = &*hook.hold_release;
        let mut rel = lock.lock().unwrap();
        *rel = true;
        cvar.notify_all();
    }
    assert_eq!(req1.join().unwrap(), 200);

    shutdown.store(true, Ordering::SeqCst);
    state.scheduler.stop();
    server.unblock();
    srv_thread.join().unwrap();
    hook.stop();
}
