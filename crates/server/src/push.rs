// 推送编排与异步/延迟队列 drain（设计 §5 v0.8 / v0.12）：
//   POST /api/push     Authorization: Bearer <任务token>
//                      {"template":"巡检","variables":{...}} / 原始 JSON 载荷 / {"messages":[...]}
//   GET  /push/<token>?template=巡检&host=pi   —— 一行流，template/dedup_key 之外的参数即变量
// 渠道由任务绑定决定，调用方不可指定渠道；多绑定省略模板 → 400；未绑定模板 → 403。
// 依次执行：绑定校验 → minijinja 渲染 → 去重冷却 → 静默时段 → 主渠道并行投递(含限频/重试) → 备用降级。

use crate::api_auth::{err, Resp};
use crate::channels::OutMessage;
use crate::delivery::{self, DeliveryOutcome};
use crate::http::ReqCtx;
use crate::noise::{self, MaintenanceWindow, SuppressionDecision, SuppressionReason};
use crate::push_log::{self, BatchRecorder, LogEntry};
use crate::queue;
use crate::retry::RetryPolicy;
use crate::task::{self, Task};
use crate::tmpl;
use crate::AppState;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Instant;

const MAX_MESSAGES: usize = 20; // 单次批量上限（设计 §5）

struct SendItem {
    template_ref: String,
    variables: Value,
    dedup_key: Option<String>,
}

/// 共享渠道组投递助手：供业务任务推送与独立失联告警共用。
/// 完整覆盖主渠道并行发送、渠道缺失/停用记录、限频入队、异步重试入队、主全败按序降级备用渠道与 BatchRecorder 终态落库。
#[allow(clippy::too_many_arguments)]
pub fn deliver_channel_group(
    state: &Arc<AppState>,
    owner_task_id: Option<i64>,
    template_id: Option<i64>,
    channel_ids: &[i64],
    fallback_channel_ids: &[i64],
    msg: &OutMessage,
    retry: &RetryPolicy,
    msg_idx: usize,
    template_ref: &str,
    batch: &mut BatchRecorder,
) -> Vec<Value> {
    let mut results = Vec::new();
    let mut enabled_chans = Vec::new();
    for cid in channel_ids {
        match delivery::load_channel(&state.db, *cid, false) {
            Some(ch) => enabled_chans.push(ch),
            None => {
                let missing = DeliveryOutcome::missing(*cid);
                batch.record(
                    &state.db,
                    LogEntry {
                        task_id: owner_task_id,
                        template_id,
                        channel_id: *cid,
                        title: &msg.title,
                        body: &msg.body,
                        ok: false,
                        via_proxy: false,
                        error: missing.error.as_deref(),
                        cost_ms: 0,
                        retries: 0,
                        is_fallback: false,
                    },
                );
                results.push(missing.to_push_result_json(msg_idx, template_ref));
            }
        }
    }

    let handles: Vec<_> = enabled_chans
        .into_iter()
        .map(|ch| {
            let st = Arc::clone(state);
            let msg = msg.clone();
            let policy = retry.clone();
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
            let next_at = queue::utc_after_duration(wait);
            queue::enqueue_deferred(
                &state.db,
                owner_task_id,
                template_id,
                outcome.channel_id,
                msg,
                &next_at,
                delivery::RATE_LIMITED_ERR,
                retry,
                false,
            );
            state.scheduler.wake();
            primary_pending_queue = true;
            results.push(json!({
                "msg": msg_idx,
                "template": template_ref,
                "channel": outcome.channel_name,
                "status": "deferred",
                "deferred_until": next_at,
                "retries": 0,
                "error": delivery::RATE_LIMITED_ERR,
            }));
            continue;
        }

        // async 模式首发失败 → 入队，终态日志与最终 retries 由 queue::drain 写
        if !outcome.ok && retry.active() && retry.is_async() {
            queue::enqueue_retry(
                &state.db,
                owner_task_id,
                template_id,
                outcome.channel_id,
                msg,
                outcome.error.as_deref(),
                retry,
                false,
            );
            state.scheduler.wake();
            primary_pending_queue = true;
            results.push(json!({
                "msg": msg_idx,
                "template": template_ref,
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
                task_id: owner_task_id,
                template_id,
                channel_id: outcome.channel_id,
                title: &msg.title,
                body: &msg.body,
                ok: outcome.ok,
                via_proxy: outcome.via_proxy,
                error: outcome.error.as_deref(),
                cost_ms: outcome.cost_ms,
                retries: outcome.retries as i64,
                is_fallback: false,
            },
        );
        results.push(outcome.to_push_result_json(msg_idx, template_ref));
    }

    // 主备降级：仅当所有主渠道均终态失败（无成功、无异步/限频入队）时依次尝试备用渠道
    if !primary_succeeded && !primary_pending_queue && !fallback_channel_ids.is_empty() {
        for fb_cid in fallback_channel_ids {
            let Some(ch) = delivery::load_channel(&state.db, *fb_cid, false) else {
                let missing = DeliveryOutcome::missing(*fb_cid);
                batch.record(
                    &state.db,
                    LogEntry {
                        task_id: owner_task_id,
                        template_id,
                        channel_id: *fb_cid,
                        title: &msg.title,
                        body: &msg.body,
                        ok: false,
                        via_proxy: false,
                        error: missing.error.as_deref(),
                        cost_ms: 0,
                        retries: 0,
                        is_fallback: true,
                    },
                );
                let mut r = missing.to_push_result_json(msg_idx, template_ref);
                r["fallback"] = json!(true);
                results.push(r);
                continue;
            };

            let _guard = state.inflight.enter();
            let outcome =
                delivery::deliver_sync(&*state.sender, Some(&state.rate_limiter), ch, msg, retry);
            if let Some(wait) = outcome.rate_limited_wait {
                let next_at = queue::utc_after_duration(wait);
                queue::enqueue_deferred(
                    &state.db,
                    owner_task_id,
                    template_id,
                    outcome.channel_id,
                    msg,
                    &next_at,
                    delivery::RATE_LIMITED_ERR,
                    retry,
                    true,
                );
                state.scheduler.wake();
                results.push(json!({
                    "msg": msg_idx,
                    "template": template_ref,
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
                    task_id: owner_task_id,
                    template_id,
                    channel_id: outcome.channel_id,
                    title: &msg.title,
                    body: &msg.body,
                    ok: outcome.ok,
                    via_proxy: outcome.via_proxy,
                    error: outcome.error.as_deref(),
                    cost_ms: outcome.cost_ms,
                    retries: outcome.retries as i64,
                    is_fallback: true,
                },
            );
            let mut r = outcome.to_push_result_json(msg_idx, template_ref);
            r["fallback"] = json!(true);
            results.push(r);
            if outcome.ok {
                break;
            }
        }
    }

    results
}

/// 独立失联告警投递入口（不借道业务 Task）：遵循全局维护 drop/defer、默认同步重试、限频入队与主备降级
pub fn deliver_heartbeat_notification(
    state: &Arc<AppState>,
    template_id: Option<i64>,
    channel_ids: &[i64],
    fallback_channel_ids: &[i64],
    msg: &OutMessage,
) -> Resp {
    if let Err(msg_err) = tmpl::validate_size(msg) {
        return err(400, msg_err);
    }
    if channel_ids.is_empty() {
        return err(400, "no channels bound");
    }
    let maint = MaintenanceWindow::load(&state.db);
    let now_utc = chrono::Utc::now();
    if maint.is_active_at(now_utc) {
        match maint.mode {
            noise::MaintenanceMode::Drop => {
                return (
                    200,
                    json!({
                        "ok": false,
                        "results": [{"status": "silenced", "reason": "maintenance", "retries": 0}]
                    }),
                    None,
                );
            }
            noise::MaintenanceMode::Defer => {
                let until_utc = maint
                    .until
                    .map(|dt| dt.format("%Y-%m-%d %H:%M:%S").to_string())
                    .unwrap_or_else(|| {
                        (now_utc + chrono::Duration::hours(1))
                            .format("%Y-%m-%d %H:%M:%S")
                            .to_string()
                    });
                let retry = RetryPolicy::default();
                for cid in channel_ids {
                    queue::enqueue_maintenance_deferred(
                        &state.db,
                        None,
                        template_id,
                        *cid,
                        msg,
                        &until_utc,
                        &retry,
                    );
                }
                state.scheduler.wake();
                return (
                    200,
                    json!({
                        "ok": false,
                        "results": [{
                            "status": "deferred",
                            "reason": "maintenance",
                            "deferred_until": until_utc,
                            "retries": 0
                        }]
                    }),
                    None,
                );
            }
            noise::MaintenanceMode::Off => {}
        }
    }
    let retry = RetryPolicy::default();
    let mut batch = BatchRecorder::new();
    let results = deliver_channel_group(
        state,
        None,
        template_id,
        channel_ids,
        fallback_channel_ids,
        msg,
        &retry,
        0,
        "",
        &mut batch,
    );
    push_log::maybe_cleanup(&state.db);
    let ok = results.iter().any(|r| r["status"] == "ok");
    (200, json!({"ok": ok, "batch_id": batch.batch_id(), "results": results}), None)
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

        // 1) 统一时间参数化抑制判定门：去重冷却查重 → 全局维护窗口 → 任务静默时段
        //    （维护 drop 与静默 drop 不消耗去重冷却，defer 与 deliver 写入冷却）
        let dedup_key_opt = (task.policy.cooldown_secs > 0).then(|| {
            noise::DedupCache::make_key(
                task.id,
                binding.template_id,
                item.dedup_key.as_deref(),
                &msg.title,
                &msg.body,
            )
        });
        let maint = MaintenanceWindow::load(&state.db);
        match noise::evaluate_suppression(
            &maint,
            &task.policy,
            &state.dedup,
            dedup_key_opt.as_deref(),
            chrono::Utc::now(),
            Instant::now(),
        ) {
            SuppressionDecision::Deduped => {
                results.push(json!({
                    "msg": msg_idx,
                    "template": item.template_ref,
                    "status": "deduped",
                    "retries": 0,
                }));
                continue;
            }
            SuppressionDecision::Silenced {
                reason: SuppressionReason::Maintenance,
            } => {
                results.push(json!({
                    "msg": msg_idx,
                    "template": item.template_ref,
                    "status": "silenced",
                    "reason": "maintenance",
                    "retries": 0,
                }));
                continue;
            }
            SuppressionDecision::Silenced {
                reason: SuppressionReason::QuietHours,
            } => {
                results.push(json!({
                    "msg": msg_idx,
                    "template": item.template_ref,
                    "status": "silenced",
                    "retries": 0,
                }));
                continue;
            }
            SuppressionDecision::Defer {
                until_utc,
                reason: SuppressionReason::Maintenance,
            } => {
                for cid in &binding.channel_ids {
                    queue::enqueue_maintenance_deferred(
                        &state.db,
                        Some(task.id),
                        Some(binding.template_id),
                        *cid,
                        &msg,
                        &until_utc,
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
            SuppressionDecision::Defer {
                until_utc,
                reason: SuppressionReason::QuietHours,
            } => {
                for cid in &binding.channel_ids {
                    queue::enqueue_deferred(
                        &state.db,
                        Some(task.id),
                        Some(binding.template_id),
                        *cid,
                        &msg,
                        &until_utc,
                        "quiet hours deferred",
                        &task.retry,
                        false,
                    );
                }
                state.scheduler.wake();
                results.push(json!({
                    "msg": msg_idx,
                    "template": item.template_ref,
                    "status": "deferred",
                    "deferred_until": until_utc,
                    "retries": 0,
                }));
                continue;
            }
            SuppressionDecision::Deliver => {}
        }

        // 3) 并行主渠道投递 + 限频/异步入队 + 主全败按序备用降级
        let mut item_results = deliver_channel_group(
            state,
            Some(task.id),
            Some(binding.template_id),
            &binding.channel_ids,
            &binding.fallback_channel_ids,
            &msg,
            &task.retry,
            msg_idx,
            &item.template_ref,
            &mut batch,
        );
        results.append(&mut item_results);
    }

    push_log::maybe_cleanup(&state.db);
    let ok = results.iter().all(|r| r["status"] == "ok");
    (200, json!({"ok": ok, "batch_id": batch.batch_id(), "results": results}), None)
}

// ---------------------------------------------------------------------------
// 三个 HTTP 入口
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
                rusqlite::params![ch_enabled as i64],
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
        state.db.with_conn(queue::depth_in_conn).total()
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
        queue::drain(&state);
        assert_eq!(queue_count(&state), 0);
        let logs = log_rows(&state);
        assert_eq!(logs.len(), 1);
        assert_eq!(logs[0].0, "ok");
        assert_eq!(logs[0].1, 1);
        assert_eq!(logs[0].3, Some(logs[0].4));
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
        queue::drain(&state_def);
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
                rusqlite::params![tpl_id, cid],
            )
            .unwrap();
        });
        let q = queue::list(&state.db);
        assert_eq!(q["total"], 1);
        assert_eq!(q["items"][0]["kind"], "deferred");
        let qid = q["items"][0]["id"].as_i64().unwrap();
        assert!(queue::cancel(&state.db, qid));
        assert!(!queue::cancel(&state.db, qid));
        assert_eq!(queue::list(&state.db)["total"], 0);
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

        assert_eq!(crate::api_admin::settings_put(&state, &mk_settings(json!({"maintenance_mode": "off"}))).0, 200);
        assert_eq!(queue::drain(&state), 1);
        assert_eq!(queue_count(&state), 0);
        assert_eq!(sender.calls(), 2);

        // 4) maintenance_until 已过期视同 off
        assert_eq!(crate::api_admin::settings_put(&state, &mk_settings(json!({"maintenance_mode": "drop", "maintenance_until": "2020-01-01 00:00:00"}))).0, 200);
        assert!(!MaintenanceWindow::load(&state.db).is_active_at(chrono::Utc::now()));
    }
}
