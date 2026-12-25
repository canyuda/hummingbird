// 管理 API：渠道 / 模板 / 任务（含绑定与 token）/ 队列 / 设置 / 热备份 / 推送日志（设计 §5）。
// 全部走 session + CSRF 头守卫，由 lib.rs::dispatch 统一路由后进入这里。

use crate::api_auth::{err, Resp};
use crate::channels::{self, MessageFormat, OutMessage};
use crate::delivery;
use crate::http::{ctype, ReqCtx};
use crate::push_log::{self, LogEntry};
use crate::task::{self, TaskUpdate};
use crate::tmpl;
use crate::AppState;
use rusqlite::params;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tiny_http::{Header, Response};

// ---------------------------------------------------------------------------
// 渠道 CRUD + 测试
// ---------------------------------------------------------------------------

pub fn channels_list(state: &AppState) -> Resp {
    let rows = state.db.with_conn(|conn| {
        let mut stmt = conn
            .prepare("SELECT id, type, name, config_json, enabled, created_at FROM channels ORDER BY id")
            .unwrap();
        stmt.query_map([], |r| {
            let ctype: String = r.get(1)?;
            let cfg_raw: String = r.get(3)?;
            let cfg = serde_json::from_str::<Value>(&cfg_raw).unwrap_or(Value::Null);
            let masked = if cfg.is_object() {
                channels::mask_config(&ctype, &cfg)
            } else {
                cfg
            };
            Ok(json!({
                "id": r.get::<_, i64>(0)?,
                "type": ctype,
                "name": r.get::<_, String>(2)?,
                "config": masked,
                "enabled": r.get::<_, i64>(4)? != 0,
                "created_at": r.get::<_, String>(5)?,
            }))
        })
        .unwrap()
        .flatten()
        .collect::<Vec<_>>()
    });
    (200, json!({"channels": rows}), None)
}

pub fn channels_create(state: &AppState, ctx: &ReqCtx) -> Resp {
    let ctype = ctx.body["type"].as_str().unwrap_or_default().to_string();
    if !channels::CHANNEL_TYPES.contains(&ctype.as_str()) {
        return err(400, "invalid channel type");
    }
    let name = ctx.body["name"].as_str().unwrap_or_default().to_string();
    if name.is_empty() {
        return err(400, "name required");
    }
    let config = ctx.body.get("config").cloned().unwrap_or(json!({}));
    let enabled = ctx.body["enabled"].as_bool().unwrap_or(true);
    let id = state.db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO channels (user_id, type, name, config_json, enabled) VALUES (1, ?1, ?2, ?3, ?4)",
            params![ctype, name, config.to_string(), enabled as i64],
        )
        .expect("insert channel");
        conn.last_insert_rowid()
    });
    (200, json!({"id": id}), None)
}

pub fn channels_update(state: &AppState, id: i64, ctx: &ReqCtx) -> Resp {
    state.db.with_conn(|conn| {
        if let Some(name) = ctx.body["name"].as_str() {
            conn.execute("UPDATE channels SET name = ?1 WHERE id = ?2", params![name, id])
                .expect("update channel name");
        }
        if let Some(config) = ctx.body.get("config") {
            let old_row: Option<(String, String)> = conn
                .query_row(
                    "SELECT type, config_json FROM channels WHERE id = ?1",
                    params![id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .ok();
            let merged = match old_row {
                Some((old_type, old_str)) => {
                    let old_cfg = serde_json::from_str::<Value>(&old_str).unwrap_or(json!({}));
                    channels::restore_masked_config(&old_type, config, &old_cfg)
                }
                None => config.clone(),
            };
            conn.execute(
                "UPDATE channels SET config_json = ?1 WHERE id = ?2",
                params![merged.to_string(), id],
            )
            .expect("update channel config");
        }
        if let Some(enabled) = ctx.body["enabled"].as_bool() {
            conn.execute(
                "UPDATE channels SET enabled = ?1 WHERE id = ?2",
                params![enabled as i64, id],
            )
            .expect("update channel enabled");
        }
    });
    (200, json!({"ok": true}), None)
}

pub fn channels_delete(state: &AppState, id: i64) -> Resp {
    state.db.with_conn(|conn| {
        conn.execute("DELETE FROM channels WHERE id = ?1", params![id])
            .expect("delete channel");
    });
    (200, json!({"ok": true}), None)
}

/// 渠道测试：锁外单次发送（允许测试停用渠道以验证连通性，设计 §6）
pub fn channels_test(state: &AppState, id: i64) -> Resp {
    let msg = OutMessage::text(
        "蜂鸟测试消息",
        format!(
            "渠道 #{id} 连通性测试，时间 {}",
            chrono::Utc::now().format("%Y-%m-%d %H:%M:%S")
        ),
    );
    let outcome = delivery::send_once(&state.db, &*state.sender, id, true, &msg);
    if outcome.missing {
        return err(404, "channel not found");
    }
    (
        200,
        json!({
            "ok": outcome.ok,
            "via_proxy": outcome.via_proxy,
            "error": outcome.error,
            "cost_ms": outcome.cost_ms,
        }),
        None,
    )
}

// ---------------------------------------------------------------------------
// 模板 CRUD + 语法校验 + 渲染预览
// ---------------------------------------------------------------------------

fn template_row(r: &rusqlite::Row) -> rusqlite::Result<Value> {
    Ok(json!({
        "id": r.get::<_, i64>(0)?,
        "name": r.get::<_, String>(1)?,
        "title_tpl": r.get::<_, String>(2)?,
        "body_tpl": r.get::<_, String>(3)?,
        "variables": serde_json::from_str::<Value>(&r.get::<_, String>(4)?).unwrap_or(json!([])),
        "format": r.get::<_, String>(5)?,
        "created_at": r.get::<_, String>(6)?,
    }))
}

pub fn templates_list(state: &AppState) -> Resp {
    let rows = state.db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(
                "SELECT id, name, title_tpl, body_tpl, variables_json, format, created_at
                 FROM templates ORDER BY id",
            )
            .unwrap();
        stmt.query_map([], template_row)
            .unwrap()
            .flatten()
            .collect::<Vec<Value>>()
    });
    (200, json!({"templates": rows}), None)
}

fn is_constraint_err(e: &rusqlite::Error) -> bool {
    matches!(
        e,
        rusqlite::Error::SqliteFailure(err, _) if err.code == rusqlite::ErrorCode::ConstraintViolation
    )
}

pub fn templates_create(state: &AppState, ctx: &ReqCtx) -> Resp {
    let name = ctx.body["name"].as_str().unwrap_or_default().to_string();
    if name.is_empty() {
        return err(400, "name required");
    }
    let title_tpl = ctx.body["title_tpl"].as_str().unwrap_or("").to_string();
    let body_tpl = ctx.body["body_tpl"].as_str().unwrap_or("").to_string();
    let format = match ctx.body.get("format").and_then(Value::as_str) {
        Some(f) => match MessageFormat::from_input(f) {
            Ok(fmt) => fmt,
            Err(e) => return err(400, &e),
        },
        None => MessageFormat::Text,
    };
    if let Err(e) = tmpl::validate_syntax(&title_tpl, &body_tpl) {
        return err(400, &e);
    }
    let variables = ctx.body.get("variables").cloned().unwrap_or(json!([]));
    state.db.with_conn(|conn| {
        match conn.execute(
            "INSERT INTO templates (user_id, name, title_tpl, body_tpl, variables_json, format)
             VALUES (1, ?1, ?2, ?3, ?4, ?5)",
            params![name, title_tpl, body_tpl, variables.to_string(), format.as_str()],
        ) {
            Ok(_) => (200, json!({"id": conn.last_insert_rowid()}), None),
            Err(e) if is_constraint_err(&e) => err(409, "template name already exists"),
            Err(e) => panic!("insert template: {e}"),
        }
    })
}

pub fn templates_update(state: &AppState, id: i64, ctx: &ReqCtx) -> Resp {
    let fmt_override = match ctx.body.get("format") {
        Some(v) => match v
            .as_str()
            .ok_or_else(|| "format must be text or markdown".to_string())
            .and_then(MessageFormat::from_input)
        {
            Ok(f) => Some(f),
            Err(e) => return err(400, &e),
        },
        None => None,
    };

    let res = state.db.with_tx(|tx| {
        let current: Option<(String, String)> = tx
            .query_row(
                "SELECT title_tpl, body_tpl FROM templates WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .ok();
        let Some((cur_title, cur_body)) = current else {
            return Err(err(404, "template not found"));
        };
        let next_title = ctx.body["title_tpl"].as_str().unwrap_or(&cur_title);
        let next_body = ctx.body["body_tpl"].as_str().unwrap_or(&cur_body);
        if ctx.body.get("title_tpl").is_some() || ctx.body.get("body_tpl").is_some() {
            if let Err(e) = tmpl::validate_syntax(next_title, next_body) {
                return Err(err(400, &e));
            }
        }
        if let Some(v) = ctx.body["name"].as_str() {
            match tx.execute("UPDATE templates SET name = ?1 WHERE id = ?2", params![v, id]) {
                Ok(_) => {}
                Err(e) if is_constraint_err(&e) => {
                    return Err(err(409, "template name already exists"));
                }
                Err(e) => panic!("update template name: {e}"),
            }
        }
        if let Some(v) = ctx.body["title_tpl"].as_str() {
            tx.execute("UPDATE templates SET title_tpl = ?1 WHERE id = ?2", params![v, id])
                .expect("update template title_tpl");
        }
        if let Some(v) = ctx.body["body_tpl"].as_str() {
            tx.execute("UPDATE templates SET body_tpl = ?1 WHERE id = ?2", params![v, id])
                .expect("update template body_tpl");
        }
        if let Some(v) = ctx.body.get("variables") {
            tx.execute(
                "UPDATE templates SET variables_json = ?1 WHERE id = ?2",
                params![v.to_string(), id],
            )
            .expect("update template variables");
        }
        if let Some(fmt) = fmt_override {
            tx.execute(
                "UPDATE templates SET format = ?1 WHERE id = ?2",
                params![fmt.as_str(), id],
            )
            .expect("update template format");
        }
        Ok(())
    });
    match res {
        Ok(()) => (200, json!({"ok": true}), None),
        Err(resp) => resp,
    }
}

pub fn templates_delete(state: &AppState, id: i64) -> Resp {
    state.db.with_conn(|conn| {
        let bound: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM task_bindings WHERE template_id = ?1",
                params![id],
                |r| r.get(0),
            )
            .expect("count template bindings");
        if bound > 0 {
            return err(409, "template is bound by tasks; unbind first");
        }
        conn.execute("DELETE FROM templates WHERE id = ?1", params![id])
            .expect("delete template");
        (200, json!({"ok": true}), None)
    })
}

/// 渲染预览：传 variables 返回替换后的 title/body/format（语法异常返回 400）
pub fn templates_render(state: &AppState, id: i64, ctx: &ReqCtx) -> Resp {
    let row = state.db.with_conn(|conn| {
        conn.query_row(
            "SELECT title_tpl, body_tpl, variables_json, format FROM templates WHERE id = ?1",
            params![id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            },
        )
        .ok()
    });
    let Some((title_tpl, body_tpl, vars_json, fmt_str)) = row else {
        return err(404, "template not found");
    };
    let caller_vars = ctx.body.get("variables").unwrap_or(&Value::Null);
    match tmpl::render_message_with_format(
        &title_tpl,
        &body_tpl,
        &vars_json,
        caller_vars,
        MessageFormat::from_stored(&fmt_str),
    ) {
        Ok(msg) => (
            200,
            json!({"title": msg.title, "body": msg.body, "format": msg.format.as_str()}),
            None,
        ),
        Err(e) => err(400, &e),
    }
}

// ---------------------------------------------------------------------------
// 任务 CRUD + token 重生成 + 按绑定锁外测试
// ---------------------------------------------------------------------------

pub fn tasks_list(state: &AppState) -> Resp {
    (200, json!({"tasks": task::list(&state.db)}), None)
}

pub fn tasks_create(state: &AppState, ctx: &ReqCtx) -> Resp {
    let name = ctx.body["name"].as_str().unwrap_or_default();
    let Some(bindings_arr) = ctx.body["bindings"].as_array() else {
        return err(400, "bindings required");
    };
    let bindings = task::parse_bindings_input(bindings_arr);
    match task::create(
        &state.db,
        name,
        &bindings,
        ctx.body.get("retry"),
        ctx.body.get("policy"),
    ) {
        Ok(token) => (
            200,
            json!({"ok": true, "token": token, "note": "token 只显示这一次，请保存"}),
            None,
        ),
        Err(e) => e.into_resp(),
    }
}

pub fn tasks_update(state: &AppState, id: i64, ctx: &ReqCtx) -> Resp {
    let patch = TaskUpdate {
        name: ctx.body["name"].as_str(),
        enabled: ctx.body["enabled"].as_bool(),
        retry: ctx.body.get("retry"),
        policy: ctx.body.get("policy"),
        bindings: ctx.body["bindings"].as_array().map(|a| task::parse_bindings_input(a)),
    };
    match task::update(&state.db, id, patch) {
        Ok(()) => (200, json!({"ok": true}), None),
        Err(e) => e.into_resp(),
    }
}

pub fn tasks_delete(state: &AppState, id: i64) -> Resp {
    task::delete(&state.db, id);
    (200, json!({"ok": true}), None)
}

pub fn tasks_regenerate(state: &AppState, id: i64) -> Resp {
    match task::regenerate_token(&state.db, id) {
        Ok(token) => (
            200,
            json!({"ok": true, "token": token, "note": "旧 token 已失效"}),
            None,
        ),
        Err(e) => e.into_resp(),
    }
}

/// 按绑定逐模板逐渠道发测试：锁外单次发送，不阻塞 SQLite Mutex（#c1）
pub fn tasks_test(state: &AppState, id: i64, ctx: &ReqCtx) -> Resp {
    let filter_tpl = ctx.body["template_id"].as_i64();
    let test_vars = ctx.body.get("variables").unwrap_or(&Value::Null);
    let bindings = match task::load_test_bindings(&state.db, id, filter_tpl) {
        Ok(rows) => rows,
        Err(e) => return e.into_resp(),
    };

    let mut results = Vec::new();
    for binding in bindings {
        let msg = match tmpl::render_message_with_format(
            &binding.title_tpl,
            &binding.body_tpl,
            &binding.variables_json,
            test_vars,
            binding.format,
        ) {
            Ok(m) => m,
            Err(e) => return err(400, &e),
        };
        for cid in binding.channel_ids {
            let outcome = delivery::send_once(&state.db, &*state.sender, cid, false, &msg);
            results.push(outcome.to_test_result_json(&binding.template_name));
        }
    }
    (200, json!({"results": results}), None)
}

// ---------------------------------------------------------------------------
// 队列管理（查看 / 取消 / 手动立即触发）
// ---------------------------------------------------------------------------

pub fn queue_list(state: &AppState) -> Resp {
    (200, crate::push::list_queue(&state.db), None)
}

pub fn queue_delete(state: &AppState, id: i64) -> Resp {
    if crate::push::delete_queue_item(&state.db, id) {
        (200, json!({"ok": true}), None)
    } else {
        err(404, "queue item not found")
    }
}

pub fn queue_drain(state: &Arc<AppState>) -> Resp {
    state.scheduler.wake();
    crate::push::trigger_drain(state);
    (200, json!({"ok": true, "triggered": true}), None)
}

// ---------------------------------------------------------------------------
// 日志详情与一键重发
// ---------------------------------------------------------------------------

pub fn messages_detail(state: &AppState, id: i64) -> Resp {
    match push_log::get_message_detail(&state.db, id) {
        Some(detail) => (200, json!({"message": detail}), None),
        None => err(404, "message not found"),
    }
}

pub fn messages_replay(state: &Arc<AppState>, id: i64) -> Resp {
    let Some(src) = push_log::load_replay_source(&state.db, id) else {
        return err(404, "message not found");
    };
    let Some(channel_id) = src.channel_id else {
        return err(400, "original log has no channel_id");
    };
    let msg = OutMessage {
        title: src.title.clone(),
        body: src.content.clone(),
        format: src.format,
    };
    let outcome = delivery::send_once(&state.db, &*state.sender, channel_id, true, &msg);
    let new_log_id = push_log::insert_standalone_log(
        &state.db,
        LogEntry {
            task_id: src.task_id.unwrap_or(0),
            template_id: src.template_id.unwrap_or(0),
            channel_id,
            title: &src.title,
            body: &src.content,
            ok: outcome.ok,
            via_proxy: outcome.via_proxy,
            error: outcome.error.as_deref(),
            cost_ms: outcome.cost_ms,
            retries: 0,
        },
    );
    (
        200,
        json!({
            "ok": outcome.ok,
            "log_id": new_log_id,
            "channel": outcome.channel_name,
            "via_proxy": outcome.via_proxy,
            "error": outcome.error,
            "cost_ms": outcome.cost_ms,
        }),
        None,
    )
}

// ---------------------------------------------------------------------------
// 设置（站点样式 + 保留天数校验）与在线热备份下载
// ---------------------------------------------------------------------------

const SETTING_DEFAULTS: &[(&str, &str)] = &[
    ("site_title", "蜂鸟 Hummingbird"),
    ("site_slogan", "轻量多渠道消息推送网关"),
    ("site_icon", ""),
    ("theme_color", "#16a34a"),
    ("log_retention_days", push_log::DEFAULT_RETENTION_DAYS_STR),
];

fn validate_retention_days(v: &Value) -> Result<String, String> {
    let parsed = match v {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    };
    match parsed {
        Some(d) if (1..=3650).contains(&d) => Ok(d.to_string()),
        _ => Err("log_retention_days must be an integer in 1..=3650".into()),
    }
}

pub fn settings_get(state: &AppState) -> Resp {
    let out = state.db.with_conn(|conn| {
        let mut map = serde_json::Map::new();
        for (k, default) in SETTING_DEFAULTS {
            let v: String = conn
                .query_row("SELECT value FROM settings WHERE key = ?1", params![k], |r| r.get(0))
                .unwrap_or_else(|_| (*default).to_string());
            map.insert((*k).to_string(), json!(v));
        }
        map
    });
    (200, json!({"settings": Value::Object(out)}), None)
}

pub fn settings_put(state: &AppState, ctx: &ReqCtx) -> Resp {
    let Some(obj) = ctx.body.as_object() else {
        return err(400, "json object required");
    };
    let res = state.db.with_tx(|tx| {
        for (k, v) in obj {
            if !SETTING_DEFAULTS.iter().any(|(allowed, _)| allowed == k) {
                return Err(err(400, &format!("unknown setting: {k}")));
            }
            let val = if k == "log_retention_days" {
                match validate_retention_days(v) {
                    Ok(s) => s,
                    Err(e) => return Err(err(400, &e)),
                }
            } else {
                match v {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                }
            };
            tx.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = ?2",
                params![k, val],
            )
            .expect("upsert setting");
        }
        Ok(())
    });
    match res {
        Ok(()) => (200, json!({"ok": true}), None),
        Err(resp) => resp,
    }
}

struct TempBackupFile(PathBuf);

impl TempBackupFile {
    fn new() -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "hb-backup-{}-{}.db",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_file(&path);
        Self(path)
    }
}

impl Drop for TempBackupFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
        let _ = std::fs::remove_file(format!("{}-wal", self.0.display()));
        let _ = std::fs::remove_file(format!("{}-shm", self.0.display()));
    }
}

/// 在线 SQLite 热备份下载：VACUUM INTO 临时文件（短锁）→ 锁外读盘 → Drop 自动清理临时文件
pub fn settings_backup(state: &AppState) -> Response<std::io::Cursor<Vec<u8>>> {
    let tmp = TempBackupFile::new();
    if let Err(e) = state.db.backup_to(&tmp.0) {
        return crate::api_auth::into_response(err(500, &e));
    }
    let bytes = match std::fs::read(&tmp.0) {
        Ok(b) => b,
        Err(e) => {
            return crate::api_auth::into_response(err(500, &format!("read backup failed: {e}")))
        }
    };
    let filename = format!(
        "hummingbird-backup-{}.db",
        chrono::Utc::now().format("%Y%m%d-%H%M%S")
    );
    let disp = Header::from_bytes(
        &b"Content-Disposition"[..],
        format!("attachment; filename=\"{filename}\"").as_bytes(),
    )
    .unwrap();
    Response::from_data(bytes)
        .with_status_code(200)
        .with_header(ctype("application/octet-stream"))
        .with_header(disp)
}

/// 推送日志查询（兼作异步重试 drain 触发点）
pub fn messages_list(state: &Arc<AppState>, ctx: &ReqCtx) -> Resp {
    crate::push::trigger_drain(state);
    (200, push_log::list_messages(&state.db, &ctx.query), None)
}

/// 概览统计（兼作异步重试 drain 触发点）
pub fn overview(state: &Arc<AppState>) -> Resp {
    crate::push::trigger_drain(state);
    (200, push_log::overview(&state.db), None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::TempDb;
    use crate::delivery::test_support::FakeChannelSender;

    fn test_state(sender: Arc<dyn delivery::ChannelSender>) -> (TempDb, Arc<AppState>) {
        let tmp = TempDb::new("admin-test");
        let db_path = tmp.db.with_conn(|c| c.path().unwrap_or("").to_string());
        let state = AppState::new(
            crate::db::init(&db_path),
            crate::config::Config {
                db_path,
                bind_addr: String::new(),
                metrics_token: None,
            },
            sender,
        );
        (tmp, state)
    }

    fn mk_ctx(body: Value) -> ReqCtx {
        ReqCtx {
            method: "POST".into(),
            path: String::new(),
            query: String::new(),
            body,
            ip: String::new(),
            user_agent: String::new(),
            session_token: None,
            bearer_token: None,
            has_xhr_header: true,
        }
    }

    #[test]
    fn templates_update_duplicate_name_and_syntax_validation() {
        let (_tmp, state) = test_state(Arc::new(FakeChannelSender::with_script(vec![])));
        assert_eq!(
            templates_create(&state, &mk_ctx(json!({"name": "a", "format": "markdown"}))).0,
            200
        );
        assert_eq!(templates_create(&state, &mk_ctx(json!({"name": "b"}))).0, 200);
        // 列表回传 format
        let (_, listed, _) = templates_list(&state);
        assert_eq!(listed["templates"][0]["format"], "markdown");
        assert_eq!(listed["templates"][1]["format"], "text");
        // 非法语法拒绝
        assert_eq!(
            templates_create(&state, &mk_ctx(json!({"name": "bad", "body_tpl": "{% if x %}"}))).0,
            400
        );
        let (code, body, _) = templates_update(&state, 2, &mk_ctx(json!({"name": "a"})));
        assert_eq!(code, 409);
        assert!(body["error"].as_str().unwrap().contains("already exists"));
    }

    #[test]
    fn settings_put_validates_log_retention_days_atomically() {
        let (_tmp, state) = test_state(Arc::new(FakeChannelSender::with_script(vec![])));
        let (c1, _, _) = settings_put(
            &state,
            &mk_ctx(json!({"site_title": "ShouldRollback", "log_retention_days": "abc"})),
        );
        assert_eq!(c1, 400);
        let (c2, _, _) = settings_put(&state, &mk_ctx(json!({"log_retention_days": "0"})));
        assert_eq!(c2, 400);
        let (c3, _, _) = settings_put(&state, &mk_ctx(json!({"log_retention_days": "9999"})));
        assert_eq!(c3, 400);
        let (_, got, _) = settings_get(&state);
        assert_eq!(got["settings"]["site_title"], "蜂鸟 Hummingbird");
        assert_eq!(got["settings"]["log_retention_days"], "90");

        let (ok, _, _) = settings_put(&state, &mk_ctx(json!({"log_retention_days": 30})));
        assert_eq!(ok, 200);
        let (_, got2, _) = settings_get(&state);
        assert_eq!(got2["settings"]["log_retention_days"], "30");
    }

    #[test]
    fn message_replay_sends_and_writes_new_log() {
        let sender = Arc::new(FakeChannelSender::with_script(vec![FakeChannelSender::ok()]));
        let (_tmp, state) = test_state(sender.clone());
        let cid = state.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO channels (user_id, type, name, config_json, enabled)
                 VALUES (1, 'webhook', 'h', '{\"url\":\"http://127.0.0.1:1/h\"}', 1)",
                [],
            )
            .unwrap();
            conn.last_insert_rowid()
        });
        let orig_id = push_log::insert_standalone_log(
            &state.db,
            LogEntry {
                task_id: 1,
                template_id: 1,
                channel_id: cid,
                title: "orig-t".into(),
                body: &"x".repeat(100),
                ok: false,
                via_proxy: false,
                error: Some("err"),
                cost_ms: 5,
                retries: 0,
            },
        );
        let (code, body, _) = messages_replay(&state, orig_id);
        assert_eq!(code, 200);
        assert_eq!(body["ok"], true);
        assert!(body["log_id"].as_i64().unwrap() > orig_id);
        assert_eq!(sender.calls(), 1);
    }

    #[test]
    fn settings_backup_returns_valid_sqlite_and_cleans_temp_file() {
        let (_tmp, state) = test_state(Arc::new(FakeChannelSender::with_script(vec![])));
        let resp = settings_backup(&state);
        assert_eq!(resp.status_code().0, 200);
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut resp.into_reader(), &mut bytes).unwrap();
        assert!(bytes.starts_with(b"SQLite format 3\0"));

        // 写回临时路径验证可被 SQLite 正常打开
        let verify = TempBackupFile::new();
        std::fs::write(&verify.0, &bytes).unwrap();
        let conn = rusqlite::Connection::open(&verify.0).unwrap();
        let cnt: i64 = conn
            .query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))
            .unwrap();
        assert_eq!(cnt, 1);
    }
}
