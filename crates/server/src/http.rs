// HTTP 基础设施：带容量上限的请求体读取、BodyState 校验、可选可信反代 IP、Cookie 与响应封装。

use serde_json::Value;
use std::io::Read;
use tiny_http::{Header, Request, Response};

pub const MAX_BODY: usize = 2 * 1024 * 1024; // 2MB 上限：覆盖 20 条 x 64KB 的批量请求

/// 请求体解析状态：区分空体、合法 JSON、非法 JSON 与超限体（用于 400/413 显式拦截）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BodyState {
    #[default]
    Empty,
    Json,
    InvalidJson,
    TooLarge,
}

pub struct ReqCtx {
    pub method: String,
    pub path: String,
    pub query: String,
    pub body: Value,
    pub body_state: BodyState,
    pub ip: String,
    pub user_agent: String,
    pub session_token: Option<String>,
    pub bearer_token: Option<String>,
    pub has_xhr_header: bool,
}

/// 纯函数解析请求体字节与状态
pub fn parse_body(raw: &[u8]) -> (BodyState, Value) {
    if raw.len() > MAX_BODY {
        return (BodyState::TooLarge, Value::Null);
    }
    if raw.is_empty() {
        return (BodyState::Empty, Value::Null);
    }
    match serde_json::from_slice(raw) {
        Ok(v) => (BodyState::Json, v),
        Err(_) => (BodyState::InvalidJson, Value::Null),
    }
}

/// 解析客户端 IP：仅在 HB_TRUST_PROXY=1 时信任 X-Real-IP / X-Forwarded-For 首段
pub fn resolve_client_ip(
    remote_ip: &str,
    x_real_ip: Option<&str>,
    x_forwarded_for: Option<&str>,
    trust_proxy: bool,
) -> String {
    if trust_proxy {
        if let Some(ip) = x_real_ip.map(str::trim).filter(|s| !s.is_empty()) {
            return ip.to_string();
        }
        if let Some(first) = x_forwarded_for
            .and_then(|s| s.split(',').next())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return first.to_string();
        }
    }
    remote_ip.to_string()
}

/// 把请求消费为上下文对象
pub fn take_ctx(req: &mut Request, trust_proxy: bool) -> ReqCtx {
    let url = req.url().to_string();
    let (path, query) = match url.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (url, String::new()),
    };
    let remote_ip = req
        .remote_addr()
        .map(|a| a.ip().to_string())
        .unwrap_or_default();
    let mut user_agent = String::new();
    let mut session_token = None;
    let mut bearer_token = None;
    let mut has_xhr_header = false;
    let mut x_real_ip: Option<String> = None;
    let mut x_forwarded_for: Option<String> = None;
    for h in req.headers() {
        if h.field.equiv("User-Agent") {
            user_agent = h.value.as_str().to_string();
        } else if h.field.equiv("Cookie") {
            session_token = parse_cookie(h.value.as_str(), "hb_session");
        } else if h.field.equiv("Authorization") {
            let v = h.value.as_str();
            bearer_token = v.strip_prefix("Bearer ").map(|t| t.trim().to_string());
        } else if h.field.equiv("X-Requested-With") {
            has_xhr_header = !h.value.as_str().trim().is_empty();
        } else if h.field.equiv("X-Real-IP") {
            x_real_ip = Some(h.value.as_str().to_string());
        } else if h.field.equiv("X-Forwarded-For") {
            x_forwarded_for = Some(h.value.as_str().to_string());
        }
    }
    let ip = resolve_client_ip(
        &remote_ip,
        x_real_ip.as_deref(),
        x_forwarded_for.as_deref(),
        trust_proxy,
    );
    let mut raw = Vec::new();
    let _ = req.as_reader().take(MAX_BODY as u64 + 1).read_to_end(&mut raw);
    let (body_state, body) = parse_body(&raw);
    ReqCtx {
        method: req.method().to_string(),
        path,
        query,
        body,
        body_state,
        ip,
        user_agent,
        session_token,
        bearer_token,
        has_xhr_header,
    }
}

fn parse_cookie(header: &str, name: &str) -> Option<String> {
    header.split(';').find_map(|pair| {
        let (k, v) = pair.trim().split_once('=')?;
        (k == name).then(|| v.to_string())
    })
}

pub fn json_resp(status: u16, body: &Value) -> Response<std::io::Cursor<Vec<u8>>> {
    Response::from_string(body.to_string())
        .with_status_code(status)
        .with_header(ctype("application/json"))
}

pub fn ctype(mime: &str) -> Header {
    Header::from_bytes(&b"Content-Type"[..], mime.as_bytes()).unwrap()
}

pub fn set_cookie_header(value: &str) -> Header {
    Header::from_bytes(&b"Set-Cookie"[..], value.as_bytes()).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_body_distinguishes_empty_json_invalid_and_too_large() {
        assert_eq!(parse_body(b""), (BodyState::Empty, Value::Null));
        assert_eq!(
            parse_body(br#"{"a":1}"#),
            (BodyState::Json, json!({"a": 1}))
        );
        assert_eq!(parse_body(b"{bad json"), (BodyState::InvalidJson, Value::Null));
        let big = vec![b'x'; MAX_BODY + 1];
        assert_eq!(parse_body(&big), (BodyState::TooLarge, Value::Null));
    }

    #[test]
    fn resolve_client_ip_respects_trust_proxy_flag() {
        // 默认关闭时忽略伪造的转发头
        assert_eq!(
            resolve_client_ip("127.0.0.1", Some("1.2.3.4"), Some("5.6.7.8, 9.9.9.9"), false),
            "127.0.0.1"
        );
        // 开启后优先 X-Real-IP，其次 X-Forwarded-For 首段，缺失回退 remote_ip
        assert_eq!(
            resolve_client_ip("127.0.0.1", Some(" 10.0.0.1 "), Some("5.6.7.8, 9.9.9.9"), true),
            "10.0.0.1"
        );
        assert_eq!(
            resolve_client_ip("127.0.0.1", None, Some("5.6.7.8, 9.9.9.9"), true),
            "5.6.7.8"
        );
        assert_eq!(
            resolve_client_ip("127.0.0.1", Some("  "), Some(""), true),
            "127.0.0.1"
        );
    }
}
