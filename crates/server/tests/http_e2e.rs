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

    // 1. Health & login & CSRF & forced password change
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
    let tpl_orphan = cli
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

    // 5. Heartbeat: unbound rejected, ping, invalid token 401, scheduler down + recovery
    let main_task_id = cli.json_req("GET", "/api/tasks", false, None).1["tasks"][0]["id"]
        .as_i64()
        .unwrap();
    assert_eq!(
        cli.json_req(
            "POST",
            "/api/heartbeats",
            true,
            Some(json!({"name": "bad-hb", "task_id": main_task_id, "template_id": tpl_orphan, "interval_secs": 1, "grace_secs": 0})),
        )
        .0,
        403
    );
    let hb_tok = cli
        .json_req(
            "POST",
            "/api/heartbeats",
            true,
            Some(json!({"name": "nightly", "task_id": main_task_id, "template_id": tpl_hb, "interval_secs": 1, "grace_secs": 0})),
        )
        .1["token"]
        .as_str()
        .unwrap()
        .to_string();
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
    let (st, rec_txt, _, _) = cli.req("POST", &format!("/hb/{hb_tok}"), false, None, None);
    assert_eq!(st, 200);
    assert_eq!(serde_json::from_str::<Value>(&rec_txt).unwrap()["recovered"], true);

    // Verify webhook received both down and recovered
    let hook_bodies = hook.received.lock().unwrap().clone();
    assert!(hook_bodies.iter().any(|(_, b, _)| b.contains("down")));
    assert!(hook_bodies.iter().any(|(_, b, _)| b.contains("recovered")));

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

    // Reference integrity 409 on deleting referenced channel & unbinding/deleting hb-referenced template
    assert_eq!(cli.json_req("DELETE", &format!("/api/channels/{ch_ok}"), true, None).0, 409);
    assert_eq!(cli.json_req("DELETE", &format!("/api/templates/{tpl_hb}"), true, None).0, 409);
    assert_eq!(
        cli.json_req(
            "PUT",
            &format!("/api/tasks/{main_task_id}"),
            true,
            Some(json!({"bindings": [{"template_id": tpl_alert, "channel_ids": [ch_ok]}]})),
        )
        .0,
        409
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
    assert!(exp_full.to_string().contains("e2e-wh-sec"));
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
