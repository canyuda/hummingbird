// 推送编排与异步/延迟队列 drain（设计 §5 v0.8 / v0.12）：
//   POST /api/push     Authorization: Bearer <任务token>
//                      {"template":"巡检","variables":{...}} / 原始 JSON 载荷 / {"messages":[...]}
//   GET  /push/<token>?template=巡检&host=pi   —— 一行流，template/dedup_key 之外的参数即变量
// 渠道由任务绑定决定，调用方不可指定渠道；多绑定省略模板 → 400；未绑定模板 → 403。
// 依次执行：绑定校验 → minijinja 渲染 → 去重冷却 → 静默时段 → 主渠道并行投递(含限频/重试) → 备用降级。

use crate::api_auth::{err, Resp};
use crate::channels::OutMessage;
use crate::db::Db;
use crate::delivery::{self, DeliveryOutcome};
use crate::http::ReqCtx;
use crate::noise::{self, QuietOutcome};
use crate::push_log::{self, BatchRecorder, LogEntry};
use crate::retry::{self, RetryDecision, RetryMode, RetryPolicy};
use crate::task::{self, Task};
use crate::tmpl;
use crate::AppState;
use rusqlite::params;
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

const MAX_MESSAGES: usize = 20; // 单次批量上限（设计 §5）
pub const MAINTENANCE_DEFERRED_ERR: &str = "maintenance deferred";

enum MaintenanceAction {
    Drop,
    Defer { until_utc: String },
}

fn active_maintenance(db: &Db) -> Option<MaintenanceAction> {
    let (mode, until) = db.with_conn(|conn| {
        let mode: String = conn
            .query_row("SELECT value FROM settings WHERE key = 'maintenance_mode'", [], |r| r.get(0))
            .unwrap_or_else(|_| "off".into());
        let until: String = conn
            .query_row("SELECT value FROM settings WHERE key = 'maintenance_until'", [], |r| r.get(0))
            .unwrap_or_default();
        (mode, until)
    });
    let until_trimmed = until.trim();
    let now = chrono::Utc::now();
    let parsed_until = if until_trimmed.is_empty() {
        None
    } else {
        chrono::NaiveDateTime::parse_from_str(until_trimmed, "%Y-%m-%d %H:%M:%S")
            .ok()
            .map(|dt| dt.and_utc())
    };
    if let Some(u) = parsed_until {
        if u <= now {
            return None;
        }
    }
    match mode.as_str() {
        "drop" => Some(MaintenanceAction::Drop),
        "defer" => {
            let until_utc = parsed_until
                .unwrap_or_else(|| now + chrono::Duration::minutes(10))
                .format("%Y-%m-%d %H:%M:%S")
                .to_string();
            Some(MaintenanceAction::Defer { until_utc })
        }
        _ => None,
    }
}

struct SendItem {
    template_ref: String,
    variables: Value,
    dedup_key: Option<String>,
}

fn utc_after_duration(wait: Duration) -> String {
    let secs = (wait.as_secs_f64().ceil() as i64).max(1);
    (chrono::Utc::now() + chrono::Duration::seconds(secs))
        .format("%Y-%m-%d %H:%M:%S")
        .to_string()
}

/// 供心跳失联/恢复等内部路径复用现有任务与模板投递链路
pub fn trigger_internal_push(
    state: &Arc<AppState>,
    task_id: i64,
    template_id: i64,
    variables: Value,
    dedup_key: Option<String>,
) -> Resp {
    let Some(task) = task::load_by_id(&state.db, task_id) else {
        return err(404, "task not found");
    };
    do_push(
        state,
        &task,
        &[SendItem {
            template_ref: template_id.to_string(),
            variables,
            dedup_key,
        }],
    )
}

/// 执行一次推送调用
fn do_push(state: &Arc<AppState>, task: &Task, items: &[SendItem]) -> Resp {
    if !task.enabled {
        return err(403, "task disabled");
    }
    if items.is_empty() || items.len() > MAX_MESSAGES {
        return err(400, &format!("messages: 1..{MAX_MESSAGES} items required"));
    }

    let allow_implicit = items.len() == 1;
    let mut plan = Vec::with_capacity(items.len());
    for item in items {
        let binding =
            match task::resolve_binding(&state.db, task.id, &item.template_ref, allow_implicit) {
                Ok(b) => b,
                Err(e) => return e.into_resp(),
            };
        plan.push((item, binding));
    }

    let mut results: Vec<Value> = Vec::new();
    let mut batch = BatchRecorder::new();

    for (msg_idx, (item, binding)) in plan.into_iter().enumerate() {
        let msg = match tmpl::render_message_with_format(
            &binding.title_tpl,
            &binding.body_tpl,
            &binding.variables_json,
            &item.variables,
            binding.format,
        ) {
            Ok(m) => m,
            Err(render_err) => {
                results.push(json!({
                    "msg": msg_idx,
                    "template": item.template_ref,
                    "status": "failed",
                    "retries": 0,
                    "error": render_err,
                }));
                continue;
            }
        };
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

        // 1) 去重冷却检查（先查不写：仅在真正进入发送或延迟入队后写入有效期，静默 drop 不消耗冷却）
        let dedup_key_opt = (task.policy.cooldown_secs > 0).then(|| {
            noise::DedupCache::make_key(
                task.id,
                binding.template_id,
                item.dedup_key.as_deref(),
                &msg.title,
                &msg.body,
            )
        });
        if let Some(ref dkey) = dedup_key_opt {
            if state.dedup.is_suppressed(dkey) {
                results.push(json!({
                    "msg": msg_idx,
                    "template": item.template_ref,
                    "status": "deduped",
                    "retries": 0,
                }));
                continue;
            }
        }

        // 1.5) 全局维护模式（drop 不消耗去重冷却；defer 标记冷却并入队 deferred）
        if let Some(maint) = active_maintenance(&state.db) {
            match maint {
                MaintenanceAction::Drop => {
                    results.push(json!({
                        "msg": msg_idx,
                        "template": item.template_ref,
                        "status": "silenced",
                        "reason": "maintenance",
                        "retries": 0,
                    }));
                    continue;
                }
                MaintenanceAction::Defer { until_utc } => {
                    if let Some(ref dkey) = dedup_key_opt {
                        state.dedup.mark(dkey, task.policy.cooldown_secs);
                    }
                    for cid in &binding.channel_ids {
                        enqueue_deferred(
                            state,
                            task.id,
                            binding.template_id,
                            *cid,
                            &msg,
                            &until_utc,
                            MAINTENANCE_DEFERRED_ERR,
                            &task.retry,
                        );
                    }
                    state.scheduler.wake();
                    results.push(json!({
                        "msg": msg_idx,
                        "template": item.template_ref,
                        "status": "deferred",
                        "reason": "maintenance",
                        "deferred_until": until_utc,
                        "retries": 0,
                    }));
                    continue;
                }
            }
        }

        // 2) 静默时段检查（drop 直接丢弃且不消耗去重冷却；defer 标记冷却并入队 deferred 至窗口结束）
        if let Some(qh) = &task.policy.quiet_hours {
            match qh.check_at(chrono::Utc::now()) {
                Some(QuietOutcome::Drop) => {
                    results.push(json!({
                        "msg": msg_idx,
                        "template": item.template_ref,
                        "status": "silenced",
                        "retries": 0,
                    }));
                    continue;
                }
                Some(QuietOutcome::Defer { until_utc }) => {
                    if let Some(ref dkey) = dedup_key_opt {
                        state.dedup.mark(dkey, task.policy.cooldown_secs);
                    }
                    let next_at = until_utc.format("%Y-%m-%d %H:%M:%S").to_string();
                    for cid in &binding.channel_ids {
                        enqueue_deferred(
                            state,
                            task.id,
                            binding.template_id,
                            *cid,
                            &msg,
                            &next_at,
                            "quiet hours deferred",
                            &task.retry,
                        );
                    }
                    state.scheduler.wake();
                    results.push(json!({
                        "msg": msg_idx,
                        "template": item.template_ref,
                        "status": "deferred",
                        "deferred_until": next_at,
                        "retries": 0,
                    }));
                    continue;
                }
                None => {}
            }
        }

        if let Some(ref dkey) = dedup_key_opt {
            state.dedup.mark(dkey, task.policy.cooldown_secs);
        }

        // 3) 主渠道：先短锁拆分可用与缺失/停用渠道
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

        let handles: Vec<_> = enabled_chans
            .into_iter()
            .map(|ch| {
                let st = Arc::clone(state);
                let msg = msg.clone();
                let policy = task.retry.clone();
                std::thread::spawn(move || {
                    let _guard = st.inflight.enter();
                    delivery::deliver_sync(&*st.sender, Some(&st.rate_limiter), ch, &msg, &policy)
                })
            })
            .collect();

        let mut primary_succeeded = false;
        let mut primary_pending_queue = false;

        for handle in handles {
            let outcome = handle.join().expect("channel thread");

            // 渠道级限频拦截 → 入队 deferred，避免触发上游限流封禁
            if let Some(wait) = outcome.rate_limited_wait {
                let next_at = utc_after_duration(wait);
                enqueue_deferred(
                    state,
                    task.id,
                    binding.template_id,
                    outcome.channel_id,
                    &msg,
                    &next_at,
                    delivery::RATE_LIMITED_ERR,
                    &task.retry,
                );
                state.scheduler.wake();
                primary_pending_queue = true;
                results.push(json!({
                    "msg": msg_idx,
                    "template": item.template_ref,
                    "channel": outcome.channel_name,
                    "status": "deferred",
                    "deferred_until": next_at,
                    "retries": 0,
                    "error": delivery::RATE_LIMITED_ERR,
                }));
                continue;
            }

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
                state.scheduler.wake();
                primary_pending_queue = true;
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

            if outcome.ok {
                primary_succeeded = true;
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

        // 4) 主备降级：仅当所有主渠道均终态失败（无成功、无异步/限频入队）时依次尝试备用渠道
        if !primary_succeeded && !primary_pending_queue && !binding.fallback_channel_ids.is_empty()
        {
            for fb_cid in &binding.fallback_channel_ids {
                let Some(ch) = delivery::load_channel(&state.db, *fb_cid, false) else {
                    let missing = DeliveryOutcome::missing(*fb_cid);
                    batch.record(
                        &state.db,
                        LogEntry {
                            task_id: task.id,
                            template_id: binding.template_id,
                            channel_id: *fb_cid,
                            title: &msg.title,
                            body: &msg.body,
                            ok: false,
                            via_proxy: false,
                            error: missing.error.as_deref(),
                            cost_ms: 0,
                            retries: 0,
                        },
                    );
                    let mut r = missing.to_push_result_json(msg_idx, &item.template_ref);
                    r["fallback"] = json!(true);
                    results.push(r);
                    continue;
                };

                let _guard = state.inflight.enter();
                let outcome =
                    delivery::deliver_sync(&*state.sender, Some(&state.rate_limiter), ch, &msg, &task.retry);
                if let Some(wait) = outcome.rate_limited_wait {
                    let next_at = utc_after_duration(wait);
                    enqueue_deferred(
                        state,
                        task.id,
                        binding.template_id,
                        outcome.channel_id,
                        &msg,
                        &next_at,
                        delivery::RATE_LIMITED_ERR,
                        &task.retry,
                    );
                    state.scheduler.wake();
                    results.push(json!({
                        "msg": msg_idx,
                        "template": item.template_ref,
                        "channel": outcome.channel_name,
                        "status": "deferred",
                        "fallback": true,
                        "deferred_until": next_at,
                        "retries": 0,
                        "error": delivery::RATE_LIMITED_ERR,
                    }));
                    break;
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
                let mut r = outcome.to_push_result_json(msg_idx, &item.template_ref);
                r["fallback"] = json!(true);
                results.push(r);
                if outcome.ok {
                    break;
                }
            }
        }
    }

    push_log::maybe_cleanup(&state.db);
    trigger_drain(state);
    let ok = results.iter().all(|r| r["status"] == "ok");
    (200, json!({"ok": ok, "batch_id": batch.batch_id(), "results": results}), None)
}

// ---------------------------------------------------------------------------
// 异步重试与延迟队列：入队 / 查询 / 取消 / drain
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
                                      attempts, max_retries, base_ms, next_retry_at, last_error, kind)
             VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6, ?7, datetime('now', ?8), ?9, ?10)",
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
                retry::KIND_RETRY,
            ],
        )
        .expect("enqueue retry");
    });
}

#[allow(clippy::too_many_arguments)]
fn enqueue_deferred(
    state: &AppState,
    task_id: i64,
    template_id: i64,
    channel_id: i64,
    msg: &OutMessage,
    next_retry_at_utc: &str,
    reason: &str,
    retry: &RetryPolicy,
) {
    let max_retries = if retry.active() && retry.is_async() {
        retry.max as i64
    } else {
        0
    };
    state.db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO retry_queue (task_id, template_id, channel_id, title, body,
                                      attempts, max_retries, base_ms, next_retry_at, last_error, kind)
             VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6, ?7, ?8, ?9, ?10)",
            params![
                task_id,
                template_id,
                channel_id,
                msg.title,
                msg.body,
                max_retries,
                retry.base_ms as i64,
                next_retry_at_utc,
                reason,
                retry::KIND_DEFERRED,
            ],
        )
        .expect("enqueue deferred");
    });
}

/// 列出待重试与延迟队列条目（GET /api/queue）
pub fn list_queue(db: &Db) -> Value {
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(
                "SELECT q.id, q.task_id, t.name, q.template_id, q.channel_id, c.name,
                        q.kind, q.title, q.attempts, q.max_retries, q.next_retry_at,
                        q.last_error, q.created_at
                 FROM retry_queue q
                 LEFT JOIN tasks t ON t.id = q.task_id
                 LEFT JOIN channels c ON c.id = q.channel_id
                 ORDER BY q.next_retry_at ASC, q.id ASC",
            )
            .unwrap();
        let items: Vec<Value> = stmt
            .query_map([], |r| {
                Ok(json!({
                    "id": r.get::<_, i64>(0)?,
                    "task_id": r.get::<_, i64>(1)?,
                    "task_name": r.get::<_, Option<String>>(2)?,
                    "template_id": r.get::<_, Option<i64>>(3)?,
                    "channel_id": r.get::<_, Option<i64>>(4)?,
                    "channel_name": r.get::<_, Option<String>>(5)?,
                    "kind": r.get::<_, String>(6)?,
                    "title": r.get::<_, String>(7)?,
                    "attempts": r.get::<_, i64>(8)?,
                    "max_retries": r.get::<_, i64>(9)?,
                    "next_retry_at": r.get::<_, String>(10)?,
                    "last_error": r.get::<_, Option<String>>(11)?,
                    "created_at": r.get::<_, String>(12)?,
                }))
            })
            .unwrap()
            .flatten()
            .collect();
        json!({"items": items, "total": items.len()})
    })
}

/// 取消指定队列条目（DELETE /api/queue/:id）
pub fn delete_queue_item(db: &Db, id: i64) -> bool {
    db.with_conn(|conn| {
        conn.execute("DELETE FROM retry_queue WHERE id = ?1", params![id])
            .unwrap_or(0)
            > 0
    })
}

/// 计算最近一条启用队列项距今的建议休眠时长，供单定时线程按需 wait_timeout
pub fn next_due_wait(db: &Db, max_wait: Duration) -> Duration {
    let secs: Option<i64> = db.with_conn(|conn| {
        conn.query_row(
            "SELECT MIN(CAST((julianday(q.next_retry_at) - julianday('now')) * 86400.0 AS INTEGER))
             FROM retry_queue q JOIN tasks t ON t.id = q.task_id
             WHERE t.enabled = 1",
            [],
            |r| r.get(0),
        )
        .ok()
        .flatten()
    });
    match secs {
        Some(s) if s <= 0 => Duration::from_millis(50),
        Some(s) => Duration::from_secs(s as u64).min(max_wait),
        None => max_wait,
    }
}

/// 懒触发 drain：已有 drain 在跑则直接返回；否则 spawn 临时线程执行，请求零阻塞。
pub fn trigger_drain(state: &Arc<AppState>) {
    if state.drain_inflight.swap(true, Ordering::SeqCst) {
        return;
    }
    let st = Arc::clone(state);
    std::thread::spawn(move || {
        let _guard = st.inflight.enter();
        drain(&st);
        st.drain_inflight.store(false, Ordering::SeqCst);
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
    kind: String,
    format: crate::channels::MessageFormat,
}

/// drain 主体（供单定时线程与懒触发/手动触发共用）
pub fn drain(state: &Arc<AppState>) {
    // 1) 过期清扫：kind='retry' 采用 1h 过期窗，kind='deferred' 采用 24h 过期窗
    let expired: Vec<(i64, i64, i64, i64, String, String, i64, String)> =
        state.db.with_conn(|conn| {
            conn.prepare(
                "SELECT id, task_id, template_id, channel_id, title, body, attempts, kind
                 FROM retry_queue
                 WHERE (kind = ?1 AND created_at < datetime('now', ?2))
                    OR (kind = ?3 AND created_at < datetime('now', ?4))",
            )
            .and_then(|mut stmt| {
                let rows: Vec<_> = stmt
                    .query_map(
                        params![
                            retry::KIND_RETRY,
                            format!("-{} seconds", retry::STALE_SECS),
                            retry::KIND_DEFERRED,
                            format!("-{} seconds", retry::DEFERRED_STALE_SECS),
                        ],
                        |r| {
                            Ok((
                                r.get(0)?,
                                r.get(1)?,
                                r.get(2)?,
                                r.get(3)?,
                                r.get(4)?,
                                r.get(5)?,
                                r.get(6)?,
                                r.get(7)?,
                            ))
                        },
                    )?
                    .flatten()
                    .collect();
                Ok(rows)
            })
            .unwrap_or_default()
        });
    for (id, task_id, template_id, channel_id, title, body, attempts, kind) in expired {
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
        log::info!("queue {id} (kind={kind}): expired");
    }

    // 2) 到期行（JOIN tasks 过滤禁用任务：禁用可逆，启用后继续）
    let due: Vec<DueRow> = state.db.with_conn(|conn| {
        conn.prepare(
            "SELECT q.id, q.task_id, q.template_id, q.channel_id, q.title, q.body,
                    q.attempts, q.max_retries, q.base_ms, q.next_retry_at, q.kind,
                    COALESCE(tp.format, 'text')
             FROM retry_queue q
             JOIN tasks t ON t.id = q.task_id
             LEFT JOIN templates tp ON tp.id = q.template_id
             WHERE q.next_retry_at <= datetime('now') AND t.enabled = 1
             ORDER BY q.next_retry_at LIMIT ?1",
        )
        .and_then(|mut stmt| {
            let rows: Vec<DueRow> = stmt
                .query_map(params![retry::DRAIN_BATCH as i64], |r| {
                    let fmt_str: String = r.get(11)?;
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
                        kind: r.get(10)?,
                        format: crate::channels::MessageFormat::from_stored(&fmt_str),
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

        // 乐观占位：短锁内推进 next_retry_at，防止多路 drain 并发双发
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

        // 出队前检查渠道级限频，仍超速则推迟到下个窗口（不计入失败尝试）
        if let Err(rl_wait) = state
            .rate_limiter
            .try_acquire(ch.id, delivery::config_rate_limit(&ch.config))
        {
            let next_at = utc_after_duration(rl_wait);
            state.db.with_conn(|conn| {
                conn.execute(
                    "UPDATE retry_queue SET next_retry_at = ?1, last_error = ?2 WHERE id = ?3",
                    params![next_at, delivery::RATE_LIMITED_ERR, row.id],
                )
                .ok();
            });
            continue;
        }

        let msg = OutMessage {
            title: row.title.clone(),
            body: row.body.clone(),
            format: row.format,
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
            log::info!("queue {} (kind={}): ok after {attempts_now} attempts", row.id, row.kind);
            continue;
        }

        // 延迟条目若未开异步重试（max_retries == 0），首次真实发送失败即终态落库
        if row.kind == retry::KIND_DEFERRED && row.max_retries <= 0 {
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
                    retries: 0,
                },
            );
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
                log::warn!("queue {}: exhausted after {attempts_now} attempts", row.id);
            }
            RetryDecision::Wait { .. } => {
                state.db.with_conn(|conn| {
                    conn.execute(
                        "UPDATE retry_queue SET attempts = ?1, kind = ?2, last_error = ?3 WHERE id = ?4",
                        params![attempts_now as i64, retry::KIND_RETRY, receipt.error, row.id],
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

fn parse_push_query_overrides(query: &str) -> (Option<String>, Option<String>) {
    let mut tpl = None;
    let mut dedup = None;
    for (k, v) in form_urlencoded::parse(query.as_bytes()) {
        if k == "template" && !v.is_empty() {
            tpl = Some(v.into_owned());
        } else if k == "dedup_key" && !v.is_empty() {
            dedup = Some(v.into_owned());
        }
    }
    (tpl, dedup)
}

fn parse_push_items(ctx: &ReqCtx) -> Vec<SendItem> {
    let (q_template, q_dedup) = parse_push_query_overrides(&ctx.query);
    if let Some(arr) = ctx.body["messages"].as_array() {
        arr.iter()
            .map(|m| SendItem {
                template_ref: m["template"].as_str().unwrap_or_default().to_string(),
                variables: match m.get("variables") {
                    Some(v) => v.clone(),
                    None if m.is_object() => m.clone(),
                    None => json!({}),
                },
                dedup_key: m
                    .get("dedup_key")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            })
            .collect()
    } else {
        // 单发时若未传 variables，直接把整个 JSON body 作为模板变量上下文（兼容 Alertmanager/Grafana）
        // URL query 的 template/dedup_key 优先覆盖 body 同名字段，防第三方原始 JSON 冲突
        let variables = match ctx.body.get("variables") {
            Some(v) => v.clone(),
            None if ctx.body.is_object() => ctx.body.clone(),
            None => json!({}),
        };
        vec![SendItem {
            template_ref: q_template.unwrap_or_else(|| {
                ctx.body["template"]
                    .as_str()
                    .map(str::to_string)
                    .unwrap_or_default()
            }),
            variables,
            dedup_key: q_dedup.or_else(|| {
                ctx.body
                    .get("dedup_key")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            }),
        }]
    }
}

pub fn api_push(state: &Arc<AppState>, ctx: &ReqCtx) -> Resp {
    let Some(token) = ctx.bearer_token.clone() else {
        return err(401, "Authorization: Bearer <task_token> required");
    };
    let Some(task) = task::auth_token(&state.db, &token) else {
        return err(401, "invalid task token");
    };
    let items = parse_push_items(ctx);
    do_push(state, &task, &items)
}

/// POST 路径令牌直连：/push/<token>?template=X&dedup_key=Y —— 兼容无法配 Bearer 头的第三方监控
pub fn post_push_by_token(state: &Arc<AppState>, ctx: &ReqCtx) -> Resp {
    let Some(token) = ctx.path.strip_prefix("/push/") else {
        return err(404, "not found");
    };
    if token.is_empty() || token.contains('/') {
        return err(400, "bad token path");
    }
    let Some(task) = task::auth_token(&state.db, token) else {
        return err(401, "invalid task token");
    };
    let items = parse_push_items(ctx);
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
    let mut dedup_key = None;
    let mut vars = serde_json::Map::new();
    for (k, v) in form_urlencoded::parse(ctx.query.as_bytes()) {
        if k == "template" {
            template_ref = v.to_string();
        } else if k == "dedup_key" {
            dedup_key = Some(v.to_string());
        } else {
            vars.insert(k.to_string(), json!(v.to_string()));
        }
    }
    let items = vec![SendItem {
        template_ref,
        variables: Value::Object(vars),
        dedup_key,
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

    fn seed_task_with_channel(
        state: &AppState,
        retry: Option<Value>,
        policy: Option<Value>,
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
            &[BindingInput {
                template_id: tpl_id,
                channel_ids: vec![cid],
                fallback_channel_ids: vec![],
            }],
            retry.as_ref(),
            policy.as_ref(),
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

    fn wait_lazy_drain(state: &AppState) {
        let start = std::time::Instant::now();
        while state.drain_inflight.load(Ordering::SeqCst) {
            assert!(start.elapsed() < Duration::from_secs(2), "lazy drain stuck");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(state.inflight.wait_idle(Duration::from_secs(2)));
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
            None,
            true,
        );
        let task = task::auth_token(&state.db, &token).unwrap();
        let (code, body, _) = do_push(
            &state,
            &task,
            &[SendItem {
                template_ref: "巡检".into(),
                variables: json!({}),
                dedup_key: None,
            }],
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
            None,
            true,
        );
        let task = task::auth_token(&state.db, &token).unwrap();
        let (code, body, _) = do_push(
            &state,
            &task,
            &[SendItem {
                template_ref: "巡检".into(),
                variables: json!({}),
                dedup_key: None,
            }],
        );
        assert_eq!(code, 200);
        assert_eq!(body["ok"], false);
        assert_eq!(body["results"][0]["status"], "failed");
        assert_eq!(body["results"][0]["retries"], 2);
        assert_eq!(sender.calls(), 3);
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
            Some(json!({"enabled": true, "max": 3, "mode": "async", "base_ms": 60_000})),
            None,
            true,
        );
        let task = task::auth_token(&state.db, &token).unwrap();
        let (code, body, _) = do_push(
            &state,
            &task,
            &[SendItem {
                template_ref: "巡检".into(),
                variables: json!({}),
                dedup_key: None,
            }],
        );
        wait_lazy_drain(&state);
        assert_eq!(code, 200);
        assert_eq!(body["batch_id"], Value::Null);
        assert_eq!(body["results"][0]["status"], "retrying");
        assert_eq!(queue_count(&state), 1);
        assert!(log_rows(&state).is_empty());

        state.db.with_conn(|conn| {
            conn.execute(
                "UPDATE retry_queue SET next_retry_at = datetime('now', '-1 second')",
                [],
            )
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
    fn enqueue_retry_subsecond_base_ms_is_strictly_future() {
        let sender = Arc::new(FakeChannelSender::with_script(vec![]));
        let (_tmp, state) = test_state(sender);
        let (tpl, cid, _token) = seed_task_with_channel(&state, None, None, true);
        enqueue_retry(
            &state,
            1,
            tpl,
            cid,
            &OutMessage::text("t", "b"),
            Some("err".into()),
            &RetryPolicy {
                enabled: true,
                max: 3,
                mode: RetryMode::Async,
                base_ms: 100,
            },
        );
        let is_future: i64 = state.db.with_conn(|conn| {
            conn.query_row(
                "SELECT next_retry_at > created_at FROM retry_queue",
                [],
                |r| r.get(0),
            )
            .unwrap()
        });
        assert_eq!(is_future, 1);
    }

    #[test]
    fn dedup_quiet_drop_defer_and_fallback_paths() {
        // 1) 去重冷却抑制
        let sender = Arc::new(FakeChannelSender::with_script(vec![
            FakeChannelSender::ok(),
            FakeChannelSender::ok(),
        ]));
        let (_tmp, state) = test_state(sender.clone());
        let (_tpl, _cid, token) = seed_task_with_channel(
            &state,
            None,
            Some(json!({"cooldown_secs": 60, "quiet_hours": null})),
            true,
        );
        let task = task::auth_token(&state.db, &token).unwrap();
        let (_, b1, _) = do_push(
            &state,
            &task,
            &[SendItem {
                template_ref: "巡检".into(),
                variables: json!({}),
                dedup_key: Some("disk".into()),
            }],
        );
        let (_, b2, _) = do_push(
            &state,
            &task,
            &[SendItem {
                template_ref: "巡检".into(),
                variables: json!({}),
                dedup_key: Some("disk".into()),
            }],
        );
        let (_, b3, _) = do_push(
            &state,
            &task,
            &[SendItem {
                template_ref: "巡检".into(),
                variables: json!({}),
                dedup_key: Some("cpu".into()),
            }],
        );
        assert_eq!(b1["results"][0]["status"], "ok");
        assert_eq!(b2["results"][0]["status"], "deduped");
        assert_eq!(b3["results"][0]["status"], "ok");
        assert_eq!(sender.calls(), 2);

        // 2) 全天静默窗口 drop 与 defer（覆盖当前 UTC 时刻的 23 小时窗口）
        let now_h = chrono::Utc::now().format("%H").to_string().parse::<i32>().unwrap();
        let start_h = (now_h + 23) % 24;
        let end_h = (now_h + 2) % 24;
        let qh_drop = json!({
            "cooldown_secs": 0,
            "quiet_hours": {
                "start": format!("{start_h:02}:00"),
                "end": format!("{end_h:02}:00"),
                "tz_offset_min": 0,
                "action": "drop"
            }
        });
        let qh_defer = json!({
            "cooldown_secs": 0,
            "quiet_hours": {
                "start": format!("{start_h:02}:00"),
                "end": format!("{end_h:02}:00"),
                "tz_offset_min": 0,
                "action": "defer"
            }
        });
        let mut t_drop = task::auth_token(&state.db, &token).unwrap();
        t_drop.policy = noise::TaskPolicy::from_input(&qh_drop).unwrap();
        let (_, bd, _) = do_push(
            &state,
            &t_drop,
            &[SendItem { template_ref: "巡检".into(), variables: json!({}), dedup_key: None }],
        );
        assert_eq!(bd["results"][0]["status"], "silenced");
        assert_eq!(queue_count(&state), 0);

        t_drop.policy = noise::TaskPolicy::from_input(&qh_defer).unwrap();
        let (_, bf, _) = do_push(
            &state,
            &t_drop,
            &[SendItem { template_ref: "巡检".into(), variables: json!({}), dedup_key: None }],
        );
        assert_eq!(bf["results"][0]["status"], "deferred");
        assert_eq!(queue_count(&state), 1);

        // 等待步骤 2 触发的懒 drain 线程收口，避免与后续 backdate + drain(&state_def) 竞态
        wait_lazy_drain(&state);

        // 3) 2 小时前的 deferred 条目不应被 1 小时过期规则清扫
        state.db.with_conn(|conn| {
            conn.execute(
                "UPDATE retry_queue SET created_at = datetime('now', '-2 hours'), next_retry_at = datetime('now', '-1 second')",
                [],
            )
            .unwrap();
        });
        let sender_def = Arc::new(FakeChannelSender::with_script(vec![FakeChannelSender::ok()]));
        let state_def = AppState::new(
            crate::db::init(&state.cfg.db_path),
            state.cfg.clone(),
            sender_def.clone(),
        );
        drain(&state_def);
        assert_eq!(queue_count(&state_def), 0);
        assert_eq!(sender_def.calls(), 1);
    }

    #[test]
    fn fallback_fires_only_when_all_primary_channels_fail() {
        // 场景 A：主渠道耗尽失败 → 备用渠道成功
        let sender = Arc::new(FakeChannelSender::with_script(vec![
            FakeChannelSender::fail("p1"),
            FakeChannelSender::ok(),
        ]));
        let (_tmp, state) = test_state(sender.clone());
        let (tpl_id, c1, _tok) = seed_task_with_channel(&state, None, None, true);
        let c2 = state.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO channels (user_id, type, name, config_json, enabled)
                 VALUES (1, 'webhook', 'backup', '{\"url\":\"http://127.0.0.1:2/b\"}', 1)",
                [],
            )
            .unwrap();
            conn.last_insert_rowid()
        });
        let tok_fb = task::create(
            &state.db,
            "fb-task",
            &[BindingInput {
                template_id: tpl_id,
                channel_ids: vec![c1],
                fallback_channel_ids: vec![c2],
            }],
            Some(&json!({"enabled": false, "max": 0, "mode": "sync", "base_ms": 100})),
            None,
        )
        .unwrap();
        let t_fb = task::auth_token(&state.db, &tok_fb).unwrap();
        let (_, body, _) = do_push(
            &state,
            &t_fb,
            &[SendItem { template_ref: "巡检".into(), variables: json!({}), dedup_key: None }],
        );
        let res = body["results"].as_array().unwrap();
        assert_eq!(res.len(), 2);
        assert_eq!(res[0]["status"], "failed");
        assert_eq!(res[1]["status"], "ok");
        assert_eq!(res[1]["fallback"], true);
        assert_eq!(sender.calls(), 2);

        // 场景 B：主渠道成功 → 不触发备用渠道
        let sender_ok = Arc::new(FakeChannelSender::with_script(vec![FakeChannelSender::ok()]));
        let state_ok = AppState::new(
            crate::db::init(&state.cfg.db_path),
            state.cfg.clone(),
            sender_ok.clone(),
        );
        let (_, body_ok, _) = do_push(
            &state_ok,
            &t_fb,
            &[SendItem { template_ref: "巡检".into(), variables: json!({}), dedup_key: None }],
        );
        assert_eq!(body_ok["results"].as_array().unwrap().len(), 1);
        assert_eq!(sender_ok.calls(), 1);
    }

    #[test]
    fn drain_exhausts_continues_skips_disabled_and_finalizes_missing() {
        let sender = Arc::new(FakeChannelSender::with_script(vec![
            FakeChannelSender::fail("x"),
            FakeChannelSender::fail("y"),
        ]));
        let (_tmp, state) = test_state(sender);
        let (_tpl, cid, _token) = seed_task_with_channel(&state, None, None, true);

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

        state.db.with_conn(|conn| {
            conn.execute(
                "UPDATE retry_queue SET next_retry_at = datetime('now', '-1 second')",
                [],
            )
            .unwrap();
            conn.execute("UPDATE tasks SET enabled = 0 WHERE id = 1", []).unwrap();
        });
        drain(&state);
        assert_eq!(queue_count(&state), 1);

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
    fn drain_expired_logs_actual_retries_count_and_24h_deferred_expiry() {
        let sender = Arc::new(FakeChannelSender::with_script(vec![]));
        let (_tmp, state) = test_state(sender);
        let (_tpl, cid, _token) = seed_task_with_channel(&state, None, None, true);
        state.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO retry_queue (task_id, template_id, channel_id, title, body,
                                          attempts, max_retries, base_ms, next_retry_at, created_at, kind)
                 VALUES (1, 1, ?1, 't1', 'b', 1, 3, 100, datetime('now', '-2 hours'), datetime('now', '-2 hours'), 'retry')",
                params![cid],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO retry_queue (task_id, template_id, channel_id, title, body,
                                          attempts, max_retries, base_ms, next_retry_at, created_at, kind)
                 VALUES (1, 1, ?1, 't2', 'b', 2, 3, 100, datetime('now', '-2 hours'), datetime('now', '-2 hours'), 'retry')",
                params![cid],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO retry_queue (task_id, template_id, channel_id, title, body,
                                          attempts, max_retries, base_ms, next_retry_at, created_at, kind)
                 VALUES (1, 1, ?1, 't3', 'b', 0, 0, 100, datetime('now', '-25 hours'), datetime('now', '-25 hours'), 'deferred')",
                params![cid],
            )
            .unwrap();
        });
        drain(&state);
        let logs = log_rows(&state);
        assert_eq!(logs.len(), 3);
        assert_eq!(logs[0].1, 0);
        assert_eq!(logs[1].1, 1);
        assert_eq!(logs[2].1, 0);
        assert_eq!(logs[2].2.as_deref(), Some("retry expired"));
    }

    #[test]
    fn drain_optimistic_claim_skips_row_claimed_concurrently() {
        let state_slot: Arc<std::sync::Mutex<Option<Arc<AppState>>>> =
            Arc::new(std::sync::Mutex::new(None));
        let slot_cb = Arc::clone(&state_slot);
        let sender = Arc::new(FakeChannelSender::with_callback(move |_, _, _, idx| {
            if idx == 0 {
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
        let (_tpl, cid, _token) = seed_task_with_channel(&state, None, None, true);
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
        let (_tpl, _cid, _token) = seed_task_with_channel(&state, None, None, true);
        let ctx = ReqCtx {
            method: "POST".into(),
            path: "/api/tasks/1/test".into(),
            query: String::new(),
            body: json!({}),
            body_state: crate::http::BodyState::Json,
            ip: String::new(),
            user_agent: String::new(),
            session_token: None,
            bearer_token: None,
            has_xhr_header: true,
        };
        let (code, body, _) = crate::api_admin::tasks_test(&state, 1, &ctx);
        assert_eq!(code, 200);
        assert_eq!(body["results"][0]["status"], "ok");
        assert_eq!(sender.calls(), 1);
    }

    #[test]
    fn queue_list_cancel_and_missing_channel_backfill() {
        let sender = Arc::new(FakeChannelSender::with_script(vec![]));
        let (_tmp, state) = test_state(sender);
        let (tpl_id, cid, token) = seed_task_with_channel(&state, None, None, false);
        let task = task::auth_token(&state.db, &token).unwrap();

        let (code, body, _) = do_push(
            &state,
            &task,
            &[SendItem {
                template_ref: "巡检".into(),
                variables: json!({}),
                dedup_key: None,
            }],
        );
        assert_eq!(code, 200);
        assert!(body["batch_id"].is_i64());

        state.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO retry_queue (task_id, template_id, channel_id, title, body,
                                          attempts, max_retries, base_ms, next_retry_at, kind)
                 VALUES (1, ?1, ?2, 'queued', 'body', 0, 0, 100, datetime('now', '+1 hour'), 'deferred')",
                params![tpl_id, cid],
            )
            .unwrap();
        });
        let q = list_queue(&state.db);
        assert_eq!(q["total"], 1);
        assert_eq!(q["items"][0]["kind"], "deferred");
        let qid = q["items"][0]["id"].as_i64().unwrap();
        assert!(delete_queue_item(&state.db, qid));
        assert!(!delete_queue_item(&state.db, qid));
        assert_eq!(list_queue(&state.db)["total"], 0);
    }

    #[test]
    fn quiet_drop_does_not_burn_dedup_cooldown() {
        let sender = Arc::new(FakeChannelSender::with_script(vec![FakeChannelSender::ok()]));
        let (_tmp, state) = test_state(sender.clone());
        let now_h = chrono::Utc::now().format("%H").to_string().parse::<i32>().unwrap();
        let start_h = (now_h + 23) % 24;
        let end_h = (now_h + 2) % 24;
        let (_tpl, _cid, token) = seed_task_with_channel(
            &state,
            None,
            Some(json!({
                "cooldown_secs": 60,
                "quiet_hours": {
                    "start": format!("{start_h:02}:00"),
                    "end": format!("{end_h:02}:00"),
                    "tz_offset_min": 0,
                    "action": "drop"
                }
            })),
            true,
        );
        let mut task = task::auth_token(&state.db, &token).unwrap();
        let item = SendItem {
            template_ref: "巡检".into(),
            variables: json!({}),
            dedup_key: Some("drop-check".into()),
        };

        // 1) 静默 drop：返回 silenced 且不写入去重冷却
        let (_, r1, _) = do_push(&state, &task, &[SendItem {
            template_ref: item.template_ref.clone(),
            variables: item.variables.clone(),
            dedup_key: item.dedup_key.clone(),
        }]);
        assert_eq!(r1["results"][0]["status"], "silenced");
        assert_eq!(sender.calls(), 0);

        // 2) 退出静默时段后立刻用同一 dedup_key 推送：应正常发送而非 deduped
        task.policy.quiet_hours = None;
        let (_, r2, _) = do_push(&state, &task, &[SendItem {
            template_ref: item.template_ref.clone(),
            variables: item.variables.clone(),
            dedup_key: item.dedup_key.clone(),
        }]);
        assert_eq!(r2["results"][0]["status"], "ok");
        assert_eq!(sender.calls(), 1);

        // 3) 再次重复推送同一 dedup_key：此次应被冷却抑制为 deduped
        let (_, r3, _) = do_push(&state, &task, &[item]);
        assert_eq!(r3["results"][0]["status"], "deduped");
        assert_eq!(sender.calls(), 1);
    }

    #[test]
    fn query_overrides_body_and_post_push_by_token_works() {
        let sender = Arc::new(FakeChannelSender::with_script(vec![
            FakeChannelSender::ok(),
            FakeChannelSender::ok(),
        ]));
        let (_tmp, state) = test_state(sender.clone());
        let (_tpl1, cid, token) = seed_task_with_channel(&state, None, Some(json!({"cooldown_secs": 60})), true);
        let tpl2 = state.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO templates (user_id, name, title_tpl, body_tpl, variables_json)
                 VALUES (1, '监控', 'ALERT:{{host}}', 'BODY:{{host}}', '[]')",
                [],
            )
            .unwrap();
            conn.last_insert_rowid()
        });
        task::update(
            &state.db,
            1,
            task::TaskUpdate {
                name: None,
                enabled: None,
                retry: None,
                policy: None,
                bindings: Some(vec![
                    BindingInput { template_id: 1, channel_ids: vec![cid], fallback_channel_ids: vec![] },
                    BindingInput { template_id: tpl2, channel_ids: vec![cid], fallback_channel_ids: vec![] },
                ]),
            },
        )
        .unwrap();

        // body 写 template=巡检，query 写 template=监控 → 应命中「监控」
        let ctx = ReqCtx {
            method: "POST".into(),
            path: "/api/push".into(),
            query: "template=%E7%9B%91%E6%8E%A7&dedup_key=qk1".into(),
            body: json!({"template": "巡检", "dedup_key": "bk1", "host": "web-1"}),
            body_state: crate::http::BodyState::Json,
            ip: String::new(),
            user_agent: String::new(),
            session_token: None,
            bearer_token: Some(token.clone()),
            has_xhr_header: false,
        };
        let (c1, r1, _) = api_push(&state, &ctx);
        assert_eq!(c1, 200);
        assert_eq!(r1["results"][0]["status"], "ok");
        assert_eq!(r1["results"][0]["template"], "监控");

        // 路径直连 POST /push/<token>?template=监控&dedup_key=qk1 → 命中去重冷却
        let ctx_dup = ReqCtx {
            method: "POST".into(),
            path: format!("/push/{token}"),
            query: "template=%E7%9B%91%E6%8E%A7&dedup_key=qk1".into(),
            body: json!({"host": "web-1"}),
            body_state: crate::http::BodyState::Json,
            ip: String::new(),
            user_agent: String::new(),
            session_token: None,
            bearer_token: None,
            has_xhr_header: false,
        };
        let (c2, r2, _) = post_push_by_token(&state, &ctx_dup);
        assert_eq!(c2, 200);
        assert_eq!(r2["results"][0]["status"], "deduped");
        assert_eq!(sender.calls(), 1);

        // 更换 dedup_key 后通过 POST /push/<token> 正常发送
        let ctx_ok = ReqCtx {
            query: "template=%E7%9B%91%E6%8E%A7&dedup_key=qk2".into(),
            ..ctx_dup
        };
        let (c3, r3, _) = post_push_by_token(&state, &ctx_ok);
        assert_eq!(c3, 200);
        assert_eq!(r3["results"][0]["status"], "ok");
        assert_eq!(sender.calls(), 2);
    }

    #[test]
    fn maintenance_drop_defer_and_turn_off_releases_queue() {
        let sender = Arc::new(FakeChannelSender::with_script(vec![
            FakeChannelSender::ok(),
            FakeChannelSender::ok(),
        ]));
        let (_tmp, state) = test_state(sender.clone());
        let (_tpl, _cid, token) = seed_task_with_channel(&state, None, Some(json!({"cooldown_secs": 60})), true);
        let task = task::auth_token(&state.db, &token).unwrap();

        let mk_settings = |v: Value| ReqCtx {
            method: "PUT".into(),
            path: "/api/settings".into(),
            query: String::new(),
            body: v,
            body_state: crate::http::BodyState::Json,
            ip: String::new(),
            user_agent: String::new(),
            session_token: None,
            bearer_token: None,
            has_xhr_header: true,
        };

        // 1) maintenance drop 不消耗去重冷却
        assert_eq!(crate::api_admin::settings_put(&state, &mk_settings(json!({"maintenance_mode": "drop", "maintenance_until": ""}))).0, 200);
        let (_, r1, _) = do_push(&state, &task, &[SendItem {
            template_ref: "巡检".into(),
            variables: json!({}),
            dedup_key: Some("m-drop".into()),
        }]);
        assert_eq!(r1["results"][0]["status"], "silenced");
        assert_eq!(r1["results"][0]["reason"], "maintenance");
        assert_eq!(sender.calls(), 0);

        // 2) 关闭维护后立刻重发同 dedup_key 应成功发送
        assert_eq!(crate::api_admin::settings_put(&state, &mk_settings(json!({"maintenance_mode": "off"}))).0, 200);
        let (_, r2, _) = do_push(&state, &task, &[SendItem {
            template_ref: "巡检".into(),
            variables: json!({}),
            dedup_key: Some("m-drop".into()),
        }]);
        assert_eq!(r2["results"][0]["status"], "ok");
        assert_eq!(sender.calls(), 1);

        // 3) maintenance defer 写入 deferred 队列，切回 off 后立刻到期并被 drain 发送
        assert_eq!(crate::api_admin::settings_put(&state, &mk_settings(json!({"maintenance_mode": "defer", "maintenance_until": "2030-01-01 00:00:00"}))).0, 200);
        let (_, r3, _) = do_push(&state, &task, &[SendItem {
            template_ref: "巡检".into(),
            variables: json!({}),
            dedup_key: Some("m-defer".into()),
        }]);
        assert_eq!(r3["results"][0]["status"], "deferred");
        assert_eq!(r3["results"][0]["reason"], "maintenance");
        assert_eq!(queue_count(&state), 1);

        // 等待 do_push 触发的懒 drain 线程收口，避免与紧随的显式 drain(&state) 竞态
        wait_lazy_drain(&state);

        assert_eq!(crate::api_admin::settings_put(&state, &mk_settings(json!({"maintenance_mode": "off"}))).0, 200);
        drain(&state);
        assert_eq!(queue_count(&state), 0);
        assert_eq!(sender.calls(), 2);

        // 4) maintenance_until 已过期视同 off
        assert_eq!(crate::api_admin::settings_put(&state, &mk_settings(json!({"maintenance_mode": "drop", "maintenance_until": "2020-01-01 00:00:00"}))).0, 200);
        assert!(active_maintenance(&state.db).is_none());
    }
}
