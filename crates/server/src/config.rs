// 运行时配置来自环境变量（设计 §10）：
//   HB_DB_PATH        SQLite 数据库文件路径（默认：./hummingbird.db，相对工作目录）
//   HB_PORT           监听端口（默认：8080）
//   HB_METRICS_TOKEN  可选，非空时 GET /metrics 校验 Authorization: Bearer <token>
//   HB_TRUST_PROXY    可选，设为 1/true 时从 X-Real-IP / X-Forwarded-For 解析客户端 IP
//   HB_MAX_CONCURRENCY 可选，同时在途请求硬上限（默认 64，超限 accept 层返回 503）

pub const DEFAULT_MAX_CONCURRENCY: usize = 64;

#[derive(Debug, Clone)]
pub struct Config {
    pub db_path: String,
    pub bind_addr: String,
    pub metrics_token: Option<String>,
    pub trust_proxy: bool,
    pub max_concurrency: usize,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            db_path: "./hummingbird.db".into(),
            bind_addr: "0.0.0.0:8080".into(),
            metrics_token: None,
            trust_proxy: false,
            max_concurrency: DEFAULT_MAX_CONCURRENCY,
        }
    }
}

impl Config {
    pub fn from_env() -> Self {
        let db_path = std::env::var("HB_DB_PATH").unwrap_or_else(|_| "./hummingbird.db".into());
        let port = std::env::var("HB_PORT").unwrap_or_else(|_| "8080".into());
        let metrics_token = std::env::var("HB_METRICS_TOKEN")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let trust_proxy = std::env::var("HB_TRUST_PROXY")
            .ok()
            .map(|s| matches!(s.trim().to_ascii_lowercase().as_str(), "1" | "true"))
            .unwrap_or(false);
        let max_concurrency = std::env::var("HB_MAX_CONCURRENCY")
            .ok()
            .and_then(|s| s.trim().parse::<usize>().ok())
            .filter(|&n| n >= 1)
            .unwrap_or(DEFAULT_MAX_CONCURRENCY);
        Self {
            db_path,
            bind_addr: format!("0.0.0.0:{port}"),
            metrics_token,
            trust_proxy,
            max_concurrency,
        }
    }
}
