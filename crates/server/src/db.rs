// SQLite 层：单连接 + Mutex，WAL 模式，pragma 按极致省内存调优（设计 §3）。
// 所有语句一律参数化，任何地方都不允许字符串拼接 SQL。

use rusqlite::{Connection, Transaction, TransactionBehavior};
use std::sync::Mutex;

/// 当前代码支持的最高数据库 schema 版本（PRAGMA user_version）
pub const CURRENT_SCHEMA_VERSION: i32 = 4;
/// 默认界面主题与允许白名单（与前端 4 套外壳严格一致）
pub const DEFAULT_UI_THEME: &str = "studio";
pub const ALLOWED_UI_THEMES: &[&str] = &["studio", "hardware", "editorial", "matrix"];

/// 判定 SQLite 错误是否为约束冲突（UNIQUE / FOREIGN KEY 等 ConstraintViolation）
pub fn is_constraint_err(e: &rusqlite::Error) -> bool {
    matches!(
        e,
        rusqlite::Error::SqliteFailure(err, _)
            if err.code == rusqlite::ErrorCode::ConstraintViolation
    )
}

pub struct Db(Mutex<Connection>);

impl Db {
    /// 词法短锁访问单连接 SQLite，闭包返回即释放 Mutex（#c7）
    pub fn with_conn<R>(&self, f: impl FnOnce(&Connection) -> R) -> R {
        let conn = self.0.lock().unwrap();
        f(&conn)
    }

    /// 单锁事务封装：闭包返回 Ok 自动提交，返回 Err 自动回滚
    pub fn with_tx<R, E>(&self, f: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<R, E>) -> Result<R, E> {
        let mut conn = self.0.lock().unwrap();
        let tx = conn.transaction().expect("begin sqlite tx");
        let res = f(&tx);
        if res.is_ok() {
            tx.commit().expect("commit sqlite tx");
        }
        res
    }

    /// 词法短锁执行 SQLite 在线热备份（VACUUM INTO 目标路径），调用方负责在锁外读盘与清理临时文件
    pub fn backup_to(&self, dest: &std::path::Path) -> Result<(), String> {
        let dest_str = dest
            .to_str()
            .ok_or_else(|| "backup path is not valid UTF-8".to_string())?
            .to_string();
        self.with_conn(|conn| {
            conn.execute("VACUUM INTO ?1", [&dest_str])
                .map_err(|e| format!("vacuum into failed: {e}"))?;
            Ok(())
        })
    }

    /// 清理已过期 session 记录，返回删除行数
    pub fn prune_expired_sessions(&self) -> usize {
        self.with_conn(|conn| {
            conn.execute(
                "DELETE FROM sessions WHERE expires_at <= datetime('now')",
                [],
            )
            .unwrap_or(0)
        })
    }

    #[cfg(test)]
    pub fn is_unlocked(&self) -> bool {
        self.0.try_lock().is_ok()
    }
}

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS users (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    username      TEXT NOT NULL UNIQUE,
    password_hash TEXT NOT NULL,
    role          TEXT NOT NULL DEFAULT 'admin',
    created_at    TEXT NOT NULL DEFAULT (datetime('now')),
    last_login_at TEXT,
    must_change_password INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS sessions (
    token_hash TEXT PRIMARY KEY,
    user_id    INTEGER NOT NULL REFERENCES users(id),
    expires_at TEXT NOT NULL,
    ip         TEXT,
    user_agent TEXT
);

CREATE TABLE IF NOT EXISTS channels (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id     INTEGER NOT NULL,
    type        TEXT NOT NULL,
    name        TEXT NOT NULL,
    config_json TEXT NOT NULL DEFAULT '{}',
    enabled     INTEGER NOT NULL DEFAULT 1,
    created_at  TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS templates (
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id        INTEGER NOT NULL,
    name           TEXT NOT NULL,
    title_tpl      TEXT NOT NULL DEFAULT '',
    body_tpl       TEXT NOT NULL DEFAULT '',
    variables_json TEXT NOT NULL DEFAULT '[]',
    format         TEXT NOT NULL DEFAULT 'text',
    created_at     TEXT NOT NULL DEFAULT (datetime('now')),
    UNIQUE (user_id, name)
);

CREATE TABLE IF NOT EXISTS tasks (
    id                 INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id            INTEGER NOT NULL,
    name               TEXT NOT NULL,
    enabled            INTEGER NOT NULL DEFAULT 1,
    token_hash         TEXT NOT NULL UNIQUE,
    token_prefix       TEXT NOT NULL,
    token_last_used_at TEXT,
    -- 失败重试配置快照（openspec add-push-retry；默认值由 retry::DEFAULT_JSON 单一来源注入）
    retry_json         TEXT NOT NULL DEFAULT '__RETRY_DEFAULT__',
    -- 去重冷却与静默时段策略（openspec expand-gateway-capabilities；默认值由 noise::DEFAULT_POLICY_JSON 单一来源注入）
    policy_json        TEXT NOT NULL DEFAULT '__POLICY_DEFAULT__',
    created_at         TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at         TEXT NOT NULL DEFAULT (datetime('now')),
    UNIQUE (user_id, name)
);

CREATE TABLE IF NOT EXISTS task_bindings (
    id                        INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id                   INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    template_id               INTEGER NOT NULL REFERENCES templates(id),
    channel_ids_json          TEXT NOT NULL DEFAULT '[]',
    fallback_channel_ids_json TEXT NOT NULL DEFAULT '[]',
    UNIQUE (task_id, template_id)
);

CREATE TABLE IF NOT EXISTS push_logs (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id       INTEGER NOT NULL,
    task_id       INTEGER,
    template_id   INTEGER,
    batch_id      INTEGER,
    channel_id    INTEGER,
    title         TEXT NOT NULL DEFAULT '',
    content_brief TEXT NOT NULL DEFAULT '',
    content_full  TEXT NOT NULL DEFAULT '',
    status        TEXT NOT NULL,
    via_proxy     INTEGER NOT NULL DEFAULT 0,
    error         TEXT,
    cost_ms       INTEGER NOT NULL DEFAULT 0,
    retries       INTEGER NOT NULL DEFAULT 0,
    is_fallback   INTEGER NOT NULL DEFAULT 0,
    created_at    TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX IF NOT EXISTS idx_push_logs_user_time ON push_logs (user_id, created_at DESC);

CREATE TABLE IF NOT EXISTS settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
"#;

/// 异步重试队列与到期索引（v4：task_id 可空以承载独立失联告警延迟条目，format 保留 Markdown/Text）。
/// 存完整渲染文本（push_logs 只有 80 字 brief 不够重发）；max_retries/base_ms 为入队时的配置快照。
/// channel_id 无外键：渠道可中途被删，drain 时判终态失败而非阻塞清理。
const RETRY_QUEUE_DDL: &str = r#"
CREATE TABLE IF NOT EXISTS retry_queue (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id       INTEGER REFERENCES tasks(id) ON DELETE CASCADE,
    template_id   INTEGER,
    channel_id    INTEGER,
    title         TEXT NOT NULL,
    body          TEXT NOT NULL,
    attempts      INTEGER NOT NULL,
    max_retries   INTEGER NOT NULL,
    base_ms       INTEGER NOT NULL,
    next_retry_at TEXT NOT NULL,
    last_error    TEXT,
    kind          TEXT NOT NULL DEFAULT 'retry',
    is_fallback   INTEGER NOT NULL DEFAULT 0,
    format        TEXT NOT NULL DEFAULT 'text',
    created_at    TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX IF NOT EXISTS idx_retry_queue_due ON retry_queue (next_retry_at);
"#;

/// 历史 v1 重试队列 DDL（供 migrate_v1 顺序升级使用，之后由 migrate_v4 重建为 v4）
const RETRY_QUEUE_V1_DDL: &str = r#"
CREATE TABLE IF NOT EXISTS retry_queue (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id       INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    template_id   INTEGER,
    channel_id    INTEGER,
    title         TEXT NOT NULL,
    body          TEXT NOT NULL,
    attempts      INTEGER NOT NULL,
    max_retries   INTEGER NOT NULL,
    base_ms       INTEGER NOT NULL,
    next_retry_at TEXT NOT NULL,
    last_error    TEXT,
    created_at    TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX IF NOT EXISTS idx_retry_queue_due ON retry_queue (next_retry_at);
"#;

/// 失联告警（Heartbeat / Dead Man's Switch）表与状态索引（v4：独立持有主/备渠道与可选自定义模板，新增 since_at 基准）。
const HEARTBEATS_DDL: &str = r#"
CREATE TABLE IF NOT EXISTS heartbeats (
    id                        INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id                   INTEGER NOT NULL,
    name                      TEXT NOT NULL,
    enabled                   INTEGER NOT NULL DEFAULT 1,
    token_hash                TEXT NOT NULL UNIQUE,
    token_prefix              TEXT NOT NULL,
    template_id               INTEGER REFERENCES templates(id),
    channel_ids_json          TEXT NOT NULL DEFAULT '[]',
    fallback_channel_ids_json TEXT NOT NULL DEFAULT '[]',
    interval_secs             INTEGER NOT NULL,
    grace_secs                INTEGER NOT NULL DEFAULT 60,
    status                    TEXT NOT NULL DEFAULT 'pending',
    since_at                  TEXT NOT NULL DEFAULT (datetime('now')),
    last_ping_at              TEXT,
    last_alert_at             TEXT,
    created_at                TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at                TEXT NOT NULL DEFAULT (datetime('now')),
    UNIQUE (user_id, name)
);
CREATE INDEX IF NOT EXISTS idx_heartbeats_enabled_status ON heartbeats (enabled, status);
"#;

/// 历史 v2 失联告警 DDL（供 migrate_v2 顺序升级使用，之后由 migrate_v4 重建为 v4）
const HEARTBEATS_V2_DDL: &str = r#"
CREATE TABLE IF NOT EXISTS heartbeats (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id       INTEGER NOT NULL,
    name          TEXT NOT NULL,
    enabled       INTEGER NOT NULL DEFAULT 1,
    token_hash    TEXT NOT NULL UNIQUE,
    token_prefix  TEXT NOT NULL,
    task_id       INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    template_id   INTEGER NOT NULL REFERENCES templates(id),
    interval_secs INTEGER NOT NULL,
    grace_secs    INTEGER NOT NULL DEFAULT 60,
    status        TEXT NOT NULL DEFAULT 'pending',
    last_ping_at  TEXT,
    last_alert_at TEXT,
    created_at    TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at    TEXT NOT NULL DEFAULT (datetime('now')),
    UNIQUE (user_id, name)
);
CREATE INDEX IF NOT EXISTS idx_heartbeats_enabled_status ON heartbeats (enabled, status);
"#;

/// 打开数据库：应用 pragma、执行建表或版本化迁移；首次运行时引导创建 admin 账号
/// （随机密码只在 stdout 打印一次）。
pub fn init(db_path: &str) -> Db {
    let mut conn = Connection::open(db_path).expect("open sqlite db");
    conn.pragma_update(None, "journal_mode", "WAL").expect("WAL");
    conn.pragma_update(None, "busy_timeout", 5000).expect("busy_timeout");
    conn.pragma_update(None, "cache_size", -512).expect("cache_size"); // 页缓存压到 512KB
    conn.pragma_update(None, "mmap_size", 67_108_864).expect("mmap_size"); // 64MB mmap：页可被系统回收，不占堆
    conn.pragma_update(None, "foreign_keys", "ON").expect("foreign_keys");
    apply_schema_and_migrations(&mut conn)
        .unwrap_or_else(|e| panic!("db schema migration failed: {e}"));

    let user_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))
        .expect("count users");
    if user_count == 0 {
        let password = crate::auth::gen_random_string(16);
        let hash = crate::auth::hash_password(&password);
        conn.execute(
            "INSERT INTO users (username, password_hash, must_change_password) VALUES ('admin', ?1, 1)",
            [&hash],
        )
        .expect("bootstrap admin");
        // 初始密码只在首启时输出这一次（丢了用 reset-password 重置）。
        println!("=====================================================");
        println!(" First run: initial admin account created.");
        println!("   username: admin");
        println!("   password: {password}");
        println!(" (shown only this once; login forces a change,");
        println!("  `hummingbird reset-password` if lost)");
        println!("=====================================================");
    }
    Db(Mutex::new(conn))
}

fn read_user_version(conn: &Connection) -> rusqlite::Result<i32> {
    conn.pragma_query_value(None, "user_version", |r| r.get(0))
}

fn has_table(conn: &Connection, table: &str) -> rusqlite::Result<bool> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
        [table],
        |r| r.get(0),
    )?;
    Ok(count > 0)
}

/// 检查列是否存在：表名为编译期常量（PRAGMA 无法参数化），不违反参数化纪律。
/// 所有 SQLite 错误一律显式向上传播，避免锁冲突或 IO 错误被误判为“缺列”。
fn has_column(conn: &Connection, table: &str, col: &str) -> rusqlite::Result<bool> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        if row.get::<_, String>(1)? == col {
            return Ok(true);
        }
    }
    Ok(false)
}

/// 基于 PRAGMA user_version 的事务化 schema 初始化与顺序迁移：
/// - 已是当前版本时走无写锁快路径（稳态重启/并发测试/reset-password 零锁冲突）；
/// - 库版本高于当前代码支持版本时 fail fast，拒绝静默误读写；
/// - 升级在 IMMEDIATE 写事务内完成（遵循 busy_timeout），避免并发启动升级锁竞态。
fn apply_schema_and_migrations(conn: &mut Connection) -> Result<(), String> {
    let ver = read_user_version(conn).map_err(|e| format!("read user_version: {e}"))?;
    if ver > CURRENT_SCHEMA_VERSION {
        return Err(format!(
            "database schema version {ver} is newer than supported version {CURRENT_SCHEMA_VERSION}"
        ));
    }
    if ver == CURRENT_SCHEMA_VERSION {
        return Ok(());
    }

    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| format!("begin migration tx: {e}"))?;

    // 事务内二次校验版本号，防止两个进程同时启动时重复执行迁移
    let ver = read_user_version(&tx).map_err(|e| format!("re-read user_version: {e}"))?;
    if ver > CURRENT_SCHEMA_VERSION {
        return Err(format!(
            "database schema version {ver} is newer than supported version {CURRENT_SCHEMA_VERSION}"
        ));
    }
    if ver == CURRENT_SCHEMA_VERSION {
        return Ok(());
    }

    if ver == 0 && !has_table(&tx, "users").map_err(|e| format!("check users table: {e}"))? {
        // 全新空库：一次建齐当前版本全部表与索引，并直接打上 CURRENT_SCHEMA_VERSION
        let default_json = crate::retry::DEFAULT_JSON.replace('\'', "''");
        let policy_default_json = crate::noise::DEFAULT_POLICY_JSON.replace('\'', "''");
        tx.execute_batch(
            &SCHEMA
                .replace("__RETRY_DEFAULT__", &default_json)
                .replace("__POLICY_DEFAULT__", &policy_default_json),
        )
            .map_err(|e| format!("apply base schema: {e}"))?;
        tx.execute_batch(RETRY_QUEUE_DDL)
            .map_err(|e| format!("apply retry_queue schema: {e}"))?;
        tx.execute_batch(HEARTBEATS_DDL)
            .map_err(|e| format!("apply heartbeats schema: {e}"))?;
        seed_default_ui_theme(&tx)
            .map_err(|e| format!("seed default ui_theme: {e}"))?;
        tx.pragma_update(None, "user_version", CURRENT_SCHEMA_VERSION)
            .map_err(|e| format!("set user_version: {e}"))?;
        tx.commit().map_err(|e| format!("commit base schema: {e}"))?;
        return Ok(());
    }

    // 存量库顺序迁移：每完成一个版本立即推进 user_version，全部在同一事务内原子提交。
    if ver < 1 {
        migrate_v1(&tx).map_err(|e| format!("migrate v1: {e}"))?;
        tx.pragma_update(None, "user_version", 1)
            .map_err(|e| format!("set user_version=1: {e}"))?;
    }
    if ver < 2 {
        migrate_v2(&tx).map_err(|e| format!("migrate v2: {e}"))?;
        tx.pragma_update(None, "user_version", 2)
            .map_err(|e| format!("set user_version=2: {e}"))?;
    }
    if ver < 3 {
        migrate_v3(&tx).map_err(|e| format!("migrate v3: {e}"))?;
        tx.pragma_update(None, "user_version", 3)
            .map_err(|e| format!("set user_version=3: {e}"))?;
    }
    if ver < 4 {
        migrate_v4(&tx).map_err(|e| format!("migrate v4: {e}"))?;
        tx.pragma_update(None, "user_version", 4)
            .map_err(|e| format!("set user_version=4: {e}"))?;
    }
    // 未来新增 v5+ 迁移时：
    // 1. 将 CURRENT_SCHEMA_VERSION 递增到 5；
    // 2. 在此处追加 `if ver < 5 { migrate_v5(&tx)?; tx.pragma_update(None, "user_version", 5)?; }`；
    // 3. 若某迁移需要重建表并临时关闭 foreign_keys，须在事务外切换 PRAGMA foreign_keys（SQLite 在事务内会忽略该设置）。

    tx.commit().map_err(|e| format!("commit migration tx: {e}"))?;
    Ok(())
}

/// v0 -> v1 迁移：兼容 v0.1.0–v0.1.4 旧库、v0.1.5 未打版本号存量库及中断的半迁移库。
/// 全程幂等：仅补齐缺失的表/索引/列，保留既有数据与自定义重试配置。
fn migrate_v1(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    tx.execute_batch(RETRY_QUEUE_V1_DDL)?;
    if !has_column(tx, "tasks", "retry_json")? {
        // 默认值引用 retry::DEFAULT_JSON（单一来源）
        let default_json = crate::retry::DEFAULT_JSON.replace('\'', "''");
        let ddl = format!(
            "ALTER TABLE tasks ADD COLUMN retry_json TEXT NOT NULL DEFAULT '{default_json}'"
        );
        tx.execute_batch(&ddl)?;
    }
    if !has_column(tx, "push_logs", "retries")? {
        tx.execute_batch("ALTER TABLE push_logs ADD COLUMN retries INTEGER NOT NULL DEFAULT 0")?;
    }
    Ok(())
}

/// v1 -> v2 迁移：为降噪策略、主备降级、模板格式、完整正文、队列类型与失联告警补齐增量列/表。
/// 全程幂等：通过 PRAGMA table_info 与 CREATE TABLE IF NOT EXISTS 兼容中断或半升级库。
fn migrate_v2(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    if !has_column(tx, "tasks", "policy_json")? {
        let policy_default = crate::noise::DEFAULT_POLICY_JSON.replace('\'', "''");
        let ddl = format!(
            "ALTER TABLE tasks ADD COLUMN policy_json TEXT NOT NULL DEFAULT '{policy_default}'"
        );
        tx.execute_batch(&ddl)?;
    }
    if !has_column(tx, "task_bindings", "fallback_channel_ids_json")? {
        tx.execute_batch(
            "ALTER TABLE task_bindings ADD COLUMN fallback_channel_ids_json TEXT NOT NULL DEFAULT '[]'",
        )?;
    }
    if !has_column(tx, "templates", "format")? {
        tx.execute_batch("ALTER TABLE templates ADD COLUMN format TEXT NOT NULL DEFAULT 'text'")?;
    }
    if !has_column(tx, "push_logs", "content_full")? {
        tx.execute_batch("ALTER TABLE push_logs ADD COLUMN content_full TEXT NOT NULL DEFAULT ''")?;
    }
    if !has_column(tx, "retry_queue", "kind")? {
        tx.execute_batch("ALTER TABLE retry_queue ADD COLUMN kind TEXT NOT NULL DEFAULT 'retry'")?;
    }
    tx.execute_batch(HEARTBEATS_V2_DDL)?;
    Ok(())
}

/// 在 settings 表幂等写入默认主题物理记录（已存在自定义值时保留不变）
fn seed_default_ui_theme(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT OR IGNORE INTO settings (key, value) VALUES ('ui_theme', ?1)",
        [DEFAULT_UI_THEME],
    )?;
    Ok(())
}

/// v2 -> v3 迁移：幂等写入 settings.ui_theme 默认记录，并为 push_logs / retry_queue 补列 is_fallback。
fn migrate_v3(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    seed_default_ui_theme(tx)?;
    if !has_column(tx, "push_logs", "is_fallback")? {
        tx.execute_batch("ALTER TABLE push_logs ADD COLUMN is_fallback INTEGER NOT NULL DEFAULT 0")?;
    }
    if !has_column(tx, "retry_queue", "is_fallback")? {
        tx.execute_batch("ALTER TABLE retry_queue ADD COLUMN is_fallback INTEGER NOT NULL DEFAULT 0")?;
    }
    Ok(())
}

/// v3 -> v4 迁移（openspec decouple-heartbeat-channels-and-builtin-alert）：
/// 1. 重建 heartbeats：移除 task_id，template_id 可空，新增 channel_ids_json/fallback_channel_ids_json/since_at；
///    存量记录自动从原 (task_id, template_id) 绑定继承主备渠道，仅模板含 `heartbeat` 占位符时保留 template_id，否则置 NULL；
/// 2. 重建 retry_queue：task_id 放宽为可空，新增 format 列（从模板格式回填，默认 'text'）。
fn migrate_v4(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    if has_column(tx, "heartbeats", "task_id")? {
        tx.execute_batch(
            "CREATE TABLE heartbeats_v4 (
                id                        INTEGER PRIMARY KEY AUTOINCREMENT,
                user_id                   INTEGER NOT NULL,
                name                      TEXT NOT NULL,
                enabled                   INTEGER NOT NULL DEFAULT 1,
                token_hash                TEXT NOT NULL UNIQUE,
                token_prefix              TEXT NOT NULL,
                template_id               INTEGER REFERENCES templates(id),
                channel_ids_json          TEXT NOT NULL DEFAULT '[]',
                fallback_channel_ids_json TEXT NOT NULL DEFAULT '[]',
                interval_secs             INTEGER NOT NULL,
                grace_secs                INTEGER NOT NULL DEFAULT 60,
                status                    TEXT NOT NULL DEFAULT 'pending',
                since_at                  TEXT NOT NULL DEFAULT (datetime('now')),
                last_ping_at              TEXT,
                last_alert_at             TEXT,
                created_at                TEXT NOT NULL DEFAULT (datetime('now')),
                updated_at                TEXT NOT NULL DEFAULT (datetime('now')),
                UNIQUE (user_id, name)
            );
            INSERT INTO heartbeats_v4 (
                id, user_id, name, enabled, token_hash, token_prefix,
                template_id, channel_ids_json, fallback_channel_ids_json,
                interval_secs, grace_secs, status, since_at,
                last_ping_at, last_alert_at, created_at, updated_at
            )
            SELECT h.id, h.user_id, h.name, h.enabled, h.token_hash, h.token_prefix,
                   CASE
                       WHEN tp.id IS NOT NULL AND (tp.title_tpl LIKE '%heartbeat%' OR tp.body_tpl LIKE '%heartbeat%')
                           THEN h.template_id
                       ELSE NULL
                   END,
                   COALESCE(
                       tb.channel_ids_json,
                       (SELECT tb2.channel_ids_json FROM task_bindings tb2 WHERE tb2.task_id = h.task_id ORDER BY tb2.id LIMIT 1),
                       '[]'
                   ),
                   COALESCE(
                       tb.fallback_channel_ids_json,
                       (SELECT tb2.fallback_channel_ids_json FROM task_bindings tb2 WHERE tb2.task_id = h.task_id ORDER BY tb2.id LIMIT 1),
                       '[]'
                   ),
                   h.interval_secs, h.grace_secs, h.status, h.created_at,
                   h.last_ping_at, h.last_alert_at, h.created_at, h.updated_at
            FROM heartbeats h
            LEFT JOIN task_bindings tb ON tb.task_id = h.task_id AND tb.template_id = h.template_id
            LEFT JOIN templates tp ON tp.id = h.template_id;
            DROP TABLE heartbeats;
            ALTER TABLE heartbeats_v4 RENAME TO heartbeats;
            CREATE INDEX idx_heartbeats_enabled_status ON heartbeats (enabled, status);",
        )?;
    }

    if !has_column(tx, "retry_queue", "format")? {
        tx.execute_batch(
            "CREATE TABLE retry_queue_v4 (
                id            INTEGER PRIMARY KEY AUTOINCREMENT,
                task_id       INTEGER REFERENCES tasks(id) ON DELETE CASCADE,
                template_id   INTEGER,
                channel_id    INTEGER,
                title         TEXT NOT NULL,
                body          TEXT NOT NULL,
                attempts      INTEGER NOT NULL,
                max_retries   INTEGER NOT NULL,
                base_ms       INTEGER NOT NULL,
                next_retry_at TEXT NOT NULL,
                last_error    TEXT,
                kind          TEXT NOT NULL DEFAULT 'retry',
                is_fallback   INTEGER NOT NULL DEFAULT 0,
                format        TEXT NOT NULL DEFAULT 'text',
                created_at    TEXT NOT NULL DEFAULT (datetime('now'))
            );
            INSERT INTO retry_queue_v4 (
                id, task_id, template_id, channel_id, title, body,
                attempts, max_retries, base_ms, next_retry_at, last_error,
                kind, is_fallback, format, created_at
            )
            SELECT q.id, q.task_id, q.template_id, q.channel_id, q.title, q.body,
                   q.attempts, q.max_retries, q.base_ms, q.next_retry_at, q.last_error,
                   q.kind, q.is_fallback,
                   COALESCE((SELECT tp.format FROM templates tp WHERE tp.id = q.template_id), 'text'),
                   q.created_at
            FROM retry_queue q;
            DROP TABLE retry_queue;
            ALTER TABLE retry_queue_v4 RENAME TO retry_queue;
            CREATE INDEX idx_retry_queue_due ON retry_queue (next_retry_at);",
        )?;
    }
    Ok(())
}

#[cfg(test)]
fn unique_temp_db_path(tag: &str) -> std::path::PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    std::env::temp_dir().join(format!(
        "hb-{tag}-{}-{}.db",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ))
}

#[cfg(test)]
fn cleanup_db_files(path: &std::path::Path) {
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(format!("{}-wal", path.display()));
    let _ = std::fs::remove_file(format!("{}-shm", path.display()));
}

#[cfg(test)]
pub struct TempDb {
    pub db: Db,
    path: std::path::PathBuf,
}

#[cfg(test)]
impl TempDb {
    pub fn new(tag: &str) -> Self {
        let path = unique_temp_db_path(tag);
        let _ = std::fs::remove_file(&path);
        let db = init(path.to_str().unwrap());
        Self { db, path }
    }
}

#[cfg(test)]
impl Drop for TempDb {
    fn drop(&mut self) {
        cleanup_db_files(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::push_log;
    use crate::retry::{RetryMode, RetryPolicy};
    use crate::task;

    /// 临时数据库路径守卫：在测试函数中先于 Db/Connection 声明，确保 Windows 下连接先关闭再删文件。
    struct TempPath(std::path::PathBuf);

    impl TempPath {
        fn new(tag: &str) -> Self {
            let path = unique_temp_db_path(tag);
            cleanup_db_files(&path);
            Self(path)
        }

        fn as_str(&self) -> &str {
            self.0.to_str().unwrap()
        }
    }

    impl Drop for TempPath {
        fn drop(&mut self) {
            cleanup_db_files(&self.0);
        }
    }

    /// 复刻 v0.1.0–v0.1.4 的 8 张旧表 DDL：tasks 无 retry_json、push_logs 无 retries、无 retry_queue。
    const V0_1_0_SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS users (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    username      TEXT NOT NULL UNIQUE,
    password_hash TEXT NOT NULL,
    role          TEXT NOT NULL DEFAULT 'admin',
    created_at    TEXT NOT NULL DEFAULT (datetime('now')),
    last_login_at TEXT,
    must_change_password INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS sessions (
    token_hash TEXT PRIMARY KEY,
    user_id    INTEGER NOT NULL REFERENCES users(id),
    expires_at TEXT NOT NULL,
    ip         TEXT,
    user_agent TEXT
);

CREATE TABLE IF NOT EXISTS channels (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id     INTEGER NOT NULL,
    type        TEXT NOT NULL,
    name        TEXT NOT NULL,
    config_json TEXT NOT NULL DEFAULT '{}',
    enabled     INTEGER NOT NULL DEFAULT 1,
    created_at  TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS templates (
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id        INTEGER NOT NULL,
    name           TEXT NOT NULL,
    title_tpl      TEXT NOT NULL DEFAULT '',
    body_tpl       TEXT NOT NULL DEFAULT '',
    variables_json TEXT NOT NULL DEFAULT '[]',
    created_at     TEXT NOT NULL DEFAULT (datetime('now')),
    UNIQUE (user_id, name)
);

CREATE TABLE IF NOT EXISTS tasks (
    id                 INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id            INTEGER NOT NULL,
    name               TEXT NOT NULL,
    enabled            INTEGER NOT NULL DEFAULT 1,
    token_hash         TEXT NOT NULL UNIQUE,
    token_prefix       TEXT NOT NULL,
    token_last_used_at TEXT,
    created_at         TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at         TEXT NOT NULL DEFAULT (datetime('now')),
    UNIQUE (user_id, name)
);

CREATE TABLE IF NOT EXISTS task_bindings (
    id                INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id           INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    template_id       INTEGER NOT NULL REFERENCES templates(id),
    channel_ids_json  TEXT NOT NULL DEFAULT '[]',
    UNIQUE (task_id, template_id)
);

CREATE TABLE IF NOT EXISTS push_logs (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id       INTEGER NOT NULL,
    task_id       INTEGER,
    template_id   INTEGER,
    batch_id      INTEGER,
    channel_id    INTEGER,
    title         TEXT NOT NULL DEFAULT '',
    content_brief TEXT NOT NULL DEFAULT '',
    status        TEXT NOT NULL,
    via_proxy     INTEGER NOT NULL DEFAULT 0,
    error         TEXT,
    cost_ms       INTEGER NOT NULL DEFAULT 0,
    created_at    TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX IF NOT EXISTS idx_push_logs_user_time ON push_logs (user_id, created_at DESC);

CREATE TABLE IF NOT EXISTS settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
"#;

    fn has_index(conn: &Connection, index: &str) -> bool {
        conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = ?1",
            [index],
            |r| r.get::<_, i64>(0),
        )
        .unwrap()
            > 0
    }

    #[test]
    fn fresh_db_sets_schema_version_and_init_is_idempotent() {
        let tmp = TempPath::new("db-fresh");
        let db = init(tmp.as_str());
        db.with_conn(|conn| {
            assert_eq!(read_user_version(conn).unwrap(), CURRENT_SCHEMA_VERSION);
            assert!(has_table(conn, "retry_queue").unwrap());
            assert!(has_index(conn, "idx_retry_queue_due"));
            assert!(has_column(conn, "tasks", "retry_json").unwrap());
            assert!(has_column(conn, "tasks", "policy_json").unwrap());
            assert!(has_column(conn, "task_bindings", "fallback_channel_ids_json").unwrap());
            assert!(has_column(conn, "templates", "format").unwrap());
            assert!(has_column(conn, "push_logs", "retries").unwrap());
            assert!(has_column(conn, "push_logs", "content_full").unwrap());
            assert!(has_column(conn, "push_logs", "is_fallback").unwrap());
            assert!(has_column(conn, "retry_queue", "kind").unwrap());
            assert!(has_column(conn, "retry_queue", "is_fallback").unwrap());
            assert!(has_table(conn, "heartbeats").unwrap());
            assert!(has_index(conn, "idx_heartbeats_enabled_status"));
            let ui_theme: String = conn
                .query_row("SELECT value FROM settings WHERE key = 'ui_theme'", [], |r| r.get(0))
                .unwrap();
            assert_eq!(ui_theme, DEFAULT_UI_THEME);
            let users: i64 = conn
                .query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))
                .unwrap();
            assert_eq!(users, 1);
        });
        drop(db);

        let db2 = init(tmp.as_str());
        db2.with_conn(|conn| {
            assert_eq!(read_user_version(conn).unwrap(), CURRENT_SCHEMA_VERSION);
            let users: i64 = conn
                .query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))
                .unwrap();
            assert_eq!(users, 1);
        });
    }

    #[test]
    fn upgrade_from_v0_1_0_preserves_data_and_supports_new_features() {
        let tmp = TempPath::new("db-upgrade-v010");
        let raw_token = "hb_legacy_token_for_upgrade_test";
        let token_hash = crate::auth::sha256_hex(raw_token);
        let legacy_hash = "argon2-legacy-hash";
        {
            let conn = Connection::open(tmp.as_str()).unwrap();
            conn.pragma_update(None, "journal_mode", "WAL").unwrap();
            conn.pragma_update(None, "foreign_keys", "ON").unwrap();
            conn.execute_batch(V0_1_0_SCHEMA).unwrap();
            assert_eq!(read_user_version(&conn).unwrap(), 0);

            conn.execute(
                "INSERT INTO users (id, username, password_hash, must_change_password)
                 VALUES (1, 'admin', ?1, 0)",
                [legacy_hash],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO sessions (token_hash, user_id, expires_at, ip, user_agent)
                 VALUES ('sess_hash_1', 1, datetime('now', '+7 days'), '127.0.0.1', 'legacy-ua')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO channels (id, user_id, type, name, config_json, enabled)
                 VALUES (1, 1, 'webhook', 'legacy-ch', '{\"url\":\"http://127.0.0.1:9/h\"}', 1)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO templates (id, user_id, name, title_tpl, body_tpl, variables_json)
                 VALUES (1, 1, 'legacy-tpl', 'T:{{k}}', 'B:{{k}}', '[]')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO tasks (id, user_id, name, enabled, token_hash, token_prefix)
                 VALUES (1, 1, 'legacy-task', 1, ?1, 'hb_legac')",
                [&token_hash],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO task_bindings (task_id, template_id, channel_ids_json)
                 VALUES (1, 1, '[1]')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO push_logs (id, user_id, task_id, template_id, batch_id, channel_id,
                                        title, content_brief, status, via_proxy, error, cost_ms)
                 VALUES (1, 1, 1, 1, NULL, 1, 'null-batch', 'brief-1', 'ok', 0, NULL, 15)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO push_logs (id, user_id, task_id, template_id, batch_id, channel_id,
                                        title, content_brief, status, via_proxy, error, cost_ms)
                 VALUES (2, 1, 1, 1, 2, 1, 'with-batch', 'brief-2', 'failed', 1, 'boom', 30)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO settings (key, value) VALUES ('site_title', '旧站标题')",
                [],
            )
            .unwrap();
        }

        let db = init(tmp.as_str());
        db.with_conn(|conn| {
            assert_eq!(read_user_version(conn).unwrap(), CURRENT_SCHEMA_VERSION);
            assert!(has_table(conn, "retry_queue").unwrap());
            assert!(has_index(conn, "idx_retry_queue_due"));

            // admin 账号未被重新初始化覆盖
            let (pw, must_change, user_count): (String, i64, i64) = conn
                .query_row(
                    "SELECT password_hash, must_change_password, (SELECT COUNT(*) FROM users)
                     FROM users WHERE id = 1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .unwrap();
            assert_eq!(pw, legacy_hash);
            assert_eq!(must_change, 0);
            assert_eq!(user_count, 1);

            // 全部存量表记录完好保留
            let sess_ua: String = conn
                .query_row(
                    "SELECT user_agent FROM sessions WHERE token_hash = 'sess_hash_1'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(sess_ua, "legacy-ua");
            let ch_name: String = conn
                .query_row("SELECT name FROM channels WHERE id = 1", [], |r| r.get(0))
                .unwrap();
            assert_eq!(ch_name, "legacy-ch");
            let tpl_name: String = conn
                .query_row("SELECT name FROM templates WHERE id = 1", [], |r| r.get(0))
                .unwrap();
            assert_eq!(tpl_name, "legacy-tpl");
            let binding: String = conn
                .query_row(
                    "SELECT channel_ids_json FROM task_bindings WHERE task_id = 1 AND template_id = 1",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(binding, "[1]");
            let site_title: String = conn
                .query_row(
                    "SELECT value FROM settings WHERE key = 'site_title'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(site_title, "旧站标题");
        });

        // 业务读取：任务鉴权与列表均返回默认 RetryPolicy
        let authed = task::auth_token(&db, raw_token).expect("legacy token must stay valid");
        assert_eq!(authed.id, 1);
        assert!(authed.enabled);
        assert_eq!(authed.retry, RetryPolicy::default());
        let tasks = task::list(&db);
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0]["name"], "legacy-task");
        assert_eq!(tasks[0]["retry"], RetryPolicy::default().to_json_value());

        // 业务读取：日志列表兼容 NULL batch_id，且老日志 retries 自动补默认 0
        let msgs = push_log::list_messages(&db, "page=1");
        assert_eq!(msgs["total"], 2);
        let rows = msgs["messages"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["title"], "with-batch");
        assert_eq!(rows[0]["batch_id"], 2);
        assert_eq!(rows[0]["retries"], 0);
        assert_eq!(rows[1]["title"], "null-batch");
        assert!(rows[1]["batch_id"].is_null());
        assert_eq!(rows[1]["retries"], 0);

        let ov = push_log::overview(&db);
        assert_eq!(ov["today_total"], 2);
        assert_eq!(ov["today_ok"], 1);
        assert_eq!(ov["today_failed"], 1);
        assert_eq!(ov["pending_retries"], 0);

        // retry_queue 写入及删除任务时的 ON DELETE CASCADE 级联清理
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO retry_queue (task_id, template_id, channel_id, title, body,
                                          attempts, max_retries, base_ms, next_retry_at)
                 VALUES (1, 1, 1, 'retry-t', 'retry-b', 1, 3, 1000, datetime('now', '+60 seconds'))",
                [],
            )
            .unwrap();
            let q_before: i64 = conn
                .query_row("SELECT COUNT(*) FROM retry_queue", [], |r| r.get(0))
                .unwrap();
            assert_eq!(q_before, 1);

            conn.execute("DELETE FROM tasks WHERE id = 1", []).unwrap();
            let q_after: i64 = conn
                .query_row("SELECT COUNT(*) FROM retry_queue", [], |r| r.get(0))
                .unwrap();
            assert_eq!(q_after, 0);
        });
        drop(db);

        // 二次 init 幂等
        let db2 = init(tmp.as_str());
        db2.with_conn(|conn| {
            assert_eq!(read_user_version(conn).unwrap(), CURRENT_SCHEMA_VERSION);
            let logs: i64 = conn
                .query_row("SELECT COUNT(*) FROM push_logs", [], |r| r.get(0))
                .unwrap();
            assert_eq!(logs, 2);
        });
    }

    #[test]
    fn upgrade_from_v0_1_5_unversioned_db_preserves_custom_retry_and_queue() {
        let tmp = TempPath::new("db-upgrade-v015");
        let custom_retry = r#"{"enabled":true,"max":7,"mode":"async","base_ms":2500}"#;
        {
            let conn = Connection::open(tmp.as_str()).unwrap();
            conn.pragma_update(None, "journal_mode", "WAL").unwrap();
            conn.pragma_update(None, "foreign_keys", "ON").unwrap();
            let default_json = crate::retry::DEFAULT_JSON.replace('\'', "''");
            conn.execute_batch(&SCHEMA.replace("__RETRY_DEFAULT__", &default_json))
                .unwrap();
            conn.execute_batch(RETRY_QUEUE_DDL).unwrap();
            assert_eq!(read_user_version(&conn).unwrap(), 0);

            conn.execute(
                "INSERT INTO users (id, username, password_hash) VALUES (1, 'admin', 'h')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO tasks (id, user_id, name, token_hash, token_prefix, retry_json)
                 VALUES (1, 1, 'async-task', 'tok_hash', 'hb_async', ?1)",
                [custom_retry],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO push_logs (id, user_id, task_id, title, status, retries)
                 VALUES (1, 1, 1, 'retried', 'ok', 2)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO retry_queue (task_id, template_id, channel_id, title, body,
                                          attempts, max_retries, base_ms, next_retry_at)
                 VALUES (1, 1, 1, 'queued-t', 'queued-b', 2, 7, 2500, datetime('now', '+60 seconds'))",
                [],
            )
            .unwrap();
        }

        let db = init(tmp.as_str());
        db.with_conn(|conn| {
            assert_eq!(read_user_version(conn).unwrap(), CURRENT_SCHEMA_VERSION);
            let stored_retry: String = conn
                .query_row("SELECT retry_json FROM tasks WHERE id = 1", [], |r| r.get(0))
                .unwrap();
            assert_eq!(stored_retry, custom_retry);
            let parsed = RetryPolicy::from_stored(&stored_retry);
            assert_eq!(parsed.max, 7);
            assert_eq!(parsed.mode, RetryMode::Async);
            assert_eq!(parsed.base_ms, 2500);

            let retries: i64 = conn
                .query_row("SELECT retries FROM push_logs WHERE id = 1", [], |r| r.get(0))
                .unwrap();
            assert_eq!(retries, 2);

            let (title, attempts): (String, i64) = conn
                .query_row(
                    "SELECT title, attempts FROM retry_queue WHERE task_id = 1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap();
            assert_eq!(title, "queued-t");
            assert_eq!(attempts, 2);
        });
    }

    #[test]
    fn upgrade_from_half_migrated_v0_db_completes_remaining_changes() {
        let tmp = TempPath::new("db-upgrade-half");
        let custom_retry = r#"{"enabled":false,"max":1,"mode":"sync","base_ms":500}"#;
        {
            let conn = Connection::open(tmp.as_str()).unwrap();
            conn.pragma_update(None, "journal_mode", "WAL").unwrap();
            conn.pragma_update(None, "foreign_keys", "ON").unwrap();
            conn.execute_batch(V0_1_0_SCHEMA).unwrap();
            let default_json = crate::retry::DEFAULT_JSON.replace('\'', "''");
            conn.execute_batch(&format!(
                "ALTER TABLE tasks ADD COLUMN retry_json TEXT NOT NULL DEFAULT '{default_json}'"
            ))
            .unwrap();
            conn.execute(
                "INSERT INTO users (id, username, password_hash) VALUES (1, 'admin', 'h')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO tasks (id, user_id, name, token_hash, token_prefix, retry_json)
                 VALUES (1, 1, 'half-task', 'tok_half', 'hb_half_', ?1)",
                [custom_retry],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO push_logs (id, user_id, task_id, title, status)
                 VALUES (1, 1, 1, 'old-log', 'ok')",
                [],
            )
            .unwrap();
            assert!(!has_column(&conn, "push_logs", "retries").unwrap());
            assert!(!has_table(&conn, "retry_queue").unwrap());
        }

        let db = init(tmp.as_str());
        db.with_conn(|conn| {
            assert_eq!(read_user_version(conn).unwrap(), CURRENT_SCHEMA_VERSION);
            assert!(has_table(conn, "retry_queue").unwrap());
            assert!(has_index(conn, "idx_retry_queue_due"));
            assert!(has_column(conn, "push_logs", "retries").unwrap());

            let stored_retry: String = conn
                .query_row("SELECT retry_json FROM tasks WHERE id = 1", [], |r| r.get(0))
                .unwrap();
            assert_eq!(stored_retry, custom_retry);

            let retries: i64 = conn
                .query_row("SELECT retries FROM push_logs WHERE id = 1", [], |r| r.get(0))
                .unwrap();
            assert_eq!(retries, 0);
        });
    }

    #[test]
    fn newer_schema_version_is_rejected() {
        let tmp = TempPath::new("db-newer-version");
        let mut conn = Connection::open(tmp.as_str()).unwrap();
        conn.pragma_update(None, "user_version", 999).unwrap();
        let err = apply_schema_and_migrations(&mut conn).unwrap_err();
        assert!(
            err.contains("newer than supported version"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn upgrade_from_v1_adds_v2_columns_and_heartbeats_table() {
        let tmp = TempPath::new("db-upgrade-v1");
        {
            let conn = Connection::open(tmp.as_str()).unwrap();
            conn.pragma_update(None, "journal_mode", "WAL").unwrap();
            conn.pragma_update(None, "foreign_keys", "ON").unwrap();
            conn.execute_batch(V0_1_0_SCHEMA).unwrap();
            conn.execute_batch(RETRY_QUEUE_DDL).unwrap();
            // 退回 v1 列集合：移除 v2 新增的 retry_queue.kind（直接重建 v1 表）
            conn.execute_batch(
                "DROP TABLE retry_queue;
                 CREATE TABLE retry_queue (
                    id            INTEGER PRIMARY KEY AUTOINCREMENT,
                    task_id       INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
                    template_id   INTEGER,
                    channel_id    INTEGER,
                    title         TEXT NOT NULL,
                    body          TEXT NOT NULL,
                    attempts      INTEGER NOT NULL,
                    max_retries   INTEGER NOT NULL,
                    base_ms       INTEGER NOT NULL,
                    next_retry_at TEXT NOT NULL,
                    last_error    TEXT,
                    created_at    TEXT NOT NULL DEFAULT (datetime('now'))
                 );
                 CREATE INDEX idx_retry_queue_due ON retry_queue (next_retry_at);",
            )
            .unwrap();
            let default_json = crate::retry::DEFAULT_JSON.replace('\'', "''");
            conn.execute_batch(&format!(
                "ALTER TABLE tasks ADD COLUMN retry_json TEXT NOT NULL DEFAULT '{default_json}';
                 ALTER TABLE push_logs ADD COLUMN retries INTEGER NOT NULL DEFAULT 0;"
            ))
            .unwrap();
            conn.pragma_update(None, "user_version", 1).unwrap();
            conn.execute(
                "INSERT INTO users (id, username, password_hash) VALUES (1, 'admin', 'h')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO templates (id, user_id, name, title_tpl, body_tpl)
                 VALUES (1, 1, 't1', 'T', 'B')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO tasks (id, user_id, name, token_hash, token_prefix)
                 VALUES (1, 1, 'k1', 'hash1', 'hb_1')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO task_bindings (task_id, template_id, channel_ids_json)
                 VALUES (1, 1, '[1]')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO push_logs (id, user_id, task_id, title, content_brief, status, retries)
                 VALUES (1, 1, 1, 'old', 'old-brief', 'ok', 0)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO retry_queue (task_id, template_id, channel_id, title, body,
                                          attempts, max_retries, base_ms, next_retry_at)
                 VALUES (1, 1, 1, 'rt', 'rb', 1, 3, 1000, datetime('now', '+60 seconds'))",
                [],
            )
            .unwrap();
        }

        let db = init(tmp.as_str());
        db.with_conn(|conn| {
            assert_eq!(read_user_version(conn).unwrap(), CURRENT_SCHEMA_VERSION);
            assert!(has_table(conn, "heartbeats").unwrap());
            assert!(has_index(conn, "idx_heartbeats_enabled_status"));
            let policy: String = conn
                .query_row("SELECT policy_json FROM tasks WHERE id = 1", [], |r| r.get(0))
                .unwrap();
            assert_eq!(policy, r#"{"cooldown_secs":0,"quiet_hours":null}"#);
            let fallback: String = conn
                .query_row(
                    "SELECT fallback_channel_ids_json FROM task_bindings WHERE task_id = 1",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(fallback, "[]");
            let format: String = conn
                .query_row("SELECT format FROM templates WHERE id = 1", [], |r| r.get(0))
                .unwrap();
            assert_eq!(format, "text");
            let content_full: String = conn
                .query_row("SELECT content_full FROM push_logs WHERE id = 1", [], |r| r.get(0))
                .unwrap();
            assert_eq!(content_full, "");
            let kind: String = conn
                .query_row("SELECT kind FROM retry_queue WHERE task_id = 1", [], |r| r.get(0))
                .unwrap();
            assert_eq!(kind, "retry");
        });
    }

    #[test]
    fn upgrade_from_v2_seeds_ui_theme_and_adds_is_fallback_preserving_custom_theme() {
        // 场景 A：v2 库缺 ui_theme 记录与 is_fallback 列 -> 补齐默认值并保留历史行
        let tmp_a = TempPath::new("db-upgrade-v2-default");
        {
            let conn = Connection::open(tmp_a.as_str()).unwrap();
            conn.pragma_update(None, "journal_mode", "WAL").unwrap();
            conn.pragma_update(None, "foreign_keys", "ON").unwrap();
            conn.execute_batch(V0_1_0_SCHEMA).unwrap();
            let default_json = crate::retry::DEFAULT_JSON.replace('\'', "''");
            let policy_default = crate::noise::DEFAULT_POLICY_JSON.replace('\'', "''");
            conn.execute_batch(&format!(
                "ALTER TABLE tasks ADD COLUMN retry_json TEXT NOT NULL DEFAULT '{default_json}';
                 ALTER TABLE tasks ADD COLUMN policy_json TEXT NOT NULL DEFAULT '{policy_default}';
                 ALTER TABLE task_bindings ADD COLUMN fallback_channel_ids_json TEXT NOT NULL DEFAULT '[]';
                 ALTER TABLE templates ADD COLUMN format TEXT NOT NULL DEFAULT 'text';
                 ALTER TABLE push_logs ADD COLUMN retries INTEGER NOT NULL DEFAULT 0;
                 ALTER TABLE push_logs ADD COLUMN content_full TEXT NOT NULL DEFAULT '';
                 CREATE TABLE retry_queue (
                    id            INTEGER PRIMARY KEY AUTOINCREMENT,
                    task_id       INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
                    template_id   INTEGER,
                    channel_id    INTEGER,
                    title         TEXT NOT NULL,
                    body          TEXT NOT NULL,
                    attempts      INTEGER NOT NULL,
                    max_retries   INTEGER NOT NULL,
                    base_ms       INTEGER NOT NULL,
                    next_retry_at TEXT NOT NULL,
                    last_error    TEXT,
                    kind          TEXT NOT NULL DEFAULT 'retry',
                    created_at    TEXT NOT NULL DEFAULT (datetime('now'))
                 );
                 CREATE INDEX idx_retry_queue_due ON retry_queue (next_retry_at);"
            ))
            .unwrap();
            conn.execute_batch(HEARTBEATS_V2_DDL).unwrap();
            conn.pragma_update(None, "user_version", 2).unwrap();
            conn.execute("INSERT INTO users (id, username, password_hash) VALUES (1, 'admin', 'h')", []).unwrap();
            conn.execute("INSERT INTO tasks (id, user_id, name, token_hash, token_prefix) VALUES (1, 1, 'k2', 'h2', 'hb_2')", []).unwrap();
            conn.execute(
                "INSERT INTO push_logs (id, user_id, task_id, title, content_brief, status) VALUES (1, 1, 1, 'old-v2', 'b', 'ok')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO retry_queue (task_id, template_id, channel_id, title, body, attempts, max_retries, base_ms, next_retry_at)
                 VALUES (1, 1, 1, 'q-v2', 'qb', 1, 3, 1000, datetime('now', '+60 seconds'))",
                [],
            )
            .unwrap();
        }
        let db_a = init(tmp_a.as_str());
        db_a.with_conn(|conn| {
            assert_eq!(read_user_version(conn).unwrap(), CURRENT_SCHEMA_VERSION);
            let theme: String = conn
                .query_row("SELECT value FROM settings WHERE key = 'ui_theme'", [], |r| r.get(0))
                .unwrap();
            assert_eq!(theme, DEFAULT_UI_THEME);
            let log_fb: i64 = conn
                .query_row("SELECT is_fallback FROM push_logs WHERE id = 1", [], |r| r.get(0))
                .unwrap();
            assert_eq!(log_fb, 0);
            let q_fb: i64 = conn
                .query_row("SELECT is_fallback FROM retry_queue WHERE task_id = 1", [], |r| r.get(0))
                .unwrap();
            assert_eq!(q_fb, 0);
        });

        // 场景 B：v2 库已存在自定义 ui_theme='matrix' -> 迁移不得覆盖
        let tmp_b = TempPath::new("db-upgrade-v2-custom");
        {
            let conn = Connection::open(tmp_b.as_str()).unwrap();
            conn.pragma_update(None, "journal_mode", "WAL").unwrap();
            conn.pragma_update(None, "foreign_keys", "ON").unwrap();
            conn.execute_batch(V0_1_0_SCHEMA).unwrap();
            let default_json = crate::retry::DEFAULT_JSON.replace('\'', "''");
            let policy_default = crate::noise::DEFAULT_POLICY_JSON.replace('\'', "''");
            conn.execute_batch(&format!(
                "ALTER TABLE tasks ADD COLUMN retry_json TEXT NOT NULL DEFAULT '{default_json}';
                 ALTER TABLE tasks ADD COLUMN policy_json TEXT NOT NULL DEFAULT '{policy_default}';
                 ALTER TABLE task_bindings ADD COLUMN fallback_channel_ids_json TEXT NOT NULL DEFAULT '[]';
                 ALTER TABLE templates ADD COLUMN format TEXT NOT NULL DEFAULT 'text';
                 ALTER TABLE push_logs ADD COLUMN retries INTEGER NOT NULL DEFAULT 0;
                 ALTER TABLE push_logs ADD COLUMN content_full TEXT NOT NULL DEFAULT '';"
            ))
            .unwrap();
            conn.execute_batch(RETRY_QUEUE_V1_DDL).unwrap();
            conn.execute_batch(
                "ALTER TABLE retry_queue ADD COLUMN kind TEXT NOT NULL DEFAULT 'retry';
                 ALTER TABLE retry_queue ADD COLUMN is_fallback INTEGER NOT NULL DEFAULT 0;",
            )
            .unwrap();
            conn.execute_batch(HEARTBEATS_V2_DDL).unwrap();
            conn.execute("INSERT INTO settings (key, value) VALUES ('ui_theme', 'matrix')", []).unwrap();
            conn.pragma_update(None, "user_version", 2).unwrap();
            conn.execute("INSERT INTO users (id, username, password_hash) VALUES (1, 'admin', 'h')", []).unwrap();
        }
        let db_b = init(tmp_b.as_str());
        db_b.with_conn(|conn| {
            assert_eq!(read_user_version(conn).unwrap(), CURRENT_SCHEMA_VERSION);
            let theme: String = conn
                .query_row("SELECT value FROM settings WHERE key = 'ui_theme'", [], |r| r.get(0))
                .unwrap();
            assert_eq!(theme, "matrix");
            assert!(has_column(conn, "push_logs", "is_fallback").unwrap());
            assert!(has_column(conn, "retry_queue", "is_fallback").unwrap());
        });
    }

    #[test]
    fn backup_to_creates_readable_sqlite_copy() {
        let src = TempPath::new("db-backup-src");
        let dst = TempPath::new("db-backup-dst");
        let db = init(src.as_str());
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO settings (key, value) VALUES ('backup_marker', 'ok')",
                [],
            )
            .unwrap();
        });
        db.backup_to(&dst.0).expect("backup_to should succeed");
        assert!(db.is_unlocked());
        let backup_conn = Connection::open(dst.as_str()).unwrap();
        let marker: String = backup_conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'backup_marker'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(marker, "ok");
        assert_eq!(read_user_version(&backup_conn).unwrap(), CURRENT_SCHEMA_VERSION);
    }

    #[test]
    fn prune_expired_sessions_removes_only_expired() {
        let tmp = TempPath::new("db-prune-sessions");
        let db = init(tmp.as_str());
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO sessions (token_hash, user_id, expires_at)
                 VALUES ('expired_1', 1, datetime('now', '-1 hour'))",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO sessions (token_hash, user_id, expires_at)
                 VALUES ('valid_1', 1, datetime('now', '+1 hour'))",
                [],
            )
            .unwrap();
        });
        let removed = db.prune_expired_sessions();
        assert_eq!(removed, 1);
        db.with_conn(|conn| {
            let left: i64 = conn
                .query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))
                .unwrap();
            assert_eq!(left, 1);
        });
    }

    #[test]
    fn constraint_err_and_fresh_policy_default_match_single_source() {
        let tmp = TempPath::new("db-constraint-policy");
        let db = init(tmp.as_str());
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO tasks (user_id, name, token_hash, token_prefix)
                 VALUES (1, 't-def', 'h-def', 'hb000000')",
                [],
            )
            .unwrap();
            let policy: String = conn
                .query_row("SELECT policy_json FROM tasks WHERE name = 't-def'", [], |r| r.get(0))
                .unwrap();
            assert_eq!(policy, crate::noise::DEFAULT_POLICY_JSON);

            let dup_err = conn
                .execute(
                    "INSERT INTO tasks (user_id, name, token_hash, token_prefix)
                     VALUES (1, 't-def', 'h-other', 'hb000001')",
                    [],
                )
                .unwrap_err();
            assert!(is_constraint_err(&dup_err));
            assert!(!is_constraint_err(&rusqlite::Error::QueryReturnedNoRows));
        });
    }

    #[test]
    fn upgrade_from_v3_migrates_heartbeat_channels_heals_business_template_and_relaxes_queue() {
        let tmp = TempPath::new("db-upgrade-v3");
        {
            let conn = Connection::open(tmp.as_str()).unwrap();
            conn.pragma_update(None, "journal_mode", "WAL").unwrap();
            conn.pragma_update(None, "foreign_keys", "ON").unwrap();
            conn.execute_batch(V0_1_0_SCHEMA).unwrap();
            let default_json = crate::retry::DEFAULT_JSON.replace('\'', "''");
            let policy_default = crate::noise::DEFAULT_POLICY_JSON.replace('\'', "''");
            conn.execute_batch(&format!(
                "ALTER TABLE tasks ADD COLUMN retry_json TEXT NOT NULL DEFAULT '{default_json}';
                 ALTER TABLE tasks ADD COLUMN policy_json TEXT NOT NULL DEFAULT '{policy_default}';
                 ALTER TABLE task_bindings ADD COLUMN fallback_channel_ids_json TEXT NOT NULL DEFAULT '[]';
                 ALTER TABLE templates ADD COLUMN format TEXT NOT NULL DEFAULT 'text';
                 ALTER TABLE push_logs ADD COLUMN retries INTEGER NOT NULL DEFAULT 0;
                 ALTER TABLE push_logs ADD COLUMN content_full TEXT NOT NULL DEFAULT '';
                 ALTER TABLE push_logs ADD COLUMN is_fallback INTEGER NOT NULL DEFAULT 0;"
            ))
            .unwrap();
            conn.execute_batch(RETRY_QUEUE_V1_DDL).unwrap();
            conn.execute_batch(
                "ALTER TABLE retry_queue ADD COLUMN kind TEXT NOT NULL DEFAULT 'retry';
                 ALTER TABLE retry_queue ADD COLUMN is_fallback INTEGER NOT NULL DEFAULT 0;",
            )
            .unwrap();
            conn.execute_batch(HEARTBEATS_V2_DDL).unwrap();
            conn.execute("INSERT INTO settings (key, value) VALUES ('ui_theme', 'studio')", []).unwrap();
            conn.pragma_update(None, "user_version", 3).unwrap();

            conn.execute("INSERT INTO users (id, username, password_hash) VALUES (1, 'admin', 'h')", []).unwrap();
            conn.execute("INSERT INTO channels (id, user_id, type, name, config_json) VALUES (3, 1, 'webhook', 'c3', '{}')", []).unwrap();
            conn.execute("INSERT INTO channels (id, user_id, type, name, config_json) VALUES (4, 1, 'webhook', 'c4', '{}')", []).unwrap();
            // 业务报表模板（不含 heartbeat 占位符）
            conn.execute(
                "INSERT INTO templates (id, user_id, name, title_tpl, body_tpl, format)
                 VALUES (5, 1, '树莓派服务状态', '【{{ model }}】服务状态', 'body', 'markdown')",
                [],
            )
            .unwrap();
            // 专用心跳模板（含 heartbeat 占位符）
            conn.execute(
                "INSERT INTO templates (id, user_id, name, title_tpl, body_tpl, format)
                 VALUES (6, 1, '心跳通知', '[{{ status }}] {{ heartbeat }}', '{{ at }}', 'markdown')",
                [],
            )
            .unwrap();
            conn.execute("INSERT INTO tasks (id, user_id, name, token_hash, token_prefix) VALUES (7, 1, 'pi4b', 'th7', 'hb7')", []).unwrap();
            conn.execute(
                "INSERT INTO task_bindings (task_id, template_id, channel_ids_json, fallback_channel_ids_json)
                 VALUES (7, 5, '[4]', '[3]'), (7, 6, '[3]', '[4]')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO heartbeats (id, user_id, name, token_hash, token_prefix, task_id, template_id, interval_secs, grace_secs, created_at)
                 VALUES (2, 1, 'test-biz', 'h2', 'p2', 7, 5, 60, 60, '2026-12-29 08:17:00'),
                        (3, 1, 'test-hb', 'h3', 'p3', 7, 6, 120, 30, '2026-12-29 08:18:00')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO retry_queue (task_id, template_id, channel_id, title, body, attempts, max_retries, base_ms, next_retry_at)
                 VALUES (7, 5, 4, 'qt', 'qb', 1, 3, 1000, datetime('now', '+60 seconds'))",
                [],
            )
            .unwrap();
        }

        let db = init(tmp.as_str());
        db.with_conn(|conn| {
            assert_eq!(read_user_version(conn).unwrap(), 4);
            assert!(!has_column(conn, "heartbeats", "task_id").unwrap());
            assert!(has_column(conn, "heartbeats", "since_at").unwrap());
            assert!(has_column(conn, "retry_queue", "format").unwrap());

            let (tpl2, ch2, fb2, since2): (Option<i64>, String, String, String) = conn
                .query_row(
                    "SELECT template_id, channel_ids_json, fallback_channel_ids_json, since_at
                     FROM heartbeats WHERE id = 2",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .unwrap();
            assert_eq!(tpl2, None); // 误绑业务模板自动治愈为内置通知
            assert_eq!(ch2, "[4]");
            assert_eq!(fb2, "[3]");
            assert_eq!(since2, "2026-12-29 08:17:00");

            let (tpl3, ch3, fb3): (Option<i64>, String, String) = conn
                .query_row(
                    "SELECT template_id, channel_ids_json, fallback_channel_ids_json
                     FROM heartbeats WHERE id = 3",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .unwrap();
            assert_eq!(tpl3, Some(6)); // 含 heartbeat 的专用模板保留
            assert_eq!(ch3, "[3]");
            assert_eq!(fb3, "[4]");

            let q_fmt: String = conn
                .query_row("SELECT format FROM retry_queue WHERE title = 'qt'", [], |r| r.get(0))
                .unwrap();
            assert_eq!(q_fmt, "markdown");
            // 验证 retry_queue 可插入 task_id = NULL 的独立心跳延迟条目
            conn.execute(
                "INSERT INTO retry_queue (task_id, template_id, channel_id, title, body, attempts, max_retries, base_ms, next_retry_at, format)
                 VALUES (NULL, NULL, 4, 'hb-q', 'b', 0, 0, 1000, datetime('now'), 'markdown')",
                [],
            )
            .unwrap();
        });
    }
}
