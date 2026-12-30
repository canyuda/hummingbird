// 管理 API：渠道 / 模板 / 任务（含绑定与 token）/ 队列 / 设置 / 热备份 / 推送日志（设计 §5）。
// 全部走 session + CSRF 头守卫，由 lib.rs::dispatch 统一路由后进入这里。

use crate::api_auth::{err, DomainError, Resp};
use crate::channels::{self, MessageFormat, OutMessage};
use crate::db;
use crate::delivery;
use crate::heartbeat::{self, HeartbeatCreate, HeartbeatUpdate};
use crate::http::{ctype, ReqCtx};
use crate::noise::{self, MaintenanceMode, MaintenanceWindow, TaskPolicy};
use crate::push_log::{self, LogEntry};
use crate::retry::RetryPolicy;
use crate::task::{self, TaskUpdate};
use crate::tmpl;
use crate::AppState;
use rusqlite::{params, Transaction};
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
        let stats_7d: std::collections::HashMap<i64, (i64, i64)> = conn
            .prepare(
                "SELECT channel_id,
                        COALESCE(SUM(CASE WHEN status = 'ok' THEN 1 ELSE 0 END), 0),
                        COALESCE(SUM(CASE WHEN status != 'ok' THEN 1 ELSE 0 END), 0)
                 FROM push_logs
                 WHERE user_id = 1 AND channel_id IS NOT NULL
                   AND created_at >= date('now', '-6 days', 'start of day')
                 GROUP BY channel_id",
            )
            .unwrap()
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, (r.get::<_, i64>(1)?, r.get::<_, i64>(2)?))))
            .unwrap()
            .flatten()
            .collect();
        let last_ok_map: std::collections::HashMap<i64, String> = conn
            .prepare(
                "SELECT channel_id, MAX(created_at)
                 FROM push_logs
                 WHERE user_id = 1 AND channel_id IS NOT NULL AND status = 'ok'
                 GROUP BY channel_id",
            )
            .unwrap()
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
            .unwrap()
            .flatten()
            .collect();

        let mut stmt = conn
            .prepare("SELECT id, type, name, config_json, enabled, created_at FROM channels ORDER BY id")
            .unwrap();
        stmt.query_map([], |r| {
            let id: i64 = r.get(0)?;
            let ctype: String = r.get(1)?;
            let cfg_raw: String = r.get(3)?;
            let cfg = serde_json::from_str::<Value>(&cfg_raw).unwrap_or(Value::Null);
            let masked = if cfg.is_object() {
                channels::mask_config(&ctype, &cfg)
            } else {
                cfg
            };
            let (ok_7d, failed_7d) = stats_7d.get(&id).copied().unwrap_or((0, 0));
            let last_ok_at = last_ok_map.get(&id).cloned();
            Ok(json!({
                "id": id,
                "type": ctype,
                "name": r.get::<_, String>(2)?,
                "config": masked,
                "enabled": r.get::<_, i64>(4)? != 0,
                "created_at": r.get::<_, String>(5)?,
                "ok_7d": ok_7d,
                "failed_7d": failed_7d,
                "last_ok_at": last_ok_at,
            }))
        })
        .unwrap()
        .flatten()
        .collect::<Vec<_>>()
    });
    (200, json!({"channels": rows}), None)
}

fn channel_create_in_tx(
    tx: &Transaction<'_>,
    ctype: &str,
    raw_name: &str,
    config_opt: Option<&Value>,
    enabled: bool,
) -> Result<i64, DomainError> {
    if !channels::CHANNEL_TYPES.contains(&ctype) {
        return Err(DomainError::BadRequest(format!("invalid channel type: {ctype}")));
    }
    let name = raw_name.trim();
    if name.is_empty() {
        return Err(DomainError::BadRequest("name required".into()));
    }
    let config = match config_opt {
        Some(v) if v.is_object() => v.clone(),
        None => json!({}),
        Some(_) => return Err(DomainError::BadRequest("channel config must be an object".into())),
    };
    tx.execute(
        "INSERT INTO channels (user_id, type, name, config_json, enabled) VALUES (1, ?1, ?2, ?3, ?4)",
        params![ctype, name, config.to_string(), enabled as i64],
    )
    .expect("insert channel");
    Ok(tx.last_insert_rowid())
}

fn channel_update_in_tx(
    tx: &Transaction<'_>,
    id: i64,
    body: &Value,
) -> Result<(), DomainError> {
    let old_row: Option<(String, String)> = tx
        .query_row(
            "SELECT type, config_json FROM channels WHERE id = ?1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok();
    let Some((old_type, old_str)) = old_row else {
        return Err(DomainError::NotFound("channel not found".into()));
    };
    if let Some(name_val) = body.get("name") {
        let Some(name_raw) = name_val.as_str() else {
            return Err(DomainError::BadRequest("name required".into()));
        };
        let name = name_raw.trim();
        if name.is_empty() {
            return Err(DomainError::BadRequest("name required".into()));
        }
        tx.execute("UPDATE channels SET name = ?1 WHERE id = ?2", params![name, id])
            .expect("update channel name");
    }
    // 显式忽略请求体中的 type 字段，防止切换渠道类型造成配置语义错配
    if let Some(config) = body.get("config") {
        if !config.is_object() {
            return Err(DomainError::BadRequest("channel config must be an object".into()));
        }
        let old_cfg = serde_json::from_str::<Value>(&old_str).unwrap_or(json!({}));
        let merged = channels::restore_masked_config(&old_type, config, &old_cfg);
        tx.execute(
            "UPDATE channels SET config_json = ?1 WHERE id = ?2",
            params![merged.to_string(), id],
        )
        .expect("update channel config");
    }
    if let Some(enabled) = body["enabled"].as_bool() {
        tx.execute(
            "UPDATE channels SET enabled = ?1 WHERE id = ?2",
            params![enabled as i64, id],
        )
        .expect("update channel enabled");
    }
    Ok(())
}

pub fn channels_create(state: &AppState, ctx: &ReqCtx) -> Resp {
    let ctype = ctx.body["type"].as_str().unwrap_or_default();
    let raw_name = ctx.body["name"].as_str().unwrap_or_default();
    let enabled = ctx.body["enabled"].as_bool().unwrap_or(true);
    match state
        .db
        .with_tx(|tx| channel_create_in_tx(tx, ctype, raw_name, ctx.body.get("config"), enabled))
    {
        Ok(id) => (200, json!({"id": id}), None),
        Err(e) => e.into_resp(),
    }
}

pub fn channels_update(state: &AppState, id: i64, ctx: &ReqCtx) -> Resp {
    match state.db.with_tx(|tx| channel_update_in_tx(tx, id, &ctx.body)) {
        Ok(()) => (200, json!({"ok": true}), None),
        Err(e) => e.into_resp(),
    }
}

fn channel_ids_contain(raw: &str, target: i64) -> bool {
    serde_json::from_str::<Value>(raw)
        .ok()
        .and_then(|v| v.as_array().cloned())
        .map(|arr| arr.iter().any(|x| x.as_i64() == Some(target)))
        .unwrap_or(false)
}

pub fn channels_delete(state: &AppState, id: i64) -> Resp {
    state.db.with_tx(|tx| {
        let mut stmt = tx
            .prepare("SELECT channel_ids_json, fallback_channel_ids_json FROM task_bindings")
            .expect("query task_bindings");
        let task_ref = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .expect("map task_bindings")
            .flatten()
            .any(|(primary, fallback)| {
                channel_ids_contain(&primary, id) || channel_ids_contain(&fallback, id)
            });
        drop(stmt);
        let mut hb_stmt = tx
            .prepare("SELECT channel_ids_json, fallback_channel_ids_json FROM heartbeats")
            .expect("query heartbeats");
        let hb_ref = hb_stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .expect("map heartbeats")
            .flatten()
            .any(|(primary, fallback)| {
                channel_ids_contain(&primary, id) || channel_ids_contain(&fallback, id)
            });
        drop(hb_stmt);
        if task_ref || hb_ref {
            return Err(err(
                409,
                "channel is referenced by tasks or heartbeats; unbind first",
            ));
        }
        tx.execute("DELETE FROM channels WHERE id = ?1", params![id])
            .expect("delete channel");
        Ok(())
    })
    .map(|()| (200, json!({"ok": true}), None))
    .unwrap_or_else(|resp| resp)
}

/// 渠道测试：锁外单次发送（允许测试停用渠道以验证连通性，设计 §6）
pub fn channels_test(state: &AppState, id: i64) -> Resp {
    let offset_min = noise::load_display_tz_offset_min(&state.db);
    let now_utc = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let msg = OutMessage::text(
        "蜂鸟测试消息",
        format!(
            "渠道 #{id} 连通性测试，时间 {}",
            noise::format_utc_with_tz(&now_utc, offset_min)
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

fn template_create_in_tx(
    tx: &Transaction<'_>,
    raw_name: &str,
    format_opt: Option<&Value>,
    title_tpl: &str,
    body_tpl: &str,
    variables: Option<&Value>,
) -> Result<i64, DomainError> {
    let name = raw_name.trim();
    if name.is_empty() {
        return Err(DomainError::BadRequest("name required".into()));
    }
    let format = match format_opt {
        Some(v) => v
            .as_str()
            .ok_or_else(|| "format must be text or markdown".to_string())
            .and_then(MessageFormat::from_input)
            .map_err(DomainError::BadRequest)?,
        None => MessageFormat::Text,
    };
    tmpl::validate_syntax(title_tpl, body_tpl).map_err(DomainError::BadRequest)?;
    let vars = variables.cloned().unwrap_or(json!([]));
    match tx.execute(
        "INSERT INTO templates (user_id, name, title_tpl, body_tpl, variables_json, format)
         VALUES (1, ?1, ?2, ?3, ?4, ?5)",
        params![name, title_tpl, body_tpl, vars.to_string(), format.as_str()],
    ) {
        Ok(_) => Ok(tx.last_insert_rowid()),
        Err(e) if db::is_constraint_err(&e) => {
            Err(DomainError::Conflict("template name already exists".into()))
        }
        Err(e) => panic!("insert template: {e}"),
    }
}

fn template_update_in_tx(
    tx: &Transaction<'_>,
    id: i64,
    body: &Value,
) -> Result<(), DomainError> {
    let fmt_override = match body.get("format") {
        Some(v) => Some(
            v.as_str()
                .ok_or_else(|| "format must be text or markdown".to_string())
                .and_then(MessageFormat::from_input)
                .map_err(DomainError::BadRequest)?,
        ),
        None => None,
    };
    let current: Option<(String, String)> = tx
        .query_row(
            "SELECT title_tpl, body_tpl FROM templates WHERE id = ?1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok();
    let Some((cur_title, cur_body)) = current else {
        return Err(DomainError::NotFound("template not found".into()));
    };
    let next_title = body["title_tpl"].as_str().unwrap_or(&cur_title);
    let next_body = body["body_tpl"].as_str().unwrap_or(&cur_body);
    if body.get("title_tpl").is_some() || body.get("body_tpl").is_some() {
        tmpl::validate_syntax(next_title, next_body).map_err(DomainError::BadRequest)?;
    }
    if let Some(name_val) = body.get("name") {
        let Some(raw) = name_val.as_str() else {
            return Err(DomainError::BadRequest("name required".into()));
        };
        let name = raw.trim();
        if name.is_empty() {
            return Err(DomainError::BadRequest("name required".into()));
        }
        match tx.execute("UPDATE templates SET name = ?1 WHERE id = ?2", params![name, id]) {
            Ok(_) => {}
            Err(e) if db::is_constraint_err(&e) => {
                return Err(DomainError::Conflict("template name already exists".into()));
            }
            Err(e) => panic!("update template name: {e}"),
        }
    }
    if let Some(v) = body["title_tpl"].as_str() {
        tx.execute("UPDATE templates SET title_tpl = ?1 WHERE id = ?2", params![v, id])
            .expect("update template title_tpl");
    }
    if let Some(v) = body["body_tpl"].as_str() {
        tx.execute("UPDATE templates SET body_tpl = ?1 WHERE id = ?2", params![v, id])
            .expect("update template body_tpl");
    }
    if let Some(v) = body.get("variables") {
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
}

pub fn templates_create(state: &AppState, ctx: &ReqCtx) -> Resp {
    let raw_name = ctx.body["name"].as_str().unwrap_or_default();
    let title_tpl = ctx.body["title_tpl"].as_str().unwrap_or("");
    let body_tpl = ctx.body["body_tpl"].as_str().unwrap_or("");
    match state.db.with_tx(|tx| {
        template_create_in_tx(
            tx,
            raw_name,
            ctx.body.get("format"),
            title_tpl,
            body_tpl,
            ctx.body.get("variables"),
        )
    }) {
        Ok(id) => (200, json!({"id": id}), None),
        Err(e) => e.into_resp(),
    }
}

pub fn templates_update(state: &AppState, id: i64, ctx: &ReqCtx) -> Resp {
    match state.db.with_tx(|tx| template_update_in_tx(tx, id, &ctx.body)) {
        Ok(()) => (200, json!({"ok": true}), None),
        Err(e) => e.into_resp(),
    }
}

pub fn templates_delete(state: &AppState, id: i64) -> Resp {
    state.db.with_tx(|tx| {
        let bound: i64 = tx
            .query_row(
                "SELECT COUNT(*) FROM task_bindings WHERE template_id = ?1",
                params![id],
                |r| r.get(0),
            )
            .expect("count template bindings");
        if bound > 0 {
            return Err(err(409, "template is bound by tasks; unbind first"));
        }
        let hb_bound: i64 = tx
            .query_row(
                "SELECT COUNT(*) FROM heartbeats WHERE template_id = ?1",
                params![id],
                |r| r.get(0),
            )
            .expect("count template heartbeats");
        if hb_bound > 0 {
            return Err(err(409, "template is referenced by heartbeats; update or delete them first"));
        }
        tx.execute("DELETE FROM templates WHERE id = ?1", params![id])
            .expect("delete template");
        Ok(())
    })
    .map(|()| (200, json!({"ok": true}), None))
    .unwrap_or_else(|resp| resp)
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

/// 免保存草稿预览：合并 variables 默认值与 sample_vars，零数据库写入
pub fn templates_preview(ctx: &ReqCtx) -> Resp {
    let title_tpl = ctx.body["title_tpl"].as_str().unwrap_or("");
    let body_tpl = ctx.body["body_tpl"].as_str().unwrap_or("");
    let format = match ctx.body.get("format").and_then(Value::as_str) {
        Some(f) => match MessageFormat::from_input(f) {
            Ok(fmt) => fmt,
            Err(e) => return err(400, &e),
        },
        None => MessageFormat::Text,
    };
    if let Err(e) = tmpl::validate_syntax(title_tpl, body_tpl) {
        return err(400, &e);
    }
    let vars_json = ctx
        .body
        .get("variables")
        .cloned()
        .unwrap_or(json!([]))
        .to_string();
    let sample_vars = ctx.body.get("sample_vars").unwrap_or(&Value::Null);
    match tmpl::render_message_with_format(title_tpl, body_tpl, &vars_json, sample_vars, format) {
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
    match task::delete(&state.db, id) {
        Ok(()) => (200, json!({"ok": true}), None),
        Err(e) => e.into_resp(),
    }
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

/// 按绑定逐模板逐渠道发测试：锁外单次发送，绕过维护/静默/去重拦截且不写 push_logs；
/// 当某绑定下主渠道全部失败时，按序单次测试备用渠道（任一成功即停）。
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
        let mut any_primary_ok = false;
        for cid in binding.channel_ids {
            let outcome = delivery::send_once(&state.db, &*state.sender, cid, false, &msg);
            if outcome.ok {
                any_primary_ok = true;
            }
            results.push(outcome.to_test_result_json(&binding.template_name, &msg.title, false));
        }
        if !any_primary_ok && !binding.fallback_channel_ids.is_empty() {
            for fb_cid in binding.fallback_channel_ids {
                let outcome = delivery::send_once(&state.db, &*state.sender, fb_cid, false, &msg);
                let ok = outcome.ok;
                results.push(outcome.to_test_result_json(&binding.template_name, &msg.title, true));
                if ok {
                    break;
                }
            }
        }
    }
    (200, json!({"results": results}), None)
}

// ---------------------------------------------------------------------------
// 失联告警管理薄 HTTP 适配（领域原语见 heartbeat.rs）
// ---------------------------------------------------------------------------

pub fn heartbeats_list(state: &AppState) -> Resp {
    (200, json!({"heartbeats": heartbeat::list(&state.db)}), None)
}

fn parse_req_id_list(val: Option<&Value>, field: &str) -> Result<Option<Vec<i64>>, Resp> {
    let Some(v) = val else {
        return Ok(None);
    };
    let Some(arr) = v.as_array() else {
        return Err(err(400, &format!("{field} must be an array")));
    };
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(id) = item.as_i64() else {
            return Err(err(400, &format!("{field} must contain integer ids")));
        };
        out.push(id);
    }
    Ok(Some(out))
}

fn parse_template_id_opt(v: &Value) -> Option<i64> {
    match v {
        Value::Null => None,
        Value::Number(n) => Some(n.as_i64().unwrap_or(0)),
        _ => Some(0),
    }
}

pub fn heartbeats_create(state: &AppState, ctx: &ReqCtx) -> Resp {
    let grace_secs = match ctx.body.get("grace_secs") {
        None => 60,
        Some(v) => v.as_i64().unwrap_or(-1),
    };
    let channel_ids = match parse_req_id_list(ctx.body.get("channel_ids"), "channel_ids") {
        Ok(Some(v)) => v,
        Ok(None) => return err(400, "channel_ids required"),
        Err(resp) => return resp,
    };
    let fallback_channel_ids =
        match parse_req_id_list(ctx.body.get("fallback_channel_ids"), "fallback_channel_ids") {
            Ok(Some(v)) => v,
            Ok(None) => vec![],
            Err(resp) => return resp,
        };
    let template_id = ctx.body.get("template_id").and_then(parse_template_id_opt);
    let input = HeartbeatCreate {
        name: ctx.body["name"].as_str().unwrap_or_default(),
        enabled: ctx.body["enabled"].as_bool().unwrap_or(true),
        channel_ids,
        fallback_channel_ids,
        template_id,
        interval_secs: ctx.body["interval_secs"].as_i64().unwrap_or(0),
        grace_secs,
    };
    match heartbeat::create(&state.db, input) {
        Ok((id, issued)) => (
            200,
            json!({
                "ok": true,
                "id": id,
                "token": issued.plaintext,
                "note": "token 只显示这一次，请保存",
            }),
            None,
        ),
        Err(e) => e.into_resp(),
    }
}

pub fn heartbeats_update(state: &AppState, id: i64, ctx: &ReqCtx) -> Resp {
    let channel_ids = match parse_req_id_list(ctx.body.get("channel_ids"), "channel_ids") {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let fallback_channel_ids =
        match parse_req_id_list(ctx.body.get("fallback_channel_ids"), "fallback_channel_ids") {
            Ok(v) => v,
            Err(resp) => return resp,
        };
    let template_id = ctx.body.get("template_id").map(parse_template_id_opt);
    let patch = HeartbeatUpdate {
        name: ctx.body.get("name").map(|v| v.as_str().unwrap_or("")),
        enabled: ctx.body["enabled"].as_bool(),
        channel_ids,
        fallback_channel_ids,
        template_id,
        interval_secs: ctx.body.get("interval_secs").map(|v| v.as_i64().unwrap_or(0)),
        grace_secs: ctx.body.get("grace_secs").map(|v| v.as_i64().unwrap_or(-1)),
    };
    match heartbeat::update(&state.db, id, patch) {
        Ok(()) => (200, json!({"ok": true}), None),
        Err(e) => e.into_resp(),
    }
}

/// 失联告警单次实况测试通知：锁外单次实发（主全败按序单次测备用），绕过维护、不改状态且不写 push_logs
pub fn heartbeats_test(state: &AppState, id: i64, ctx: &ReqCtx) -> Resp {
    let kind_raw = match ctx.body.get("kind") {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_str() {
            Some(s) => Some(s),
            None => return err(400, "kind must be 'down' or 'recovered'"),
        },
    };
    let kind = match heartbeat::HeartbeatAlertKind::from_input(kind_raw) {
        Ok(k) => k,
        Err(e) => return err(400, e),
    };
    let Some(snap) = heartbeat::load_snapshot(&state.db, id) else {
        return err(404, "heartbeat not found");
    };
    let (overdue_sim, downtime_sim) = match kind {
        heartbeat::HeartbeatAlertKind::Down => (Some(snap.overdue_secs.unwrap_or(60).max(1)), None),
        heartbeat::HeartbeatAlertKind::Recovered => (None, Some(120)),
    };
    let msg = match heartbeat::build_heartbeat_message(
        &state.db,
        &snap,
        kind,
        chrono::Utc::now(),
        overdue_sim,
        downtime_sim,
    ) {
        Ok(m) => m,
        Err(e) => return err(400, &e),
    };
    let mut results = Vec::new();
    let mut any_primary_ok = false;
    for cid in snap.channel_ids {
        let outcome = delivery::send_once(&state.db, &*state.sender, cid, false, &msg);
        if outcome.ok {
            any_primary_ok = true;
        }
        results.push(outcome.to_test_result_json(&snap.name, &msg.title, false));
    }
    if !any_primary_ok && !snap.fallback_channel_ids.is_empty() {
        for fb_cid in snap.fallback_channel_ids {
            let outcome = delivery::send_once(&state.db, &*state.sender, fb_cid, false, &msg);
            let ok = outcome.ok;
            results.push(outcome.to_test_result_json(&snap.name, &msg.title, true));
            if ok {
                break;
            }
        }
    }
    (200, json!({"results": results, "title": msg.title}), None)
}

pub fn heartbeats_delete(state: &AppState, id: i64) -> Resp {
    heartbeat::delete(&state.db, id);
    (200, json!({"ok": true}), None)
}

pub fn heartbeats_regenerate(state: &AppState, id: i64) -> Resp {
    match heartbeat::regenerate_token(&state.db, id) {
        Ok(issued) => (
            200,
            json!({"ok": true, "token": issued.plaintext, "note": "旧 token 已失效"}),
            None,
        ),
        Err(e) => e.into_resp(),
    }
}

// ---------------------------------------------------------------------------
// 队列管理（查看 / 取消 / 手动立即触发）
// ---------------------------------------------------------------------------

pub fn queue_list(state: &AppState) -> Resp {
    (200, crate::queue::list(&state.db), None)
}

pub fn queue_delete(state: &AppState, id: i64) -> Resp {
    if crate::queue::cancel(&state.db, id) {
        (200, json!({"ok": true}), None)
    } else {
        err(404, "queue item not found")
    }
}

pub fn queue_drain(state: &Arc<AppState>) -> Resp {
    let processed = crate::queue::drain(state);
    state.scheduler.wake();
    (200, json!({"ok": true, "triggered": true, "processed": processed}), None)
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
            task_id: src.task_id,
            template_id: src.template_id,
            channel_id,
            title: &src.title,
            body: &src.content,
            ok: outcome.ok,
            via_proxy: outcome.via_proxy,
            error: outcome.error.as_deref(),
            cost_ms: outcome.cost_ms,
            retries: 0,
            is_fallback: src.is_fallback,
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
    ("theme_color", "#10b981"),
    ("ui_theme", crate::db::DEFAULT_UI_THEME),
    ("log_retention_days", push_log::DEFAULT_RETENTION_DAYS_STR),
    ("display_tz_offset_min", noise::DEFAULT_DISPLAY_TZ_OFFSET_MIN_STR),
    ("maintenance_mode", "off"),
    ("maintenance_until", ""),
];

const PUBLIC_SITE_KEYS: &[&str] = &[
    "site_title",
    "site_slogan",
    "site_icon",
    "theme_color",
    "ui_theme",
];

fn validate_ui_theme(v: &Value) -> Result<String, String> {
    match v.as_str() {
        Some(s) if crate::db::ALLOWED_UI_THEMES.contains(&s) => Ok(s.to_string()),
        _ => Err(format!(
            "ui_theme must be one of: {}",
            crate::db::ALLOWED_UI_THEMES.join(", ")
        )),
    }
}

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

fn apply_settings_in_tx(
    tx: &Transaction<'_>,
    obj: &serde_json::Map<String, Value>,
) -> Result<(usize, bool), DomainError> {
    let mut count = 0usize;
    let mut turned_off_maintenance = false;
    for (k, v) in obj {
        if !SETTING_DEFAULTS.iter().any(|(allowed, _)| allowed == k) {
            return Err(DomainError::BadRequest(format!("unknown setting: {k}")));
        }
        let val = match k.as_str() {
            "log_retention_days" => validate_retention_days(v).map_err(DomainError::BadRequest)?,
            "display_tz_offset_min" => {
                noise::validate_display_tz_offset(v).map_err(DomainError::BadRequest)?
            }
            "ui_theme" => validate_ui_theme(v).map_err(DomainError::BadRequest)?,
            "maintenance_mode" => MaintenanceMode::from_input(v)
                .map(|m| m.as_str().to_string())
                .map_err(DomainError::BadRequest)?,
            "maintenance_until" => {
                noise::normalize_maintenance_until(v).map_err(DomainError::BadRequest)?
            }
            _ => match v {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            },
        };
        if k == "maintenance_mode" && val == "off" {
            turned_off_maintenance = true;
        }
        tx.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = ?2",
            params![k, val],
        )
        .expect("upsert setting");
        count += 1;
    }
    if turned_off_maintenance {
        crate::queue::release_maintenance_deferred_in_tx(tx);
    }
    Ok((count, turned_off_maintenance))
}

pub fn site_public_get(state: &AppState) -> Resp {
    let out = state.db.with_conn(|conn| {
        let mut map = serde_json::Map::new();
        for key in PUBLIC_SITE_KEYS {
            let default = SETTING_DEFAULTS
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, d)| *d)
                .unwrap_or("");
            let v: String = conn
                .query_row("SELECT value FROM settings WHERE key = ?1", params![key], |r| r.get(0))
                .unwrap_or_else(|_| default.to_string());
            map.insert((*key).to_string(), json!(v));
        }
        map
    });
    (200, Value::Object(out), None)
}

pub fn settings_get(state: &AppState) -> Resp {
    let (out, maintenance_active) = state.db.with_conn(|conn| {
        let mut map = serde_json::Map::new();
        for (k, default) in SETTING_DEFAULTS {
            let v: String = conn
                .query_row("SELECT value FROM settings WHERE key = ?1", params![k], |r| r.get(0))
                .unwrap_or_else(|_| (*default).to_string());
            map.insert((*k).to_string(), json!(v));
        }
        let maint = MaintenanceWindow::from_stored(
            map.get("maintenance_mode").and_then(Value::as_str).unwrap_or("off"),
            map.get("maintenance_until").and_then(Value::as_str).unwrap_or(""),
        );
        let active = maint.is_active_at(chrono::Utc::now());
        (map, active)
    });
    (
        200,
        json!({"settings": Value::Object(out), "maintenance_active": maintenance_active}),
        None,
    )
}

pub fn settings_put(state: &AppState, ctx: &ReqCtx) -> Resp {
    let Some(obj) = ctx.body.as_object() else {
        return err(400, "json object required");
    };
    match state.db.with_tx(|tx| apply_settings_in_tx(tx, obj)) {
        Ok((_, turned_off_maintenance)) => {
            if turned_off_maintenance {
                state.scheduler.wake();
            }
            (200, json!({"ok": true}), None)
        }
        Err(e) => e.into_resp(),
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

struct TempFileStream {
    // 必须先声明 file，再声明 _guard：Drop 顺序保证 Windows 下先关闭文件句柄再删临时文件
    file: std::fs::File,
    _guard: TempBackupFile,
}

impl std::io::Read for TempFileStream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.file.read(buf)
    }
}

/// 在线 SQLite 流式热备份下载：VACUUM INTO 临时文件（短锁）→ 锁外文件流式输出（O(1) 堆内存）→ Drop 自动清理
pub fn settings_backup(state: &AppState) -> crate::ResponseBox {
    let tmp = TempBackupFile::new();
    if let Err(e) = state.db.backup_to(&tmp.0) {
        return crate::box_resp(crate::api_auth::into_response(err(500, &e)));
    }
    let file = match std::fs::File::open(&tmp.0) {
        Ok(f) => f,
        Err(e) => {
            return crate::box_resp(crate::api_auth::into_response(err(
                500,
                &format!("open backup failed: {e}"),
            )))
        }
    };
    let file_len = match file.metadata() {
        Ok(m) => m.len() as usize,
        Err(e) => {
            return crate::box_resp(crate::api_auth::into_response(err(
                500,
                &format!("stat backup failed: {e}"),
            )))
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
    let stream = TempFileStream { file, _guard: tmp };
    Response::new(
        tiny_http::StatusCode(200),
        vec![ctype("application/octet-stream"), disp],
        Box::new(stream) as Box<dyn std::io::Read + Send>,
        Some(file_len),
        None,
    )
    .with_chunked_threshold(usize::MAX)
}

// ---------------------------------------------------------------------------
// 配置 JSON 导出（默认脱敏）与单事务原子导入（按名称跨库引用）
// ---------------------------------------------------------------------------

pub fn settings_export(state: &AppState, ctx: &ReqCtx) -> Resp {
    let include_secrets = form_urlencoded::parse(ctx.query.as_bytes())
        .any(|(k, v)| k == "include_secrets" && (v == "1" || v.eq_ignore_ascii_case("true")));

    let payload = state.db.with_conn(|conn| {
        let mut settings_map = serde_json::Map::new();
        for (k, default) in SETTING_DEFAULTS {
            let v: String = conn
                .query_row("SELECT value FROM settings WHERE key = ?1", params![k], |r| r.get(0))
                .unwrap_or_else(|_| (*default).to_string());
            settings_map.insert((*k).to_string(), json!(v));
        }

        let mut ch_names: std::collections::HashMap<i64, String> = std::collections::HashMap::new();
        let channels_out: Vec<Value> = conn
            .prepare("SELECT id, name, type, config_json, enabled FROM channels ORDER BY id")
            .unwrap()
            .query_map([], |r| {
                let id: i64 = r.get(0)?;
                let name: String = r.get(1)?;
                let ctype: String = r.get(2)?;
                let cfg_raw: String = r.get(3)?;
                let enabled = r.get::<_, i64>(4)? != 0;
                Ok((id, name, ctype, cfg_raw, enabled))
            })
            .unwrap()
            .flatten()
            .map(|(id, name, ctype, cfg_raw, enabled)| {
                ch_names.insert(id, name.clone());
                let cfg = serde_json::from_str::<Value>(&cfg_raw).unwrap_or(json!({}));
                let exported_cfg = if !include_secrets && cfg.is_object() {
                    channels::mask_config(&ctype, &cfg)
                } else {
                    cfg
                };
                json!({"name": name, "type": ctype, "config": exported_cfg, "enabled": enabled})
            })
            .collect();

        let mut tpl_names: std::collections::HashMap<i64, String> = std::collections::HashMap::new();
        let templates_out: Vec<Value> = conn
            .prepare(
                "SELECT id, name, format, title_tpl, body_tpl, variables_json
                 FROM templates ORDER BY id",
            )
            .unwrap()
            .query_map([], |r| {
                let id: i64 = r.get(0)?;
                let name: String = r.get(1)?;
                let format: String = r.get(2)?;
                let title_tpl: String = r.get(3)?;
                let body_tpl: String = r.get(4)?;
                let vars_raw: String = r.get(5)?;
                Ok((id, name, format, title_tpl, body_tpl, vars_raw))
            })
            .unwrap()
            .flatten()
            .map(|(id, name, format, title_tpl, body_tpl, vars_raw)| {
                tpl_names.insert(id, name.clone());
                json!({
                    "name": name,
                    "format": format,
                    "title_tpl": title_tpl,
                    "body_tpl": body_tpl,
                    "variables": serde_json::from_str::<Value>(&vars_raw).unwrap_or(json!([])),
                })
            })
            .collect();

        let map_cids = |raw: &str| -> Vec<String> {
            serde_json::from_str::<Value>(raw)
                .ok()
                .and_then(|v| v.as_array().cloned())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_i64())
                        .filter_map(|cid| ch_names.get(&cid).cloned())
                        .collect()
                })
                .unwrap_or_default()
        };

        let mut _task_names: std::collections::HashMap<i64, String> = std::collections::HashMap::new();
        let raw_tasks: Vec<(i64, String, bool, String, String)> = conn
            .prepare("SELECT id, name, enabled, retry_json, policy_json FROM tasks ORDER BY id")
            .unwrap()
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get::<_, i64>(2)? != 0,
                    r.get(3)?,
                    r.get(4)?,
                ))
            })
            .unwrap()
            .flatten()
            .collect();

        let mut tasks_out = Vec::with_capacity(raw_tasks.len());
        let mut bstmt = conn
            .prepare(
                "SELECT template_id, channel_ids_json, fallback_channel_ids_json
                 FROM task_bindings WHERE task_id = ?1 ORDER BY template_id",
            )
            .unwrap();
        for (tid, name, enabled, retry_raw, policy_raw) in raw_tasks {
            _task_names.insert(tid, name.clone());
            let bindings: Vec<Value> = bstmt
                .query_map(params![tid], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })
                .unwrap()
                .flatten()
                .filter_map(|(tpl_id, cids_raw, fbs_raw)| {
                    let tname = tpl_names.get(&tpl_id)?;
                    Some(json!({
                        "template_name": tname,
                        "channel_names": map_cids(&cids_raw),
                        "fallback_channel_names": map_cids(&fbs_raw),
                    }))
                })
                .collect();
            tasks_out.push(json!({
                "name": name,
                "enabled": enabled,
                "retry": RetryPolicy::from_stored(&retry_raw).to_json_value(),
                "policy": TaskPolicy::from_stored(&policy_raw).to_json_value(),
                "bindings": bindings,
            }));
        }

        let heartbeats_out: Vec<Value> = conn
            .prepare(
                "SELECT name, enabled, channel_ids_json, fallback_channel_ids_json,
                        template_id, interval_secs, grace_secs
                 FROM heartbeats ORDER BY id",
            )
            .unwrap()
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)? != 0,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, Option<i64>>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, i64>(6)?,
                ))
            })
            .unwrap()
            .flatten()
            .map(
                |(name, enabled, cids_raw, fbs_raw, tpl_id, interval_secs, grace_secs)| {
                    let tpl_name = tpl_id.and_then(|id| tpl_names.get(&id).cloned());
                    json!({
                        "name": name,
                        "enabled": enabled,
                        "channel_names": map_cids(&cids_raw),
                        "fallback_channel_names": map_cids(&fbs_raw),
                        "template_name": tpl_name,
                        "interval_secs": interval_secs,
                        "grace_secs": grace_secs,
                    })
                },
            )
            .collect();

        json!({
            "version": 1,
            "exported_at": chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string(),
            "settings": Value::Object(settings_map),
            "channels": channels_out,
            "templates": templates_out,
            "tasks": tasks_out,
            "heartbeats": heartbeats_out,
        })
    });
    (200, payload, None)
}

pub fn settings_import(state: &AppState, ctx: &ReqCtx) -> Resp {
    let Some(root) = ctx.body.as_object() else {
        return err(400, "json object required");
    };
    let mode = root.get("mode").and_then(Value::as_str).unwrap_or("skip");
    if mode != "skip" {
        return err(400, "unsupported import mode; only 'skip' is supported");
    }

    let mut turned_off_maintenance = false;
    let res = state.db.with_tx(|tx| {
        let mut imp_settings = 0usize;
        let mut imp_channels = 0usize;
        let mut imp_templates = 0usize;
        let mut imp_tasks = 0usize;
        let mut imp_heartbeats = 0usize;
        let mut skip_channels = 0usize;
        let mut skip_templates = 0usize;
        let mut skip_tasks = 0usize;
        let mut skip_heartbeats = 0usize;
        let mut task_tokens = serde_json::Map::new();
        let mut hb_tokens = serde_json::Map::new();

        // 1) settings
        if let Some(settings_val) = root.get("settings") {
            let Some(obj) = settings_val.as_object() else {
                return Err(err(400, "settings must be a json object"));
            };
            let (count, turned_off) = apply_settings_in_tx(tx, obj).map_err(DomainError::into_resp)?;
            imp_settings = count;
            turned_off_maintenance = turned_off;
        }

        // 2) channels
        let mut ch_map: std::collections::HashMap<String, i64> = tx
            .prepare("SELECT name, id FROM channels")
            .unwrap()
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
            .unwrap()
            .flatten()
            .collect();
        if let Some(ch_val) = root.get("channels") {
            let Some(arr) = ch_val.as_array() else {
                return Err(err(400, "channels must be an array"));
            };
            for item in arr {
                let raw_name = item["name"].as_str().unwrap_or("");
                let name = raw_name.trim();
                if name.is_empty() {
                    return Err(err(400, "channel name required"));
                }
                if ch_map.contains_key(name) {
                    skip_channels += 1;
                    continue;
                }
                let ctype = item["type"].as_str().unwrap_or("");
                let enabled = item.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                let id = channel_create_in_tx(tx, ctype, raw_name, item.get("config"), enabled)
                    .map_err(|e| e.into_import_resp(&format!("channel '{name}'")))?;
                ch_map.insert(name.to_string(), id);
                imp_channels += 1;
            }
        }

        // 3) templates
        let mut tpl_map: std::collections::HashMap<String, i64> = tx
            .prepare("SELECT name, id FROM templates")
            .unwrap()
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
            .unwrap()
            .flatten()
            .collect();
        if let Some(tpl_val) = root.get("templates") {
            let Some(arr) = tpl_val.as_array() else {
                return Err(err(400, "templates must be an array"));
            };
            for item in arr {
                let raw_name = item["name"].as_str().unwrap_or("");
                let name = raw_name.trim();
                if name.is_empty() {
                    return Err(err(400, "template name required"));
                }
                if tpl_map.contains_key(name) {
                    skip_templates += 1;
                    continue;
                }
                let title_tpl = item["title_tpl"].as_str().unwrap_or("");
                let body_tpl = item["body_tpl"].as_str().unwrap_or("");
                let id = template_create_in_tx(
                    tx,
                    raw_name,
                    item.get("format"),
                    title_tpl,
                    body_tpl,
                    item.get("variables"),
                )
                .map_err(|e| e.into_import_resp(&format!("template '{name}'")))?;
                tpl_map.insert(name.to_string(), id);
                imp_templates += 1;
            }
        }

        // 4) tasks
        let mut task_map: std::collections::HashMap<String, i64> = tx
            .prepare("SELECT name, id FROM tasks")
            .unwrap()
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
            .unwrap()
            .flatten()
            .collect();
        if let Some(tasks_val) = root.get("tasks") {
            let Some(arr) = tasks_val.as_array() else {
                return Err(err(400, "tasks must be an array"));
            };
            for item in arr {
                let raw_name = item["name"].as_str().unwrap_or("");
                let name = raw_name.trim();
                if name.is_empty() {
                    return Err(err(400, "task name required"));
                }
                if task_map.contains_key(name) {
                    skip_tasks += 1;
                    continue;
                }
                let enabled = item.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                let Some(bindings_arr) = item.get("bindings").and_then(Value::as_array) else {
                    return Err(err(400, &format!("task '{name}': bindings array required")));
                };
                let mut resolved_bindings = Vec::with_capacity(bindings_arr.len());
                for b in bindings_arr {
                    let tname = b["template_name"].as_str().unwrap_or("").trim();
                    let Some(&tpl_id) = tpl_map.get(tname) else {
                        return Err(err(400, &format!("task '{name}': unknown template '{tname}'")));
                    };
                    let resolve_cnames = |key: &str| -> Result<Vec<i64>, Resp> {
                        let Some(cnames) = b.get(key) else {
                            return Ok(vec![]);
                        };
                        let Some(carr) = cnames.as_array() else {
                            return Err(err(400, &format!("task '{name}': {key} must be an array")));
                        };
                        let mut out = Vec::with_capacity(carr.len());
                        for cv in carr {
                            let cname = cv.as_str().unwrap_or("").trim();
                            let Some(&cid) = ch_map.get(cname) else {
                                return Err(err(
                                    400,
                                    &format!("task '{name}': unknown channel '{cname}'"),
                                ));
                            };
                            out.push(cid);
                        }
                        Ok(out)
                    };
                    resolved_bindings.push(task::BindingInput {
                        template_id: tpl_id,
                        channel_ids: resolve_cnames("channel_names")?,
                        fallback_channel_ids: resolve_cnames("fallback_channel_names")?,
                    });
                }
                let (task_id, issued) = task::create_in_tx(
                    tx,
                    raw_name,
                    enabled,
                    &resolved_bindings,
                    item.get("retry"),
                    item.get("policy"),
                )
                .map_err(|e| e.into_import_resp(&format!("task '{name}'")))?;
                task_map.insert(name.to_string(), task_id);
                task_tokens.insert(name.to_string(), json!(issued.plaintext));
                imp_tasks += 1;
            }
        }

        // 5) heartbeats
        let mut hb_names: std::collections::HashSet<String> = tx
            .prepare("SELECT name FROM heartbeats")
            .unwrap()
            .query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .flatten()
            .collect();
        if let Some(hb_val) = root.get("heartbeats") {
            let Some(arr) = hb_val.as_array() else {
                return Err(err(400, "heartbeats must be an array"));
            };
            for item in arr {
                let raw_name = item["name"].as_str().unwrap_or("");
                let name = raw_name.trim();
                if name.is_empty() {
                    return Err(err(400, "heartbeat name required"));
                }
                if hb_names.contains(name) {
                    skip_heartbeats += 1;
                    continue;
                }
                let (channel_ids, fallback_channel_ids, template_id) =
                    if item.get("channel_names").is_some() {
                        let resolve_hb_cnames = |key: &str| -> Result<Vec<i64>, Resp> {
                            let Some(cnames) = item.get(key) else {
                                return Ok(vec![]);
                            };
                            let Some(carr) = cnames.as_array() else {
                                return Err(err(
                                    400,
                                    &format!("heartbeat '{name}': {key} must be an array"),
                                ));
                            };
                            let mut out = Vec::with_capacity(carr.len());
                            for cv in carr {
                                let cname = cv.as_str().unwrap_or("").trim();
                                let Some(&cid) = ch_map.get(cname) else {
                                    return Err(err(
                                        400,
                                        &format!("heartbeat '{name}': unknown channel '{cname}'"),
                                    ));
                                };
                                out.push(cid);
                            }
                            Ok(out)
                        };
                        let cids = resolve_hb_cnames("channel_names")?;
                        let fb_cids = resolve_hb_cnames("fallback_channel_names")?;
                        let tpl_opt = match item.get("template_name") {
                            None | Some(Value::Null) => None,
                            Some(v) => {
                                let tn = v.as_str().unwrap_or("").trim();
                                if tn.is_empty() {
                                    None
                                } else {
                                    let Some(&tid) = tpl_map.get(tn) else {
                                        return Err(err(
                                            400,
                                            &format!("heartbeat '{name}': unknown template '{tn}'"),
                                        ));
                                    };
                                    Some(tid)
                                }
                            }
                        };
                        (cids, fb_cids, tpl_opt)
                    } else if item.get("task_name").is_some() {
                        // 兼容旧版 {task_name, template_name} 快照导入：提取原绑定渠道并治愈误绑业务模板
                        let tname = item["task_name"].as_str().unwrap_or("").trim();
                        let Some(&task_id) = task_map.get(tname) else {
                            return Err(err(
                                400,
                                &format!("heartbeat '{name}': unknown task '{tname}'"),
                            ));
                        };
                        let tpl_name = item["template_name"].as_str().unwrap_or("").trim();
                        let Some(&tpl_id) = tpl_map.get(tpl_name) else {
                            return Err(err(
                                400,
                                &format!("heartbeat '{name}': unknown template '{tpl_name}'"),
                            ));
                        };
                        let binding_row: Option<(String, String)> = tx
                            .query_row(
                                "SELECT channel_ids_json, fallback_channel_ids_json
                                 FROM task_bindings WHERE task_id = ?1 AND template_id = ?2",
                                params![task_id, tpl_id],
                                |r| Ok((r.get(0)?, r.get(1)?)),
                            )
                            .ok()
                            .or_else(|| {
                                tx.query_row(
                                    "SELECT channel_ids_json, fallback_channel_ids_json
                                     FROM task_bindings WHERE task_id = ?1 ORDER BY id LIMIT 1",
                                    params![task_id],
                                    |r| Ok((r.get(0)?, r.get(1)?)),
                                )
                                .ok()
                            });
                        let (cids, fb_cids) = binding_row
                            .map(|(c, f)| {
                                (
                                    heartbeat::parse_id_list_json(&c),
                                    heartbeat::parse_id_list_json(&f),
                                )
                            })
                            .unwrap_or_default();
                        let is_hb_tpl: i64 = tx
                            .query_row(
                                "SELECT COUNT(*) FROM templates
                                 WHERE id = ?1 AND (title_tpl LIKE '%heartbeat%' OR body_tpl LIKE '%heartbeat%')",
                                params![tpl_id],
                                |r| r.get(0),
                            )
                            .unwrap_or(0);
                        (cids, fb_cids, if is_hb_tpl > 0 { Some(tpl_id) } else { None })
                    } else {
                        return Err(err(
                            400,
                            &format!("heartbeat '{name}': channel_names required"),
                        ));
                    };
                let grace_secs = match item.get("grace_secs") {
                    None => 60,
                    Some(v) => v.as_i64().unwrap_or(-1),
                };
                let (_hb_id, issued) = heartbeat::create_in_tx(
                    tx,
                    HeartbeatCreate {
                        name: raw_name,
                        enabled: item.get("enabled").and_then(Value::as_bool).unwrap_or(true),
                        channel_ids,
                        fallback_channel_ids,
                        template_id,
                        interval_secs: item["interval_secs"].as_i64().unwrap_or(0),
                        grace_secs,
                    },
                )
                .map_err(|e| e.into_import_resp(&format!("heartbeat '{name}'")))?;
                hb_names.insert(name.to_string());
                hb_tokens.insert(name.to_string(), json!(issued.plaintext));
                imp_heartbeats += 1;
            }
        }

        Ok(json!({
            "ok": true,
            "imported": {
                "settings": imp_settings,
                "channels": imp_channels,
                "templates": imp_templates,
                "tasks": imp_tasks,
                "heartbeats": imp_heartbeats,
            },
            "skipped": {
                "channels": skip_channels,
                "templates": skip_templates,
                "tasks": skip_tasks,
                "heartbeats": skip_heartbeats,
            },
            "tokens": {
                "tasks": Value::Object(task_tokens),
                "heartbeats": Value::Object(hb_tokens),
            }
        }))
    });

    match res {
        Ok(body) => {
            if turned_off_maintenance {
                state.scheduler.wake();
            }
            (200, body, None)
        }
        Err(resp) => resp,
    }
}

/// 推送日志查询（不再派生后台懒触发线程）
pub fn messages_list(state: &Arc<AppState>, ctx: &ReqCtx) -> Resp {
    (200, push_log::list_messages(&state.db, &ctx.query), None)
}

/// 概览统计（不再派生后台懒触发线程，补充 db_path/started_at 采集运行时遥测）
pub fn overview(state: &Arc<AppState>) -> Resp {
    (
        200,
        push_log::overview_with_runtime(
            &state.db,
            Some(&state.cfg.db_path),
            Some(state.started_at),
        ),
        None,
    )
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
                ..Default::default()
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
            body_state: if body.is_null() {
                crate::http::BodyState::Empty
            } else {
                crate::http::BodyState::Json
            },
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
    fn settings_ui_theme_validation_rollback_and_public_site_whitelist() {
        let (_tmp, state) = test_state(Arc::new(FakeChannelSender::with_script(vec![])));

        // 默认公开接口仅返回 5 个白名单字段，不泄露运维字段
        let (st, pub0, _) = site_public_get(&state);
        assert_eq!(st, 200);
        let obj0 = pub0.as_object().unwrap();
        assert_eq!(obj0.len(), 5);
        assert_eq!(obj0["ui_theme"], "studio");
        assert_eq!(obj0["theme_color"], "#10b981");
        assert!(obj0.contains_key("site_title"));
        assert!(obj0.contains_key("site_slogan"));
        assert!(obj0.contains_key("site_icon"));
        assert!(!obj0.contains_key("log_retention_days"));
        assert!(!obj0.contains_key("maintenance_mode"));
        assert!(!obj0.contains_key("maintenance_until"));
        assert!(!obj0.contains_key("maintenance_active"));

        // 仅传 ui_theme 时不隐式修改 theme_color
        for theme in ["hardware", "editorial", "matrix", "studio"] {
            assert_eq!(settings_put(&state, &mk_ctx(json!({"ui_theme": theme}))).0, 200);
            let (_, pub_now, _) = site_public_get(&state);
            assert_eq!(pub_now["ui_theme"], theme);
            assert_eq!(pub_now["theme_color"], "#10b981");
        }

        // 同时传 ui_theme + theme_color 一起落库
        assert_eq!(
            settings_put(
                &state,
                &mk_ctx(json!({"ui_theme": "matrix", "theme_color": "#1b60cc"}))
            )
            .0,
            200
        );
        let (_, pub_m, _) = site_public_get(&state);
        assert_eq!(pub_m["ui_theme"], "matrix");
        assert_eq!(pub_m["theme_color"], "#1b60cc");

        // 非法值或非字符串 -> 400 且原子回滚同批次其它字段
        for bad in [json!("cyberpunk"), json!(""), json!(123), Value::Null] {
            let (code, _, _) = settings_put(
                &state,
                &mk_ctx(json!({"site_title": "ShouldRollback", "ui_theme": bad})),
            );
            assert_eq!(code, 400);
        }
        let (_, got, _) = settings_get(&state);
        assert_eq!(got["settings"]["site_title"], "蜂鸟 Hummingbird");
        assert_eq!(got["settings"]["ui_theme"], "matrix");

        // 导出包含 ui_theme，导入非法 ui_theme 原子回滚，合法导入生效
        let (_, exported, _) = settings_export(&state, &mk_ctx(Value::Null));
        assert_eq!(exported["settings"]["ui_theme"], "matrix");

        let mut bad_imp = exported.clone();
        bad_imp["settings"]["site_title"] = json!("ImpRollback");
        bad_imp["settings"]["ui_theme"] = json!("unknown-theme");
        assert_eq!(settings_import(&state, &mk_ctx(bad_imp)).0, 400);
        let (_, after_bad_imp, _) = settings_get(&state);
        assert_eq!(after_bad_imp["settings"]["site_title"], "蜂鸟 Hummingbird");
        assert_eq!(after_bad_imp["settings"]["ui_theme"], "matrix");

        let mut ok_imp = exported;
        ok_imp["settings"]["ui_theme"] = json!("editorial");
        assert_eq!(settings_import(&state, &mk_ctx(ok_imp)).0, 200);
        let (_, after_ok_imp, _) = site_public_get(&state);
        assert_eq!(after_ok_imp["ui_theme"], "editorial");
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
                task_id: Some(1),
                template_id: Some(1),
                channel_id: cid,
                title: "orig-t",
                body: &"x".repeat(100),
                ok: false,
                via_proxy: false,
                error: Some("err"),
                cost_ms: 5,
                retries: 0,
                is_fallback: true,
            },
        );
        let (code, body, _) = messages_replay(&state, orig_id);
        assert_eq!(code, 200);
        assert_eq!(body["ok"], true);
        let new_id = body["log_id"].as_i64().unwrap();
        assert!(new_id > orig_id);
        assert_eq!(push_log::get_message_detail(&state.db, new_id).unwrap()["is_fallback"], true);
        assert_eq!(sender.calls(), 1);
    }

    #[test]
    fn tasks_test_bypasses_maintenance_skips_logs_and_falls_back_once() {
        let sender = Arc::new(FakeChannelSender::with_script(vec![
            FakeChannelSender::fail("primary down"),
            FakeChannelSender::ok(),
            FakeChannelSender::ok(),
        ]));
        let (_tmp, state) = test_state(sender.clone());
        let c1 = channels_create(
            &state,
            &mk_ctx(json!({"type": "webhook", "name": "p1", "config": {"url": "http://127.0.0.1/p1"}})),
        )
        .1["id"]
        .as_i64()
        .unwrap();
        let c2 = channels_create(
            &state,
            &mk_ctx(json!({"type": "webhook", "name": "f1", "config": {"url": "http://127.0.0.1/f1"}})),
        )
        .1["id"]
        .as_i64()
        .unwrap();
        let c3 = channels_create(
            &state,
            &mk_ctx(json!({"type": "webhook", "name": "f2", "config": {"url": "http://127.0.0.1/f2"}})),
        )
        .1["id"]
        .as_i64()
        .unwrap();
        let tpl_id = templates_create(
            &state,
            &mk_ctx(json!({"name": "t", "title_tpl": "T:{{host}}", "body_tpl": "B"})),
        )
        .1["id"]
        .as_i64()
        .unwrap();
        task::create(
            &state.db,
            "ops",
            &[task::BindingInput {
                template_id: tpl_id,
                channel_ids: vec![c1],
                fallback_channel_ids: vec![c2, c3],
            }],
            None,
            None,
        )
        .unwrap();
        // 开启全局维护 drop 模式
        assert_eq!(
            settings_put(&state, &mk_ctx(json!({"maintenance_mode": "drop"}))).0,
            200
        );
        let (code, body, _) = tasks_test(
            &state,
            1,
            &mk_ctx(json!({"template_id": tpl_id, "variables": {"host": "pi-01"}})),
        );
        assert_eq!(code, 200);
        let arr = body["results"].as_array().unwrap();
        assert_eq!(arr.len(), 2); // 主失败 + 第一个备成功即停（不测 f2）
        assert_eq!(arr[0]["fallback"], false);
        assert_eq!(arr[0]["status"], "failed");
        assert_eq!(arr[0]["title"], "T:pi-01");
        assert_eq!(arr[1]["fallback"], true);
        assert_eq!(arr[1]["status"], "ok");
        assert_eq!(arr[1]["title"], "T:pi-01");
        assert_eq!(sender.calls(), 2);

        // 不写 push_logs，不污染统计
        let logs_count: i64 = state.db.with_conn(|conn| {
            conn.query_row("SELECT COUNT(*) FROM push_logs", [], |r| r.get(0))
                .unwrap()
        });
        assert_eq!(logs_count, 0);

        // 核实 channels_list 7 日统计与 last_ok_at（含零记录渠道）
        push_log::insert_standalone_log(
            &state.db,
            LogEntry {
                task_id: Some(1),
                template_id: Some(tpl_id),
                channel_id: c1,
                title: "x",
                body: "b",
                ok: true,
                via_proxy: false,
                error: None,
                cost_ms: 10,
                retries: 0,
                is_fallback: false,
            },
        );
        push_log::insert_standalone_log(
            &state.db,
            LogEntry {
                task_id: Some(1),
                template_id: Some(tpl_id),
                channel_id: c1,
                title: "y",
                body: "b",
                ok: false,
                via_proxy: false,
                error: Some("e"),
                cost_ms: 10,
                retries: 0,
                is_fallback: false,
            },
        );
        let (_, chs, _) = channels_list(&state);
        assert_eq!(chs["channels"][0]["ok_7d"], 1);
        assert_eq!(chs["channels"][0]["failed_7d"], 1);
        assert!(chs["channels"][0]["last_ok_at"].is_string());
        assert_eq!(chs["channels"][1]["ok_7d"], 0);
        assert_eq!(chs["channels"][1]["failed_7d"], 0);
        assert!(chs["channels"][1]["last_ok_at"].is_null());
    }

    #[test]
    fn settings_backup_returns_valid_sqlite_and_cleans_temp_file() {
        let (_tmp, state) = test_state(Arc::new(FakeChannelSender::with_script(vec![])));
        let resp = settings_backup(&state);
        assert_eq!(resp.status_code().0, 200);
        let expected_len = resp.data_length().expect("streaming backup must report length");
        assert!(expected_len > 0);
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut resp.into_reader(), &mut bytes).unwrap();
        assert_eq!(bytes.len(), expected_len);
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

    #[test]
    fn channel_update_validation_and_delete_reference_integrity() {
        let (_tmp, state) = test_state(Arc::new(FakeChannelSender::with_script(vec![])));
        assert_eq!(channels_update(&state, 999, &mk_ctx(json!({"name": "x"}))).0, 404);
        assert_eq!(
            channels_create(
                &state,
                &mk_ctx(json!({"type": "webhook", "name": "primary", "config": {"url": "http://127.0.0.1/a"}}))
            )
            .0,
            200
        );
        assert_eq!(
            channels_create(
                &state,
                &mk_ctx(json!({"type": "webhook", "name": "fallback", "config": {"url": "http://127.0.0.1/b"}}))
            )
            .0,
            200
        );
        assert_eq!(channels_update(&state, 1, &mk_ctx(json!({"name": "   "}))).0, 400);
        // 尝试修改 type 应被忽略
        assert_eq!(channels_update(&state, 1, &mk_ctx(json!({"type": "bark", "name": "pri2"}))).0, 200);
        let (_, chs, _) = channels_list(&state);
        assert_eq!(chs["channels"][0]["type"], "webhook");
        assert_eq!(chs["channels"][0]["name"], "pri2");

        assert_eq!(templates_create(&state, &mk_ctx(json!({"name": "t1"}))).0, 200);
        task::create(
            &state.db,
            "ops",
            &[task::BindingInput {
                template_id: 1,
                channel_ids: vec![1],
                fallback_channel_ids: vec![2],
            }],
            None,
            None,
        )
        .unwrap();
        // 主渠道和备用渠道均被引用 → 409
        assert_eq!(channels_delete(&state, 1).0, 409);
        assert_eq!(channels_delete(&state, 2).0, 409);

        // 模板与独立渠道（主/备）被心跳引用时也应返回 409
        assert_eq!(templates_create(&state, &mk_ctx(json!({"name": "t_hb"}))).0, 200);
        assert_eq!(
            channels_create(
                &state,
                &mk_ctx(json!({"type": "webhook", "name": "hb_pri", "config": {"url": "http://127.0.0.1/hp"}}))
            )
            .0,
            200
        );
        assert_eq!(
            channels_create(
                &state,
                &mk_ctx(json!({"type": "webhook", "name": "hb_fb", "config": {"url": "http://127.0.0.1/hf"}}))
            )
            .0,
            200
        );
        state.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO heartbeats (user_id, name, token_hash, token_prefix, channel_ids_json, fallback_channel_ids_json, template_id, interval_secs, grace_secs)
                 VALUES (1, 'hb1', 'hh', 'hp', '[3]', '[4]', 2, 60, 10)",
                [],
            )
            .unwrap();
        });
        assert_eq!(templates_delete(&state, 2).0, 409);
        assert_eq!(channels_delete(&state, 3).0, 409);
        assert_eq!(channels_delete(&state, 4).0, 409);
    }

    #[test]
    fn settings_put_validates_maintenance_fields_and_releases_deferred_rows() {
        let (_tmp, state) = test_state(Arc::new(FakeChannelSender::with_script(vec![])));
        assert_eq!(
            settings_put(
                &state,
                &mk_ctx(json!({"site_title": "Nope", "maintenance_mode": "invalid"}))
            )
            .0,
            400
        );
        assert_eq!(
            settings_put(&state, &mk_ctx(json!({"maintenance_until": "not-a-date"}))).0,
            400
        );
        let (_, got, _) = settings_get(&state);
        assert_eq!(got["settings"]["site_title"], "蜂鸟 Hummingbird");
        assert_eq!(got["settings"]["maintenance_mode"], "off");

        assert_eq!(
            settings_put(
                &state,
                &mk_ctx(json!({"maintenance_mode": "defer", "maintenance_until": "2030-01-01T01:02:03Z"}))
            )
            .0,
            200
        );
        let (_, got2, _) = settings_get(&state);
        assert_eq!(got2["settings"]["maintenance_until"], "2030-01-01 01:02:03");

        assert_eq!(
            channels_create(
                &state,
                &mk_ctx(json!({"type": "webhook", "name": "wh", "config": {"url": "http://127.0.0.1/h"}}))
            )
            .0,
            200
        );
        assert_eq!(templates_create(&state, &mk_ctx(json!({"name": "tpl"}))).0, 200);
        task::create(
            &state.db,
            "ops",
            &[task::BindingInput {
                template_id: 1,
                channel_ids: vec![1],
                fallback_channel_ids: vec![],
            }],
            None,
            None,
        )
        .unwrap();
        crate::queue::enqueue_maintenance_deferred(
            &state.db,
            Some(1),
            Some(1),
            1,
            &OutMessage::text("m", "b"),
            "2030-01-01 01:02:03",
            &crate::retry::RetryPolicy::default(),
        );
        assert_eq!(settings_put(&state, &mk_ctx(json!({"maintenance_mode": "off"}))).0, 200);
        let due_now: i64 = state.db.with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM retry_queue WHERE next_retry_at <= datetime('now')",
                [],
                |r| r.get(0),
            )
            .unwrap()
        });
        assert_eq!(due_now, 1);
    }

    #[test]
    fn templates_preview_renders_draft_without_db_writes() {
        let (code, body, _) = templates_preview(&mk_ctx(json!({
            "format": "markdown",
            "title_tpl": "Alert: {{host}}",
            "body_tpl": "**{{msg}}** ({{env}})",
            "variables": [{"key": "env", "default": "prod"}],
            "sample_vars": {"host": "pi-01", "msg": "disk 95%"}
        })));
        assert_eq!(code, 200);
        assert_eq!(body["title"], "Alert: pi-01");
        assert_eq!(body["body"], "**disk 95%** (prod)");
        assert_eq!(body["format"], "markdown");

        assert_eq!(
            templates_preview(&mk_ctx(json!({"body_tpl": "{% if x %}"}))).0,
            400
        );
        assert_eq!(
            templates_preview(&mk_ctx(json!({"format": "html", "body_tpl": "x"}))).0,
            400
        );
    }

    #[test]
    fn templates_preview_types_numeric_string_defaults() {
        // 默认值 "0" 经渲染入口转为数字 0，{% if bad > 0 %} 不再因"字符串恒大于数字"而为真
        let (code, body, _) = templates_preview(&mk_ctx(json!({
            "title_tpl": "告警{% if bad > 0 %} · {{ bad }} 个异常{% endif %}",
            "body_tpl": "{% if bad > 0 %}**⚠️ 请关注异常服务**{% endif %}",
            "variables": [{"key": "bad", "default": "0"}]
        })));
        assert_eq!(code, 200);
        assert_eq!(body["title"], "告警");
        assert_eq!(body["body"], "");
    }

    #[test]
    fn settings_export_masks_by_default_and_import_is_atomic() {
        let (_tmp, src) = test_state(Arc::new(FakeChannelSender::with_script(vec![])));
        assert_eq!(
            settings_put(&src, &mk_ctx(json!({"site_title": "Prod GW"}))).0,
            200
        );
        assert_eq!(
            channels_create(
                &src,
                &mk_ctx(json!({
                    "type": "webhook",
                    "name": "hook1",
                    "config": {
                        "url": "https://example.com/hook?token=real",
                        "secret": "real-sec",
                        "headers": {"Authorization": "Bearer real-tok", "X-Env": "prod"}
                    }
                }))
            )
            .0,
            200
        );
        assert_eq!(
            templates_create(
                &src,
                &mk_ctx(json!({"name": "tpl1", "format": "markdown", "title_tpl": "{{h}}", "body_tpl": "ok"}))
            )
            .0,
            200
        );
        task::create(
            &src.db,
            "task1",
            &[task::BindingInput {
                template_id: 1,
                channel_ids: vec![1],
                fallback_channel_ids: vec![],
            }],
            None,
            None,
        )
        .unwrap();
        src.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO heartbeats (user_id, name, token_hash, token_prefix, channel_ids_json, fallback_channel_ids_json, template_id, interval_secs, grace_secs)
                 VALUES (1, 'hb1', 'hash1', 'p1', '[1]', '[]', NULL, 60, 15)",
                [],
            )
            .unwrap();
        });

        // 默认脱敏导出
        let (ec, masked_exp, _) = settings_export(&src, &mk_ctx(Value::Null));
        assert_eq!(ec, 200);
        let masked_str = masked_exp.to_string();
        assert!(!masked_str.contains("real-sec"));
        assert!(!masked_str.contains("real-tok"));
        assert!(!masked_str.contains("token=real"));
        assert!(!masked_str.contains("hash1"));
        assert_eq!(masked_exp["channels"][0]["config"]["headers"]["X-Env"], "prod");
        assert_eq!(masked_exp["heartbeats"][0]["channel_names"], json!(["hook1"]));
        assert!(masked_exp["heartbeats"][0]["template_name"].is_null());
        assert_eq!(masked_exp["settings"]["display_tz_offset_min"], "480");

        // 显式 include_secrets=1 导出明文
        let mut qctx = mk_ctx(Value::Null);
        qctx.query = "include_secrets=1".into();
        let (_, plain_exp, _) = settings_export(&src, &qctx);
        assert_eq!(plain_exp["channels"][0]["config"]["secret"], "real-sec");

        // 导入到空库：全部原子创建并生成一次性令牌
        let (_tmp2, dst) = test_state(Arc::new(FakeChannelSender::with_script(vec![])));
        let (ic, ires, _) = settings_import(&dst, &mk_ctx(plain_exp.clone()));
        assert_eq!(ic, 200);
        assert_eq!(ires["imported"]["channels"], 1);
        assert_eq!(ires["imported"]["templates"], 1);
        assert_eq!(ires["imported"]["tasks"], 1);
        assert_eq!(ires["imported"]["heartbeats"], 1);
        assert!(ires["tokens"]["tasks"]["task1"].as_str().unwrap().len() >= 16);
        assert!(ires["tokens"]["heartbeats"]["hb1"].as_str().unwrap().len() >= 16);

        // 兼容导入旧版 {task_name, template_name} 快照并治愈误绑业务模板
        let (lc, lres, _) = settings_import(
            &dst,
            &mk_ctx(json!({
                "heartbeats": [{
                    "name": "legacy-hb",
                    "enabled": true,
                    "task_name": "task1",
                    "template_name": "tpl1",
                    "interval_secs": 90,
                    "grace_secs": 15
                }]
            })),
        );
        assert_eq!(lc, 200);
        assert_eq!(lres["imported"]["heartbeats"], 1);
        let legacy_hb = heartbeat::list(&dst.db)
            .into_iter()
            .find(|h| h["name"] == "legacy-hb")
            .unwrap();
        assert_eq!(legacy_hb["channel_ids"], json!([1]));
        assert!(legacy_hb["template_id"].is_null());

        // 再次 skip 导入：全部跳过不报错
        let (ic2, ires2, _) = settings_import(&dst, &mk_ctx(plain_exp));
        assert_eq!(ic2, 200);
        assert_eq!(ires2["skipped"]["channels"], 1);
        assert_eq!(ires2["skipped"]["templates"], 1);
        assert_eq!(ires2["skipped"]["tasks"], 1);
        assert_eq!(ires2["skipped"]["heartbeats"], 1);

        // 非法批次整批 400 回滚：第 1 项渠道合法、第 2 项模板语法错误 → 渠道不得入库
        let (_tmp3, dst3) = test_state(Arc::new(FakeChannelSender::with_script(vec![])));
        let (bad_code, _, _) = settings_import(
            &dst3,
            &mk_ctx(json!({
                "channels": [{"name": "ok-ch", "type": "webhook", "config": {"url": "http://127.0.0.1"}}],
                "templates": [{"name": "bad-tpl", "body_tpl": "{% if broken %}"}]
            })),
        );
        assert_eq!(bad_code, 400);
        let ch_cnt: i64 = dst3
            .db
            .with_conn(|c| c.query_row("SELECT COUNT(*) FROM channels", [], |r| r.get(0)).unwrap());
        assert_eq!(ch_cnt, 0);
    }

    #[test]
    fn create_and_import_share_validation_and_export_normalizes_policies() {
        let (_tmp, state) = test_state(Arc::new(FakeChannelSender::with_script(vec![])));

        // CRUD 创建/更新统一校验空白名称与非对象 config
        assert_eq!(
            channels_create(&state, &mk_ctx(json!({"type": "webhook", "name": "   "}))).0,
            400
        );
        assert_eq!(
            channels_create(
                &state,
                &mk_ctx(json!({"type": "webhook", "name": "bad", "config": "not-an-object"}))
            )
            .0,
            400
        );
        assert_eq!(
            channels_create(
                &state,
                &mk_ctx(json!({"type": "webhook", "name": " trimmed ", "config": {"url": "http://127.0.0.1"}}))
            )
            .0,
            200
        );
        assert_eq!(
            channels_update(&state, 1, &mk_ctx(json!({"config": [1, 2]}))).0,
            400
        );
        let (_, chs, _) = channels_list(&state);
        assert_eq!(chs["channels"][0]["name"], "trimmed");

        assert_eq!(templates_create(&state, &mk_ctx(json!({"name": "   "}))).0, 400);
        assert_eq!(templates_create(&state, &mk_ctx(json!({"name": " tpl "}))).0, 200);
        assert_eq!(templates_update(&state, 1, &mk_ctx(json!({"name": "  "}))).0, 400);
        let (_, tpls, _) = templates_list(&state);
        assert_eq!(tpls["templates"][0]["name"], "tpl");

        // import 同样拒绝空白名称、非对象 config 与未绑定心跳
        assert_eq!(
            settings_import(&state, &mk_ctx(json!({"channels": [{"name": "   ", "type": "webhook"}]}))).0,
            400
        );
        assert_eq!(
            settings_import(&state, &mk_ctx(json!({"channels": [{"name": "x", "type": "webhook", "config": 123}]}))).0,
            400
        );

        // 存量任务 retry_json/policy_json 损坏时，export 仍输出完整规范化默认对象
        task::create(
            &state.db,
            "legacy-task",
            &[task::BindingInput {
                template_id: 1,
                channel_ids: vec![1],
                fallback_channel_ids: vec![],
            }],
            None,
            None,
        )
        .unwrap();
        state.db.with_conn(|conn| {
            conn.execute(
                "UPDATE tasks SET retry_json = 'broken', policy_json = 'bad' WHERE id = 1",
                [],
            )
            .unwrap();
        });
        let (_, exp, _) = settings_export(&state, &mk_ctx(Value::Null));
        assert_eq!(exp["tasks"][0]["retry"], RetryPolicy::default().to_json_value());
        assert_eq!(exp["tasks"][0]["policy"], TaskPolicy::default().to_json_value());

        // GET /api/settings 顶层返回服务端计算的 maintenance_active
        assert_eq!(settings_get(&state).1["maintenance_active"], false);
        assert_eq!(
            settings_put(
                &state,
                &mk_ctx(json!({"maintenance_mode": "drop", "maintenance_until": ""}))
            )
            .0,
            200
        );
        assert_eq!(settings_get(&state).1["maintenance_active"], true);
        assert_eq!(
            settings_put(
                &state,
                &mk_ctx(json!({"maintenance_mode": "defer", "maintenance_until": "2020-01-01 00:00:00"}))
            )
            .0,
            200
        );
        assert_eq!(settings_get(&state).1["maintenance_active"], false);
        assert_eq!(
            settings_put(
                &state,
                &mk_ctx(json!({"maintenance_mode": "defer", "maintenance_until": "2035-01-01 00:00:00"}))
            )
            .0,
            200
        );
        assert_eq!(settings_get(&state).1["maintenance_active"], true);
    }

    #[test]
    fn display_tz_offset_min_validation_and_public_site_exclusion() {
        let (_tmp, state) = test_state(Arc::new(FakeChannelSender::with_script(vec![])));
        assert_eq!(settings_get(&state).1["settings"]["display_tz_offset_min"], "480");
        assert!(site_public_get(&state).1.get("display_tz_offset_min").is_none());

        assert_eq!(
            settings_put(
                &state,
                &mk_ctx(json!({"site_title": "ShouldNotStick", "display_tz_offset_min": "999"}))
            )
            .0,
            400
        );
        let (_, got, _) = settings_get(&state);
        assert_eq!(got["settings"]["site_title"], "蜂鸟 Hummingbird");
        assert_eq!(got["settings"]["display_tz_offset_min"], "480");

        assert_eq!(
            settings_put(&state, &mk_ctx(json!({"display_tz_offset_min": 0}))).0,
            200
        );
        assert_eq!(settings_get(&state).1["settings"]["display_tz_offset_min"], "0");
    }

    #[test]
    fn heartbeats_test_bypasses_maintenance_skips_logs_and_falls_back_once() {
        let sender = Arc::new(FakeChannelSender::with_script(vec![
            FakeChannelSender::fail("pri fail"),
            FakeChannelSender::ok(),
            FakeChannelSender::ok(),
        ]));
        let (_tmp, state) = test_state(sender.clone());
        let c1 = channels_create(
            &state,
            &mk_ctx(json!({"type": "webhook", "name": "hp1", "config": {"url": "http://127.0.0.1/hp1"}})),
        )
        .1["id"]
            .as_i64()
            .unwrap();
        let c2 = channels_create(
            &state,
            &mk_ctx(json!({"type": "webhook", "name": "hf1", "config": {"url": "http://127.0.0.1/hf1"}})),
        )
        .1["id"]
            .as_i64()
            .unwrap();
        let hb_id = heartbeats_create(
            &state,
            &mk_ctx(json!({
                "name": "nightly",
                "channel_ids": [c1],
                "fallback_channel_ids": [c2],
                "interval_secs": 60,
                "grace_secs": 10
            })),
        )
        .1["id"]
            .as_i64()
            .unwrap();
        assert_eq!(settings_put(&state, &mk_ctx(json!({"maintenance_mode": "drop"}))).0, 200);
        assert_eq!(
            heartbeats_test(&state, hb_id, &mk_ctx(json!({"kind": "invalid"}))).0,
            400
        );
        assert_eq!(heartbeats_test(&state, 999, &mk_ctx(json!({}))).0, 404);

        let (code, body, _) = heartbeats_test(&state, hb_id, &mk_ctx(json!({})));
        assert_eq!(code, 200);
        assert_eq!(body["title"], "🔴【失联告警】nightly 超时未上报");
        let results = body["results"].as_array().unwrap();
        assert_eq!(results.len(), 2);
        assert_eq!(results[0]["fallback"], false);
        assert_eq!(results[0]["status"], "failed");
        assert_eq!(results[1]["fallback"], true);
        assert_eq!(results[1]["status"], "ok");
        assert_eq!(sender.calls(), 2);

        // 状态与 push_logs 均不被测试污染
        assert_eq!(heartbeat::list(&state.db)[0]["status"], "pending");
        let log_cnt: i64 = state
            .db
            .with_conn(|c| c.query_row("SELECT COUNT(*) FROM push_logs", [], |r| r.get(0)).unwrap());
        assert_eq!(log_cnt, 0);
    }
}
