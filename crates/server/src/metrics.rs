// 可观测指标导出 module（openspec expand-gateway-capabilities）：
// 输出 OpenMetrics / Prometheus 文本格式指标；默认公开只读，配置 HB_METRICS_TOKEN 后校验 Bearer。
// 安全红线：绝不输出消息标题、正文、错误信息或任何渠道/任务凭据。

use crate::api_auth::{err, into_response};
use crate::http::{ctype, ReqCtx};
use crate::AppState;
use std::fmt::Write;
use tiny_http::Response;

fn escape_label(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            _ => out.push(ch),
        }
    }
    out
}

pub fn render_prometheus(state: &AppState) -> String {
    let uptime_secs = state.started_at.elapsed().as_secs();
    let (push_counts, queue_retry, queue_deferred, hb_counts, hb_down) = state.db.with_conn(|conn| {
        let mut push_counts: Vec<(String, String, i64)> = Vec::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT p.status, COALESCE(c.name, 'unknown'), COUNT(*)
             FROM push_logs p LEFT JOIN channels c ON c.id = p.channel_id
             GROUP BY p.status, COALESCE(c.name, 'unknown')
             ORDER BY p.status, COALESCE(c.name, 'unknown')",
        ) {
            if let Ok(rows) = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))) {
                push_counts = rows.flatten().collect();
            }
        }
        let queue_retry: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM retry_queue WHERE kind = 'retry'",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let queue_deferred: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM retry_queue WHERE kind = 'deferred'",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let mut hb_counts: Vec<(String, i64)> = Vec::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT status, COUNT(*) FROM heartbeats WHERE enabled = 1 GROUP BY status ORDER BY status",
        ) {
            if let Ok(rows) = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?))) {
                hb_counts = rows.flatten().collect();
            }
        }
        let hb_down: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM heartbeats WHERE enabled = 1 AND status = 'down'",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        (push_counts, queue_retry, queue_deferred, hb_counts, hb_down)
    });

    let mut out = String::with_capacity(512);
    let _ = writeln!(out, "# HELP hummingbird_up Gateway running indicator.");
    let _ = writeln!(out, "# TYPE hummingbird_up gauge");
    let _ = writeln!(out, "hummingbird_up 1");
    let _ = writeln!(out, "# HELP hummingbird_uptime_seconds Process uptime in seconds.");
    let _ = writeln!(out, "# TYPE hummingbird_uptime_seconds gauge");
    let _ = writeln!(out, "hummingbird_uptime_seconds {uptime_secs}");
    let _ = writeln!(out, "# HELP hummingbird_push_total Total terminal push logs by status and channel.");
    let _ = writeln!(out, "# TYPE hummingbird_push_total counter");
    for (status, channel, count) in push_counts {
        let _ = writeln!(
            out,
            "hummingbird_push_total{{status=\"{}\",channel=\"{}\"}} {count}",
            escape_label(&status),
            escape_label(&channel)
        );
    }
    let _ = writeln!(out, "# HELP hummingbird_retry_queue_depth Current pending items in retry_queue.");
    let _ = writeln!(out, "# TYPE hummingbird_retry_queue_depth gauge");
    let _ = writeln!(out, "hummingbird_retry_queue_depth{{kind=\"retry\"}} {queue_retry}");
    let _ = writeln!(
        out,
        "hummingbird_retry_queue_depth{{kind=\"deferred\"}} {queue_deferred}"
    );
    let _ = writeln!(out, "# HELP hummingbird_heartbeats_total Enabled heartbeats grouped by status.");
    let _ = writeln!(out, "# TYPE hummingbird_heartbeats_total gauge");
    for (status, count) in hb_counts {
        let _ = writeln!(
            out,
            "hummingbird_heartbeats_total{{status=\"{}\"}} {count}",
            escape_label(&status)
        );
    }
    let _ = writeln!(out, "# HELP hummingbird_heartbeats_down Number of enabled heartbeats currently down.");
    let _ = writeln!(out, "# TYPE hummingbird_heartbeats_down gauge");
    let _ = writeln!(out, "hummingbird_heartbeats_down {hb_down}");
    out
}

pub fn handle(state: &AppState, ctx: &ReqCtx) -> Response<std::io::Cursor<Vec<u8>>> {
    if let Some(expected) = state.metrics_token.as_deref() {
        if ctx.bearer_token.as_deref() != Some(expected) {
            return into_response(err(401, "unauthorized"));
        }
    }
    let body = render_prometheus(state);
    Response::from_string(body)
        .with_status_code(200)
        .with_header(ctype("text/plain; version=0.0.4; charset=utf-8"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::TempDb;
    use crate::delivery::test_support::FakeChannelSender;
    use crate::push_log::{insert_standalone_log, LogEntry};
    use serde_json::Value;
    use std::sync::Arc;

    fn mk_ctx(bearer: Option<&str>) -> ReqCtx {
        ReqCtx {
            method: "GET".into(),
            path: "/metrics".into(),
            query: String::new(),
            body: Value::Null,
            body_state: crate::http::BodyState::Empty,
            ip: String::new(),
            user_agent: String::new(),
            session_token: None,
            bearer_token: bearer.map(str::to_string),
            has_xhr_header: false,
        }
    }

    #[test]
    fn metrics_public_and_bearer_auth_without_sensitive_leaks() {
        let tmp = TempDb::new("metrics-pub");
        let db_path = tmp.db.with_conn(|c| c.path().unwrap_or("").to_string());
        let state = AppState::new(
            crate::db::init(&db_path),
            crate::config::Config {
                db_path: db_path.clone(),
                bind_addr: String::new(),
                ..Default::default()
            },
            Arc::new(FakeChannelSender::with_script(vec![])),
        );
        state.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO channels (user_id, type, name, config_json, enabled)
                 VALUES (1, 'telegram', 'tg-ops', '{\"bot_token\":\"SECRET_TOKEN_XYZ\"}', 1)",
                [],
            )
            .unwrap();
        });
        insert_standalone_log(
            &state.db,
            LogEntry {
                task_id: 1,
                template_id: 1,
                channel_id: 1,
                title: "SENSITIVE_TITLE".into(),
                body: "SENSITIVE_BODY".into(),
                ok: true,
                via_proxy: false,
                error: None,
                cost_ms: 10,
                retries: 0,
            },
        );

        let resp = handle(&state, &mk_ctx(None));
        assert_eq!(resp.status_code().0, 200);
        let mut text = String::new();
        std::io::Read::read_to_string(&mut resp.into_reader(), &mut text).unwrap();
        assert!(text.contains("hummingbird_up 1"));
        assert!(text.contains("hummingbird_push_total{status=\"ok\",channel=\"tg-ops\"} 1"));
        assert!(!text.contains("SECRET_TOKEN_XYZ"));
        assert!(!text.contains("SENSITIVE_TITLE"));
        assert!(!text.contains("SENSITIVE_BODY"));

        // 配置 HB_METRICS_TOKEN 后校验 Bearer
        let state_auth = AppState::new(
            crate::db::init(&db_path),
            crate::config::Config {
                db_path,
                bind_addr: String::new(),
                metrics_token: Some("secret-m".into()),
                ..Default::default()
            },
            Arc::new(FakeChannelSender::with_script(vec![])),
        );
        assert_eq!(handle(&state_auth, &mk_ctx(None)).status_code().0, 401);
        assert_eq!(handle(&state_auth, &mk_ctx(Some("wrong"))).status_code().0, 401);
        assert_eq!(handle(&state_auth, &mk_ctx(Some("secret-m"))).status_code().0, 200);
    }
}
