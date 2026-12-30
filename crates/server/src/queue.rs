// 统一投递队列 module（openspec deepen-core-seams-and-channels）：
// 独占 retry_queue 全部 SQL、常量、乐观抢占、1h/24h 过期窗口、深度统计、维护延后释放
// 与 single-flight drain 守卫。仅由单定时线程与同步 POST /api/queue/drain 驱动。

use crate::channels::{MessageFormat, OutMessage};
use crate::db::Db;
use crate::delivery;
use crate::noise::MaintenanceWindow;
use crate::push_log::{self, LogEntry};
use crate::retry::{self, RetryDecision, RetryMode, RetryPolicy};
use crate::AppState;
use rusqlite::{params, Connection, Transaction};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

pub const DRAIN_BATCH: usize = 20;
pub const RETRY_STALE_SECS: i64 = 3600;
pub const DEFERRED_STALE_SECS: i64 = 86_400;
const MAINTENANCE_DEFERRED_TAG: &str = "maintenance deferred";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueKind {
    Retry,
    Deferred,
}

impl QueueKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Retry => "retry",
            Self::Deferred => "deferred",
        }
    }

    pub fn from_stored(s: &str) -> Self {
        match s {
            "deferred" => Self::Deferred,
            _ => Self::Retry,
        }
    }
}

/// 队列深度统计快照（供 overview 与 Prometheus 指标复用）
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct QueueDepth {
    pub retry: i64,
    pub deferred: i64,
}

impl QueueDepth {
    pub fn total(self) -> i64 {
        self.retry + self.deferred
    }
}

pub fn depth_in_conn(conn: &Connection) -> QueueDepth {
    let retry: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM retry_queue WHERE kind = ?1",
            params![QueueKind::Retry.as_str()],
            |r| r.get(0),
        )
        .unwrap_or(0);
    let deferred: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM retry_queue WHERE kind = ?1",
            params![QueueKind::Deferred.as_str()],
            |r| r.get(0),
        )
        .unwrap_or(0);
    QueueDepth { retry, deferred }
}

/// 将 Duration 向上取整为未来 UTC 字符串 "%Y-%m-%d %H:%M:%S"
pub fn utc_after_duration(wait: Duration) -> String {
    let secs = (wait.as_secs_f64().ceil() as i64).max(1);
    (chrono::Utc::now() + chrono::Duration::seconds(secs))
        .format("%Y-%m-%d %H:%M:%S")
        .to_string()
}

#[allow(clippy::too_many_arguments)]
pub fn enqueue_retry(
    db: &Db,
    task_id: Option<i64>,
    template_id: Option<i64>,
    channel_id: i64,
    msg: &OutMessage,
    error: Option<&str>,
    retry: &RetryPolicy,
    is_fallback: bool,
) {
    let wait = retry::ms_modifier(retry::backoff_ms(retry.base_ms, 1));
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO retry_queue (task_id, template_id, channel_id, title, body,
                                      attempts, max_retries, base_ms, next_retry_at, last_error, kind, is_fallback, format)
             VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6, ?7, datetime('now', ?8), ?9, ?10, ?11, ?12)",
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
                QueueKind::Retry.as_str(),
                is_fallback as i64,
                msg.format.as_str(),
            ],
        )
        .expect("enqueue retry");
    });
}

#[allow(clippy::too_many_arguments)]
pub fn enqueue_deferred(
    db: &Db,
    task_id: Option<i64>,
    template_id: Option<i64>,
    channel_id: i64,
    msg: &OutMessage,
    next_retry_at_utc: &str,
    reason: &str,
    retry: &RetryPolicy,
    is_fallback: bool,
) {
    let max_retries = if retry.active() && retry.is_async() {
        retry.max as i64
    } else {
        0
    };
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO retry_queue (task_id, template_id, channel_id, title, body,
                                      attempts, max_retries, base_ms, next_retry_at, last_error, kind, is_fallback, format)
             VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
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
                QueueKind::Deferred.as_str(),
                is_fallback as i64,
                msg.format.as_str(),
            ],
        )
        .expect("enqueue deferred");
    });
}

pub fn enqueue_maintenance_deferred(
    db: &Db,
    task_id: Option<i64>,
    template_id: Option<i64>,
    channel_id: i64,
    msg: &OutMessage,
    next_retry_at_utc: &str,
    retry: &RetryPolicy,
) {
    enqueue_deferred(
        db,
        task_id,
        template_id,
        channel_id,
        msg,
        next_retry_at_utc,
        MAINTENANCE_DEFERRED_TAG,
        retry,
        false,
    );
}

/// 关闭维护模式时，在同一事务内将维护延后条目立即推进为到期
pub fn release_maintenance_deferred_in_tx(tx: &Transaction<'_>) -> usize {
    tx.execute(
        "UPDATE retry_queue SET next_retry_at = datetime('now')
         WHERE kind = ?1 AND last_error = ?2",
        params![QueueKind::Deferred.as_str(), MAINTENANCE_DEFERRED_TAG],
    )
    .expect("release maintenance deferred rows")
}

/// 列出待重试与延迟队列条目（GET /api/queue）：补充 body 与服务端计算的 paused 暂停态
pub fn list(db: &Db) -> Value {
    // 必须先于 with_conn 读取维护窗口，避免非重入 Mutex 死锁
    let paused = MaintenanceWindow::load(db).is_active_at(chrono::Utc::now());
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(
                "SELECT q.id, q.task_id, t.name, q.template_id, q.channel_id, c.name,
                        q.kind, q.title, q.body, q.attempts, q.max_retries, q.next_retry_at,
                        q.last_error, q.created_at, q.is_fallback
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
                    "task_id": r.get::<_, Option<i64>>(1)?,
                    "task_name": r.get::<_, Option<String>>(2)?,
                    "template_id": r.get::<_, Option<i64>>(3)?,
                    "channel_id": r.get::<_, Option<i64>>(4)?,
                    "channel_name": r.get::<_, Option<String>>(5)?,
                    "kind": r.get::<_, String>(6)?,
                    "title": r.get::<_, String>(7)?,
                    "body": r.get::<_, String>(8)?,
                    "attempts": r.get::<_, i64>(9)?,
                    "max_retries": r.get::<_, i64>(10)?,
                    "next_retry_at": r.get::<_, String>(11)?,
                    "last_error": r.get::<_, Option<String>>(12)?,
                    "created_at": r.get::<_, String>(13)?,
                    "is_fallback": r.get::<_, i64>(14)? != 0,
                }))
            })
            .unwrap()
            .flatten()
            .collect();
        json!({"items": items, "total": items.len(), "paused": paused})
    })
}

/// 取消指定队列条目（DELETE /api/queue/:id）
pub fn cancel(db: &Db, id: i64) -> bool {
    db.with_conn(|conn| {
        conn.execute("DELETE FROM retry_queue WHERE id = ?1", params![id])
            .unwrap_or(0)
            > 0
    })
}

/// 单事务内完成出队并写入独立批次终态日志（防止崩溃时双写或丢日志）
fn finalize_queue_item(db: &Db, queue_row_id: i64, entry: LogEntry<'_>) {
    let _: Result<(), ()> = db.with_tx(|tx| {
        tx.execute("DELETE FROM retry_queue WHERE id = ?1", params![queue_row_id])
            .expect("dequeue retry");
        push_log::record_standalone_in_tx(tx, &entry);
        Ok(())
    });
}

/// 计算单定时线程下次唤醒等待时长：
/// - 维护激活期间：若有截止时间则对齐剩余等待（到期即自动恢复投递），无限期则休眠 max_wait；
/// - 非维护期：按最早到期启用任务条目对齐。
pub fn next_due_wait(db: &Db, max_wait: Duration) -> Duration {
    let now_utc = chrono::Utc::now();
    let maint = MaintenanceWindow::load(db);
    if maint.is_active_at(now_utc) {
        return maint
            .remaining_until(now_utc)
            .map_or(max_wait, |rem| rem.min(max_wait));
    }
    let secs: Option<i64> = db.with_conn(|conn| {
        conn.query_row(
            "SELECT MIN(CAST((julianday(q.next_retry_at) - julianday('now')) * 86400.0 AS INTEGER))
             FROM retry_queue q LEFT JOIN tasks t ON t.id = q.task_id
             WHERE q.task_id IS NULL OR t.enabled = 1",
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

struct DrainFlightGuard<'a>(&'a AtomicBool);

impl Drop for DrainFlightGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

struct DueRow {
    id: i64,
    task_id: Option<i64>,
    template_id: Option<i64>,
    channel_id: i64,
    title: String,
    body: String,
    attempts: i64,
    max_retries: i64,
    base_ms: i64,
    next_retry_at: String,
    kind: QueueKind,
    is_fallback: bool,
    format: MessageFormat,
}

struct ExpiredRow {
    id: i64,
    task_id: Option<i64>,
    template_id: Option<i64>,
    channel_id: i64,
    title: String,
    body: String,
    attempts: i64,
    kind: String,
    is_fallback: bool,
}

/// single-flight 队列处理入口（供单定时线程与同步 POST /api/queue/drain 共用）。
/// 全局维护激活期间冻结既有队列条目：返回 0，不发送、不递增 attempts、不因 drop 误删。
/// 注意：此处不进入 state.inflight，以免定时线程触发 drain 占用 HTTP 并发护栏额度。
pub fn drain(state: &Arc<AppState>) -> usize {
    if state
        .drain_inflight
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return 0;
    }
    let _guard = DrainFlightGuard(&state.drain_inflight);

    if MaintenanceWindow::load(&state.db).is_active_at(chrono::Utc::now()) {
        return 0;
    }

    let mut processed = 0usize;

    // 1) 过期清扫：retry 1h 过期窗，deferred 24h 过期窗
    let expired: Vec<ExpiredRow> = state.db.with_conn(|conn| {
        conn.prepare(
            "SELECT id, task_id, template_id, channel_id, title, body, attempts, kind, is_fallback
             FROM retry_queue
             WHERE (kind = ?1 AND created_at < datetime('now', ?2))
                OR (kind = ?3 AND created_at < datetime('now', ?4))",
        )
        .and_then(|mut stmt| {
            let rows: Vec<ExpiredRow> = stmt
                .query_map(
                    params![
                        QueueKind::Retry.as_str(),
                        format!("-{RETRY_STALE_SECS} seconds"),
                        QueueKind::Deferred.as_str(),
                        format!("-{DEFERRED_STALE_SECS} seconds"),
                    ],
                    |r| {
                        Ok(ExpiredRow {
                            id: r.get(0)?,
                            task_id: r.get(1)?,
                            template_id: r.get(2)?,
                            channel_id: r.get(3)?,
                            title: r.get(4)?,
                            body: r.get(5)?,
                            attempts: r.get(6)?,
                            kind: r.get(7)?,
                            is_fallback: r.get::<_, i64>(8)? != 0,
                        })
                    },
                )?
                .flatten()
                .collect();
            Ok(rows)
        })
        .unwrap_or_default()
    });
    for row in expired {
        finalize_queue_item(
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
                error: Some("retry expired"),
                cost_ms: 0,
                retries: retry::expired_retries(row.attempts),
                is_fallback: row.is_fallback,
            },
        );
        processed += 1;
        log::info!("queue {} (kind={}): expired", row.id, row.kind);
    }

    // 2) 到期行（LEFT JOIN tasks：独立心跳 task_id IS NULL 直接放行，任务行仅启用时放行）
    let due: Vec<DueRow> = state.db.with_conn(|conn| {
        conn.prepare(
            "SELECT q.id, q.task_id, q.template_id, q.channel_id, q.title, q.body,
                    q.attempts, q.max_retries, q.base_ms, q.next_retry_at, q.kind,
                    q.is_fallback, q.format
             FROM retry_queue q
             LEFT JOIN tasks t ON t.id = q.task_id
             WHERE q.next_retry_at <= datetime('now') AND (q.task_id IS NULL OR t.enabled = 1)
             ORDER BY q.next_retry_at LIMIT ?1",
        )
        .and_then(|mut stmt| {
            let rows: Vec<DueRow> = stmt
                .query_map(params![DRAIN_BATCH as i64], |r| {
                    let kind_str: String = r.get(10)?;
                    let fmt_str: String = r.get(12)?;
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
                        kind: QueueKind::from_stored(&kind_str),
                        is_fallback: r.get::<_, i64>(11)? != 0,
                        format: MessageFormat::from_stored(&fmt_str),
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
            finalize_queue_item(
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
                    is_fallback: row.is_fallback,
                },
            );
            processed += 1;
            continue;
        };

        // 乐观占位：短锁内推进 next_retry_at，防止多路并发双发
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
        processed += 1;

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
            finalize_queue_item(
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
                    is_fallback: row.is_fallback,
                },
            );
            log::info!(
                "queue {} (kind={}): ok after {attempts_now} attempts",
                row.id,
                row.kind.as_str()
            );
            continue;
        }

        // 延迟条目若未开异步重试（max_retries == 0），首次真实发送失败即终态落库
        if row.kind == QueueKind::Deferred && row.max_retries <= 0 {
            finalize_queue_item(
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
                    is_fallback: row.is_fallback,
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
                finalize_queue_item(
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
                        is_fallback: row.is_fallback,
                    },
                );
                log::warn!("queue {}: exhausted after {attempts_now} attempts", row.id);
            }
            RetryDecision::Wait { .. } => {
                state.db.with_conn(|conn| {
                    conn.execute(
                        "UPDATE retry_queue SET attempts = ?1, kind = ?2, last_error = ?3 WHERE id = ?4",
                        params![
                            attempts_now as i64,
                            QueueKind::Retry.as_str(),
                            receipt.error,
                            row.id
                        ],
                    )
                    .expect("update retry attempts");
                });
            }
        }
    }

    processed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::TempDb;
    use crate::delivery::test_support::FakeChannelSender;
    use crate::task::{self, BindingInput};

    fn test_state(sender: Arc<dyn crate::delivery::ChannelSender>) -> (TempDb, Arc<AppState>) {
        let tmp = TempDb::new("queue-test");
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

    fn seed(state: &AppState) -> (i64, i64) {
        let (tpl_id, cid) = state.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO templates (user_id, name, title_tpl, body_tpl, variables_json)
                 VALUES (1, 'q-tpl', 'T', 'B', '[]')",
                [],
            )
            .unwrap();
            let tpl_id = conn.last_insert_rowid();
            conn.execute(
                "INSERT INTO channels (user_id, type, name, config_json, enabled)
                 VALUES (1, 'webhook', 'q-hook', '{\"url\":\"http://127.0.0.1:1/x\"}', 1)",
                [],
            )
            .unwrap();
            let cid = conn.last_insert_rowid();
            (tpl_id, cid)
        });
        let _ = task::create(
            &state.db,
            "q-task",
            &[BindingInput {
                template_id: tpl_id,
                channel_ids: vec![cid],
                fallback_channel_ids: vec![],
            }],
            None,
            None,
        )
        .unwrap();
        (tpl_id, cid)
    }

    fn queue_count(state: &AppState) -> i64 {
        state.db.with_conn(depth_in_conn).total()
    }

    fn log_rows(state: &AppState) -> Vec<(String, i64, Option<String>)> {
        state.db.with_conn(|conn| {
            conn.prepare("SELECT status, retries, error FROM push_logs ORDER BY id")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .unwrap()
                .flatten()
                .collect()
        })
    }

    #[test]
    fn enqueue_retry_subsecond_base_ms_is_strictly_future() {
        let (_tmp, state) = test_state(Arc::new(FakeChannelSender::with_script(vec![])));
        let (tpl, cid) = seed(&state);
        enqueue_retry(
            &state.db,
            Some(1),
            Some(tpl),
            cid,
            &OutMessage::text("t", "b"),
            Some("err"),
            &RetryPolicy {
                enabled: true,
                max: 3,
                mode: RetryMode::Async,
                base_ms: 100,
            },
            false,
        );
        let is_future: i64 = state.db.with_conn(|conn| {
            conn.query_row("SELECT next_retry_at > created_at FROM retry_queue", [], |r| r.get(0))
                .unwrap()
        });
        assert_eq!(is_future, 1);
    }

    #[test]
    fn drain_expired_logs_actual_retries_count_and_24h_deferred_expiry() {
        let (_tmp, state) = test_state(Arc::new(FakeChannelSender::with_script(vec![])));
        let (_tpl, cid) = seed(&state);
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
        assert_eq!(drain(&state), 3);
        let logs = log_rows(&state);
        assert_eq!(logs.len(), 3);
        assert_eq!(logs[0].1, 0);
        assert_eq!(logs[1].1, 1);
        assert_eq!(logs[2].1, 0);
        assert_eq!(logs[2].2.as_deref(), Some("retry expired"));
    }

    #[test]
    fn drain_exhausts_continues_skips_disabled_and_finalizes_missing() {
        let sender = Arc::new(FakeChannelSender::with_script(vec![
            FakeChannelSender::fail("x"),
            FakeChannelSender::fail("y"),
        ]));
        let (_tmp, state) = test_state(sender);
        let (_tpl, cid) = seed(&state);

        state.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO retry_queue (task_id, template_id, channel_id, title, body,
                                          attempts, max_retries, base_ms, next_retry_at)
                 VALUES (1, 1, ?1, 't', 'b', 1, 1, 100, datetime('now', '-1 second'))",
                params![cid],
            )
            .unwrap();
        });
        assert_eq!(drain(&state), 1);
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
        assert_eq!(drain(&state), 1);
        assert_eq!(queue_count(&state), 1);
        let att: i64 = state
            .db
            .with_conn(|conn| conn.query_row("SELECT attempts FROM retry_queue", [], |r| r.get(0)).unwrap());
        assert_eq!(att, 2);

        state.db.with_conn(|conn| {
            conn.execute("UPDATE retry_queue SET next_retry_at = datetime('now', '-1 second')", [])
                .unwrap();
            conn.execute("UPDATE tasks SET enabled = 0 WHERE id = 1", []).unwrap();
        });
        assert_eq!(drain(&state), 0);
        assert_eq!(queue_count(&state), 1);

        state.db.with_conn(|conn| {
            conn.execute("UPDATE tasks SET enabled = 1 WHERE id = 1", []).unwrap();
            conn.execute("DELETE FROM channels WHERE id = ?1", params![cid]).unwrap();
        });
        assert_eq!(drain(&state), 1);
        assert_eq!(queue_count(&state), 0);
        let last = log_rows(&state).pop().unwrap();
        assert_eq!(last.2.as_deref(), Some(delivery::MISSING_CHANNEL_ERR));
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
        let (_tpl, cid) = seed(&state);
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
        assert_eq!(drain(&state), 1);
        assert_eq!(sender.calls(), 1);
        assert_eq!(queue_count(&state), 1);
    }

    #[test]
    fn drain_single_flight_and_maintenance_freeze_then_resume() {
        let sender = Arc::new(FakeChannelSender::with_script(vec![FakeChannelSender::ok()]));
        let (_tmp, state) = test_state(sender.clone());
        let (_tpl, cid) = seed(&state);
        state.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO retry_queue (task_id, template_id, channel_id, title, body,
                                          attempts, max_retries, base_ms, next_retry_at, kind)
                 VALUES (1, 1, ?1, 'held', 'b', 1, 3, 100, datetime('now', '-1 second'), 'retry')",
                params![cid],
            )
            .unwrap();
        });

        // 已有 drain 占位时，single-flight 直接返回 0
        state.drain_inflight.store(true, Ordering::SeqCst);
        assert_eq!(drain(&state), 0);
        assert_eq!(sender.calls(), 0);
        state.drain_inflight.store(false, Ordering::SeqCst);

        // 维护 drop 激活期间冻结既有条目：不发、不增 attempts、不误删
        let future_until = (chrono::Utc::now() + chrono::Duration::seconds(10))
            .format("%Y-%m-%d %H:%M:%S")
            .to_string();
        state.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO settings (key, value) VALUES ('maintenance_mode', 'drop'), ('maintenance_until', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![future_until],
            )
            .unwrap();
        });
        assert_eq!(drain(&state), 0);
        assert_eq!(sender.calls(), 0);
        assert_eq!(queue_count(&state), 1);
        let att: i64 = state
            .db
            .with_conn(|conn| conn.query_row("SELECT attempts FROM retry_queue", [], |r| r.get(0)).unwrap());
        assert_eq!(att, 1);
        assert!(log_rows(&state).is_empty());
        // next_due_wait 对齐剩余维护时长（<= 10s，而非 50ms 忙轮询）
        let wait = next_due_wait(&state.db, Duration::from_secs(30));
        assert!(wait > Duration::from_secs(1) && wait <= Duration::from_secs(10));

        // 维护 defer 激活期间同样冻结
        state.db.with_conn(|conn| {
            conn.execute(
                "UPDATE settings SET value = 'defer' WHERE key = 'maintenance_mode'",
                [],
            )
            .unwrap();
        });
        assert_eq!(drain(&state), 0);
        assert_eq!(queue_count(&state), 1);

        // 维护到期后自动恢复投递
        state.db.with_conn(|conn| {
            conn.execute(
                "UPDATE settings SET value = '2020-01-01 00:00:00' WHERE key = 'maintenance_until'",
                [],
            )
            .unwrap();
        });
        assert_eq!(drain(&state), 1);
        assert_eq!(sender.calls(), 1);
        assert_eq!(queue_count(&state), 0);
        assert_eq!(log_rows(&state)[0].0, "ok");
    }

    #[test]
    fn list_includes_body_paused_and_drain_preserves_is_fallback() {
        let sender = Arc::new(FakeChannelSender::with_script(vec![FakeChannelSender::ok()]));
        let (_tmp, state) = test_state(sender);
        let (tpl, cid) = seed(&state);
        enqueue_deferred(
            &state.db,
            Some(1),
            Some(tpl),
            cid,
            &OutMessage::text("fb-q-title", "fb-q-body-full"),
            "2020-01-01 00:00:00",
            "rate limited, deferred",
            &RetryPolicy::default(),
            true,
        );
        let listed = list(&state.db);
        assert_eq!(listed["paused"], false);
        assert_eq!(listed["items"][0]["body"], "fb-q-body-full");
        assert_eq!(listed["items"][0]["is_fallback"], true);

        // 维护开启时 paused = true
        state.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO settings (key, value) VALUES ('maintenance_mode', 'defer'), ('maintenance_until', '')
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [],
            )
            .unwrap();
        });
        assert_eq!(list(&state.db)["paused"], true);

        // 关闭维护后出队，push_logs 保留 is_fallback = 1
        state.db.with_conn(|conn| {
            conn.execute(
                "UPDATE settings SET value = 'off' WHERE key = 'maintenance_mode'",
                [],
            )
            .unwrap();
        });
        assert_eq!(drain(&state), 1);
        let fb_flag: i64 = state.db.with_conn(|conn| {
            conn.query_row("SELECT is_fallback FROM push_logs WHERE title = 'fb-q-title'", [], |r| {
                r.get(0)
            })
            .unwrap()
        });
        assert_eq!(fb_flag, 1);
    }

    #[test]
    fn nullable_task_heartbeat_item_lists_wakes_and_drains_with_markdown_format() {
        let captured = Arc::new(std::sync::Mutex::new(None));
        let cap_cb = Arc::clone(&captured);
        let sender = Arc::new(FakeChannelSender::with_callback(move |_, _, msg, _| {
            *cap_cb.lock().unwrap() = Some(msg.format);
            FakeChannelSender::ok()
        }));
        let (_tmp, state) = test_state(sender);
        let (_tpl, cid) = seed(&state);
        enqueue_deferred(
            &state.db,
            None,
            None,
            cid,
            &OutMessage {
                title: "hb-down".into(),
                body: "**card**".into(),
                format: MessageFormat::Markdown,
            },
            "2020-01-01 00:00:00",
            "maintenance deferred",
            &RetryPolicy::default(),
            false,
        );
        let listed = list(&state.db);
        assert_eq!(listed["total"], 1);
        assert!(listed["items"][0]["task_id"].is_null());
        assert_eq!(next_due_wait(&state.db, Duration::from_secs(30)), Duration::from_millis(50));

        assert_eq!(drain(&state), 1);
        assert_eq!(*captured.lock().unwrap(), Some(MessageFormat::Markdown));
        let task_id_in_log: Option<i64> = state.db.with_conn(|conn| {
            conn.query_row("SELECT task_id FROM push_logs WHERE title = 'hb-down'", [], |r| {
                r.get(0)
            })
            .unwrap()
        });
        assert_eq!(task_id_in_log, None);
    }
}
