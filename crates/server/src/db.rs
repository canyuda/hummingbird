// SQLite 层：单连接 + Mutex，WAL 模式，pragma 按极致省内存调优（设计 §3）。
// 所有语句一律参数化，任何地方都不允许字符串拼接 SQL。

use rusqlite::Connection;
use std::sync::Mutex;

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
    retries       INTEGER NOT NULL DEFAULT 0,
    created_at    TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX IF NOT EXISTS idx_push_logs_user_time ON push_logs (user_id, created_at DESC);

-- 异步重试队列（openspec add-push-retry 设计 §5.2）：存完整渲染文本（push_logs 只有
-- 80 字 brief 不够重发）；max_retries/base_ms 为入队时的任务配置快照。
-- channel_id 无外键：渠道可中途被删，drain 时判终态失败而非阻塞清理。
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

CREATE TABLE IF NOT EXISTS settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
"#;

/// 打开数据库：应用 pragma 与建表 DDL；首次运行时引导创建 admin 账号
/// （随机密码只在 stdout 打印一次）。
pub fn init(db_path: &str) -> Db {
    let conn = Connection::open(db_path).expect("open sqlite db");
    conn.pragma_update(None, "journal_mode", "WAL").expect("WAL");
    conn.pragma_update(None, "busy_timeout", 5000).expect("busy_timeout");
    conn.pragma_update(None, "cache_size", -512).expect("cache_size"); // 页缓存压到 512KB
    conn.pragma_update(None, "mmap_size", 67_108_864).expect("mmap_size"); // 64MB mmap：页可被系统回收，不占堆
    conn.pragma_update(None, "foreign_keys", "ON").expect("foreign_keys");
    conn.execute_batch(&SCHEMA.replace("__RETRY_DEFAULT__", crate::retry::DEFAULT_JSON))
        .expect("apply schema");
    migrate_columns(&conn);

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

/// 存量库补列：CREATE TABLE IF NOT EXISTS 不会给已有表加列，需显式 ALTER。
/// PRAGMA 表名/列名为编译期常量（PRAGMA 无法参数化），不违反参数化纪律。
fn migrate_columns(conn: &Connection) {
    let has_col = |table: &str, col: &str| -> bool {
        conn.prepare(&format!("PRAGMA table_info({table})"))
            .and_then(|mut stmt| {
                let names: Vec<String> =
                    stmt.query_map([], |r| r.get::<_, String>(1))?.flatten().collect();
                Ok(names.iter().any(|n| n == col))
            })
            .unwrap_or(false)
    };
    if !has_col("tasks", "retry_json") {
        // 默认值引用 retry::DEFAULT_JSON（单一来源）
        let ddl = format!(
            "ALTER TABLE tasks ADD COLUMN retry_json TEXT NOT NULL DEFAULT '{}'",
            crate::retry::DEFAULT_JSON
        );
        conn.execute_batch(&ddl).expect("migrate tasks.retry_json");
    }
    if !has_col("push_logs", "retries") {
        conn.execute_batch("ALTER TABLE push_logs ADD COLUMN retries INTEGER NOT NULL DEFAULT 0")
            .expect("migrate push_logs.retries");
    }
}

#[cfg(test)]
pub struct TempDb {
    pub db: Db,
    path: std::path::PathBuf,
}

#[cfg(test)]
impl TempDb {
    pub fn new(tag: &str) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "hb-{tag}-{}-{}.db",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_file(&path);
        let db = init(path.to_str().unwrap());
        Self { db, path }
    }
}

#[cfg(test)]
impl Drop for TempDb {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        let _ = std::fs::remove_file(format!("{}-wal", self.path.display()));
        let _ = std::fs::remove_file(format!("{}-shm", self.path.display()));
    }
}
