// 渠道层：统一的出站发送抽象 + 13 种渠道实现 + Markdown 适配与代理 Agent 缓存（设计 §6）。
// 支持：dingtalk_bot / wecom_bot / wecom_app / feishu_bot / telegram / bark / ntfy / webhook
//       以及新增 discord / slack / pushplus / serverchan / smtp（纯同步 lettre + rustls）。

use hmac::{Hmac, Mac};
use lettre::message::header::ContentType;
use lettre::message::MultiPart;
use lettre::transport::smtp::authentication::Credentials;
use lettre::{Message, SmtpTransport, Transport};
use serde_json::{json, Value};
use sha2::Sha256;
use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use ureq::Agent;

type HmacSha256 = Hmac<Sha256>;

/// 消息正文格式（templates.format）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MessageFormat {
    #[default]
    Text,
    Markdown,
}

impl MessageFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            MessageFormat::Text => "text",
            MessageFormat::Markdown => "markdown",
        }
    }

    pub fn from_input(s: &str) -> Result<Self, String> {
        match s {
            "text" => Ok(MessageFormat::Text),
            "markdown" => Ok(MessageFormat::Markdown),
            _ => Err("format must be text or markdown".into()),
        }
    }

    pub fn from_stored(s: &str) -> Self {
        match s {
            "markdown" => MessageFormat::Markdown,
            _ => MessageFormat::Text,
        }
    }
}

/// 待发送的消息（模板渲染后的最终文本与格式）
#[derive(Debug, Clone)]
pub struct OutMessage {
    pub title: String,
    pub body: String,
    pub format: MessageFormat,
}

impl OutMessage {
    pub fn text(title: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            body: body.into(),
            format: MessageFormat::Text,
        }
    }
}

/// 单渠道发送回执：成败、是否经代理、错误信息、耗时
#[derive(Debug, Clone)]
pub struct Receipt {
    pub ok: bool,
    pub via_proxy: bool,
    pub error: Option<String>,
    pub cost_ms: u64,
}

/// 渠道类型枚举（与 channels.type 字段一一对应，共 13 种）
pub const CHANNEL_TYPES: &[&str] = &[
    "dingtalk_bot",
    "wecom_bot",
    "wecom_app",
    "feishu_bot",
    "telegram",
    "bark",
    "ntfy",
    "webhook",
    "discord",
    "slack",
    "pushplus",
    "serverchan",
    "smtp",
];

// ---------------------------------------------------------------------------
// 垂直渠道规格表（13 种渠道：脱敏/还原规则与发送分发单表内聚）
// ---------------------------------------------------------------------------

enum ChannelDispatch {
    Http(fn(&HttpCtx<'_>, &OutMessage) -> Result<(), String>),
    Smtp,
}

struct ChannelSpec {
    name: &'static str,
    secret_keys: &'static [&'static str],
    url_query_keys: &'static [&'static str],
    mask_final_path_segment: bool,
    mask_sensitive_headers: bool,
    dispatch: ChannelDispatch,
}

const CHANNEL_SPECS: &[ChannelSpec] = &[
    ChannelSpec {
        name: "dingtalk_bot",
        secret_keys: &["secret"],
        url_query_keys: &["webhook"],
        mask_final_path_segment: false,
        mask_sensitive_headers: false,
        dispatch: ChannelDispatch::Http(dingtalk_bot),
    },
    ChannelSpec {
        name: "wecom_bot",
        secret_keys: &[],
        url_query_keys: &["webhook"],
        mask_final_path_segment: false,
        mask_sensitive_headers: false,
        dispatch: ChannelDispatch::Http(wecom_bot),
    },
    ChannelSpec {
        name: "wecom_app",
        secret_keys: &["secret"],
        url_query_keys: &[],
        mask_final_path_segment: false,
        mask_sensitive_headers: false,
        dispatch: ChannelDispatch::Http(wecom_app),
    },
    ChannelSpec {
        name: "feishu_bot",
        secret_keys: &["secret"],
        url_query_keys: &["webhook"],
        // 飞书凭据在末段路径 /hook/<token>，与 discord/slack 同样须打码
        mask_final_path_segment: true,
        mask_sensitive_headers: false,
        dispatch: ChannelDispatch::Http(feishu_bot),
    },
    ChannelSpec {
        name: "telegram",
        secret_keys: &["bot_token"],
        url_query_keys: &[],
        mask_final_path_segment: false,
        mask_sensitive_headers: false,
        dispatch: ChannelDispatch::Http(telegram),
    },
    ChannelSpec {
        name: "bark",
        secret_keys: &["key"],
        url_query_keys: &[],
        mask_final_path_segment: false,
        mask_sensitive_headers: false,
        dispatch: ChannelDispatch::Http(bark),
    },
    ChannelSpec {
        name: "ntfy",
        secret_keys: &["token"],
        url_query_keys: &[],
        mask_final_path_segment: false,
        mask_sensitive_headers: false,
        dispatch: ChannelDispatch::Http(ntfy),
    },
    ChannelSpec {
        name: "webhook",
        secret_keys: &["secret"],
        url_query_keys: &["url"],
        mask_final_path_segment: false,
        mask_sensitive_headers: true,
        dispatch: ChannelDispatch::Http(webhook_channel),
    },
    ChannelSpec {
        name: "discord",
        secret_keys: &[],
        url_query_keys: &["webhook"],
        mask_final_path_segment: true,
        mask_sensitive_headers: false,
        dispatch: ChannelDispatch::Http(discord),
    },
    ChannelSpec {
        name: "slack",
        secret_keys: &[],
        url_query_keys: &["webhook"],
        mask_final_path_segment: true,
        mask_sensitive_headers: false,
        dispatch: ChannelDispatch::Http(slack),
    },
    ChannelSpec {
        name: "pushplus",
        secret_keys: &["token"],
        url_query_keys: &[],
        mask_final_path_segment: false,
        mask_sensitive_headers: false,
        dispatch: ChannelDispatch::Http(pushplus),
    },
    ChannelSpec {
        name: "serverchan",
        secret_keys: &["sendkey"],
        url_query_keys: &[],
        mask_final_path_segment: false,
        mask_sensitive_headers: false,
        dispatch: ChannelDispatch::Http(serverchan),
    },
    ChannelSpec {
        name: "smtp",
        secret_keys: &["password"],
        url_query_keys: &[],
        mask_final_path_segment: false,
        mask_sensitive_headers: false,
        dispatch: ChannelDispatch::Smtp,
    },
];

fn find_spec(channel_type: &str) -> Option<&'static ChannelSpec> {
    CHANNEL_SPECS.iter().find(|spec| spec.name == channel_type)
}

/// 判定通用 webhook 自定义请求头名称是否敏感（不区分大小写）
fn is_sensitive_header_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    ["auth", "token", "key", "secret", "cookie", "pass"]
        .iter()
        .any(|kw| lower.contains(kw))
}

/// 拆分代理 URL 中的认证信息：`scheme://userinfo@host...` → (scheme://, userinfo, host...)
fn split_proxy_userinfo(url: &str) -> Option<(&str, &str, &str)> {
    let scheme_idx = url.find("://")?;
    let scheme_prefix = &url[..scheme_idx + 3];
    let rest = &url[scheme_idx + 3..];
    let auth_end = rest.find('/').unwrap_or(rest.len());
    let at = rest[..auth_end].rfind('@')?;
    let userinfo = &rest[..at];
    let host_and_rest = &rest[at + 1..];
    Some((scheme_prefix, userinfo, host_and_rest))
}

/// 拆分 URL 的基础路径（无查询串）、查询串与路径前缀
fn split_path_token(url: &str) -> Option<(&str, &str)> {
    let scheme_idx = url.find("://")?;
    let after_scheme = &url[scheme_idx + 3..];
    let slash_idx = after_scheme.rfind('/')?;
    let abs_slash = scheme_idx + 3 + slash_idx;
    if abs_slash == scheme_idx + 2 {
        return None;
    }
    let prefix = &url[..=abs_slash];
    let tail = &url[abs_slash + 1..];
    if tail.is_empty() {
        return None;
    }
    Some((prefix, tail))
}

/// 渠道配置脱敏：GET 列表/详情时对敏感密钥、URL 查询串/路径令牌及 proxy 凭据打码
pub fn mask_config(channel_type: &str, config: &Value) -> Value {
    let mut masked = config.clone();
    let spec = find_spec(channel_type);
    if let Some(obj) = masked.as_object_mut() {
        if let Some(spec) = spec {
            for k in spec.secret_keys {
                if obj.get(*k).map(|v| !v.is_null()).unwrap_or(false) {
                    obj.insert((*k).to_string(), json!("***"));
                }
            }
            for k in spec.url_query_keys {
                if let Some(url) = obj.get(*k).and_then(Value::as_str).map(str::to_string) {
                    let (base, has_query) = match url.split_once('?') {
                        Some((b, _)) => (b, true),
                        None => (url.as_str(), false),
                    };
                    let masked_base = if spec.mask_final_path_segment {
                        match split_path_token(base) {
                            Some((prefix, _)) => format!("{prefix}***"),
                            None => base.to_string(),
                        }
                    } else {
                        base.to_string()
                    };
                    if has_query {
                        obj.insert((*k).to_string(), json!(format!("{masked_base}?***")));
                    } else if masked_base != url {
                        obj.insert((*k).to_string(), json!(masked_base));
                    }
                }
            }
        }
        if let Some(proxy) = obj.get("proxy").and_then(Value::as_str).map(str::to_string) {
            if let Some((scheme, _, host_rest)) = split_proxy_userinfo(&proxy) {
                obj.insert("proxy".to_string(), json!(format!("{scheme}***@{host_rest}")));
            }
        }
        if spec.is_some_and(|s| s.mask_sensitive_headers) {
            if let Some(headers) = obj.get_mut("headers").and_then(Value::as_object_mut) {
                let keys: Vec<String> = headers.keys().cloned().collect();
                for k in keys {
                    if is_sensitive_header_name(&k)
                        && headers.get(&k).map(|v| !v.is_null()).unwrap_or(false)
                    {
                        headers.insert(k, json!("***"));
                    }
                }
            }
        }
    }
    masked
}

/// 脱敏占位符对称还原：仅在基础路径/前缀与旧值一致时回填旧凭据，避免串改泄露。
pub fn restore_masked_config(channel_type: &str, new_config: &Value, old_config: &Value) -> Value {
    let mut merged = new_config.clone();
    let spec = find_spec(channel_type);
    if let Some(new_obj) = merged.as_object_mut() {
        if let Some(spec) = spec {
            for k in spec.secret_keys {
                if new_obj.get(*k).and_then(Value::as_str) == Some("***") {
                    match old_config.get(*k) {
                        Some(v) if !v.is_null() => {
                            new_obj.insert((*k).to_string(), v.clone());
                        }
                        _ => {
                            new_obj.remove(*k);
                        }
                    }
                }
            }
            for k in spec.url_query_keys {
                let Some(new_url) = new_obj.get(*k).and_then(Value::as_str).map(str::to_string) else {
                    continue;
                };
                let Some(old_url) = old_config.get(*k).and_then(Value::as_str) else {
                    continue;
                };
                let (new_no_q, new_has_q) = match new_url.strip_suffix("?***") {
                    Some(b) => (b, true),
                    None => (new_url.as_str(), false),
                };
                let old_no_q = match old_url.split_once('?') {
                    Some((b, _)) => b,
                    None => old_url,
                };

                if spec.mask_final_path_segment {
                    if let Some(new_prefix) = new_no_q.strip_suffix("***") {
                        if let Some((old_prefix, _)) = split_path_token(old_no_q) {
                            if new_prefix == old_prefix {
                                if new_has_q {
                                    new_obj.insert((*k).to_string(), json!(old_url));
                                } else {
                                    new_obj.insert((*k).to_string(), json!(old_no_q));
                                }
                                continue;
                            }
                        }
                    }
                }
                if new_has_q {
                    if let Some((old_base, _)) = old_url.split_once('?') {
                        if old_base == new_no_q {
                            new_obj.insert((*k).to_string(), json!(old_url));
                        }
                    }
                }
            }
        }
        let new_proxy = new_obj.get("proxy").and_then(Value::as_str).map(str::to_string);
        if let Some(new_p) = new_proxy.as_deref() {
            if let Some((ns, "***", nh)) = split_proxy_userinfo(new_p) {
                if let Some(old_p) = old_config.get("proxy").and_then(Value::as_str) {
                    if let Some((os, _, oh)) = split_proxy_userinfo(old_p) {
                        if ns == os && nh == oh {
                            new_obj.insert("proxy".to_string(), json!(old_p));
                        }
                    }
                }
            }
        }
        if spec.is_some_and(|s| s.mask_sensitive_headers) {
            let old_headers = old_config.get("headers").and_then(Value::as_object);
            if let Some(new_headers) = new_obj.get_mut("headers").and_then(Value::as_object_mut) {
                let keys: Vec<String> = new_headers.keys().cloned().collect();
                for k in keys {
                    if is_sensitive_header_name(&k)
                        && new_headers.get(&k).and_then(Value::as_str) == Some("***")
                    {
                        match old_headers.and_then(|oh| oh.get(&k)) {
                            Some(v) if !v.is_null() => {
                                new_headers.insert(k, v.clone());
                            }
                            _ => {
                                new_headers.remove(&k);
                            }
                        }
                    }
                }
            }
        }
    }
    merged
}

// ---------------------------------------------------------------------------
// 有界 Agent 缓存（上限 16 条，满容淘汰最早未用条目，防止动态代理导致内存无界增长）
// ---------------------------------------------------------------------------

const MAX_AGENT_CACHE: usize = 16;

struct BoundedAgentCache {
    cap: usize,
    entries: VecDeque<(String, Agent)>,
}

impl BoundedAgentCache {
    fn new(cap: usize) -> Self {
        Self {
            cap: cap.max(1),
            entries: VecDeque::with_capacity(cap.min(MAX_AGENT_CACHE)),
        }
    }

    fn get_or_insert(
        &mut self,
        key: String,
        build: impl FnOnce() -> Result<Agent, String>,
    ) -> Result<Agent, String> {
        if let Some(idx) = self.entries.iter().position(|(k, _)| k == &key) {
            let entry = self.entries.remove(idx).expect("cached agent index");
            let agent = entry.1.clone();
            self.entries.push_back(entry);
            return Ok(agent);
        }
        let agent = build()?;
        if self.entries.len() >= self.cap {
            self.entries.pop_front();
        }
        self.entries.push_back((key, agent.clone()));
        Ok(agent)
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    fn contains(&self, key: &str) -> bool {
        self.entries.iter().any(|(k, _)| k == key)
    }
}

fn agent_cache() -> &'static Mutex<BoundedAgentCache> {
    static CACHE: OnceLock<Mutex<BoundedAgentCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(BoundedAgentCache::new(MAX_AGENT_CACHE)))
}

fn build_agent(proxy: &Option<String>, timeout_ms: u64) -> Result<Agent, String> {
    let mut builder = ureq::AgentBuilder::new().timeout(Duration::from_millis(timeout_ms));
    if let Some(p) = proxy {
        let parsed = ureq::Proxy::new(p).map_err(|e| format!("invalid proxy {p}: {e}"))?;
        builder = builder.proxy(parsed);
    }
    Ok(builder.build())
}

fn agent_for(proxy: &Option<String>, timeout_ms: u64) -> Result<Agent, String> {
    let key = format!("{}|{timeout_ms}", proxy.as_deref().unwrap_or(""));
    let mut cache = agent_cache().lock().unwrap();
    cache.get_or_insert(key, || build_agent(proxy, timeout_ms))
}

// ---------------------------------------------------------------------------
// 私有 HttpTransport 接缝与可实例化企微令牌缓存（支持全渠道零套接字离线单测）
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HttpMethod {
    Get,
    Post,
}

#[derive(Debug, Clone)]
struct HttpRequest {
    method: HttpMethod,
    url: String,
    headers: Vec<(String, String)>,
    body: Option<String>,
}

#[derive(Debug, Clone)]
struct HttpResponse {
    #[allow(dead_code)]
    status: u16,
    body: String,
}

trait HttpTransport {
    fn execute(&self, req: HttpRequest) -> Result<HttpResponse, String>;
}

struct UreqTransport<'a> {
    agent: &'a Agent,
}

impl HttpTransport for UreqTransport<'_> {
    fn execute(&self, req: HttpRequest) -> Result<HttpResponse, String> {
        let mut builder = match req.method {
            HttpMethod::Get => self.agent.get(&req.url),
            HttpMethod::Post => self.agent.post(&req.url),
        };
        for (k, v) in &req.headers {
            builder = builder.set(k, v);
        }
        let resp = match req.body {
            Some(body) => builder.send_string(&body),
            None => builder.call(),
        }
        .map_err(|e| e.to_string())?;
        let status = resp.status();
        let body = resp.into_string().unwrap_or_default();
        Ok(HttpResponse { status, body })
    }
}

#[derive(Default)]
struct WecomTokenCache {
    entries: Mutex<HashMap<String, (String, Instant)>>,
}

impl WecomTokenCache {
    fn get_or_fetch(
        &self,
        transport: &dyn HttpTransport,
        corpid: &str,
        secret: &str,
        now: Instant,
    ) -> Result<String, String> {
        let cache_key = wecom_token_cache_key(corpid, secret);
        if let Some((tok, until)) = self.entries.lock().unwrap().get(&cache_key) {
            if now < *until {
                return Ok(tok.clone());
            }
        }
        // 企微官方接口参数名为 corpsecret（无下划线）
        let url = format!(
            "https://qyapi.weixin.qq.com/cgi-bin/gettoken?corpid={corpid}&corpsecret={secret}"
        );
        let resp = transport
            .execute(HttpRequest {
                method: HttpMethod::Get,
                url,
                headers: Vec::new(),
                body: None,
            })
            .map_err(|e| format!("gettoken: {e}"))?;
        let body: Value =
            serde_json::from_str(&resp.body).map_err(|e| format!("gettoken json: {e}"))?;
        let tok = body["access_token"]
            .as_str()
            .ok_or_else(|| format!("gettoken failed: {body}"))?
            .to_string();
        let ttl = body["expires_in"].as_u64().unwrap_or(7200).saturating_sub(300);
        self.entries
            .lock()
            .unwrap()
            .insert(cache_key, (tok.clone(), now + Duration::from_secs(ttl)));
        Ok(tok)
    }
}

fn global_wecom_tokens() -> &'static WecomTokenCache {
    static TOKENS: OnceLock<WecomTokenCache> = OnceLock::new();
    TOKENS.get_or_init(WecomTokenCache::default)
}

/// 统一 HTTP 渠道执行上下文（注入传输接缝、令牌缓存与时间戳，便于离线确定性测试）
struct HttpCtx<'a> {
    raw: &'a Value,
    transport: &'a dyn HttpTransport,
    wecom_tokens: &'a WecomTokenCache,
    now_ms: u64,
    mono_now: Instant,
}

// ---------------------------------------------------------------------------
// 统一入口：按 ChannelSpec 分发
// ---------------------------------------------------------------------------

/// 发送一条消息到指定渠道。config 为渠道的 config_json（已含 proxy/timeout_ms 通用字段）。
pub fn send(channel_type: &str, config: &Value, msg: &OutMessage) -> Receipt {
    let started = Instant::now();
    let via_proxy = config["proxy"].is_string();
    let timeout_ms = config["timeout_ms"].as_u64().unwrap_or(10_000);
    let proxy = config["proxy"].as_str().map(|s| s.to_string());

    let result = (|| -> Result<(), String> {
        let Some(spec) = find_spec(channel_type) else {
            return Err(format!("unknown channel type: {channel_type}"));
        };
        match spec.dispatch {
            ChannelDispatch::Smtp => smtp_channel(config, msg, timeout_ms),
            ChannelDispatch::Http(handler) => {
                let agent = agent_for(&proxy, timeout_ms)?;
                let transport = UreqTransport { agent: &agent };
                let ctx = HttpCtx {
                    raw: config,
                    transport: &transport,
                    wecom_tokens: global_wecom_tokens(),
                    now_ms: now_ms(),
                    mono_now: Instant::now(),
                };
                handler(&ctx, msg)
            }
        }
    })();

    Receipt {
        ok: result.is_ok(),
        via_proxy,
        error: result.err(),
        cost_ms: started.elapsed().as_millis() as u64,
    }
}

fn s(cfg: &HttpCtx<'_>, key: &str) -> Result<String, String> {
    cfg_str(cfg.raw, key)
}

fn cfg_str(raw: &Value, key: &str) -> Result<String, String> {
    raw[key]
        .as_str()
        .filter(|v| !v.is_empty())
        .map(|v| v.to_string())
        .ok_or_else(|| format!("missing config field: {key}"))
}

fn post_json_raw(
    cfg: &HttpCtx<'_>,
    url: &str,
    payload: Value,
    extra_headers: Vec<(String, String)>,
) -> Result<HttpResponse, String> {
    let mut headers = Vec::with_capacity(extra_headers.len() + 1);
    headers.push(("Content-Type".to_string(), "application/json".to_string()));
    headers.extend(extra_headers);
    cfg.transport
        .execute(HttpRequest {
            method: HttpMethod::Post,
            url: url.to_string(),
            headers,
            body: Some(payload.to_string()),
        })
        .map_err(|e| format!("http: {e}"))
}

fn post_json_checked(
    cfg: &HttpCtx<'_>,
    url: &str,
    payload: Value,
    ok_pred: fn(&Value) -> bool,
) -> Result<(), String> {
    let resp = post_json_raw(cfg, url, payload, Vec::new())?;
    let body: Value =
        serde_json::from_str(&resp.body).map_err(|e| format!("bad response json: {e}"))?;
    if ok_pred(&body) {
        Ok(())
    } else {
        Err(format!("channel rejected: {body}"))
    }
}

fn post_json_allow_text_or_empty(
    cfg: &HttpCtx<'_>,
    url: &str,
    payload: Value,
) -> Result<(), String> {
    let resp = post_json_raw(cfg, url, payload, Vec::new())?;
    let trimmed = resp.body.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("ok") {
        return Ok(());
    }
    if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
        if v.get("errcode").and_then(Value::as_i64).unwrap_or(0) != 0 {
            return Err(format!("channel rejected: {trimmed}"));
        }
    }
    Ok(())
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn hmac_sha256_b64(key: &str, message: &str) -> String {
    let mut mac = HmacSha256::new_from_slice(key.as_bytes()).expect("hmac key");
    mac.update(message.as_bytes());
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes())
}

pub fn hmac_sha256_hex(key: &str, message: &str) -> String {
    let mut mac = HmacSha256::new_from_slice(key.as_bytes()).expect("hmac key");
    mac.update(message.as_bytes());
    mac.finalize()
        .into_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn dingtalk_signed_url(webhook: &str, secret: &str, ts: u64) -> String {
    let sign = hmac_sha256_b64(secret, &format!("{ts}\n{secret}"));
    let sep = if webhook.contains('?') { '&' } else { '?' };
    format!("{webhook}{sep}timestamp={ts}&sign={}", urlencode(&sign))
}

fn wecom_token_cache_key(corpid: &str, secret: &str) -> String {
    format!("{corpid}:{}", crate::auth::sha256_hex(secret))
}

/// 过滤 CRLF 注入字符与保留头，构造安全出站请求头列表
fn sanitize_webhook_headers(raw: &Value) -> Vec<(String, String)> {
    let Some(obj) = raw.get("headers").and_then(Value::as_object) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(obj.len());
    for (k, v) in obj {
        let key = k.trim();
        if key.is_empty() || key.contains('\r') || key.contains('\n') {
            continue;
        }
        let lower = key.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "host" | "content-length" | "transfer-encoding" | "content-type"
        ) {
            continue;
        }
        let val = match v {
            Value::String(s) => s.as_str(),
            _ => continue,
        };
        if val.contains('\r') || val.contains('\n') {
            continue;
        }
        out.push((key.to_string(), val.to_string()));
    }
    out
}

fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

/// 轻量零依赖 Markdown -> 安全 HTML（先完整转义 HTML 特殊字符，再映射基础排版）
fn markdown_to_safe_html(title: &str, body: &str) -> String {
    let mut html = String::with_capacity(title.len() + body.len() + 128);
    html.push_str("<!doctype html><html><body style=\"font-family:sans-serif;line-height:1.6\">");
    if !title.is_empty() {
        html.push_str("<h3>");
        html.push_str(&escape_html(title));
        html.push_str("</h3>");
    }
    for line in body.lines() {
        let escaped = escape_html(line);
        // 简单行内 **bold** 与 `code`
        let formatted = format_inline_md(&escaped);
        if let Some(rest) = formatted.strip_prefix("### ") {
            html.push_str("<h4>");
            html.push_str(rest);
            html.push_str("</h4>");
        } else if let Some(rest) = formatted.strip_prefix("## ") {
            html.push_str("<h3>");
            html.push_str(rest);
            html.push_str("</h3>");
        } else if let Some(rest) = formatted.strip_prefix("# ") {
            html.push_str("<h2>");
            html.push_str(rest);
            html.push_str("</h2>");
        } else if let Some(rest) = formatted.strip_prefix("- ") {
            html.push_str("<div>&bull; ");
            html.push_str(rest);
            html.push_str("</div>");
        } else if formatted.is_empty() {
            html.push_str("<br>");
        } else {
            html.push_str("<p style=\"margin:4px 0\">");
            html.push_str(&formatted);
            html.push_str("</p>");
        }
    }
    html.push_str("</body></html>");
    html
}

fn format_inline_md(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find("**") {
        if let Some(end) = rest[pos + 2..].find("**") {
            out.push_str(&rest[..pos]);
            out.push_str("<strong>");
            out.push_str(&rest[pos + 2..pos + 2 + end]);
            out.push_str("</strong>");
            rest = &rest[pos + 2 + end + 2..];
            continue;
        }
        break;
    }
    out.push_str(rest);
    out
}

// ---------------------------------------------------------------------------
// 载荷组装（与网络发送分离，便于单测验证 Markdown 原生输出与纯文本优雅降级）
// ---------------------------------------------------------------------------

fn plain_text(msg: &OutMessage) -> String {
    format!("{}\n{}", msg.title, msg.body)
}

fn dingtalk_payload(msg: &OutMessage) -> Value {
    match msg.format {
        MessageFormat::Markdown => json!({
            "msgtype": "markdown",
            "markdown": {
                "title": msg.title,
                "text": format!("### {}\n{}", msg.title, msg.body),
            }
        }),
        MessageFormat::Text => json!({
            "msgtype": "text",
            "text": {"content": plain_text(msg)},
        }),
    }
}

fn wecom_bot_payload(msg: &OutMessage) -> Value {
    match msg.format {
        MessageFormat::Markdown => json!({
            "msgtype": "markdown",
            "markdown": {"content": format!("### {}\n{}", msg.title, msg.body)},
        }),
        MessageFormat::Text => json!({
            "msgtype": "text",
            "text": {"content": plain_text(msg)},
        }),
    }
}

fn feishu_payload(msg: &OutMessage) -> Value {
    match msg.format {
        MessageFormat::Markdown => json!({
            "msg_type": "interactive",
            "card": {
                "header": {
                    "title": {"tag": "plain_text", "content": msg.title},
                },
                "elements": [
                    {"tag": "markdown", "content": msg.body}
                ]
            }
        }),
        MessageFormat::Text => json!({
            "msg_type": "text",
            "content": {"text": plain_text(msg)},
        }),
    }
}

fn telegram_payload(raw: &Value, chat_id: &str, msg: &OutMessage) -> Value {
    let mut payload = match msg.format {
        MessageFormat::Markdown => json!({
            "chat_id": chat_id,
            "text": format!("*{}*\n{}", msg.title, msg.body),
            "parse_mode": "Markdown",
        }),
        MessageFormat::Text => json!({
            "chat_id": chat_id,
            "text": plain_text(msg),
        }),
    };
    if let Some(tid) = raw["message_thread_id"].as_i64() {
        payload["message_thread_id"] = json!(tid);
    }
    if let Some(silent) = raw["disable_notification"].as_bool() {
        if silent {
            payload["disable_notification"] = json!(true);
        }
    }
    payload
}

fn bark_payload(raw: &Value, key: &str, msg: &OutMessage) -> Value {
    let mut payload = json!({"device_key": key, "title": msg.title, "body": msg.body});
    for field in ["group", "sound", "level", "icon", "url"] {
        if let Some(v) = raw[field].as_str().filter(|s| !s.is_empty()) {
            payload[field] = json!(v);
        }
    }
    payload
}

fn ntfy_payload(raw: &Value, topic: &str, msg: &OutMessage) -> Value {
    let mut payload = match msg.format {
        MessageFormat::Markdown => json!({
            "topic": topic,
            "title": msg.title,
            "message": msg.body,
            "markdown": true,
        }),
        MessageFormat::Text => json!({
            "topic": topic,
            "title": msg.title,
            "message": msg.body,
        }),
    };
    if let Some(p) = raw.get("priority") {
        if let Some(n) = p.as_i64().filter(|n| (1..=5).contains(n)) {
            payload["priority"] = json!(n);
        } else if let Some(s) = p.as_str().filter(|s| !s.is_empty()) {
            if let Ok(n) = s.parse::<i64>() {
                if (1..=5).contains(&n) {
                    payload["priority"] = json!(n);
                }
            }
        }
    }
    if let Some(tags) = raw.get("tags") {
        if let Some(arr) = tags.as_array() {
            let list: Vec<String> = arr
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect();
            if !list.is_empty() {
                payload["tags"] = json!(list);
            }
        } else if let Some(s) = tags.as_str() {
            let list: Vec<String> = s
                .split(',')
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .map(str::to_string)
                .collect();
            if !list.is_empty() {
                payload["tags"] = json!(list);
            }
        }
    }
    payload
}

// ---------------------------------------------------------------------------
// 各渠道实现（13 种）
// ---------------------------------------------------------------------------

/// 钉钉群机器人：webhook + 可选加签（HMAC-SHA256）
fn dingtalk_bot(cfg: &HttpCtx<'_>, msg: &OutMessage) -> Result<(), String> {
    let webhook = s(cfg, "webhook")?;
    let url = match s(cfg, "secret") {
        Ok(secret) => dingtalk_signed_url(&webhook, &secret, cfg.now_ms),
        Err(_) => webhook,
    };
    post_json_checked(cfg, &url, dingtalk_payload(msg), |b| {
        b["errcode"].as_i64() == Some(0)
    })
}

/// 企微群机器人：完整 webhook 地址
fn wecom_bot(cfg: &HttpCtx<'_>, msg: &OutMessage) -> Result<(), String> {
    let webhook = s(cfg, "webhook")?;
    post_json_checked(cfg, &webhook, wecom_bot_payload(msg), |b| {
        b["errcode"].as_i64() == Some(0)
    })
}

/// 企微自建应用：corpid + secret + agentid，access_token 内存缓存（纯文本降级发送）
fn wecom_app(cfg: &HttpCtx<'_>, msg: &OutMessage) -> Result<(), String> {
    let corpid = s(cfg, "corpid")?;
    let secret = s(cfg, "secret")?;
    let agentid = cfg.raw["agentid"]
        .as_i64()
        .ok_or("missing config field: agentid")?;
    let touser = cfg.raw["touser"].as_str().unwrap_or("@all").to_string();

    let token = cfg
        .wecom_tokens
        .get_or_fetch(cfg.transport, &corpid, &secret, cfg.mono_now)?;
    post_json_checked(
        cfg,
        &format!("https://qyapi.weixin.qq.com/cgi-bin/message/send?access_token={token}"),
        json!({"touser": touser, "msgtype": "text", "agentid": agentid,
               "text": {"content": plain_text(msg)}}),
        |b| b["errcode"].as_i64() == Some(0),
    )
}

/// 飞书群机器人：webhook + 可选签名（Markdown 走 interactive 卡片）
fn feishu_bot(cfg: &HttpCtx<'_>, msg: &OutMessage) -> Result<(), String> {
    let webhook = s(cfg, "webhook")?;
    let mut payload = feishu_payload(msg);
    if let Ok(secret) = s(cfg, "secret") {
        let ts = cfg.now_ms / 1000;
        let sign = hmac_sha256_b64(&format!("{ts}\n{secret}"), "");
        payload["timestamp"] = json!(ts);
        payload["sign"] = json!(sign);
    }
    post_json_checked(cfg, &webhook, payload, |b| {
        b["code"].as_i64().is_some_and(|c| c == 0) || b["StatusCode"].as_i64() == Some(0)
    })
}

/// Telegram Bot：bot_token + chat_id
fn telegram(cfg: &HttpCtx<'_>, msg: &OutMessage) -> Result<(), String> {
    let bot_token = s(cfg, "bot_token")?;
    let chat_id = s(cfg, "chat_id")?;
    post_json_checked(
        cfg,
        &format!("https://api.telegram.org/bot{bot_token}/sendMessage"),
        telegram_payload(cfg.raw, &chat_id, msg),
        |b| b["ok"].as_bool() == Some(true),
    )
}

/// Bark（iOS 推送）：纯文本协议（Markdown 直接降级可读文本，支持可选 group/sound/level/icon/url）
fn bark(cfg: &HttpCtx<'_>, msg: &OutMessage) -> Result<(), String> {
    let server = cfg.raw["server"]
        .as_str()
        .unwrap_or("https://api.day.app")
        .trim_end_matches('/')
        .to_string();
    let key = s(cfg, "key")?;
    post_json_checked(
        cfg,
        &format!("{server}/push"),
        bark_payload(cfg.raw, &key, msg),
        |b| b["code"].as_i64() == Some(200),
    )
}

/// ntfy：server（默认官方）+ 主题名（支持 markdown: true、可选 token/priority/tags）
fn ntfy(cfg: &HttpCtx<'_>, msg: &OutMessage) -> Result<(), String> {
    let server = cfg.raw["server"]
        .as_str()
        .unwrap_or("https://ntfy.sh")
        .trim_end_matches('/')
        .to_string();
    let topic = s(cfg, "topic")?;
    let mut extra_headers = Vec::new();
    if let Ok(token) = s(cfg, "token") {
        extra_headers.push(("Authorization".to_string(), format!("Bearer {token}")));
    }
    let resp = post_json_raw(cfg, &server, ntfy_payload(cfg.raw, &topic, msg), extra_headers)?;
    let body: Value =
        serde_json::from_str(&resp.body).map_err(|e| format!("bad response json: {e}"))?;
    if body["id"].is_string() {
        Ok(())
    } else {
        Err(format!("channel rejected: {body}"))
    }
}

/// 通用 webhook：POST JSON 到任意 URL，支持自定义 headers 与可选 HMAC-SHA256 签名
fn webhook_channel(cfg: &HttpCtx<'_>, msg: &OutMessage) -> Result<(), String> {
    let url = s(cfg, "url")?;
    let payload_str = json!({
        "title": msg.title,
        "body": msg.body,
        "format": msg.format.as_str(),
        "timestamp": cfg.now_ms / 1000,
    })
    .to_string();
    let mut headers = Vec::new();
    headers.push(("Content-Type".to_string(), "application/json".to_string()));
    headers.extend(sanitize_webhook_headers(cfg.raw));
    if let Ok(secret) = s(cfg, "secret") {
        let sig = hmac_sha256_hex(&secret, &payload_str);
        headers.push(("X-Hummingbird-Signature".to_string(), format!("sha256={sig}")));
    }
    cfg.transport
        .execute(HttpRequest {
            method: HttpMethod::Post,
            url,
            headers,
            body: Some(payload_str),
        })
        .map_err(|e| format!("http: {e}"))?;
    Ok(())
}

/// Discord Webhook（支持 Markdown；204 No Content 视为成功）
fn discord(cfg: &HttpCtx<'_>, msg: &OutMessage) -> Result<(), String> {
    let webhook = s(cfg, "webhook")?;
    let content = match msg.format {
        MessageFormat::Markdown => format!("**{}**\n{}", msg.title, msg.body),
        MessageFormat::Text => plain_text(msg),
    };
    post_json_allow_text_or_empty(cfg, &webhook, json!({"content": content}))
}

/// Slack Incoming Webhook（返回纯文本 "ok" 视为成功）
fn slack(cfg: &HttpCtx<'_>, msg: &OutMessage) -> Result<(), String> {
    let webhook = s(cfg, "webhook")?;
    let text = match msg.format {
        MessageFormat::Markdown => format!("*{}*\n{}", msg.title, msg.body),
        MessageFormat::Text => plain_text(msg),
    };
    post_json_allow_text_or_empty(cfg, &webhook, json!({"text": text}))
}

/// PushPlus 推送加：token + 可选 topic/channel
fn pushplus(cfg: &HttpCtx<'_>, msg: &OutMessage) -> Result<(), String> {
    let token = s(cfg, "token")?;
    let endpoint = cfg.raw["endpoint"]
        .as_str()
        .filter(|v| !v.is_empty())
        .unwrap_or("https://www.pushplus.plus/send");
    let mut payload = json!({
        "token": token,
        "title": msg.title,
        "content": msg.body,
        "template": if msg.format == MessageFormat::Markdown { "markdown" } else { "txt" },
    });
    if let Some(topic) = cfg.raw["topic"].as_str().filter(|v| !v.is_empty()) {
        payload["topic"] = json!(topic);
    }
    if let Some(ch) = cfg.raw["channel"].as_str().filter(|v| !v.is_empty()) {
        payload["channel"] = json!(ch);
    }
    post_json_checked(cfg, endpoint, payload, |b| b["code"].as_i64() == Some(200))
}

/// ServerChan（Server 酱）：sendkey，desp 原生支持 Markdown
fn serverchan(cfg: &HttpCtx<'_>, msg: &OutMessage) -> Result<(), String> {
    let sendkey = s(cfg, "sendkey")?;
    let url = format!("https://sctapi.ftqq.com/{sendkey}.send");
    post_json_checked(
        cfg,
        &url,
        json!({"title": msg.title, "desp": msg.body}),
        |b| b["code"].as_i64() == Some(0),
    )
}

/// 独立 SMTP 邮件构建（与网络投递分离，便于离线校验 MIME 头、多收件人与 HTML 转义）
fn build_email(config: &Value, msg: &OutMessage) -> Result<Message, String> {
    let from_raw = cfg_str(config, "from")?;
    let to_raw = cfg_str(config, "to")?;
    let from_addr = from_raw
        .parse()
        .map_err(|e| format!("invalid smtp from address: {e}"))?;
    let mut builder = Message::builder().from(from_addr).subject(&msg.title);
    let mut recipient_count = 0usize;
    for part in to_raw.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let to_addr = part
            .parse()
            .map_err(|e| format!("invalid smtp to address '{part}': {e}"))?;
        builder = builder.to(to_addr);
        recipient_count += 1;
    }
    if recipient_count == 0 {
        return Err("missing config field: to".into());
    }
    if msg.format == MessageFormat::Markdown {
        let html = markdown_to_safe_html(&msg.title, &msg.body);
        builder
            .multipart(MultiPart::alternative_plain_html(msg.body.clone(), html))
            .map_err(|e| format!("build email failed: {e}"))
    } else {
        builder
            .header(ContentType::TEXT_PLAIN)
            .body(msg.body.clone())
            .map_err(|e| format!("build email failed: {e}"))
    }
}

/// SMTP / Email（纯同步 lettre + rustls；不依赖 tokio/async）
fn smtp_channel(config: &Value, msg: &OutMessage, timeout_ms: u64) -> Result<(), String> {
    let host = cfg_str(config, "host")?;
    let email = build_email(config, msg)?;
    let tls_mode = config["tls"].as_str().unwrap_or("starttls");
    let default_port = match tls_mode {
        "smtps" => 465u16,
        "none" => 25u16,
        _ => 587u16,
    };
    let port = config["port"]
        .as_u64()
        .map(|p| p.min(u16::MAX as u64) as u16)
        .unwrap_or(default_port);

    let mut transport_builder = match tls_mode {
        "starttls" => SmtpTransport::starttls_relay(&host)
            .map_err(|e| format!("smtp starttls init failed: {e}"))?,
        "smtps" => SmtpTransport::relay(&host)
            .map_err(|e| format!("smtp smtps init failed: {e}"))?,
        "none" => SmtpTransport::builder_dangerous(&host),
        other => return Err(format!("invalid smtp tls mode: {other}")),
    }
    .port(port)
    .timeout(Some(Duration::from_millis(timeout_ms)));

    if let Some(username) = config["username"].as_str().filter(|v| !v.is_empty()) {
        let password = config["password"].as_str().unwrap_or_default();
        transport_builder =
            transport_builder.credentials(Credentials::new(username.to_string(), password.to_string()));
    }

    let mailer = transport_builder.build();
    mailer.send(&email).map_err(|e| format!("smtp send failed: {e}"))?;
    Ok(())
}

// ---------------------------------------------------------------------------

/// 极简百分号编码（只编码签名/路径等安全字符集之外的）
fn urlencode(input: &str) -> String {
    let mut out = String::new();
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urlencode_covers_non_alnum() {
        assert_eq!(urlencode("ab-_~."), "ab-_~.");
        assert_eq!(urlencode("+/="), "%2B%2F%3D");
    }

    #[test]
    fn unknown_type_fails_fast() {
        let r = send("nope", &json!({}), &OutMessage::text("t", "b"));
        assert!(!r.ok);
        assert!(r.error.unwrap().contains("unknown channel type"));
    }

    #[test]
    fn missing_config_field_reported_for_http_and_smtp() {
        let r = send("telegram", &json!({}), &OutMessage::text("t", "b"));
        assert!(r.error.unwrap().contains("missing config field"));

        let s_err = send("smtp", &json!({"host": "smtp.example.com"}), &OutMessage::text("t", "b"));
        assert!(!s_err.ok);
        assert!(s_err.error.unwrap().contains("missing config field: from"));

        let p_err = send("pushplus", &json!({}), &OutMessage::text("t", "b"));
        assert!(p_err.error.unwrap().contains("missing config field: token"));

        let sc_err = send("serverchan", &json!({}), &OutMessage::text("t", "b"));
        assert!(sc_err.error.unwrap().contains("missing config field: sendkey"));
    }

    #[test]
    fn hmac_b64_known_vector() {
        let out = hmac_sha256_b64("key", "msg");
        assert_eq!(out.len(), 44);
    }

    #[test]
    fn mask_and_restore_all_thirteen_channel_types() {
        let cases = [
            ("dingtalk_bot", json!({"webhook": "https://oapi.dingtalk.com/robot/send?access_token=tok1", "secret": "SEC1"})),
            ("wecom_bot", json!({"webhook": "https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=k1"})),
            ("wecom_app", json!({"corpid": "ww1", "secret": "sec-app", "agentid": "100"})),
            ("feishu_bot", json!({"webhook": "https://open.feishu.cn/open-apis/bot/v2/hook/abc?k=1", "secret": "fs-sec"})),
            ("telegram", json!({"bot_token": "123:ABC", "chat_id": "99", "proxy": "http://u:p@127.0.0.1:7890"})),
            ("bark", json!({"key": "dev-key", "server": "https://api.day.app"})),
            ("ntfy", json!({"topic": "alerts", "server": "https://ntfy.sh", "token": "ntfy-tok"})),
            ("webhook", json!({"url": "https://example.com/hook?token=xyz", "secret": "wh-sec", "headers": {"Authorization": "Bearer abc", "X-Env": "prod"}, "proxy": "socks5://alice:p@ss@127.0.0.1:7891/path"})),
            ("discord", json!({"webhook": "https://discord.com/api/webhooks/12345/secret_tok?thread_id=9"})),
            ("slack", json!({"webhook": "https://hooks.slack.com/services/T1/B1/SECRET1"})),
            ("pushplus", json!({"token": "pp-tok-123"})),
            ("serverchan", json!({"sendkey": "SCT123456"})),
            ("smtp", json!({"host": "smtp.example.com", "port": 587, "username": "u@example.com", "password": "pw!", "from": "u@example.com", "to": "ops@example.com", "tls": "starttls"})),
        ];
        assert_eq!(cases.len(), CHANNEL_TYPES.len());
        for (ctype, orig) in cases {
            let spec = find_spec(ctype).expect("spec exists");
            let masked = mask_config(ctype, &orig);
            for k in spec.secret_keys {
                assert_eq!(masked[*k], "***", "{ctype}.{k} should be masked");
            }
            for k in spec.url_query_keys {
                let s = masked[*k].as_str().unwrap();
                if orig[*k].as_str().unwrap().contains('?') {
                    assert!(s.ends_with("?***"), "{ctype}.{k} should mask query: {s}");
                }
                if spec.mask_final_path_segment {
                    assert!(
                        s.contains("/***") && !s.contains("secret_tok") && !s.contains("SECRET1"),
                        "{ctype}.{k} should mask path token: {s}"
                    );
                }
            }
            if orig.get("proxy").is_some() {
                let p = masked["proxy"].as_str().unwrap();
                assert!(p.contains("://***@"), "{ctype}.proxy should mask userinfo: {p}");
                assert!(!p.contains("alice") && !p.contains("u:p"));
            }
            let restored = restore_masked_config(ctype, &masked, &orig);
            assert_eq!(restored, orig, "{ctype} round-trip restore failed");
        }
    }

    #[test]
    fn feishu_webhook_path_token_is_masked_and_restored() {
        // 飞书机器人凭据在 webhook 末段路径（/hook/<token>），无查询串时也必须打码
        let orig = json!({"webhook": "https://open.feishu.cn/open-apis/bot/v2/hook/0cbf7cb7-ebfc", "secret": "fs-sec"});
        let masked = mask_config("feishu_bot", &orig);
        assert_eq!(masked["webhook"], "https://open.feishu.cn/open-apis/bot/v2/hook/***");
        assert_eq!(masked["secret"], "***");
        assert_eq!(restore_masked_config("feishu_bot", &masked, &orig), orig);

        // 带查询串：末段令牌与查询串同时打码，还原后回到原值
        let orig_q = json!({"webhook": "https://open.feishu.cn/open-apis/bot/v2/hook/abc?k=1"});
        let masked_q = mask_config("feishu_bot", &orig_q);
        assert_eq!(masked_q["webhook"], "https://open.feishu.cn/open-apis/bot/v2/hook/***?***");
        assert_eq!(restore_masked_config("feishu_bot", &masked_q, &orig_q), orig_q);
    }

    #[test]
    fn webhook_url_and_proxy_base_change_do_not_restore_old_values() {
        let old = json!({
            "webhook": "https://old.example/hook?key=abc",
            "proxy": "http://alice:s3cr3t@127.0.0.1:7890",
        });
        let edited = json!({
            "webhook": "https://new.example/hook?***",
            "proxy": "http://***@10.0.0.2:7890",
        });
        let out = restore_masked_config("feishu_bot", &edited, &old);
        assert_eq!(out["webhook"], "https://new.example/hook?***");
        assert_eq!(out["proxy"], "http://***@10.0.0.2:7890");

        let old_dc = json!({"webhook": "https://discord.com/api/webhooks/111/orig_tok"});
        let edited_dc = json!({"webhook": "https://discord.com/api/webhooks/222/***"});
        let out_dc = restore_masked_config("discord", &edited_dc, &old_dc);
        assert_eq!(out_dc["webhook"], "https://discord.com/api/webhooks/222/***");
    }

    #[test]
    fn markdown_payloads_and_plain_text_degradation() {
        let md = OutMessage {
            title: "磁盘告警".into(),
            body: "**Usage** 95%".into(),
            format: MessageFormat::Markdown,
        };
        assert_eq!(dingtalk_payload(&md)["msgtype"], "markdown");
        assert_eq!(wecom_bot_payload(&md)["msgtype"], "markdown");
        assert_eq!(feishu_payload(&md)["msg_type"], "interactive");
        assert_eq!(telegram_payload(&json!({}), "1", &md)["parse_mode"], "Markdown");
        assert_eq!(ntfy_payload(&json!({}), "ops", &md)["markdown"], true);

        let txt = OutMessage::text("磁盘告警", "Usage 95%");
        assert_eq!(dingtalk_payload(&txt)["msgtype"], "text");
        assert_eq!(wecom_bot_payload(&txt)["msgtype"], "text");
        assert_eq!(feishu_payload(&txt)["msg_type"], "text");
        assert!(telegram_payload(&json!({}), "1", &txt).get("parse_mode").is_none());
        assert!(ntfy_payload(&json!({}), "ops", &txt).get("markdown").is_none());
    }

    #[test]
    fn wecom_cache_key_dingtalk_sep_optional_fields_and_smtp_html() {
        assert_ne!(
            wecom_token_cache_key("ww1", "secA"),
            wecom_token_cache_key("ww1", "secB")
        );
        let u1 = dingtalk_signed_url("https://oapi.dingtalk.com/robot/send?access_token=abc", "S", 123);
        assert!(u1.contains("?access_token=abc&timestamp=123&sign="));
        let u2 = dingtalk_signed_url("https://mock.local/ding", "S", 123);
        assert!(u2.contains("/ding?timestamp=123&sign="));

        // 缺省不注入额外字段
        let txt = OutMessage::text("T", "B");
        let bark_def = bark_payload(&json!({}), "k", &txt);
        assert!(bark_def.get("group").is_none() && bark_def.get("sound").is_none());
        let bark_opt = bark_payload(
            &json!({"group": "ops", "sound": "alarm", "level": "critical", "icon": "https://x/i.png", "url": "https://x"}),
            "k",
            &txt,
        );
        assert_eq!(bark_opt["group"], "ops");
        assert_eq!(bark_opt["level"], "critical");

        let ntfy_opt = ntfy_payload(&json!({"priority": 5, "tags": "warning,disk"}), "ops", &txt);
        assert_eq!(ntfy_opt["priority"], 5);
        assert_eq!(ntfy_opt["tags"], json!(["warning", "disk"]));

        let tg_opt = telegram_payload(
            &json!({"message_thread_id": 42, "disable_notification": true}),
            "100",
            &txt,
        );
        assert_eq!(tg_opt["message_thread_id"], 42);
        assert_eq!(tg_opt["disable_notification"], true);

        let html = markdown_to_safe_html("标题<1>", "**粗体**\n<script>alert(1)</script>");
        assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
        assert!(!html.contains("<script>"));
        assert!(html.contains("<strong>粗体</strong>"));
    }

    #[test]
    fn webhook_headers_signing_and_ntfy_token_mask_restore() {
        let sig = hmac_sha256_hex("key", "msg");
        assert_eq!(sig.len(), 64);

        let cfg = json!({
            "url": "https://example.com/hook",
            "secret": "wh-sec",
            "headers": {
                "Authorization": "Bearer abc",
                "X-Api-Key": "k99",
                "X-Env": "prod",
                "Host": "evil.local",
                "X-Bad": "a\r\nb"
            }
        });
        let sanitized = sanitize_webhook_headers(&cfg);
        assert!(sanitized.iter().any(|(k, v)| k == "X-Env" && v == "prod"));
        assert!(!sanitized.iter().any(|(k, _)| k == "Host" || k == "X-Bad"));

        let masked = mask_config("webhook", &cfg);
        assert_eq!(masked["secret"], "***");
        assert_eq!(masked["headers"]["Authorization"], "***");
        assert_eq!(masked["headers"]["X-Api-Key"], "***");
        assert_eq!(masked["headers"]["X-Env"], "prod");
        let restored = restore_masked_config("webhook", &masked, &cfg);
        assert_eq!(restored, cfg);

        let ntfy_cfg = json!({"topic": "ops", "token": "tk_123"});
        let ntfy_masked = mask_config("ntfy", &ntfy_cfg);
        assert_eq!(ntfy_masked["token"], "***");
        assert_eq!(restore_masked_config("ntfy", &ntfy_masked, &ntfy_cfg), ntfy_cfg);
    }

    #[test]
    fn plain_urls_and_proxies_untouched_and_missing_secret_removed() {
        let cfg = json!({
            "url": "http://127.0.0.1:18981/hook",
            "proxy": "http://127.0.0.1:7890",
        });
        assert_eq!(mask_config("webhook", &cfg), cfg);

        let restored = restore_masked_config("feishu_bot", &json!({"secret": "***"}), &json!({}));
        assert!(restored.get("secret").is_none());
    }

    struct RecordingTransport {
        requests: Mutex<Vec<HttpRequest>>,
        responses: Mutex<VecDeque<Result<HttpResponse, String>>>,
    }

    impl RecordingTransport {
        fn new(responses: Vec<Result<HttpResponse, String>>) -> Self {
            Self {
                requests: Mutex::new(Vec::new()),
                responses: Mutex::new(responses.into()),
            }
        }

        fn ok_json(body: &str) -> Result<HttpResponse, String> {
            Ok(HttpResponse {
                status: 200,
                body: body.to_string(),
            })
        }

        fn recorded(&self) -> Vec<HttpRequest> {
            self.requests.lock().unwrap().clone()
        }
    }

    impl HttpTransport for RecordingTransport {
        fn execute(&self, req: HttpRequest) -> Result<HttpResponse, String> {
            self.requests.lock().unwrap().push(req);
            self.responses
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| Err("no scripted response".into()))
        }
    }

    fn run_http(
        channel_type: &str,
        config: &Value,
        msg: &OutMessage,
        transport: &RecordingTransport,
        tokens: &WecomTokenCache,
        mono_now: Instant,
    ) -> Result<(), String> {
        let spec = find_spec(channel_type).expect("channel spec exists");
        let ChannelDispatch::Http(handler) = spec.dispatch else {
            panic!("{channel_type} is not an HTTP channel");
        };
        let ctx = HttpCtx {
            raw: config,
            transport,
            wecom_tokens: tokens,
            now_ms: 1_700_000_000_123,
            mono_now,
        };
        handler(&ctx, msg)
    }

    #[test]
    fn channel_specs_match_channel_types_one_to_one() {
        let spec_names: Vec<&str> = CHANNEL_SPECS.iter().map(|s| s.name).collect();
        assert_eq!(spec_names, CHANNEL_TYPES);
    }

    #[test]
    fn bounded_agent_cache_caps_at_sixteen_and_evicts_oldest() {
        let mut cache = BoundedAgentCache::new(MAX_AGENT_CACHE);
        for i in 0..20 {
            let key = format!("http://127.0.0.1:{}|10000", 8000 + i);
            cache.get_or_insert(key.clone(), || build_agent(&None, 10_000)).unwrap();
            assert!(cache.len() <= MAX_AGENT_CACHE);
            if i == 15 {
                // 触达最老项 0，使 LRU 淘汰目标变为 1
                let k0 = "http://127.0.0.1:8000|10000".to_string();
                cache.get_or_insert(k0, || build_agent(&None, 10_000)).unwrap();
            }
        }
        assert_eq!(cache.len(), MAX_AGENT_CACHE);
        assert!(cache.contains("http://127.0.0.1:8000|10000"));
        assert!(!cache.contains("http://127.0.0.1:8001|10000"));
        assert!(!cache.contains("http://127.0.0.1:8004|10000"));
        assert!(cache.contains("http://127.0.0.1:8019|10000"));
    }

    #[test]
    fn offline_all_twelve_http_channels_wire_protocol_and_predicates() {
        let md = OutMessage {
            title: "磁盘告警".into(),
            body: "**Usage** 95%".into(),
            format: MessageFormat::Markdown,
        };
        let tokens = WecomTokenCache::default();
        let t0 = Instant::now();

        // 1) dingtalk_bot（加签无 ? URL 与错误码拒绝）
        let tr = RecordingTransport::new(vec![
            RecordingTransport::ok_json(r#"{"errcode":0}"#),
            RecordingTransport::ok_json(r#"{"errcode":310000,"errmsg":"sign error"}"#),
        ]);
        let ding_cfg = json!({"webhook": "https://mock.local/ding", "secret": "SEC"});
        run_http("dingtalk_bot", &ding_cfg, &md, &tr, &tokens, t0).unwrap();
        assert!(run_http("dingtalk_bot", &ding_cfg, &md, &tr, &tokens, t0).is_err());
        assert!(tr.recorded()[0].url.contains("?timestamp=1700000000123&sign="));

        // 2) wecom_bot
        let tr = RecordingTransport::new(vec![RecordingTransport::ok_json(r#"{"errcode":0}"#)]);
        run_http("wecom_bot", &json!({"webhook": "https://mock.local/wb"}), &md, &tr, &tokens, t0).unwrap();
        assert!(tr.recorded()[0].body.as_deref().unwrap().contains("\"markdown\""));

        // 3) wecom_app（独立验证在下个测试，此处覆盖完整发送路径）
        let tr = RecordingTransport::new(vec![
            RecordingTransport::ok_json(r#"{"access_token":"tok1","expires_in":7200}"#),
            RecordingTransport::ok_json(r#"{"errcode":0}"#),
        ]);
        run_http(
            "wecom_app",
            &json!({"corpid": "ww1", "secret": "s1", "agentid": 1001}),
            &md,
            &tr,
            &tokens,
            t0,
        )
        .unwrap();
        let recs = tr.recorded();
        assert!(recs[0].url.contains("corpsecret=s1"));
        assert!(recs[1].url.contains("access_token=tok1"));

        // 4) feishu_bot（含签名 + StatusCode == 0）
        let tr = RecordingTransport::new(vec![RecordingTransport::ok_json(r#"{"StatusCode":0}"#)]);
        run_http(
            "feishu_bot",
            &json!({"webhook": "https://mock.local/fs", "secret": "fssec"}),
            &md,
            &tr,
            &tokens,
            t0,
        )
        .unwrap();
        let fs_body: Value = serde_json::from_str(tr.recorded()[0].body.as_deref().unwrap()).unwrap();
        assert_eq!(fs_body["msg_type"], "interactive");
        assert_eq!(fs_body["timestamp"], 1_700_000_000);
        assert!(fs_body["sign"].is_string());

        // 5) telegram
        let tr = RecordingTransport::new(vec![
            RecordingTransport::ok_json(r#"{"ok":true}"#),
            RecordingTransport::ok_json(r#"{"ok":false}"#),
        ]);
        let tg_cfg = json!({"bot_token": "BT", "chat_id": "99", "message_thread_id": 7, "disable_notification": true});
        run_http("telegram", &tg_cfg, &md, &tr, &tokens, t0).unwrap();
        assert!(run_http("telegram", &tg_cfg, &md, &tr, &tokens, t0).is_err());
        assert_eq!(tr.recorded()[0].url, "https://api.telegram.org/botBT/sendMessage");

        // 6) bark
        let tr = RecordingTransport::new(vec![
            RecordingTransport::ok_json(r#"{"code":200}"#),
            RecordingTransport::ok_json(r#"{"code":400}"#),
        ]);
        let bark_cfg = json!({"server": "https://bark.local/", "key": "K1", "group": "ops"});
        run_http("bark", &bark_cfg, &md, &tr, &tokens, t0).unwrap();
        assert!(run_http("bark", &bark_cfg, &md, &tr, &tokens, t0).is_err());
        assert_eq!(tr.recorded()[0].url, "https://bark.local/push");

        // 7) ntfy
        let tr = RecordingTransport::new(vec![
            RecordingTransport::ok_json(r#"{"id":"msg1"}"#),
            RecordingTransport::ok_json(r#"{"error":"denied"}"#),
        ]);
        let ntfy_cfg = json!({"server": "https://ntfy.local/", "topic": "ops", "token": "nt-tok"});
        run_http("ntfy", &ntfy_cfg, &md, &tr, &tokens, t0).unwrap();
        assert!(run_http("ntfy", &ntfy_cfg, &md, &tr, &tokens, t0).is_err());
        assert!(tr.recorded()[0]
            .headers
            .iter()
            .any(|(k, v)| k == "Authorization" && v == "Bearer nt-tok"));

        // 8) webhook（自定义头、CRLF/Host 过滤、精确 HMAC 验签）
        let tr = RecordingTransport::new(vec![RecordingTransport::ok_json("ok")]);
        let wh_cfg = json!({
            "url": "https://hook.local/ev",
            "secret": "wh-sec",
            "headers": {"X-Env": "prod", "Host": "bad.local", "X-Bad": "a\r\nb"}
        });
        run_http("webhook", &wh_cfg, &md, &tr, &tokens, t0).unwrap();
        let wh_req = &tr.recorded()[0];
        let wh_body = wh_req.body.as_deref().unwrap();
        let expect_sig = format!("sha256={}", hmac_sha256_hex("wh-sec", wh_body));
        assert!(wh_req.headers.iter().any(|(k, v)| k == "X-Env" && v == "prod"));
        assert!(!wh_req.headers.iter().any(|(k, _)| k == "Host" || k == "X-Bad"));
        assert!(wh_req
            .headers
            .iter()
            .any(|(k, v)| k == "X-Hummingbird-Signature" && v == &expect_sig));

        // 9) discord（204 空响应成功）
        let tr = RecordingTransport::new(vec![Ok(HttpResponse { status: 204, body: String::new() })]);
        run_http("discord", &json!({"webhook": "https://dc.local/w"}), &md, &tr, &tokens, t0).unwrap();

        // 10) slack（"ok" 纯文本成功，errcode 非 0 失败）
        let tr = RecordingTransport::new(vec![
            Ok(HttpResponse { status: 200, body: "ok".into() }),
            RecordingTransport::ok_json(r#"{"errcode":1}"#),
        ]);
        let slack_cfg = json!({"webhook": "https://sl.local/w"});
        run_http("slack", &slack_cfg, &md, &tr, &tokens, t0).unwrap();
        assert!(run_http("slack", &slack_cfg, &md, &tr, &tokens, t0).is_err());

        // 11) pushplus
        let tr = RecordingTransport::new(vec![RecordingTransport::ok_json(r#"{"code":200}"#)]);
        run_http(
            "pushplus",
            &json!({"token": "pp1", "topic": "g1", "channel": "wechat"}),
            &md,
            &tr,
            &tokens,
            t0,
        )
        .unwrap();
        let pp_body: Value = serde_json::from_str(tr.recorded()[0].body.as_deref().unwrap()).unwrap();
        assert_eq!(pp_body["template"], "markdown");
        assert_eq!(pp_body["topic"], "g1");

        // 12) serverchan
        let tr = RecordingTransport::new(vec![RecordingTransport::ok_json(r#"{"code":0}"#)]);
        run_http("serverchan", &json!({"sendkey": "SCT99"}), &md, &tr, &tokens, t0).unwrap();
        assert_eq!(tr.recorded()[0].url, "https://sctapi.ftqq.com/SCT99.send");
    }

    #[test]
    fn wecom_token_cache_isolates_reuses_and_refreshes_on_expiry() {
        let cache = WecomTokenCache::default();
        let tr = RecordingTransport::new(vec![
            RecordingTransport::ok_json(r#"{"access_token":"tA1","expires_in":600}"#),
            RecordingTransport::ok_json(r#"{"access_token":"tB1","expires_in":600}"#),
            RecordingTransport::ok_json(r#"{"access_token":"tA2","expires_in":600}"#),
        ]);
        let t0 = Instant::now();
        // 同企业不同 secret 隔离
        assert_eq!(cache.get_or_fetch(&tr, "ww", "secA", t0).unwrap(), "tA1");
        assert_eq!(cache.get_or_fetch(&tr, "ww", "secB", t0).unwrap(), "tB1");
        // TTL 内命中缓存（600 - 300 = 300s），不触发新请求
        assert_eq!(
            cache
                .get_or_fetch(&tr, "ww", "secA", t0 + Duration::from_secs(299))
                .unwrap(),
            "tA1"
        );
        assert_eq!(tr.recorded().len(), 2);
        // 到期后自动刷新
        assert_eq!(
            cache
                .get_or_fetch(&tr, "ww", "secA", t0 + Duration::from_secs(300))
                .unwrap(),
            "tA2"
        );
        assert_eq!(tr.recorded().len(), 3);
        assert!(tr.recorded()[0].url.contains("corpsecret=secA"));
        assert!(tr.recorded()[1].url.contains("corpsecret=secB"));
    }

    #[test]
    fn smtp_build_email_formats_plain_and_escaped_markdown_multipart() {
        let cfg = json!({
            "from": "bot@example.com",
            "to": "a@example.com, b@example.com",
        });
        let plain = OutMessage::text("Plain", "hello world");
        let plain_raw = String::from_utf8(build_email(&cfg, &plain).unwrap().formatted()).unwrap();
        assert!(plain_raw.contains("Content-Type: text/plain"));
        assert!(plain_raw.contains("a@example.com"));
        assert!(plain_raw.contains("b@example.com"));
        assert!(plain_raw.contains("hello world"));

        let md = OutMessage {
            title: "Alert <1>".into(),
            body: "**High**\n<script>alert(1)</script>".into(),
            format: MessageFormat::Markdown,
        };
        let md_raw = String::from_utf8(build_email(&cfg, &md).unwrap().formatted()).unwrap();
        assert!(md_raw.contains("multipart/alternative"));
        assert!(md_raw.contains("text/plain"));
        let (_, html_part) = md_raw
            .split_once("Content-Type: text/html")
            .expect("html alternative part exists");
        assert!(!html_part.contains("<script>"));
        assert!(html_part.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));

        let bad_to = json!({"from": "bot@example.com", "to": " , "});
        assert!(build_email(&bad_to, &plain)
            .unwrap_err()
            .contains("missing config field: to"));
    }
}
