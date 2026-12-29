// 推送日志与批次 module（#c3）：统一批次终态写入、80 字摘要、首行 batch_id 回填、
// 默认 90 天保留懒清理，以及管理台日志列表/概览查询口径。

use crate::channels::MessageFormat;
use crate::db::Db;
use rusqlite::{params, Connection};
use serde_json::{json, Value};

/// 单一来源的日志保留天数默认值（settings 读取与懒清理共用）
pub const DEFAULT_RETENTION_DAYS: i64 = 90;
pub const DEFAULT_RETENTION_DAYS_STR: &str = "90";

/// 一条待写入 push_logs 的终态记录
pub struct LogEntry<'a> {
    pub task_id: i64,
    pub template_id: i64,
    pub channel_id: i64,
    pub title: &'a str,
    pub body: &'a str,
    pub ok: bool,
    pub via_proxy: bool,
    pub error: Option<&'a str>,
    pub cost_ms: u64,
    pub retries: i64,
    pub is_fallback: bool,
}

fn content_brief(body: &str) -> String {
    body.chars().take(80).collect()
}

fn insert_log_row(conn: &Connection, batch_id: Option<i64>, entry: &LogEntry<'_>) -> i64 {
    let brief = content_brief(entry.body);
    conn.execute(
        "INSERT INTO push_logs (user_id, task_id, template_id, batch_id, channel_id,
                                title, content_brief, content_full, status, via_proxy, error, cost_ms, retries, is_fallback)
         VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![
            entry.task_id,
            entry.template_id,
            batch_id,
            entry.channel_id,
            entry.title,
            brief,
            entry.body,
            if entry.ok { "ok" } else { "failed" },
            entry.via_proxy as i64,
            entry.error,
            entry.cost_ms as i64,
            entry.retries,
            entry.is_fallback as i64,
        ],
    )
    .expect("insert push_log");
    conn.last_insert_rowid()
}

/// 独立单条日志落库（供重发等不隶属于现有推送批次的场景使用）
pub fn insert_standalone_log(db: &Db, entry: LogEntry<'_>) -> i64 {
    let mut rec = BatchRecorder::new();
    rec.record(db, entry)
}

/// 日志详情查询：content_full 为空（升级前存量日志）时平滑回退至 content_brief
pub fn get_message_detail(db: &Db, id: i64) -> Option<Value> {
    db.with_conn(|conn| {
        conn.query_row(
            "SELECT p.id, p.batch_id, p.title, p.content_brief, p.content_full,
                    p.status, p.via_proxy, p.error, p.cost_ms, p.created_at,
                    p.task_id, p.template_id, p.channel_id, t.name, c.name, p.retries, p.is_fallback
             FROM push_logs p
             LEFT JOIN tasks t ON t.id = p.task_id
             LEFT JOIN channels c ON c.id = p.channel_id
             WHERE p.id = ?1",
            params![id],
            |r| {
                let brief: String = r.get(3)?;
                let full: String = r.get(4)?;
                let content = if full.is_empty() { brief.clone() } else { full.clone() };
                Ok(json!({
                    "id": r.get::<_, i64>(0)?,
                    "batch_id": r.get::<_, Option<i64>>(1)?,
                    "title": r.get::<_, String>(2)?,
                    "content_brief": brief,
                    "content_full": full,
                    "content": content,
                    "status": r.get::<_, String>(5)?,
                    "via_proxy": r.get::<_, i64>(6)? != 0,
                    "error": r.get::<_, Option<String>>(7)?,
                    "cost_ms": r.get::<_, i64>(8)?,
                    "created_at": r.get::<_, String>(9)?,
                    "task_id": r.get::<_, Option<i64>>(10)?,
                    "template_id": r.get::<_, Option<i64>>(11)?,
                    "channel_id": r.get::<_, Option<i64>>(12)?,
                    "task": r.get::<_, Option<String>>(13)?,
                    "channel": r.get::<_, Option<String>>(14)?,
                    "retries": r.get::<_, i64>(15)?,
                    "is_fallback": r.get::<_, i64>(16)? != 0,
                }))
            },
        )
        .ok()
    })
}

/// 日志一键重发来源快照
pub struct ReplaySource {
    pub task_id: Option<i64>,
    pub template_id: Option<i64>,
    pub channel_id: Option<i64>,
    pub title: String,
    pub content: String,
    pub format: MessageFormat,
    pub is_fallback: bool,
}

pub fn load_replay_source(db: &Db, id: i64) -> Option<ReplaySource> {
    db.with_conn(|conn| {
        conn.query_row(
            "SELECT p.task_id, p.template_id, p.channel_id, p.title, p.content_brief, p.content_full,
                    COALESCE(t.format, 'text'), p.is_fallback
             FROM push_logs p
             LEFT JOIN templates t ON t.id = p.template_id
             WHERE p.id = ?1",
            params![id],
            |r| {
                let brief: String = r.get(4)?;
                let full: String = r.get(5)?;
                let fmt: String = r.get(6)?;
                Ok(ReplaySource {
                    task_id: r.get(0)?,
                    template_id: r.get(1)?,
                    channel_id: r.get(2)?,
                    title: r.get(3)?,
                    content: if full.is_empty() { brief } else { full },
                    format: MessageFormat::from_stored(&fmt),
                    is_fallback: r.get::<_, i64>(7)? != 0,
                })
            },
        )
        .ok()
    })
}

/// 同一次推送调用内的批次日志记录器：首条落库行（含渠道缺失）自动回填为 batch_id
#[derive(Default)]
pub struct BatchRecorder {
    batch_id: Option<i64>,
}

impl BatchRecorder {
    pub fn new() -> Self {
        Self { batch_id: None }
    }

    pub fn batch_id(&self) -> Option<i64> {
        self.batch_id
    }

    pub fn record(&mut self, db: &Db, entry: LogEntry<'_>) -> i64 {
        db.with_conn(|conn| {
            let id = insert_log_row(conn, self.batch_id, &entry);
            if self.batch_id.is_none() {
                self.batch_id = Some(id);
                // 首行插入时批次键还未知，这里回填，确保单发与首条渠道缺失都满足 batch_id == id
                conn.execute("UPDATE push_logs SET batch_id = ?1 WHERE id = ?1", params![id])
                    .expect("backfill batch_id");
            }
            id
        })
    }
}

/// 在既有事务内写入一条独立批次终态日志（batch_id 回填为自身 id；供队列出队与日志原子收口复用）
pub fn record_standalone_in_tx(tx: &rusqlite::Transaction<'_>, entry: &LogEntry<'_>) -> i64 {
    let id = insert_log_row(tx, None, entry);
    tx.execute("UPDATE push_logs SET batch_id = ?1 WHERE id = ?1", params![id])
        .expect("backfill batch_id");
    id
}

/// 日志懒清理：距上次清理超过 24h 才执行一次（无常驻后台线程，设计 §3）
pub fn maybe_cleanup(db: &Db) {
    db.with_conn(|conn| {
        let last: Option<String> = conn
            .query_row("SELECT value FROM settings WHERE key = 'last_cleanup_at'", [], |r| r.get(0))
            .ok();
        let due = last
            .map(|l| {
                conn.query_row(
                    "SELECT datetime(?) < datetime('now', '-1 day')",
                    params![l],
                    |r| r.get::<_, i64>(0),
                )
                .unwrap_or(1)
                    == 1
            })
            .unwrap_or(true);
        if !due {
            return;
        }
        let days: i64 = conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'log_retention_days'",
                [],
                |r| r.get::<_, String>(0),
            )
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(DEFAULT_RETENTION_DAYS);
        let deleted = conn
            .execute(
                "DELETE FROM push_logs WHERE created_at < datetime('now', ?1)",
                params![format!("-{days} days")],
            )
            .unwrap_or(0);
        if deleted > 0 {
            log::info!("cleanup: pruned {deleted} push_logs older than {days} days");
        }
        conn.execute(
            "INSERT INTO settings (key, value) VALUES ('last_cleanup_at', datetime('now'))
             ON CONFLICT(key) DO UPDATE SET value = datetime('now')",
            [],
        )
        .ok();
    });
}

fn escape_like(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

/// 推送日志查询：分页（每页 50），支持 task/status/channel/q 过滤，total 与 WHERE 口径一致
pub fn list_messages(db: &Db, query: &str) -> Value {
    let pairs: Vec<(String, String)> = form_urlencoded::parse(query.as_bytes())
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    let page: u32 = pairs
        .iter()
        .find(|(k, _)| k == "page")
        .and_then(|(_, v)| v.parse().ok())
        .unwrap_or(1)
        .max(1);

    let mut where_sql = String::new();
    let mut args: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::new();
    for (k, v) in &pairs {
        match k.as_str() {
            "task" => {
                where_sql.push_str(&format!(" AND p.task_id = ?{}", args.len() + 1));
                args.push(Box::new(v.parse::<i64>().unwrap_or(0)));
            }
            "channel" => {
                where_sql.push_str(&format!(" AND p.channel_id = ?{}", args.len() + 1));
                args.push(Box::new(v.parse::<i64>().unwrap_or(0)));
            }
            "status" => {
                where_sql.push_str(&format!(" AND p.status = ?{}", args.len() + 1));
                args.push(Box::new(v.clone()));
            }
            "q" => {
                let trimmed = v.trim();
                if !trimmed.is_empty() {
                    let idx = args.len() + 1;
                    where_sql.push_str(&format!(
                        " AND (p.title LIKE ?{idx} ESCAPE '\\' OR p.content_brief LIKE ?{idx} ESCAPE '\\' OR COALESCE(p.error, '') LIKE ?{idx} ESCAPE '\\')"
                    ));
                    args.push(Box::new(format!("%{}%", escape_like(trimmed))));
                }
            }
            _ => {}
        }
    }

    let from_where = format!(
        "FROM push_logs p
         LEFT JOIN tasks t ON t.id = p.task_id
         LEFT JOIN channels c ON c.id = p.channel_id
         WHERE p.user_id = 1{where_sql}"
    );
    let count_sql = format!(
        "SELECT COUNT(*),
                COALESCE(SUM(CASE WHEN p.status = 'ok' THEN 1 ELSE 0 END), 0),
                COALESCE(CAST(ROUND(AVG(p.cost_ms)) AS INTEGER), 0)
         {from_where}"
    );
    let list_sql = format!(
        "SELECT p.id, p.batch_id, p.title, p.content_brief, p.status, p.via_proxy, p.error,
                p.cost_ms, p.created_at, p.task_id, p.template_id, p.channel_id,
                t.name, c.name, p.retries, p.is_fallback
         {from_where}
         ORDER BY p.id DESC LIMIT 50 OFFSET {}",
        (page - 1) * 50
    );

    db.with_conn(|conn| {
        let (total, ok_count, avg_cost_ms): (i64, i64, i64) = conn
            .query_row(&count_sql, rusqlite::params_from_iter(args.iter()), |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .unwrap_or((0, 0, 0));
        let mut stmt = conn.prepare(&list_sql).unwrap();
        let rows: Vec<Value> = stmt
            .query_map(rusqlite::params_from_iter(args.iter()), |r| {
                Ok(json!({
                    "id": r.get::<_, i64>(0)?,
                    "batch_id": r.get::<_, Option<i64>>(1)?,
                    "title": r.get::<_, String>(2)?,
                    "content_brief": r.get::<_, String>(3)?,
                    "status": r.get::<_, String>(4)?,
                    "via_proxy": r.get::<_, i64>(5)? != 0,
                    "error": r.get::<_, Option<String>>(6)?,
                    "cost_ms": r.get::<_, i64>(7)?,
                    "created_at": r.get::<_, String>(8)?,
                    "task_id": r.get::<_, Option<i64>>(9)?,
                    "task": r.get::<_, Option<String>>(12)?,
                    "template_id": r.get::<_, Option<i64>>(10)?,
                    "channel_id": r.get::<_, Option<i64>>(11)?,
                    "channel": r.get::<_, Option<String>>(13)?,
                    "retries": r.get::<_, i64>(14)?,
                    "is_fallback": r.get::<_, i64>(15)? != 0,
                }))
            })
            .unwrap()
            .flatten()
            .collect();
        json!({
            "messages": rows,
            "total": total,
            "ok_count": ok_count,
            "avg_cost_ms": avg_cost_ms,
            "page": page
        })
    })
}

pub const RSS_BUDGET_BYTES: u64 = 16 * 1024 * 1024;

/// 零新增依赖跨平台采集当前进程常驻内存（字节）：Linux/Windows/macOS 返回真实值，其余平台返回 None
fn current_rss_bytes() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let status = std::fs::read_to_string("/proc/self/status").ok()?;
        for line in status.lines() {
            if let Some(rest) = line.strip_prefix("VmRSS:") {
                let kb: u64 = rest.split_whitespace().next()?.parse().ok()?;
                return Some(kb * 1024);
            }
        }
        None
    }
    #[cfg(target_os = "windows")]
    {
        #[repr(C)]
        struct ProcessMemoryCounters {
            cb: u32,
            page_fault_count: u32,
            peak_working_set_size: usize,
            working_set_size: usize,
            quota_peak_paged_pool_usage: usize,
            quota_paged_pool_usage: usize,
            quota_peak_non_paged_pool_usage: usize,
            quota_non_paged_pool_usage: usize,
            pagefile_usage: usize,
            peak_pagefile_usage: usize,
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentProcess() -> isize;
            fn K32GetProcessMemoryInfo(
                process: isize,
                ppsmem_counters: *mut ProcessMemoryCounters,
                cb: u32,
            ) -> i32;
        }
        let mut pmc = std::mem::MaybeUninit::<ProcessMemoryCounters>::zeroed();
        let cb = std::mem::size_of::<ProcessMemoryCounters>() as u32;
        unsafe {
            let proc_handle = GetCurrentProcess();
            if K32GetProcessMemoryInfo(proc_handle, pmc.as_mut_ptr(), cb) != 0 {
                let val = pmc.assume_init().working_set_size as u64;
                if val > 0 {
                    return Some(val);
                }
            }
        }
        None
    }
    #[cfg(target_os = "macos")]
    {
        #[repr(C)]
        struct MachTaskBasicInfo {
            virtual_size: u64,
            resident_size: u64,
            resident_size_max: u64,
            user_time: [u32; 2],
            system_time: [u32; 2],
            policy: i32,
            suspend_count: i32,
        }
        const MACH_TASK_BASIC_INFO: u32 = 20;
        extern "C" {
            static mach_task_self_: u32;
            fn task_info(
                target_task: u32,
                flavor: u32,
                task_info_out: *mut MachTaskBasicInfo,
                task_info_out_cnt: *mut u32,
            ) -> i32;
        }
        let mut info = std::mem::MaybeUninit::<MachTaskBasicInfo>::zeroed();
        let mut count = (std::mem::size_of::<MachTaskBasicInfo>() / std::mem::size_of::<u32>()) as u32;
        unsafe {
            if task_info(mach_task_self_, MACH_TASK_BASIC_INFO, info.as_mut_ptr(), &mut count) == 0 {
                let val = info.assume_init().resident_size;
                if val > 0 {
                    return Some(val);
                }
            }
        }
        None
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        None
    }
}

fn collect_runtime(db_path: &str, schema_version: i32, started_at: Option<std::time::Instant>) -> Value {
    let db_bytes: u64 = if db_path.is_empty() || db_path == ":memory:" {
        0
    } else {
        let main_len = std::fs::metadata(db_path).map(|m| m.len()).unwrap_or(0);
        let wal_len = std::fs::metadata(format!("{db_path}-wal")).map(|m| m.len()).unwrap_or(0);
        main_len + wal_len
    };
    let binary_bytes: u64 = std::env::current_exe()
        .ok()
        .and_then(|p| std::fs::metadata(p).ok())
        .map(|m| m.len())
        .unwrap_or(0);
    let uptime_secs = started_at.map(|t| t.elapsed().as_secs()).unwrap_or(0);
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "schema_version": schema_version,
        "uptime_secs": uptime_secs,
        "db_bytes": db_bytes,
        "binary_bytes": binary_bytes,
        "rss_bytes": current_rss_bytes(),
        "rss_budget_bytes": RSS_BUDGET_BYTES,
    })
}

/// 概览统计（兼容旧签名，默认从 SQLite 连接读取路径）
pub fn overview(db: &Db) -> Value {
    overview_with_runtime(db, None, None)
}

/// 概览统计（UTC 口径）：含 templates/logs_total 与零新增依赖 runtime 运行时遥测
pub fn overview_with_runtime(
    db: &Db,
    db_path: Option<&str>,
    started_at: Option<std::time::Instant>,
) -> Value {
    let (mut payload, resolved_db_path, schema_version) = db.with_conn(|conn| {
        let (total, ok): (i64, i64) = conn
            .query_row(
                "SELECT COUNT(*), SUM(CASE WHEN status='ok' THEN 1 ELSE 0 END)
                 FROM push_logs WHERE user_id = 1 AND created_at >= date('now')",
                [],
                |r| Ok((r.get(0)?, r.get(1).unwrap_or(0))),
            )
            .unwrap();
        let channels: i64 =
            conn.query_row("SELECT COUNT(*) FROM channels", [], |r| r.get(0)).unwrap();
        let templates: i64 =
            conn.query_row("SELECT COUNT(*) FROM templates", [], |r| r.get(0)).unwrap();
        let tasks: i64 = conn.query_row("SELECT COUNT(*) FROM tasks", [], |r| r.get(0)).unwrap();
        let logs_total: i64 = conn
            .query_row("SELECT COUNT(*) FROM push_logs WHERE user_id = 1", [], |r| r.get(0))
            .unwrap();
        let pending_retries = crate::queue::depth_in_conn(conn).total();
        let (heartbeats_total, heartbeats_down): (i64, i64) = conn
            .query_row(
                "SELECT COUNT(*), COALESCE(SUM(CASE WHEN status='down' THEN 1 ELSE 0 END), 0)
                 FROM heartbeats WHERE enabled = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        let schema_version: i32 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap_or(crate::db::CURRENT_SCHEMA_VERSION);
        let resolved_db_path = db_path
            .map(str::to_string)
            .or_else(|| conn.path().map(str::to_string))
            .unwrap_or_default();

        let mut days7 = Vec::new();
        {
            let mut stmt = conn
                .prepare(
                    "SELECT date(created_at) d, COUNT(*), SUM(CASE WHEN status='ok' THEN 1 ELSE 0 END)
                     FROM push_logs
                     WHERE user_id = 1 AND created_at >= date('now', '-6 days', 'start of day')
                     GROUP BY d ORDER BY d",
                )
                .unwrap();
            for row in stmt
                .query_map([], |r| {
                    Ok(json!({
                        "date": r.get::<_, String>(0)?,
                        "total": r.get::<_, i64>(1)?,
                        "ok": r.get::<_, i64>(2)?,
                    }))
                })
                .unwrap()
            {
                days7.push(row.unwrap());
            }
        }

        let mut channels7 = Vec::new();
        {
            let mut stmt = conn
                .prepare(
                    "SELECT COALESCE(c.name, '未知') name, COUNT(*) n
                     FROM push_logs p LEFT JOIN channels c ON c.id = p.channel_id
                     WHERE p.user_id = 1 AND p.created_at >= date('now', '-6 days', 'start of day')
                     GROUP BY p.channel_id ORDER BY n DESC LIMIT 8",
                )
                .unwrap();
            for row in stmt
                .query_map([], |r| {
                    Ok(json!({"name": r.get::<_, String>(0)?, "count": r.get::<_, i64>(1)?}))
                })
                .unwrap()
            {
                channels7.push(row.unwrap());
            }
        }

        (
            json!({
                "today_total": total,
                "today_ok": ok,
                "today_failed": total - ok,
                "channels": channels,
                "templates": templates,
                "tasks": tasks,
                "logs_total": logs_total,
                "days7": days7,
                "channels7": channels7,
                "pending_retries": pending_retries,
                "heartbeats_total": heartbeats_total,
                "heartbeats_down": heartbeats_down,
            }),
            resolved_db_path,
            schema_version,
        )
    });
    // 锁外读取文件系统与进程内存，避免在 SQLite Mutex 内做 IO/FFI
    payload["runtime"] = collect_runtime(&resolved_db_path, schema_version, started_at);
    payload
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::TempDb;

    fn sample_entry<'a>(channel_id: i64, ok: bool, error: Option<&'a str>, retries: i64) -> LogEntry<'a> {
        LogEntry {
            task_id: 1,
            template_id: 1,
            channel_id,
            title: "t",
            body: "b",
            ok,
            via_proxy: false,
            error,
            cost_ms: 12,
            retries,
            is_fallback: false,
        }
    }

    #[test]
    fn batch_recorder_backfills_first_missing_channel_and_subsequent_rows() {
        let tmp = TempDb::new("push-log-batch");
        let mut rec = BatchRecorder::new();
        let first = rec.record(&tmp.db, sample_entry(99, false, Some("channel missing/disabled"), 0));
        let second = rec.record(&tmp.db, sample_entry(1, true, None, 1));
        assert_eq!(rec.batch_id(), Some(first));

        let rows: Vec<(i64, Option<i64>, String)> = tmp.db.with_conn(|conn| {
            conn.prepare("SELECT id, batch_id, status FROM push_logs ORDER BY id")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .unwrap()
                .flatten()
                .collect()
        });
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0], (first, Some(first), "failed".into()));
        assert_eq!(rows[1], (second, Some(first), "ok".into()));
    }

    #[test]
    fn batch_recorder_all_missing_still_sets_non_null_batch_id() {
        let tmp = TempDb::new("push-log-all-missing");
        let mut rec = BatchRecorder::new();
        let first = rec.record(&tmp.db, sample_entry(10, false, Some("channel missing/disabled"), 0));
        rec.record(&tmp.db, sample_entry(11, false, Some("channel missing/disabled"), 0));
        assert_eq!(rec.batch_id(), Some(first));

        let nulls: i64 = tmp.db.with_conn(|conn| {
            conn.query_row("SELECT COUNT(*) FROM push_logs WHERE batch_id IS NULL", [], |r| r.get(0))
                .unwrap()
        });
        assert_eq!(nulls, 0);
    }

    #[test]
    fn maybe_cleanup_prunes_older_than_default_90_days() {
        let tmp = TempDb::new("push-log-cleanup");
        tmp.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO push_logs (user_id, task_id, template_id, batch_id, channel_id,
                                        title, content_brief, status, created_at)
                 VALUES (1, 1, 1, 1, 1, 'old', 'b', 'ok', datetime('now', '-91 days'))",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO push_logs (user_id, task_id, template_id, batch_id, channel_id,
                                        title, content_brief, status, created_at)
                 VALUES (1, 1, 1, 2, 1, 'recent', 'b', 'ok', datetime('now', '-10 days'))",
                [],
            )
            .unwrap();
        });
        maybe_cleanup(&tmp.db);
        let titles: Vec<String> = tmp.db.with_conn(|conn| {
            conn.prepare("SELECT title FROM push_logs")
                .unwrap()
                .query_map([], |r| r.get(0))
                .unwrap()
                .flatten()
                .collect()
        });
        assert_eq!(titles, vec!["recent"]);
    }

    #[test]
    fn list_messages_filters_and_overview_counts_match() {
        let tmp = TempDb::new("push-log-query");
        let mut rec = BatchRecorder::new();
        rec.record(&tmp.db, sample_entry(1, true, None, 0));
        rec.record(&tmp.db, sample_entry(2, false, Some("boom"), 2));

        let failed = list_messages(&tmp.db, "status=failed&page=1");
        assert_eq!(failed["total"], 1);
        assert_eq!(failed["messages"].as_array().unwrap().len(), 1);
        assert_eq!(failed["messages"][0]["retries"], 2);

        let ov = overview(&tmp.db);
        assert_eq!(ov["today_total"], 2);
        assert_eq!(ov["today_ok"], 1);
        assert_eq!(ov["today_failed"], 1);
        assert_eq!(ov["pending_retries"], 0);
    }

    #[test]
    fn message_detail_returns_full_body_and_falls_back_for_legacy_rows() {
        let tmp = TempDb::new("push-log-detail");
        let long_body = "中".repeat(120);
        let id = insert_standalone_log(
            &tmp.db,
            LogEntry {
                task_id: 1,
                template_id: 1,
                channel_id: 1,
                title: "长正文".into(),
                body: &long_body,
                ok: false,
                via_proxy: false,
                error: Some("upstream timeout"),
                cost_ms: 45,
                retries: 1,
                is_fallback: false,
            },
        );
        let detail = get_message_detail(&tmp.db, id).expect("detail should exist");
        assert_eq!(detail["content"], long_body);
        assert_eq!(detail["content_brief"].as_str().unwrap().chars().count(), 80);
        assert_eq!(detail["error"], "upstream timeout");

        // 升级前历史行：content_full 为空 → 自动回退至 content_brief
        tmp.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO push_logs (user_id, task_id, template_id, batch_id, channel_id,
                                        title, content_brief, content_full, status)
                 VALUES (1, 1, 1, 99, 1, 'legacy', 'legacy-brief', '', 'ok')",
                [],
            )
            .unwrap();
        });
        let legacy_id = tmp.db.with_conn(|conn| {
            conn.query_row(
                "SELECT id FROM push_logs WHERE title = 'legacy'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .unwrap()
        });
        let legacy_detail = get_message_detail(&tmp.db, legacy_id).unwrap();
        assert_eq!(legacy_detail["content"], "legacy-brief");
    }

    #[test]
    fn list_messages_q_search_and_overview_heartbeat_counts() {
        let tmp = TempDb::new("push-log-q-hb");
        insert_standalone_log(
            &tmp.db,
            LogEntry {
                task_id: 1,
                template_id: 1,
                channel_id: 1,
                title: "CPU_100% alert",
                body: "node-alpha high load",
                ok: false,
                via_proxy: false,
                error: Some("timeout 504"),
                cost_ms: 10,
                retries: 0,
                is_fallback: false,
            },
        );
        insert_standalone_log(
            &tmp.db,
            LogEntry {
                task_id: 1,
                template_id: 1,
                channel_id: 1,
                title: "normal",
                body: "everything ok",
                ok: true,
                via_proxy: false,
                error: None,
                cost_ms: 3,
                retries: 0,
                is_fallback: false,
            },
        );
        // 含通配符字面量 % 的检索必须被转义
        let r_pct = list_messages(&tmp.db, "q=100%25");
        assert_eq!(r_pct["total"], 1);
        let r_body = list_messages(&tmp.db, "q=node-alpha");
        assert_eq!(r_body["total"], 1);
        let r_err = list_messages(&tmp.db, "q=504");
        assert_eq!(r_err["total"], 1);

        // overview 仅统计 enabled=1 的心跳（先造 task/template 满足外键约束）
        tmp.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO templates (user_id, name, title_tpl, body_tpl, variables_json)
                 VALUES (1, 'hb-tpl', 'T', 'B', '[]')",
                [],
            )
            .unwrap();
            let tpl_id = conn.last_insert_rowid();
            conn.execute(
                "INSERT INTO tasks (user_id, name, token_hash, token_prefix, retry_json, policy_json)
                 VALUES (1, 'hb-task', 'th', 'tp', '{}', '{}')",
                [],
            )
            .unwrap();
            let task_id = conn.last_insert_rowid();
            conn.execute(
                "INSERT INTO task_bindings (task_id, template_id, channel_ids_json, fallback_channel_ids_json)
                 VALUES (?1, ?2, '[]', '[]')",
                params![task_id, tpl_id],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO heartbeats (user_id, name, enabled, token_hash, token_prefix, task_id, template_id, interval_secs, grace_secs, status)
                 VALUES (1, 'hb-down', 1, 'h1', 'p1', ?1, ?2, 60, 10, 'down')",
                params![task_id, tpl_id],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO heartbeats (user_id, name, enabled, token_hash, token_prefix, task_id, template_id, interval_secs, grace_secs, status)
                 VALUES (1, 'hb-ok', 1, 'h2', 'p2', ?1, ?2, 60, 10, 'ok')",
                params![task_id, tpl_id],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO heartbeats (user_id, name, enabled, token_hash, token_prefix, task_id, template_id, interval_secs, grace_secs, status)
                 VALUES (1, 'hb-off', 0, 'h3', 'p3', ?1, ?2, 60, 10, 'down')",
                params![task_id, tpl_id],
            )
            .unwrap();
        });
        let ov = overview(&tmp.db);
        assert_eq!(ov["heartbeats_total"], 2);
        assert_eq!(ov["heartbeats_down"], 1);
    }

    #[test]
    fn list_messages_aggregates_fallback_and_overview_runtime() {
        let tmp = TempDb::new("push-log-agg-runtime");
        tmp.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO templates (user_id, name, title_tpl, body_tpl) VALUES (1, 't1', 'T', 'B')",
                [],
            )
            .unwrap();
        });
        insert_standalone_log(
            &tmp.db,
            LogEntry {
                task_id: 7,
                template_id: 1,
                channel_id: 10,
                title: "pri-ok",
                body: "b",
                ok: true,
                via_proxy: false,
                error: None,
                cost_ms: 20,
                retries: 0,
                is_fallback: false,
            },
        );
        let fb_id = insert_standalone_log(
            &tmp.db,
            LogEntry {
                task_id: 7,
                template_id: 1,
                channel_id: 11,
                title: "fb-fail",
                body: "b",
                ok: false,
                via_proxy: false,
                error: Some("err"),
                cost_ms: 40,
                retries: 1,
                is_fallback: true,
            },
        );

        let all = list_messages(&tmp.db, "page=1");
        assert_eq!(all["total"], 2);
        assert_eq!(all["ok_count"], 1);
        assert_eq!(all["avg_cost_ms"], 30);
        assert_eq!(all["messages"][0]["is_fallback"], true);
        assert_eq!(all["messages"][0]["task_id"], 7);
        assert_eq!(all["messages"][0]["channel_id"], 11);
        assert_eq!(all["messages"][1]["is_fallback"], false);

        let empty = list_messages(&tmp.db, "q=no-such-row");
        assert_eq!(empty["total"], 0);
        assert_eq!(empty["ok_count"], 0);
        assert_eq!(empty["avg_cost_ms"], 0);

        assert_eq!(get_message_detail(&tmp.db, fb_id).unwrap()["is_fallback"], true);
        assert!(load_replay_source(&tmp.db, fb_id).unwrap().is_fallback);

        let db_path = tmp.db.with_conn(|c| c.path().unwrap_or("").to_string());
        let ov = overview_with_runtime(&tmp.db, Some(&db_path), Some(std::time::Instant::now()));
        assert_eq!(ov["templates"], 1);
        assert_eq!(ov["logs_total"], 2);
        assert_eq!(ov["runtime"]["schema_version"], crate::db::CURRENT_SCHEMA_VERSION);
        assert_eq!(ov["runtime"]["rss_budget_bytes"], RSS_BUDGET_BYTES);
        assert!(ov["runtime"]["binary_bytes"].as_u64().unwrap() > 0);
        assert!(ov["runtime"]["db_bytes"].as_u64().unwrap() > 0);
        #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
        assert!(
            ov["runtime"]["rss_bytes"].as_u64().unwrap() > 0,
            "expected positive rss_bytes on supported OS"
        );
    }
}
