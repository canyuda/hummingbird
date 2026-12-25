// 推送编排与异步重试 drain（设计 §5 v0.8 / v0.10）：
//   POST /api/push     Authorization: Bearer <任务token>
//                      {"template":"巡检","variables":{...}} 或 {"messages":[...]}（批量）
//   GET  /push/<token>?template=巡检&host=pi   —— 一行流，template 之外的查询参数即变量
// 渠道由任务绑定决定，调用方不可指定渠道；多绑定省略模板 → 400；未绑定模板 → 403。
// 具体职责已收束进 retry / task / delivery / push_log / tmpl 各 deep module。

use crate::api_auth::{err, Resp};
use crate::channels::OutMessage;
use crate::delivery::{self, DeliveryOutcome};
use crate::http::ReqCtx;
use crate::push_log::{self, BatchRecorder, LogEntry};
use crate::retry::{self, RetryDecision, RetryMode, RetryPolicy};
use crate::task::{self, Task};
use crate::tmpl;
use crate::AppState;
use rusqlite::params;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

const MAX_MESSAGES: usize = 20; // 单次批量上限（设计 §5）

struct SendItem {
    template_ref: String,
    variables: Value,
}

/// 执行一次推送调用：逐条解析绑定并渲染 → 绑定渠道并行发送（sync 模式含线程内退避重试）
/// → 统一批次记录终态日志（async 首发失败转入队）→ 返回结果数组。
fn do_push(state: &Arc<AppState>, task: &Task, items: &[SendItem]) -> Resp {
    if !task.enabled {
        return err(403, "task disabled");
    }
    if items.is_empty() || items.len() > MAX_MESSAGES {
        return err(400, &format!("messages: 1..{MAX_MESSAGES} items required"));
    }

    // 预解析每条消息的绑定（fail fast：多绑定省略模板返回 400，未绑定模板返回 403）
    let allow_implicit = items.len() == 1;
    let mut plan = Vec::with_capacity(items.len());
    for item in items {
        let binding = match task::resolve_binding(&state.db, task.id, &item.template_ref, allow_implicit) {
            Ok(b) => b,
            Err(e) => return e.into_resp(),
        };
        plan.push((item, binding));
    }

    let mut results: Vec<Value> = Vec::new();
    let mut batch = BatchRecorder::new();

    for (msg_idx, (item, binding)) in plan.into_iter().enumerate() {
        let msg = tmpl::render_message(
            &binding.title_tpl,
            &binding.body_tpl,
            &binding.variables_json,
            &item.variables,
        );
        if let Err(msg_err) = tmpl::validate_size(&msg) {
            results.push(json!({
                "msg": msg_idx,
                "template": item.template_ref,
                "status": "failed",
                "retries": 0,
                "error": msg_err,
            }));
            continue;
        }
        if binding.channel_ids.is_empty() {
            results.push(json!({
                "msg": msg_idx,
                "template": item.template_ref,
                "status": "failed",
                "retries": 0,
                "error": "no channels bound",
            }));
            continue;
        }

        // 先用短锁拆分可用渠道与缺失/停用渠道；缺失渠道统一经过 BatchRecorder 确保首行回填 batch_id
        let mut enabled_chans = Vec::new();
        for cid in &binding.channel_ids {
            match delivery::load_channel(&state.db, *cid, false) {
                Some(ch) => enabled_chans.push(ch),
                None => {
                    let missing = DeliveryOutcome::missing(*cid);
                    batch.record(
                        &state.db,
                        LogEntry {
                            task_id: task.id,
                            template_id: binding.template_id,
                            channel_id: *cid,
                            title: &msg.title,
                            body: &msg.body,
                            ok: false,
                            via_proxy: false,
                            error: missing.error.as_deref(),
                            cost_ms: 0,
                            retries: 0,
                        },
                    );
                    results.push(missing.to_push_result_json(msg_idx, &item.template_ref));
                }
            }
        }

        // 每渠道一个短命线程并行发送（锁外执行，sync 模式线程内退避重试，async 模式仅首发）
        let handles: Vec<_> = enabled_chans
            .into_iter()
            .map(|ch| {
                let sender = Arc::clone(&state.sender);
                let msg = OutMessage {
                    title: msg.title.clone(),
                    body: msg.body.clone(),
                };
                let policy = task.retry.clone();
                std::thread::spawn(move || delivery::deliver_sync(&*sender, ch, &msg, &policy))
            })
            .collect();

        for handle in handles {
            let outcome = handle.join().expect("channel thread");

            // async 模式首发失败 → 入队，终态日志与最终 retries 由 drain 写
            if !outcome.ok && task.retry.active() && task.retry.is_async() {
                enqueue_retry(
                    state,
                    task.id,
                    binding.template_id,
                    outcome.channel_id,
                    &msg,
                    outcome.error.clone(),
                    &task.retry,
                );
                results.push(json!({
                    "msg": msg_idx,
                    "template": item.template_ref,
                    "channel": outcome.channel_name,
                    "status": "retrying",
                    "via_proxy": outcome.via_proxy,
                    "retries": 0,
                    "error": outcome.error,
                    "cost_ms": outcome.cost_ms,
                }));
                continue;
            }

            batch.record(
                &state.db,
                LogEntry {
                    task_id: task.id,
                    template_id: binding.template_id,
                    channel_id: outcome.channel_id,
                    title: &msg.title,
                    body: &msg.body,
                    ok: outcome.ok,
                    via_proxy: outcome.via_proxy,
                    error: outcome.error.as_deref(),
                    cost_ms: outcome.cost_ms,
                    retries: outcome.retries as i64,
                },
            );
            results.push(outcome.to_push_result_json(msg_idx, &item.template_ref));
        }
    }

    push_log::maybe_cleanup(&state.db); // 懒触发日志清理（无常驻后台线程）
    trigger_drain(state); // 懒触发异步重试 drain
    let ok = results.iter().all(|r| r["status"] == "ok");
    (200, json!({"ok": ok, "batch_id": batch.batch_id(), "results": results}), None)
}

// ---------------------------------------------------------------------------
// 异步重试：入队 + 懒触发 drain（临时短命线程，无常驻后台线程）
// ---------------------------------------------------------------------------

fn enqueue_retry(
    state: &AppState,
    task_id: i64,
    template_id: i64,
    channel_id: i64,
    msg: &OutMessage,
    error: Option<String>,
    retry: &RetryPolicy,
) {
    let wait = retry::ms_modifier(retry::backoff_ms(retry.base_ms, 1));
    state.db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO retry_queue (task_id, template_id, channel_id, title, body,
                                      attempts, max_retries, base_ms, next_retry_at, last_error)
             VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6, ?7, datetime('now', ?8), ?9)",
            params![
                task_id,
                template_id,
                channel_id,
                msg.title,
                msg.body,
                retry.max as i64,
                retry.base_ms as i64,
                wait,
                error,
            ],
        )
        .expect("enqueue retry");
    });
}

fn drain_inflight() -> &'static AtomicBool {
    static INFLIGHT: AtomicBool = AtomicBool::new(false);
    &INFLIGHT
}

/// 懒触发 drain：已有 drain 在跑则直接返回；否则 spawn 临时线程执行，请求零阻塞。
pub fn trigger_drain(state: &Arc<AppState>) {
    if drain_inflight().swap(true, Ordering::SeqCst) {
        return;
    }
    let st = Arc::clone(state);
    std::thread::spawn(move || {
        drain(&st);
        drain_inflight().store(false, Ordering::SeqCst);
    });
}

struct DueRow {
    id: i64,
    task_id: i64,
    template_id: i64,
    channel_id: i64,
    title: String,
    body: String,
    attempts: i64,
    max_retries: i64,
    base_ms: i64,
    next_retry_at: String,
}

/// drain 主体：过期清扫 → 到期行逐条（渠道缺失终态 → 乐观占位 → 锁外发送 → 终态/续期）
fn drain(state: &Arc<AppState>) {
    // 1) 过期清扫：滞留超窗的条目终态失败（retries 记录真实已重试次数 attempts - 1，Q4b）
    let expired: Vec<(i64, i64, i64, i64, String, String, i64)> = state.db.with_conn(|conn| {
        conn.prepare(
            "SELECT id, task_id, template_id, channel_id, title, body, attempts
             FROM retry_queue
             WHERE created_at < datetime('now', ?1)",
        )
        .and_then(|mut stmt| {
            let rows: Vec<_> = stmt
                .query_map(params![format!("-{} seconds", retry::STALE_SECS)], |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                    ))
                })?
                .flatten()
                .collect();
            Ok(rows)
        })
        .unwrap_or_default()
    });
    for (id, task_id, template_id, channel_id, title, body, attempts) in expired {
        push_log::finalize_retry_log(
            &state.db,
            id,
            LogEntry {
                task_id,
                template_id,
                channel_id,
                title: &title,
                body: &body,
                ok: false,
                via_proxy: false,
                error: Some("retry expired"),
                cost_ms: 0,
                retries: retry::expired_retries(attempts),
            },
        );
        log::info!("retry {id}: expired (stale > {}s)", retry::STALE_SECS);
    }

    // 2) 到期行（JOIN tasks 过滤禁用任务：禁用可逆，启用后继续重试）
    let due: Vec<DueRow> = state.db.with_conn(|conn| {
        conn.prepare(
            "SELECT q.id, q.task_id, q.template_id, q.channel_id, q.title, q.body,
                    q.attempts, q.max_retries, q.base_ms, q.next_retry_at
             FROM retry_queue q JOIN tasks t ON t.id = q.task_id
             WHERE q.next_retry_at <= datetime('now') AND t.enabled = 1
             ORDER BY q.next_retry_at LIMIT ?1",
        )
        .and_then(|mut stmt| {
            let rows: Vec<DueRow> = stmt
                .query_map(params![retry::DRAIN_BATCH as i64], |r| {
                    Ok(DueRow {
                        id: r.get(0)?,
                        task_id: r.get(1)?,
                        template_id: r.get(2)?,
                        channel_id: r.get(3)?,
                        title: r.get(4)?,
                        body: r.get(5)?,
                        attempts: r.get(6)?,
                        max_retries: r.get(7)?,
                        base_ms: r.get(8)?,
                        next_retry_at: r.get(9)?,
                    })
                })?
                .flatten()
                .collect();
            Ok(rows)
        })
        .unwrap_or_default()
    });

    for row in due {
        let Some(ch) = delivery::load_channel(&state.db, row.channel_id, false) else {
            push_log::finalize_retry_log(
                &state.db,
                row.id,
                LogEntry {
                    task_id: row.task_id,
                    template_id: row.template_id,
                    channel_id: row.channel_id,
                    title: &row.title,
                    body: &row.body,
                    ok: false,
                    via_proxy: false,
                    error: Some(delivery::MISSING_CHANNEL_ERR),
                    cost_ms: 0,
                    retries: retry::expired_retries(row.attempts),
                },
            );
            continue;
        };

        // 乐观占位：短锁内推进 next_retry_at；rows_changed=0 说明已被其他 drain 领取，跳过防双发
        let wait = retry::ms_modifier(retry::backoff_ms(
            row.base_ms.max(1) as u64,
            (row.attempts + 1) as u32,
        ));
        let claimed = state.db.with_conn(|conn| {
            conn.execute(
                "UPDATE retry_queue SET next_retry_at = datetime('now', ?1)
                 WHERE id = ?2 AND next_retry_at = ?3",
                params![wait, row.id, row.next_retry_at],
            )
            .unwrap_or(0)
                == 1
        });
        if !claimed {
            continue;
        }

        // 锁外真实发送（使用渠道最新配置）
        let msg = OutMessage {
            title: row.title.clone(),
            body: row.body.clone(),
        };
        let receipt = state.sender.send(&ch.ctype, &ch.config, &msg);
        let attempts_now = (row.attempts + 1) as u32;
        if receipt.ok {
            push_log::finalize_retry_log(
                &state.db,
                row.id,
                LogEntry {
                    task_id: row.task_id,
                    template_id: row.template_id,
                    channel_id: row.channel_id,
                    title: &row.title,
                    body: &row.body,
                    ok: true,
                    via_proxy: receipt.via_proxy,
                    error: None,
                    cost_ms: receipt.cost_ms,
                    retries: (attempts_now - 1) as i64,
                },
            );
            log::info!("retry {}: ok after {attempts_now} attempts", row.id);
            continue;
        }

        let snapshot = RetryPolicy {
            enabled: true,
            max: row.max_retries.max(0) as u32,
            mode: RetryMode::Async,
            base_ms: row.base_ms.max(1) as u64,
        };
        match snapshot.next_after_failure(attempts_now) {
            RetryDecision::Exhausted { retries } => {
                push_log::finalize_retry_log(
                    &state.db,
                    row.id,
                    LogEntry {
                        task_id: row.task_id,
                        template_id: row.template_id,
                        channel_id: row.channel_id,
                        title: &row.title,
                        body: &row.body,
                        ok: false,
                        via_proxy: receipt.via_proxy,
                        error: receipt.error.as_deref(),
                        cost_ms: receipt.cost_ms,
                        retries: retries as i64,
                    },
                );
                log::warn!("retry {}: exhausted after {attempts_now} attempts", row.id);
            }
            RetryDecision::Wait { .. } => {
                // 占位已推进 next_retry_at，这里只更新计数与最近错误
                state.db.with_conn(|conn| {
                    conn.execute(
                        "UPDATE retry_queue SET attempts = ?1, last_error = ?2 WHERE id = ?3",
                        params![attempts_now as i64, receipt.error, row.id],
                    )
                    .expect("update retry attempts");
                });
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 两个 HTTP 入口
// ---------------------------------------------------------------------------

pub fn api_push(state: &Arc<AppState>, ctx: &ReqCtx) -> Resp {
    let Some(token) = ctx.bearer_token.clone() else {
        return err(401, "Authorization: Bearer <task_token> required");
    };
    let Some(task) = task::auth_token(&state.db, &token) else {
        return err(401, "invalid task token");
    };

    let items: Vec<SendItem> = if let Some(arr) = ctx.body["messages"].as_array() {
        arr.iter()
            .map(|m| SendItem {
                template_ref: m["template"].as_str().unwrap_or_default().to_string(),
                variables: m.get("variables").cloned().unwrap_or(json!({})),
            })
            .collect()
    } else {
        vec![SendItem {
            template_ref: ctx.body["template"]
                .as_str()
                .map(str::to_string)
                .unwrap_or_default(),
            variables: ctx.body.get("variables").cloned().unwrap_or(json!({})),
        }]
    };
    do_push(state, &task, &items)
}

/// GET 一行流：/push/<token>?template=X&host=pi —— 其余查询参数全部作为变量
pub fn get_push(state: &Arc<AppState>, ctx: &ReqCtx) -> Resp {
    let Some(token) = ctx.path.strip_prefix("/push/") else {
        return err(404, "not found");
    };
    if token.is_empty() || token.contains('/') {
        return err(400, "bad token path");
    }
    let Some(task) = task::auth_token(&state.db, token) else {
        return err(401, "invalid task token");
    };

    let mut template_ref = String::new();
    let mut vars = serde_json::Map::new();
    for (k, v) in form_urlencoded::parse(ctx.query.as_bytes()) {
        if k == "template" {
            template_ref = v.to_string();
        } else {
            vars.insert(k.to_string(), json!(v.to_string()));
        }
    }
    let items = vec![SendItem {
        template_ref,
        variables: Value::Object(vars),
    }];
    do_push(state, &task, &items)
}

// ---------------------------------------------------------------------------
// 行为测试（基于 FakeChannelSender + TempDb：零公网、零 HTTP 服务、自动清理临时库）
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::TempDb;
    use crate::delivery::test_support::FakeChannelSender;
    use crate::task::BindingInput;

    fn test_state(sender: Arc<dyn delivery::ChannelSender>) -> (TempDb, Arc<AppState>) {
        let tmp = TempDb::new("push-iface");
        let db_path = tmp.db.with_conn(|c| c.path().unwrap_or("").to_string());
        let state = Arc::new(AppState {
            // 通过独立测试句柄持有 TempDb，避免改动 AppState 字段
            db: crate::db::init(&db_path),
            lockout: crate::auth::Lockout::default(),
            cfg: crate::config::Config {
                db_path,
                bind_addr: String::new(),
            },
            sender,
        });
        (tmp, state)
    }

    fn seed_task_with_channel(
        state: &AppState,
        retry: Option<Value>,
        ch_enabled: bool,
    ) -> (i64, i64, String) {
        let (tpl_id, cid) = state.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO templates (user_id, name, title_tpl, body_tpl, variables_json)
                 VALUES (1, '巡检', 'T:{{host}}', 'B:{{host}}', '[{\"key\":\"host\",\"default\":\"pi\"}]')",
                [],
            )
            .unwrap();
            let tpl_id = conn.last_insert_rowid();
            conn.execute(
                "INSERT INTO channels (user_id, type, name, config_json, enabled)
                 VALUES (1, 'webhook', 'hook', '{\"url\":\"http://127.0.0.1:1/x\"}', ?1)",
                params![ch_enabled as i64],
            )
            .unwrap();
            let cid = conn.last_insert_rowid();
            (tpl_id, cid)
        });
        let token = task::create(
            &state.db,
            "t",
            &[BindingInput { template_id: tpl_id, channel_ids: vec![cid] }],
            retry.as_ref(),
        )
        .unwrap();
        (tpl_id, cid, token)
    }

    fn queue_count(state: &AppState) -> i64 {
        state.db.with_conn(|conn| {
            conn.query_row("SELECT COUNT(*) FROM retry_queue", [], |r| r.get(0))
                .unwrap()
        })
    }

    fn log_rows(state: &AppState) -> Vec<(String, i64, Option<String>, Option<i64>, i64)> {
        state.db.with_conn(|conn| {
            conn.prepare("SELECT status, retries, error, batch_id, id FROM push_logs ORDER BY id")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
                .unwrap()
                .flatten()
                .collect()
        })
    }

    #[test]
    fn sync_retry_succeeds_on_third_attempt() {
        let sender = Arc::new(FakeChannelSender::with_script(vec![
            FakeChannelSender::fail("err1"),
            FakeChannelSender::fail("err2"),
            FakeChannelSender::ok(),
        ]));
        let (_tmp, state) = test_state(sender.clone());
        let (_tpl, _cid, token) = seed_task_with_channel(
            &state,
            Some(json!({"enabled": true, "max": 3, "mode": "sync", "base_ms": 100})),
            true,
        );
        let task = task::auth_token(&state.db, &token).unwrap();
        let (code, body, _) = do_push(
            &state,
            &task,
            &[SendItem { template_ref: "巡检".into(), variables: json!({}) }],
        );
        assert_eq!(code, 200);
        assert_eq!(body["ok"], true);
        assert_eq!(body["results"][0]["status"], "ok");
        assert_eq!(body["results"][0]["retries"], 2);
        assert_eq!(sender.calls(), 3);
        let logs = log_rows(&state);
        assert_eq!(logs.len(), 1);
        assert_eq!(logs[0].0, "ok");
        assert_eq!(logs[0].1, 2);
    }

    #[test]
    fn sync_retry_exhausts_at_max() {
        let sender = Arc::new(FakeChannelSender::with_script(vec![
            FakeChannelSender::fail("e1"),
            FakeChannelSender::fail("e2"),
            FakeChannelSender::fail("e3"),
        ]));
        let (_tmp, state) = test_state(sender.clone());
        let (_tpl, _cid, token) = seed_task_with_channel(
            &state,
            Some(json!({"enabled": true, "max": 2, "mode": "sync", "base_ms": 100})),
            true,
        );
        let task = task::auth_token(&state.db, &token).unwrap();
        let (code, body, _) = do_push(
            &state,
            &task,
            &[SendItem { template_ref: "巡检".into(), variables: json!({}) }],
        );
        assert_eq!(code, 200);
        assert_eq!(body["ok"], false);
        assert_eq!(body["results"][0]["status"], "failed");
        assert_eq!(body["results"][0]["retries"], 2);
        assert_eq!(sender.calls(), 3);
        let logs = log_rows(&state);
        assert_eq!(logs.len(), 1);
        assert_eq!(logs[0].0, "failed");
        assert_eq!(logs[0].1, 2);
    }

    #[test]
    fn async_enqueue_then_drain_succeeds_without_duplicate_logs() {
        let sender = Arc::new(FakeChannelSender::with_script(vec![
            FakeChannelSender::fail("temp"),
            FakeChannelSender::ok(),
        ]));
        let (_tmp, state) = test_state(sender.clone());
        let (_tpl, _cid, token) = seed_task_with_channel(
            &state,
            Some(json!({"enabled": true, "max": 3, "mode": "async", "base_ms": 100})),
            true,
        );
        let task = task::auth_token(&state.db, &token).unwrap();
        let (code, body, _) = do_push(
            &state,
            &task,
            &[SendItem { template_ref: "巡检".into(), variables: json!({}) }],
        );
        assert_eq!(code, 200);
        assert_eq!(body["batch_id"], Value::Null);
        assert_eq!(body["results"][0]["status"], "retrying");
        assert_eq!(queue_count(&state), 1);
        assert!(log_rows(&state).is_empty());

        // 把队头推进为到期后手动执行 drain
        state.db.with_conn(|conn| {
            conn.execute("UPDATE retry_queue SET next_retry_at = datetime('now', '-1 second')", [])
                .unwrap();
        });
        drain(&state);
        assert_eq!(queue_count(&state), 0);
        let logs = log_rows(&state);
        assert_eq!(logs.len(), 1);
        assert_eq!(logs[0].0, "ok");
        assert_eq!(logs[0].1, 1);
        assert_eq!(logs[0].3, Some(logs[0].4));
    }

    #[test]
    fn drain_exhausts_continues_skips_disabled_and_finalizes_missing() {
        let sender = Arc::new(FakeChannelSender::with_script(vec![
            FakeChannelSender::fail("x"),
            FakeChannelSender::fail("y"),
        ]));
        let (_tmp, state) = test_state(sender);
        let (_tpl, cid, _token) = seed_task_with_channel(&state, None, true);

        // 1) 耗尽：attempts=1, max=1
        state.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO retry_queue (task_id, template_id, channel_id, title, body,
                                          attempts, max_retries, base_ms, next_retry_at)
                 VALUES (1, 1, ?1, 't', 'b', 1, 1, 100, datetime('now', '-1 second'))",
                params![cid],
            )
            .unwrap();
        });
        drain(&state);
        assert_eq!(queue_count(&state), 0);
        assert_eq!(log_rows(&state)[0].1, 1);

        // 2) 余量续期：attempts=1, max=3
        state.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO retry_queue (task_id, template_id, channel_id, title, body,
                                          attempts, max_retries, base_ms, next_retry_at)
                 VALUES (1, 1, ?1, 't', 'b', 1, 3, 100, datetime('now', '-1 second'))",
                params![cid],
            )
            .unwrap();
        });
        drain(&state);
        assert_eq!(queue_count(&state), 1);
        let att: i64 = state.db.with_conn(|conn| {
            conn.query_row("SELECT attempts FROM retry_queue", [], |r| r.get(0)).unwrap()
        });
        assert_eq!(att, 2);

        // 3) 禁用任务跳过保留
        state.db.with_conn(|conn| {
            conn.execute("UPDATE retry_queue SET next_retry_at = datetime('now', '-1 second')", [])
                .unwrap();
            conn.execute("UPDATE tasks SET enabled = 0 WHERE id = 1", []).unwrap();
        });
        drain(&state);
        assert_eq!(queue_count(&state), 1);

        // 4) 启用后删除渠道 → 终态 missing
        state.db.with_conn(|conn| {
            conn.execute("UPDATE tasks SET enabled = 1 WHERE id = 1", []).unwrap();
            conn.execute("DELETE FROM channels WHERE id = ?1", params![cid]).unwrap();
        });
        drain(&state);
        assert_eq!(queue_count(&state), 0);
        let last = log_rows(&state).pop().unwrap();
        assert_eq!(last.2.as_deref(), Some(delivery::MISSING_CHANNEL_ERR));
    }

    #[test]
    fn drain_expired_logs_actual_retries_count() {
        let sender = Arc::new(FakeChannelSender::with_script(vec![]));
        let (_tmp, state) = test_state(sender);
        let (_tpl, cid, _token) = seed_task_with_channel(&state, None, true);
        state.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO retry_queue (task_id, template_id, channel_id, title, body,
                                          attempts, max_retries, base_ms, next_retry_at, created_at)
                 VALUES (1, 1, ?1, 't1', 'b', 1, 3, 100, datetime('now', '-2 hours'), datetime('now', '-2 hours'))",
                params![cid],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO retry_queue (task_id, template_id, channel_id, title, body,
                                          attempts, max_retries, base_ms, next_retry_at, created_at)
                 VALUES (1, 1, ?1, 't2', 'b', 2, 3, 100, datetime('now', '-2 hours'), datetime('now', '-2 hours'))",
                params![cid],
            )
            .unwrap();
        });
        drain(&state);
        let logs = log_rows(&state);
        assert_eq!(logs.len(), 2);
        assert_eq!(logs[0].1, 0);
        assert_eq!(logs[0].2.as_deref(), Some("retry expired"));
        assert_eq!(logs[1].1, 1);
        assert_eq!(logs[1].2.as_deref(), Some("retry expired"));
    }

    #[test]
    fn drain_optimistic_claim_skips_row_claimed_concurrently() {
        let state_slot: Arc<std::sync::Mutex<Option<Arc<AppState>>>> =
            Arc::new(std::sync::Mutex::new(None));
        let slot_cb = Arc::clone(&state_slot);
        let sender = Arc::new(FakeChannelSender::with_callback(move |_, _, _, idx| {
            if idx == 0 {
                // 在第 1 条发送期间模拟另一并发 drain 已抢占第 2 条的 next_retry_at
                let st = slot_cb.lock().unwrap().as_ref().unwrap().clone();
                st.db.with_conn(|conn| {
                    conn.execute(
                        "UPDATE retry_queue SET next_retry_at = datetime('now', '+60 seconds') WHERE id = 2",
                        [],
                    )
                    .unwrap();
                });
            }
            FakeChannelSender::ok()
        }));
        let (_tmp, state) = test_state(sender.clone());
        *state_slot.lock().unwrap() = Some(Arc::clone(&state));
        let (_tpl, cid, _token) = seed_task_with_channel(&state, None, true);
        state.db.with_conn(|conn| {
            for i in 1..=2 {
                conn.execute(
                    "INSERT INTO retry_queue (task_id, template_id, channel_id, title, body,
                                              attempts, max_retries, base_ms, next_retry_at)
                     VALUES (1, 1, ?1, ?2, 'b', 1, 3, 100, datetime('now', '-1 second'))",
                    params![cid, format!("m{i}")],
                )
                .unwrap();
            }
        });
        drain(&state);
        assert_eq!(sender.calls(), 1);
        assert_eq!(queue_count(&state), 1);
    }

    #[test]
    fn tasks_test_releases_db_lock_during_send() {
        let state_slot: Arc<std::sync::Mutex<Option<Arc<AppState>>>> =
            Arc::new(std::sync::Mutex::new(None));
        let slot_cb = Arc::clone(&state_slot);
        let sender = Arc::new(FakeChannelSender::with_callback(move |_, _, _, _| {
            let st = slot_cb.lock().unwrap().as_ref().unwrap().clone();
            assert!(st.db.is_unlocked(), "DB mutex must not be held during tasks_test send");
            FakeChannelSender::ok()
        }));
        let (_tmp, state) = test_state(sender.clone());
        *state_slot.lock().unwrap() = Some(Arc::clone(&state));
        let (_tpl, _cid, _token) = seed_task_with_channel(&state, None, true);
        let ctx = ReqCtx {
            method: "POST".into(),
            path: "/api/tasks/1/test".into(),
            query: String::new(),
            body: json!({}),
            ip: String::new(),
            user_agent: String::new(),
            session_token: None,
            bearer_token: None,
        };
        let (code, body, _) = crate::api_admin::tasks_test(&state, 1, &ctx);
        assert_eq!(code, 200);
        assert_eq!(body["results"][0]["status"], "ok");
        assert_eq!(sender.calls(), 1);
    }

    #[test]
    fn do_push_missing_channel_backfills_batch_id_and_multi_binding_empty_returns_400() {
        let sender = Arc::new(FakeChannelSender::with_script(vec![]));
        let (_tmp, state) = test_state(sender);
        let (tpl_id, _cid, token) = seed_task_with_channel(&state, None, false);
        let task = task::auth_token(&state.db, &token).unwrap();

        let (code, body, _) = do_push(
            &state,
            &task,
            &[SendItem { template_ref: "巡检".into(), variables: json!({}) }],
        );
        assert_eq!(code, 200);
        assert!(body["batch_id"].is_i64(), "missing channel must backfill non-null batch_id");
        let logs = log_rows(&state);
        assert_eq!(logs[0].3, Some(logs[0].4));

        // 增加第 2 条绑定后省略 template → 400
        let tpl2 = state.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO templates (user_id, name, title_tpl, body_tpl, variables_json)
                 VALUES (1, '备份', 'T2', 'B2', '[]')",
                [],
            )
            .unwrap();
            conn.last_insert_rowid()
        });
        let tok2 = task::create(
            &state.db,
            "multi",
            &[
                BindingInput { template_id: tpl_id, channel_ids: vec![1] },
                BindingInput { template_id: tpl2, channel_ids: vec![1] },
            ],
            None,
        )
        .unwrap();
        let task2 = task::auth_token(&state.db, &tok2).unwrap();
        let (code, body, _) = do_push(
            &state,
            &task2,
            &[SendItem { template_ref: String::new(), variables: json!({}) }],
        );
        assert_eq!(code, 400);
        assert!(body["error"].as_str().unwrap().contains("multiple bindings"));
    }
}
