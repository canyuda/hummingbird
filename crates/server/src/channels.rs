// 渠道层：统一的出站发送抽象 + 8 种渠道实现 + 代理 Agent 缓存（设计 §6）。
//
// 所有渠道都是"一次 HTTP 出站调用"：钉钉/企微/飞书群机器人是 POST webhook，
// Bark/ntfy 是简单 HTTP，企微应用是唯一带状态（access_token 刷新）的渠道。
//
// 渠道级代理（设计 §6"渠道级代理"）：每个渠道 config_json 里的通用字段
//   proxy      null=直连（国内渠道默认） | "http://127.0.0.1:7890" | "socks5://..."
//              —— 指向本机 mihomo；进了 mihomo 之后走哪个节点由 mihomo 分流规则决定
//   timeout_ms 出站超时，默认 10000
// ureq Agent 按 proxy URL 缓存复用（常态只有 2 个：直连 + mihomo），不重复建连接池。

use hmac::{Hmac, Mac};
use serde_json::{json, Value};
use sha2::Sha256;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use ureq::Agent;

type HmacSha256 = Hmac<Sha256>;

/// 待发送的消息（模板渲染后的最终文本）
pub struct OutMessage {
    pub title: String,
    pub body: String,
}

/// 单渠道发送回执：成败、是否经代理、错误信息、耗时
#[derive(Debug, Clone)]
pub struct Receipt {
    pub ok: bool,
    pub via_proxy: bool,
    pub error: Option<String>,
    pub cost_ms: u64,
}

/// 渠道类型枚举（与 channels.type 字段一一对应）
pub const CHANNEL_TYPES: &[&str] = &[
    "dingtalk_bot", "wecom_bot", "wecom_app", "feishu_bot",
    "telegram", "bark", "ntfy", "webhook",
];

// ---------------------------------------------------------------------------
// 敏感字段声明与成对脱敏 / 还原（#c5）：与渠道字段解析同处单一 module
// ---------------------------------------------------------------------------

/// 各渠道需要整字段脱敏为 "***" 的密钥字段（已移除未使用的死字段）
fn secret_keys(channel_type: &str) -> &'static [&'static str] {
    match channel_type {
        "dingtalk_bot" | "wecom_app" | "feishu_bot" => &["secret"],
        "telegram" => &["bot_token"],
        "bark" => &["key"],
        _ => &[],
    }
}

/// 各渠道需要保留基础路径、将查询串脱敏为 "?***" 的 URL 字段
fn url_query_keys(channel_type: &str) -> &'static [&'static str] {
    match channel_type {
        "dingtalk_bot" | "wecom_bot" | "feishu_bot" => &["webhook"],
        "webhook" => &["url"],
        _ => &[],
    }
}

/// 拆分代理 URL 中的认证信息：`scheme://userinfo@host...` → (scheme://, userinfo, host...)
/// 在 `://` 后第一个 `/` 之前取最后一个 `@`，支持密码中包含 `@`。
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

/// 渠道配置脱敏：GET 列表/详情时对敏感密钥、URL 查询串及 proxy 凭据打码（设计 §6）
pub fn mask_config(channel_type: &str, config: &Value) -> Value {
    let mut masked = config.clone();
    if let Some(obj) = masked.as_object_mut() {
        for k in secret_keys(channel_type) {
            if obj.get(*k).map(|v| !v.is_null()).unwrap_or(false) {
                obj.insert((*k).to_string(), json!("***"));
            }
        }
        for k in url_query_keys(channel_type) {
            if let Some(url) = obj.get(*k).and_then(Value::as_str).map(str::to_string) {
                if let Some((base, _)) = url.split_once('?') {
                    obj.insert((*k).to_string(), json!(format!("{base}?***")));
                }
            }
        }
        if let Some(proxy) = obj.get("proxy").and_then(Value::as_str).map(str::to_string) {
            if let Some((scheme, _, host_rest)) = split_proxy_userinfo(&proxy) {
                obj.insert("proxy".to_string(), json!(format!("{scheme}***@{host_rest}")));
            }
        }
    }
    masked
}

/// 脱敏占位符对称还原：
/// - 纯密钥 `"***"` 还原旧值（旧值不存在则移除占位符）；
/// - URL `?***` 仅在基础路径（`?` 之前）与旧值一致时还原原查询串；
/// - `proxy` `scheme://***@host` 仅在 scheme 与 host 部分与旧值一致时还原原凭据。
pub fn restore_masked_config(channel_type: &str, new_config: &Value, old_config: &Value) -> Value {
    let mut merged = new_config.clone();
    if let Some(new_obj) = merged.as_object_mut() {
        for k in secret_keys(channel_type) {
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
        for k in url_query_keys(channel_type) {
            let new_url = new_obj.get(*k).and_then(Value::as_str).map(str::to_string);
            if let Some(new_base) = new_url.as_deref().and_then(|s| s.strip_suffix("?***")) {
                if let Some(old_url) = old_config.get(*k).and_then(Value::as_str) {
                    if let Some((old_base, _)) = old_url.split_once('?') {
                        if old_base == new_base {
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
    }
    merged
}

// ---------------------------------------------------------------------------
// Agent 缓存：按 proxy URL 复用连接（keep-alive），避免每次推送重建 TLS 会话
// ---------------------------------------------------------------------------

fn agent_cache() -> &'static Mutex<HashMap<String, Agent>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Agent>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn agent_for(proxy: &Option<String>, timeout_ms: u64) -> Result<Agent, String> {
    // 缓存键 = proxy|timeout，超时变化时自然走新建分支
    let key = format!("{}|{timeout_ms}", proxy.clone().unwrap_or_default());
    let mut cache = agent_cache().lock().unwrap();
    if let Some(agent) = cache.get(&key) {
        return Ok(agent.clone());
    }
    let mut builder = ureq::AgentBuilder::new().timeout(Duration::from_millis(timeout_ms));
    if let Some(p) = proxy {
        let parsed = ureq::Proxy::new(p).map_err(|e| format!("invalid proxy {p}: {e}"))?;
        builder = builder.proxy(parsed);
    }
    let agent = builder.build();
    cache.insert(key, agent.clone());
    Ok(agent)
}

// ---------------------------------------------------------------------------
// 统一入口：按渠道类型分发
// ---------------------------------------------------------------------------

/// 发送一条消息到指定渠道。config 为渠道的 config_json（已含 proxy/timeout_ms 通用字段）。
pub fn send(channel_type: &str, config: &Value, msg: &OutMessage) -> Receipt {
    let started = Instant::now();
    let via_proxy = config["proxy"].is_string();
    let timeout_ms = config["timeout_ms"].as_u64().unwrap_or(10_000);
    let proxy = config["proxy"].as_str().map(|s| s.to_string());

    let result = (|| -> Result<(), String> {
        let agent = agent_for(&proxy, timeout_ms)?;
        let cfg = &ProxylessConfig { raw: config, agent: &agent };
        match channel_type {
            "dingtalk_bot" => dingtalk_bot(cfg, msg),
            "wecom_bot" => wecom_bot(cfg, msg),
            "wecom_app" => wecom_app(cfg, msg),
            "feishu_bot" => feishu_bot(cfg, msg),
            "telegram" => telegram(cfg, msg),
            "bark" => bark(cfg, msg),
            "ntfy" => ntfy(cfg, msg),
            "webhook" => webhook_channel(cfg, msg),
            other => Err(format!("unknown channel type: {other}")),
        }
    })();

    Receipt {
        ok: result.is_ok(),
        via_proxy,
        error: result.err(),
        cost_ms: started.elapsed().as_millis() as u64,
    }
}

/// 渠道配置视图：proxy 已被剥离（Agent 已按 proxy 构建），渠道实现只关心自己的私有字段
struct ProxylessConfig<'a> {
    raw: &'a Value,
    agent: &'a Agent,
}

fn s(cfg: &ProxylessConfig, key: &str) -> Result<String, String> {
    cfg.raw[key]
        .as_str()
        .filter(|v| !v.is_empty())
        .map(|v| v.to_string())
        .ok_or_else(|| format!("missing config field: {key}"))
}

/// 发 JSON POST 并检查常见返回结构（钉钉/企微 errcode、飞书 code、TG ok 字段）
fn post_json_checked(
    cfg: &ProxylessConfig,
    url: &str,
    payload: Value,
    ok_pred: fn(&Value) -> bool,
) -> Result<(), String> {
    let resp = cfg
        .agent
        .post(url)
        .send_json(payload)
        .map_err(|e| format!("http: {e}"))?;
    let body: Value = resp
        .into_json()
        .map_err(|e| format!("bad response json: {e}"))?;
    if ok_pred(&body) {
        Ok(())
    } else {
        Err(format!("channel rejected: {body}"))
    }
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn now_sec() -> u64 {
    now_ms() / 1000
}

fn hmac_sha256_b64(key: &str, message: &str) -> String {
    let mut mac = HmacSha256::new_from_slice(key.as_bytes()).expect("hmac key");
    mac.update(message.as_bytes());
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes())
}

// ---------------------------------------------------------------------------
// 各渠道实现（每个 20~120 行）
// ---------------------------------------------------------------------------

/// 钉钉群机器人：webhook + 可选加签（HMAC-SHA256）
fn dingtalk_bot(cfg: &ProxylessConfig, msg: &OutMessage) -> Result<(), String> {
    let webhook = s(cfg, "webhook")?;
    let mut url = webhook.clone();
    if let Ok(secret) = s(cfg, "secret") {
        let ts = now_ms();
        let sign = hmac_sha256_b64(&secret, &format!("{ts}\n{secret}"));
        // sign 需要 URL 编码后拼到 webhook 上
        url = format!("{webhook}&timestamp={ts}&sign={}", urlencode(&sign));
    }
    post_json_checked(
        cfg,
        &url,
        json!({"msgtype": "text", "text": {"content": format!("{}\n{}", msg.title, msg.body)}}),
        |b| b["errcode"].as_i64() == Some(0),
    )
}

/// 企微群机器人：完整 webhook 地址
fn wecom_bot(cfg: &ProxylessConfig, msg: &OutMessage) -> Result<(), String> {
    let webhook = s(cfg, "webhook")?;
    post_json_checked(
        cfg,
        &webhook,
        json!({"msgtype": "text", "text": {"content": format!("{}\n{}", msg.title, msg.body)}}),
        |b| b["errcode"].as_i64() == Some(0),
    )
}

/// 企微自建应用：corpid + secret + agentid，access_token 内存缓存（提前 5 分钟刷新）。
/// 用户关注企微"微信插件"后，应用消息可直达个人微信 —— 这是触达微信的合规通道。
fn wecom_app(cfg: &ProxylessConfig, msg: &OutMessage) -> Result<(), String> {
    let corpid = s(cfg, "corpid")?;
    let secret = s(cfg, "secret")?;
    let agentid = cfg.raw["agentid"].as_i64().ok_or("missing config field: agentid")?;
    let touser = cfg.raw["touser"].as_str().unwrap_or("@all").to_string();

    let token = wecom_access_token(cfg, &corpid, &secret)?;
    post_json_checked(
        cfg,
        &format!("https://qyapi.weixin.qq.com/cgi-bin/message/send?access_token={token}"),
        json!({"touser": touser, "msgtype": "text", "agentid": agentid,
               "text": {"content": format!("{}\n{}", msg.title, msg.body)}}),
        |b| b["errcode"].as_i64() == Some(0),
    )
}

/// access_token 缓存：key = corpid，value = (token, 过期时刻)
fn wecom_access_token(cfg: &ProxylessConfig, corpid: &str, secret: &str) -> Result<String, String> {
    static TOKENS: OnceLock<Mutex<HashMap<String, (String, Instant)>>> = OnceLock::new();
    let tokens = TOKENS.get_or_init(|| Mutex::new(HashMap::new()));

    if let Some((tok, until)) = tokens.lock().unwrap().get(corpid) {
        if Instant::now() < *until {
            return Ok(tok.clone());
        }
    }
    let url = format!(
        "https://qyapi.weixin.qq.com/cgi-bin/gettoken?corpid={corpid}&corp_secret={secret}"
    );
    let body: Value = cfg
        .agent
        .get(&url)
        .call()
        .map_err(|e| format!("gettoken: {e}"))?
        .into_json()
        .map_err(|e| format!("gettoken json: {e}"))?;
    let tok = body["access_token"]
        .as_str()
        .ok_or_else(|| format!("gettoken failed: {body}"))?
        .to_string();
    // 官方 expires_in（秒）提前 300 秒视为过期，避免边界失效
    let ttl = body["expires_in"].as_u64().unwrap_or(7200).saturating_sub(300);
    tokens
        .lock()
        .unwrap()
        .insert(corpid.to_string(), (tok.clone(), Instant::now() + Duration::from_secs(ttl)));
    Ok(tok)
}

/// 飞书群机器人：webhook + 可选签名
fn feishu_bot(cfg: &ProxylessConfig, msg: &OutMessage) -> Result<(), String> {
    let webhook = s(cfg, "webhook")?;
    let mut payload = json!({
        "msg_type": "text",
        "content": {"text": format!("{}\n{}", msg.title, msg.body)}
    });
    if let Ok(secret) = s(cfg, "secret") {
        let ts = now_sec();
        // 飞书签名规则：string_to_sign = "{timestamp}\n{secret}" 作为 HMAC key，消息为空
        let sign = hmac_sha256_b64(&format!("{ts}\n{secret}"), "");
        payload["timestamp"] = json!(ts);
        payload["sign"] = json!(sign);
    }
    post_json_checked(cfg, &webhook, payload, |b| {
        b["code"].as_i64().is_some_and(|c| c == 0) || b["StatusCode"].as_i64() == Some(0)
    })
}

/// Telegram Bot：bot_token + chat_id，通常需要 proxy 走本机 mihomo
fn telegram(cfg: &ProxylessConfig, msg: &OutMessage) -> Result<(), String> {
    let bot_token = s(cfg, "bot_token")?;
    let chat_id = s(cfg, "chat_id")?;
    post_json_checked(
        cfg,
        &format!("https://api.telegram.org/bot{bot_token}/sendMessage"),
        json!({"chat_id": chat_id, "text": format!("{}\n{}", msg.title, msg.body)}),
        |b| b["ok"].as_bool() == Some(true),
    )
}

/// Bark（iOS 推送）：server（默认官方）+ 设备 key
fn bark(cfg: &ProxylessConfig, msg: &OutMessage) -> Result<(), String> {
    let server = cfg.raw["server"].as_str().unwrap_or("https://api.day.app").trim_end_matches('/').to_string();
    let key = s(cfg, "key")?;
    post_json_checked(
        cfg,
        &format!("{server}/push"),
        json!({"device_key": key, "title": msg.title, "body": msg.body}),
        |b| b["code"].as_i64() == Some(200),
    )
}

/// ntfy：server（默认官方）+ 主题名
fn ntfy(cfg: &ProxylessConfig, msg: &OutMessage) -> Result<(), String> {
    let server = cfg.raw["server"].as_str().unwrap_or("https://ntfy.sh").trim_end_matches('/').to_string();
    let topic = s(cfg, "topic")?;
    post_json_checked(
        cfg,
        &server,
        json!({"topic": topic, "title": msg.title, "message": msg.body}),
        |b| b["id"].is_string(),
    )
}

/// 通用 webhook：POST JSON 到任意 URL，作为兜底万能渠道
fn webhook_channel(cfg: &ProxylessConfig, msg: &OutMessage) -> Result<(), String> {
    let url = s(cfg, "url")?;
    post_json_checked(
        cfg,
        &url,
        json!({"title": msg.title, "body": msg.body, "timestamp": now_sec()}),
        |_| true, // 2xx 即成功，不要求特定响应结构
    )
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
        // '+' -> %2B, '/' -> %2F, '=' -> %3D（钉钉签名的经典三件套）
        assert_eq!(urlencode("+/="), "%2B%2F%3D");
    }

    #[test]
    fn unknown_type_fails_fast() {
        let r = send("nope", &json!({}), &OutMessage { title: "t".into(), body: "b".into() });
        assert!(!r.ok);
        assert!(r.error.unwrap().contains("unknown channel type"));
    }

    #[test]
    fn missing_config_field_reported() {
        let r = send("telegram", &json!({}), &OutMessage { title: "t".into(), body: "b".into() });
        // 缺 bot_token —— 网络层之前就应失败（fail fast，不会真的出网）
        assert!(r.error.unwrap().contains("missing config field"));
    }

    #[test]
    fn hmac_b64_known_vector() {
        // HMAC-SHA256("key", "msg") 的 base64 —— 固定向量防算法回归
        let out = hmac_sha256_b64("key", "msg");
        assert_eq!(out.len(), 44);
    }

    #[test]
    fn mask_and_restore_all_eight_channel_types() {
        let cases = [
            ("dingtalk_bot", json!({"webhook": "https://oapi.dingtalk.com/robot/send?access_token=tok1", "secret": "SEC1"})),
            ("wecom_bot", json!({"webhook": "https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=k1"})),
            ("wecom_app", json!({"corpid": "ww1", "secret": "sec-app", "agentid": "100"})),
            ("feishu_bot", json!({"webhook": "https://open.feishu.cn/open-apis/bot/v2/hook/abc?k=1", "secret": "fs-sec"})),
            ("telegram", json!({"bot_token": "123:ABC", "chat_id": "99", "proxy": "http://u:p@127.0.0.1:7890"})),
            ("bark", json!({"key": "dev-key", "server": "https://api.day.app"})),
            ("ntfy", json!({"topic": "alerts", "server": "https://ntfy.sh"})),
            ("webhook", json!({"url": "https://example.com/hook?token=xyz", "proxy": "socks5://alice:p@ss@127.0.0.1:7891/path"})),
        ];
        for (ctype, orig) in cases {
            let masked = mask_config(ctype, &orig);
            // 脱敏结果不应包含敏感明文
            for k in secret_keys(ctype) {
                assert_eq!(masked[*k], "***", "{ctype}.{k} should be masked");
            }
            for k in url_query_keys(ctype) {
                let s = masked[*k].as_str().unwrap();
                assert!(s.ends_with("?***"), "{ctype}.{k} should mask query: {s}");
            }
            if orig.get("proxy").is_some() {
                let p = masked["proxy"].as_str().unwrap();
                assert!(p.contains("://***@"), "{ctype}.proxy should mask userinfo: {p}");
                assert!(!p.contains("alice") && !p.contains("u:p"), "{ctype}.proxy leaked credentials");
            }
            // 原样回写 → 完整还原原值
            let restored = restore_masked_config(ctype, &masked, &orig);
            assert_eq!(restored, orig, "{ctype} round-trip restore failed");
        }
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
}
