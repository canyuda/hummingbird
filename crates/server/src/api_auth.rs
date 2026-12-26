// 认证 API：登录 / 登出 / 会话信息 / 改密（设计 §5、§8）。
// 登录事件写进程日志（stdout -> journalctl），绝不入库。

use crate::auth;
use crate::http::{json_resp, set_cookie_header, ReqCtx};
use crate::AppState;
use rusqlite::params;
use serde_json::json;
use tiny_http::{Header, Response};

pub struct Session {
    pub user_id: i64,
    pub username: String,
    pub must_change_password: bool,
}

/// 把 hb_session Cookie 解析为有效会话（过期即失败）。
pub fn current_session(state: &AppState, token: &Option<String>) -> Option<Session> {
    let token = token.as_ref()?;
    let hash = auth::sha256_hex(token);
    state.db.with_conn(|conn| {
        conn.query_row(
            "SELECT u.id, u.username, u.must_change_password
             FROM sessions s JOIN users u ON u.id = s.user_id
             WHERE s.token_hash = ?1 AND s.expires_at > datetime('now')",
            params![hash],
            |r| {
                Ok(Session {
                    user_id: r.get(0)?,
                    username: r.get(1)?,
                    must_change_password: r.get::<_, i64>(2)? != 0,
                })
            },
        )
        .ok()
    })
}

pub fn login(state: &AppState, ctx: &ReqCtx) -> Resp {
    let username = ctx.body["username"].as_str().unwrap_or_default().to_string();
    let password = ctx.body["password"].as_str().unwrap_or_default().to_string();

    if state.lockout.is_locked(&username, &ctx.ip) {
        log::warn!("login rejected (locked): {username} from {}", ctx.ip);
        return (403, json!({"error": "locked, retry in 15 minutes"}), None);
    }

    let row = state.db.with_conn(|conn| {
        conn.query_row(
            "SELECT id, password_hash, must_change_password FROM users WHERE username = ?1",
            params![username],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)? != 0,
                ))
            },
        )
        .ok()
    });

    let verified = row
        .as_ref()
        .map(|(_, hash, _)| auth::verify_password(&password, hash))
        .unwrap_or(false);

    if !verified {
        state.lockout.record_failure(&username, &ctx.ip);
        log::warn!("login failed: {username} from {} ua={}", ctx.ip, ctx.user_agent);
        // 失败响应统一措辞，不给用户名枚举的信息差。
        return (401, json!({"error": "invalid credentials"}), None);
    }

    state.lockout.reset(&username, &ctx.ip);
    let (user_id, _, must_change) = row.unwrap();

    let token = auth::gen_random_string(32);
    let hash = auth::sha256_hex(&token);
    state.db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO sessions (token_hash, user_id, expires_at, ip, user_agent)
             VALUES (?1, ?2, datetime('now', '+7 days'), ?3, ?4)",
            params![hash, user_id, ctx.ip, ctx.user_agent],
        )
        .expect("insert session");
        conn.execute("UPDATE users SET last_login_at = datetime('now') WHERE id = ?1", params![user_id])
            .expect("update last_login");
    });
    log::info!("login ok: {username} from {}", ctx.ip);

    let cookie = format!(
        "hb_session={token}; HttpOnly; SameSite=Strict; Path=/; Max-Age=604800"
    );
    (
        200,
        json!({"ok": true, "username": username, "must_change_password": must_change}),
        Some(set_cookie_header(&cookie)),
    )
}

pub fn logout(state: &AppState, ctx: &ReqCtx) -> Resp {
    if let Some(token) = &ctx.session_token {
        let hash = auth::sha256_hex(token);
        state.db.with_conn(|conn| {
            conn.execute("DELETE FROM sessions WHERE token_hash = ?1", params![hash])
                .expect("delete session");
        });
    }
    (
        200,
        json!({"ok": true}),
        Some(set_cookie_header(
            "hb_session=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0",
        )),
    )
}

pub fn me(_state: &AppState, session: &Session) -> Resp {
    (
        200,
        json!({"username": session.username, "must_change_password": session.must_change_password}),
        None,
    )
}

/// 列出当前用户有效会话（复用 sessions 表与 rowid，绝不暴露 token_hash）
pub fn sessions_list(state: &AppState, session: &Session, ctx: &ReqCtx) -> Resp {
    let cur_hash = auth::sha256_hex(ctx.session_token.as_deref().unwrap_or(""));
    let rows = state.db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(
                "SELECT rowid, ip, user_agent, expires_at, token_hash
                 FROM sessions
                 WHERE user_id = ?1 AND expires_at > datetime('now')
                 ORDER BY rowid DESC",
            )
            .expect("query sessions");
        stmt.query_map(params![session.user_id], |r| {
            let hash: String = r.get(4)?;
            Ok(json!({
                "id": r.get::<_, i64>(0)?,
                "ip": r.get::<_, String>(1)?,
                "user_agent": r.get::<_, String>(2)?,
                "expires_at": r.get::<_, String>(3)?,
                "is_current": !cur_hash.is_empty() && hash == cur_hash,
            }))
        })
        .expect("map sessions")
        .flatten()
        .collect::<Vec<_>>()
    });
    (200, json!({"sessions": rows}), None)
}

/// 踢出指定会话（禁踢当前会话 400，不存在或已过期 404）
pub fn sessions_delete(state: &AppState, session: &Session, ctx: &ReqCtx, id: i64) -> Resp {
    let cur_hash = auth::sha256_hex(ctx.session_token.as_deref().unwrap_or(""));
    state
        .db
        .with_conn(|conn| {
            let row_hash: Option<String> = conn
                .query_row(
                    "SELECT token_hash FROM sessions
                     WHERE rowid = ?1 AND user_id = ?2 AND expires_at > datetime('now')",
                    params![id, session.user_id],
                    |r| r.get(0),
                )
                .ok();
            let Some(hash) = row_hash else {
                return err(404, "session not found");
            };
            if !cur_hash.is_empty() && hash == cur_hash {
                return err(400, "cannot revoke current session");
            }
            conn.execute(
                "DELETE FROM sessions WHERE rowid = ?1 AND user_id = ?2",
                params![id, session.user_id],
            )
            .expect("delete session by rowid");
            (200, json!({"ok": true}), None)
        })
}

/// 踢出除当前外的所有其他会话
pub fn sessions_delete_others(state: &AppState, session: &Session, ctx: &ReqCtx) -> Resp {
    let cur_hash = auth::sha256_hex(ctx.session_token.as_deref().unwrap_or(""));
    let revoked = state.db.with_conn(|conn| {
        conn.execute(
            "DELETE FROM sessions WHERE user_id = ?1 AND token_hash != ?2",
            params![session.user_id, cur_hash],
        )
        .expect("delete other sessions")
    });
    (200, json!({"ok": true, "revoked": revoked}), None)
}

pub fn change_password(state: &AppState, session: &Session, ctx: &ReqCtx) -> Resp {
    let old = ctx.body["old_password"].as_str().unwrap_or_default();
    let new = ctx.body["new_password"].as_str().unwrap_or_default();
    if new.len() < 8 {
        return (400, json!({"error": "new password must be at least 8 chars"}), None);
    }

    let stored: String = state.db.with_conn(|conn| {
        conn.query_row(
            "SELECT password_hash FROM users WHERE id = ?1",
            params![session.user_id],
            |r| r.get(0),
        )
        .unwrap_or_default()
    });
    if !auth::verify_password(old, &stored) {
        return (401, json!({"error": "invalid credentials"}), None);
    }

    let hash = auth::hash_password(new);
    let current_hash = auth::sha256_hex(ctx.session_token.as_deref().unwrap_or(""));
    let _: Result<(), ()> = state.db.with_tx(|tx| {
        tx.execute(
            "UPDATE users SET password_hash = ?1, must_change_password = 0 WHERE id = ?2",
            params![hash, session.user_id],
        )
        .expect("update password");
        // 改密后吊销除当前外的所有会话（与密码更新在同一事务内原子提交）。
        tx.execute(
            "DELETE FROM sessions WHERE user_id = ?1 AND token_hash != ?2",
            params![session.user_id, current_hash],
        )
        .expect("purge sessions");
        Ok(())
    });
    log::info!("password changed for {}", session.username);
    (200, json!({"ok": true}), None)
}

pub type Resp = (u16, serde_json::Value, Option<Header>);

/// 统一领域错误类型（解耦领域写原语与 HTTP Resp/ReqCtx）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DomainError {
    BadRequest(String),
    Forbidden(String),
    NotFound(String),
    Conflict(String),
}

impl DomainError {
    pub fn message(&self) -> &str {
        match self {
            DomainError::BadRequest(m)
            | DomainError::Forbidden(m)
            | DomainError::NotFound(m)
            | DomainError::Conflict(m) => m,
        }
    }

    pub fn into_resp(self) -> Resp {
        match self {
            DomainError::BadRequest(msg) => err(400, &msg),
            DomainError::Forbidden(msg) => err(403, &msg),
            DomainError::NotFound(msg) => err(404, &msg),
            DomainError::Conflict(msg) => err(409, &msg),
        }
    }

    /// 配置快照原子导入时，任一单项校验或引用错误统一映射为 400 并触发整批回滚
    pub fn into_import_resp(self, prefix: &str) -> Resp {
        err(400, &format!("{prefix}: {}", self.message()))
    }
}

pub fn into_response(resp: Resp) -> Response<std::io::Cursor<Vec<u8>>> {
    let (status, body, header) = resp;
    let mut r = json_resp(status, &body);
    if let Some(h) = header {
        r = r.with_header(h);
    }
    r
}

pub fn err(status: u16, msg: &str) -> Resp {
    (status, json!({"error": msg}), None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::TempDb;
    use crate::delivery::test_support::FakeChannelSender;
    use std::sync::Arc;

    fn mk_ctx(token: Option<&str>, ip: &str, ua: &str) -> ReqCtx {
        ReqCtx {
            method: "GET".into(),
            path: "/api/auth/sessions".into(),
            query: String::new(),
            body_state: crate::http::BodyState::Empty,
            body: serde_json::Value::Null,
            ip: ip.into(),
            user_agent: ua.into(),
            session_token: token.map(str::to_string),
            bearer_token: None,
            has_xhr_header: true,
        }
    }

    #[test]
    fn active_sessions_list_revoke_other_and_block_self_revoke() {
        let tmp = TempDb::new("api-auth-sessions");
        let db_path = tmp.db.with_conn(|c| c.path().unwrap_or("").to_string());
        let state = AppState::new(
            crate::db::init(&db_path),
            crate::config::Config {
                db_path,
                bind_addr: String::new(),
                ..Default::default()
            },
            Arc::new(FakeChannelSender::with_script(vec![])),
        );
        // 写入两条有效会话与一条过期会话
        state.db.with_conn(|conn| {
            for (tok, ip, ua, exp) in [
                ("tok-a", "1.1.1.1", "BrowserA", "+7 days"),
                ("tok-b", "2.2.2.2", "BrowserB", "+7 days"),
                ("tok-old", "3.3.3.3", "Old", "-1 day"),
            ] {
                conn.execute(
                    "INSERT INTO sessions (token_hash, user_id, expires_at, ip, user_agent)
                     VALUES (?1, 1, datetime('now', ?2), ?3, ?4)",
                    params![auth::sha256_hex(tok), exp, ip, ua],
                )
                .unwrap();
            }
        });
        let ctx_a = mk_ctx(Some("tok-a"), "1.1.1.1", "BrowserA");
        let sess_a = current_session(&state, &ctx_a.session_token).unwrap();

        let (code, body, _) = sessions_list(&state, &sess_a, &ctx_a);
        assert_eq!(code, 200);
        let list = body["sessions"].as_array().unwrap();
        assert_eq!(list.len(), 2);
        assert!(!body.to_string().contains("token_hash"));
        let cur_id = list.iter().find(|s| s["is_current"] == true).unwrap()["id"].as_i64().unwrap();
        let other_id = list.iter().find(|s| s["is_current"] == false).unwrap()["id"].as_i64().unwrap();

        // 禁止踢当前会话
        assert_eq!(sessions_delete(&state, &sess_a, &ctx_a, cur_id).0, 400);
        assert_eq!(sessions_delete(&state, &sess_a, &ctx_a, 9999).0, 404);

        // 踢出他端后 tok-b 立即失效
        assert_eq!(sessions_delete(&state, &sess_a, &ctx_a, other_id).0, 200);
        assert!(current_session(&state, &Some("tok-b".into())).is_none());
        assert!(current_session(&state, &Some("tok-a".into())).is_some());

        // 再插一条 tok-c 并踢出其他全部（同时清理此前已过期的 tok-old，共 2 条）
        state.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO sessions (token_hash, user_id, expires_at, ip, user_agent)
                 VALUES (?1, 1, datetime('now', '+7 days'), '4.4.4.4', 'BrowserC')",
                params![auth::sha256_hex("tok-c")],
            )
            .unwrap();
        });
        let (oc, ob, _) = sessions_delete_others(&state, &sess_a, &ctx_a);
        assert_eq!(oc, 200);
        assert_eq!(ob["revoked"], 2);
        assert!(current_session(&state, &Some("tok-c".into())).is_none());
        assert!(current_session(&state, &Some("tok-a".into())).is_some());
    }

    #[test]
    fn change_password_updates_user_and_revokes_other_sessions_atomically() {
        let tmp = TempDb::new("api-auth-chpw");
        let db_path = tmp.db.with_conn(|c| c.path().unwrap_or("").to_string());
        let state = AppState::new(
            crate::db::init(&db_path),
            crate::config::Config {
                db_path,
                bind_addr: String::new(),
                ..Default::default()
            },
            Arc::new(FakeChannelSender::with_script(vec![])),
        );
        let old_hash = auth::hash_password("OldPass123!");
        state.db.with_conn(|conn| {
            conn.execute(
                "UPDATE users SET password_hash = ?1, must_change_password = 1 WHERE id = 1",
                params![old_hash],
            )
            .unwrap();
            for tok in ["cur-tok", "other-tok-1", "other-tok-2"] {
                conn.execute(
                    "INSERT INTO sessions (token_hash, user_id, expires_at, ip, user_agent)
                     VALUES (?1, 1, datetime('now', '+7 days'), '1.1.1.1', 'UA')",
                    params![auth::sha256_hex(tok)],
                )
                .unwrap();
            }
        });
        let sess = current_session(&state, &Some("cur-tok".into())).unwrap();
        assert!(sess.must_change_password);
        let mut ctx = mk_ctx(Some("cur-tok"), "1.1.1.1", "UA");
        ctx.method = "PUT".into();
        ctx.path = "/api/auth/password".into();
        ctx.body_state = crate::http::BodyState::Json;
        ctx.body = json!({"old_password": "OldPass123!", "new_password": "NewPass456!"});

        let (code, _, _) = change_password(&state, &sess, &ctx);
        assert_eq!(code, 200);
        // 当前会话保留且 must_change_password 清零；他端会话全部吊销
        let cur_after = current_session(&state, &Some("cur-tok".into())).unwrap();
        assert!(!cur_after.must_change_password);
        assert!(current_session(&state, &Some("other-tok-1".into())).is_none());
        assert!(current_session(&state, &Some("other-tok-2".into())).is_none());
        // 新密码生效、旧密码失效
        let stored: String = state
            .db
            .with_conn(|c| c.query_row("SELECT password_hash FROM users WHERE id = 1", [], |r| r.get(0)).unwrap());
        assert!(auth::verify_password("NewPass456!", &stored));
        assert!(!auth::verify_password("OldPass123!", &stored));
    }
}
