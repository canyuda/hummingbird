// 失联告警（Heartbeat / Dead Man's Switch）module（openspec expand-gateway-capabilities）：
// 复用既有 Task + Template 发送失联（status="down"）与恢复（status="recovered"）通知；
// 心跳令牌与任务令牌独立，库内仅保存 SHA-256 哈希。

use crate::api_auth::{err, Resp};
use crate::auth;
use crate::http::ReqCtx;
use crate::push;
use crate::AppState;
use rusqlite::params;
use serde_json::{json, Value};
use std::sync::Arc;

const MAX_INTERVAL_SECS: i64 = 2_592_000; // 30 天
const MAX_GRACE_SECS: i64 = 86_400; // 24 小时

fn is_constraint_err(e: &rusqlite::Error) -> bool {
    matches!(
        e,
        rusqlite::Error::SqliteFailure(err, _) if err.code == rusqlite::ErrorCode::ConstraintViolation
    )
}

fn issue_token() -> (String, String, String) {
    let token = auth::gen_task_token();
    let hash = auth::sha256_hex(&token);
    let prefix = token.chars().take(8).collect::<String>();
    (token, hash, prefix)
}

fn ensure_bound(conn: &rusqlite::Connection, task_id: i64, template_id: i64) -> Result<(), Resp> {
    let task_exists: i64 = conn
        .query_row("SELECT COUNT(*) FROM tasks WHERE id = ?1", params![task_id], |r| r.get(0))
        .unwrap_or(0);
    if task_exists == 0 {
        return Err(err(400, "task not found"));
    }
    let tpl_exists: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM templates WHERE id = ?1",
            params![template_id],
            |r| r.get(0),
        )
        .unwrap_or(0);
    if tpl_exists == 0 {
        return Err(err(400, "template not found"));
    }
    let bound: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM task_bindings WHERE task_id = ?1 AND template_id = ?2",
            params![task_id, template_id],
            |r| r.get(0),
        )
        .unwrap_or(0);
    if bound == 0 {
        return Err(err(403, "template is not bound to this task"));
    }
    Ok(())
}

pub fn list(state: &AppState) -> Resp {
    let rows = state.db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(
                "SELECT h.id, h.name, h.enabled, h.token_prefix, h.task_id, tk.name,
                        h.template_id, tp.name, h.interval_secs, h.grace_secs,
                        h.status, h.last_ping_at, h.last_alert_at, h.created_at, h.updated_at
                 FROM heartbeats h
                 LEFT JOIN tasks tk ON tk.id = h.task_id
                 LEFT JOIN templates tp ON tp.id = h.template_id
                 ORDER BY h.id",
            )
            .unwrap();
        stmt.query_map([], |r| {
            Ok(json!({
                "id": r.get::<_, i64>(0)?,
                "name": r.get::<_, String>(1)?,
                "enabled": r.get::<_, i64>(2)? != 0,
                "token_prefix": r.get::<_, String>(3)?,
                "task_id": r.get::<_, i64>(4)?,
                "task_name": r.get::<_, Option<String>>(5)?,
                "template_id": r.get::<_, i64>(6)?,
                "template_name": r.get::<_, Option<String>>(7)?,
                "interval_secs": r.get::<_, i64>(8)?,
                "grace_secs": r.get::<_, i64>(9)?,
                "status": r.get::<_, String>(10)?,
                "last_ping_at": r.get::<_, Option<String>>(11)?,
                "last_alert_at": r.get::<_, Option<String>>(12)?,
                "created_at": r.get::<_, String>(13)?,
                "updated_at": r.get::<_, String>(14)?,
            }))
        })
        .unwrap()
        .flatten()
        .collect::<Vec<Value>>()
    });
    (200, json!({"heartbeats": rows}), None)
}

pub fn create(state: &AppState, ctx: &ReqCtx) -> Resp {
    let name = ctx.body["name"].as_str().unwrap_or_default().trim().to_string();
    if name.is_empty() {
        return err(400, "name required");
    }
    let task_id = ctx.body["task_id"].as_i64().unwrap_or(0);
    let template_id = ctx.body["template_id"].as_i64().unwrap_or(0);
    let interval_secs = ctx.body["interval_secs"].as_i64().unwrap_or(0);
    if !(1..=MAX_INTERVAL_SECS).contains(&interval_secs) {
        return err(400, &format!("interval_secs must be 1..={MAX_INTERVAL_SECS}"));
    }
    let grace_secs = ctx.body["grace_secs"].as_i64().unwrap_or(60);
    if !(0..=MAX_GRACE_SECS).contains(&grace_secs) {
        return err(400, &format!("grace_secs must be 0..={MAX_GRACE_SECS}"));
    }
    let enabled = ctx.body["enabled"].as_bool().unwrap_or(true);
    let (token, hash, prefix) = issue_token();

    let res = state.db.with_tx(|tx| {
        ensure_bound(tx, task_id, template_id)?;
        match tx.execute(
            "INSERT INTO heartbeats (user_id, name, enabled, token_hash, token_prefix,
                                     task_id, template_id, interval_secs, grace_secs)
             VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                name,
                enabled as i64,
                hash,
                prefix,
                task_id,
                template_id,
                interval_secs,
                grace_secs
            ],
        ) {
            Ok(_) => Ok(tx.last_insert_rowid()),
            Err(e) if is_constraint_err(&e) => Err(err(409, "heartbeat name already exists")),
            Err(e) => panic!("insert heartbeat: {e}"),
        }
    });
    match res {
        Ok(id) => (
            200,
            json!({"ok": true, "id": id, "token": token, "note": "token 只显示这一次，请保存"}),
            None,
        ),
        Err(resp) => resp,
    }
}

pub fn update(state: &AppState, id: i64, ctx: &ReqCtx) -> Resp {
    let res = state.db.with_tx(|tx| {
        let current: Option<(i64, i64)> = tx
            .query_row(
                "SELECT task_id, template_id FROM heartbeats WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .ok();
        let Some((cur_task, cur_tpl)) = current else {
            return Err(err(404, "heartbeat not found"));
        };
        let next_task = ctx.body["task_id"].as_i64().unwrap_or(cur_task);
        let next_tpl = ctx.body["template_id"].as_i64().unwrap_or(cur_tpl);
        if next_task != cur_task || next_tpl != cur_tpl {
            ensure_bound(tx, next_task, next_tpl)?;
            tx.execute(
                "UPDATE heartbeats SET task_id = ?1, template_id = ?2, updated_at = datetime('now') WHERE id = ?3",
                params![next_task, next_tpl, id],
            )
            .expect("update heartbeat binding");
        }
        if let Some(name_raw) = ctx.body["name"].as_str() {
            let name = name_raw.trim();
            if name.is_empty() {
                return Err(err(400, "name required"));
            }
            match tx.execute(
                "UPDATE heartbeats SET name = ?1, updated_at = datetime('now') WHERE id = ?2",
                params![name, id],
            ) {
                Ok(_) => {}
                Err(e) if is_constraint_err(&e) => {
                    return Err(err(409, "heartbeat name already exists"));
                }
                Err(e) => panic!("update heartbeat name: {e}"),
            }
        }
        if let Some(interval_val) = ctx.body.get("interval_secs") {
            let interval_secs = interval_val.as_i64().unwrap_or(0);
            if !(1..=MAX_INTERVAL_SECS).contains(&interval_secs) {
                return Err(err(400, &format!("interval_secs must be 1..={MAX_INTERVAL_SECS}")));
            }
            tx.execute(
                "UPDATE heartbeats SET interval_secs = ?1, updated_at = datetime('now') WHERE id = ?2",
                params![interval_secs, id],
            )
            .expect("update heartbeat interval");
        }
        if let Some(grace_val) = ctx.body.get("grace_secs") {
            let Some(grace_secs) = grace_val.as_i64() else {
                return Err(err(400, &format!("grace_secs must be 0..={MAX_GRACE_SECS}")));
            };
            if !(0..=MAX_GRACE_SECS).contains(&grace_secs) {
                return Err(err(400, &format!("grace_secs must be 0..={MAX_GRACE_SECS}")));
            }
            tx.execute(
                "UPDATE heartbeats SET grace_secs = ?1, updated_at = datetime('now') WHERE id = ?2",
                params![grace_secs, id],
            )
            .expect("update heartbeat grace");
        }
        if let Some(enabled) = ctx.body["enabled"].as_bool() {
            tx.execute(
                "UPDATE heartbeats SET enabled = ?1, updated_at = datetime('now') WHERE id = ?2",
                params![enabled as i64, id],
            )
            .expect("update heartbeat enabled");
        }
        Ok(())
    });
    match res {
        Ok(()) => (200, json!({"ok": true}), None),
        Err(resp) => resp,
    }
}

pub fn delete(state: &AppState, id: i64) -> Resp {
    state.db.with_conn(|conn| {
        conn.execute("DELETE FROM heartbeats WHERE id = ?1", params![id])
            .expect("delete heartbeat");
    });
    (200, json!({"ok": true}), None)
}

pub fn regenerate_token(state: &AppState, id: i64) -> Resp {
    let (token, hash, prefix) = issue_token();
    let updated = state.db.with_conn(|conn| {
        conn.execute(
            "UPDATE heartbeats SET token_hash = ?1, token_prefix = ?2, updated_at = datetime('now') WHERE id = ?3",
            params![hash, prefix, id],
        )
        .expect("regenerate heartbeat token")
    });
    if updated == 0 {
        return err(404, "heartbeat not found");
    }
    (200, json!({"ok": true, "token": token, "note": "旧 token 已失效"}), None)
}

/// 公开上报端点：GET/POST /hb/<token>（仅接受有效且启用的心跳令牌）
pub fn ping(state: &Arc<AppState>, ctx: &ReqCtx) -> Resp {
    let Some(token) = ctx.path.strip_prefix("/hb/") else {
        return err(404, "not found");
    };
    if token.is_empty() || token.contains('/') {
        return err(400, "bad token path");
    }
    let hash = auth::sha256_hex(token);
    let hit: Option<(i64, String, String, i64, i64)> = state
        .db
        .with_tx::<_, ()>(|tx| {
        let row = tx
            .query_row(
                "SELECT id, name, status, task_id, template_id
                 FROM heartbeats WHERE token_hash = ?1 AND enabled = 1",
                params![hash],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .ok();
        let Some(ref info) = row else {
            return Ok(None);
        };
        tx.execute(
            "UPDATE heartbeats
             SET status = 'up', last_ping_at = datetime('now'), updated_at = datetime('now')
             WHERE id = ?1",
            params![info.0],
        )
        .expect("update heartbeat ping");
        Ok(row)
    }).unwrap();

    let Some((_id, name, prev_status, task_id, template_id)) = hit else {
        return err(401, "invalid heartbeat token");
    };
    let recovered = prev_status == "down";
    if recovered {
        let now_str = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
        let _ = push::trigger_internal_push(
            state,
            task_id,
            template_id,
            json!({
                "heartbeat": name,
                "status": "recovered",
                "event": "heartbeat_recovered",
                "last_ping_at": now_str,
            }),
            None,
        );
    }
    (200, json!({"ok": true, "status": "up", "recovered": recovered}), None)
}

/// 定时线程调用：扫描超时未上报的启用心跳，原子切换为 down 并仅触发一次失联告警
pub fn scan_overdue(state: &Arc<AppState>) -> usize {
    let candidates: Vec<(i64, String, i64, i64, Option<String>)> = state.db.with_conn(|conn| {
        conn.prepare(
            "SELECT id, name, task_id, template_id, last_ping_at
             FROM heartbeats
             WHERE enabled = 1
               AND status != 'down'
               AND (julianday('now') - julianday(COALESCE(last_ping_at, created_at))) * 86400.0
                   > (interval_secs + grace_secs)",
        )
        .and_then(|mut stmt| {
            let rows = stmt
                .query_map([], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })?
                .flatten()
                .collect();
            Ok(rows)
        })
        .unwrap_or_default()
    });

    let mut alerted = 0usize;
    for (id, name, task_id, template_id, last_ping_at) in candidates {
        let flipped = state.db.with_conn(|conn| {
            conn.execute(
                "UPDATE heartbeats
                 SET status = 'down', last_alert_at = datetime('now'), updated_at = datetime('now')
                 WHERE id = ?1 AND enabled = 1 AND status != 'down'",
                params![id],
            )
            .unwrap_or(0)
                == 1
        });
        if !flipped {
            continue;
        }
        alerted += 1;
        let _ = push::trigger_internal_push(
            state,
            task_id,
            template_id,
            json!({
                "heartbeat": name,
                "status": "down",
                "event": "heartbeat_down",
                "last_ping_at": last_ping_at.unwrap_or_default(),
            }),
            None,
        );
    }
    alerted
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::TempDb;
    use crate::delivery::test_support::FakeChannelSender;
    use crate::task::{self, BindingInput};

    fn setup() -> (TempDb, Arc<AppState>, Arc<FakeChannelSender>, i64, i64, i64) {
        let sender = Arc::new(FakeChannelSender::with_callback(|_, _, msg, _| {
            let _ = msg;
            FakeChannelSender::ok()
        }));
        let tmp = TempDb::new("hb-test");
        let db_path = tmp.db.with_conn(|c| c.path().unwrap_or("").to_string());
        let state = AppState::new(
            crate::db::init(&db_path),
            crate::config::Config {
                db_path,
                bind_addr: String::new(),
                ..Default::default()
            },
            sender.clone(),
        );
        let (tpl_ok, tpl_unbound, cid) = state.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO templates (user_id, name, title_tpl, body_tpl, variables_json)
                 VALUES (1, 'hb-tpl', '{{heartbeat}}', '{{status}}', '[]')",
                [],
            )
            .unwrap();
            let t1 = conn.last_insert_rowid();
            conn.execute(
                "INSERT INTO templates (user_id, name, title_tpl, body_tpl, variables_json)
                 VALUES (1, 'orphan', 'x', 'y', '[]')",
                [],
            )
            .unwrap();
            let t2 = conn.last_insert_rowid();
            conn.execute(
                "INSERT INTO channels (user_id, type, name, config_json, enabled)
                 VALUES (1, 'webhook', 'h', '{\"url\":\"http://127.0.0.1:1/x\"}', 1)",
                [],
            )
            .unwrap();
            let c1 = conn.last_insert_rowid();
            (t1, t2, c1)
        });
        let _ = task::create(
            &state.db,
            "ops",
            &[BindingInput {
                template_id: tpl_ok,
                channel_ids: vec![cid],
                fallback_channel_ids: vec![],
            }],
            None,
            None,
        )
        .unwrap();
        (tmp, state, sender, 1, tpl_ok, tpl_unbound)
    }

    fn mk_req(path: &str, body: Value) -> ReqCtx {
        ReqCtx {
            method: "POST".into(),
            path: path.into(),
            query: String::new(),
            body,
            body_state: crate::http::BodyState::Json,
            ip: String::new(),
            user_agent: String::new(),
            session_token: None,
            bearer_token: None,
            has_xhr_header: true,
        }
    }

    #[test]
    fn heartbeat_crud_rejects_unbound_and_hides_token_in_list() {
        let (_tmp, state, _sender, task_id, tpl_ok, tpl_unbound) = setup();
        // 未绑定模板被拒
        let (code, _, _) = create(
            &state,
            &mk_req(
                "/api/heartbeats",
                json!({"name": "bad", "task_id": task_id, "template_id": tpl_unbound, "interval_secs": 60}),
            ),
        );
        assert_eq!(code, 403);

        // 正常创建返回一次性 token，列表仅含 prefix
        let (code, body, _) = create(
            &state,
            &mk_req(
                "/api/heartbeats",
                json!({"name": "backup", "task_id": task_id, "template_id": tpl_ok, "interval_secs": 60, "grace_secs": 10}),
            ),
        );
        assert_eq!(code, 200);
        let tok = body["token"].as_str().unwrap().to_string();
        assert!(tok.starts_with("hb"));

        let (_, listed, _) = list(&state);
        assert!(!listed.to_string().contains(&tok));
        assert!(listed["heartbeats"][0]["token_prefix"].is_string());

        // 伪造令牌返回 401
        assert_eq!(ping(&state, &mk_req("/hb/invalid-token", Value::Null)).0, 401);
    }

    #[test]
    fn heartbeat_overdue_alerts_once_and_ping_recovers() {
        let (_tmp, state, sender, task_id, tpl_ok, _tpl_unbound) = setup();
        let (_, body, _) = create(
            &state,
            &mk_req(
                "/api/heartbeats",
                json!({"name": "cron-nightly", "task_id": task_id, "template_id": tpl_ok, "interval_secs": 30, "grace_secs": 10}),
            ),
        );
        let tok = body["token"].as_str().unwrap().to_string();

        // 首次正常上报 → up
        let (code, pbody, _) = ping(&state, &mk_req(&format!("/hb/{tok}"), Value::Null));
        assert_eq!(code, 200);
        assert_eq!(pbody["recovered"], false);
        assert_eq!(sender.calls(), 0);

        // 模拟超时 120s
        state.db.with_conn(|conn| {
            conn.execute(
                "UPDATE heartbeats SET last_ping_at = datetime('now', '-120 seconds')",
                [],
            )
            .unwrap();
        });
        assert_eq!(scan_overdue(&state), 1);
        assert_eq!(sender.calls(), 1);
        // 连续第二次扫描不重复告警
        assert_eq!(scan_overdue(&state), 0);
        assert_eq!(sender.calls(), 1);

        // 重新上报 → 触发 recovered 通知
        let (code, rbody, _) = ping(&state, &mk_req(&format!("/hb/{tok}"), Value::Null));
        assert_eq!(code, 200);
        assert_eq!(rbody["recovered"], true);
        assert_eq!(sender.calls(), 2);

        let bodies: Vec<String> = state.db.with_conn(|conn| {
            conn.prepare("SELECT content_full FROM push_logs ORDER BY id")
                .unwrap()
                .query_map([], |r| r.get(0))
                .unwrap()
                .flatten()
                .collect()
        });
        assert_eq!(bodies, vec!["down", "recovered"]);
    }
}
