// 失联告警（Heartbeat / Dead Man's Switch）module（openspec decouple-heartbeat-channels-and-builtin-alert）：
// 独立于业务 Task，直接持有主/备渠道组与可选自定义模板（默认内置 Markdown 失联/恢复卡片）；
// 心跳令牌库内仅保存 SHA-256 哈希；停用→启用与重置令牌刷新 since_at 基准以防误报（保留 last_ping_at）。

use crate::api_auth::{err, DomainError, Resp};
use crate::auth;
use crate::channels::{MessageFormat, OutMessage};
use crate::db::{self, Db};
use crate::http::ReqCtx;
use crate::noise;
use crate::push;
use crate::tmpl;
use crate::AppState;
use chrono::{DateTime, NaiveDateTime, Utc};
use rusqlite::{params, Transaction};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::Arc;

pub const MAX_INTERVAL_SECS: i64 = 2_592_000; // 30 天
pub const MAX_GRACE_SECS: i64 = 86_400; // 24 小时

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeartbeatAlertKind {
    Down,
    Recovered,
}

impl HeartbeatAlertKind {
    pub fn from_input(raw: Option<&str>) -> Result<Self, &'static str> {
        match raw.unwrap_or("down").trim() {
            "down" | "" => Ok(Self::Down),
            "recovered" => Ok(Self::Recovered),
            _ => Err("kind must be 'down' or 'recovered'"),
        }
    }
}

pub struct HeartbeatCreate<'a> {
    pub name: &'a str,
    pub enabled: bool,
    pub channel_ids: Vec<i64>,
    pub fallback_channel_ids: Vec<i64>,
    pub template_id: Option<i64>,
    pub interval_secs: i64,
    pub grace_secs: i64,
}

pub struct HeartbeatUpdate<'a> {
    pub name: Option<&'a str>,
    pub enabled: Option<bool>,
    pub channel_ids: Option<Vec<i64>>,
    pub fallback_channel_ids: Option<Vec<i64>>,
    /// None = 未传不改；Some(None) = 切回内置通知；Some(Some(id)) = 指定自定义模板
    pub template_id: Option<Option<i64>>,
    pub interval_secs: Option<i64>,
    pub grace_secs: Option<i64>,
}

/// 供投递与测试端点共用的心跳只读快照
#[derive(Debug, Clone)]
pub struct HeartbeatSnapshot {
    pub id: i64,
    pub name: String,
    pub template_id: Option<i64>,
    pub channel_ids: Vec<i64>,
    pub fallback_channel_ids: Vec<i64>,
    pub interval_secs: i64,
    pub grace_secs: i64,
    pub since_at: String,
    pub last_ping_at: Option<String>,
    pub last_alert_at: Option<String>,
    pub created_at: String,
    pub overdue_secs: Option<i64>,
}

pub fn parse_id_list_json(raw: &str) -> Vec<i64> {
    serde_json::from_str::<Vec<Value>>(raw)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|v| v.as_i64())
        .collect()
}

fn dedup_ids(ids: &[i64]) -> Vec<i64> {
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(ids.len());
    for &id in ids {
        if seen.insert(id) {
            out.push(id);
        }
    }
    out
}

fn validate_channels(
    tx: &Transaction<'_>,
    channel_ids: &[i64],
    fallback_channel_ids: &[i64],
) -> Result<(Vec<i64>, Vec<i64>), DomainError> {
    let primary = dedup_ids(channel_ids);
    if primary.is_empty() {
        return Err(DomainError::BadRequest("channel_ids required".into()));
    }
    let fallback = dedup_ids(fallback_channel_ids);
    if let Some(&dup) = fallback.iter().find(|cid| primary.contains(cid)) {
        return Err(DomainError::BadRequest(format!(
            "channel {dup} cannot be in both channel_ids and fallback_channel_ids"
        )));
    }
    for cid in primary.iter().chain(fallback.iter()) {
        let exists: i64 = tx
            .query_row("SELECT COUNT(*) FROM channels WHERE id = ?1", params![cid], |r| r.get(0))
            .unwrap_or(0);
        if exists == 0 {
            return Err(DomainError::BadRequest(format!("channel {cid} not found")));
        }
    }
    Ok((primary, fallback))
}

fn validate_template(tx: &Transaction<'_>, template_id: Option<i64>) -> Result<(), DomainError> {
    let Some(tid) = template_id else {
        return Ok(());
    };
    if tid <= 0 {
        return Err(DomainError::BadRequest("invalid template_id".into()));
    }
    let exists: i64 = tx
        .query_row("SELECT COUNT(*) FROM templates WHERE id = ?1", params![tid], |r| r.get(0))
        .unwrap_or(0);
    if exists == 0 {
        return Err(DomainError::BadRequest("template not found".into()));
    }
    Ok(())
}

/// 将秒数格式化为中文可读时长，如 `45秒`、`2分05秒`、`1小时15分`、`1天02小时`
pub fn fmt_duration_zh(secs: i64) -> String {
    let s = secs.max(0);
    if s >= 86_400 {
        let d = s / 86_400;
        let h = (s % 86_400) / 3600;
        if h > 0 {
            format!("{d}天{h:02}小时")
        } else {
            format!("{d}天")
        }
    } else if s >= 3600 {
        let h = s / 3600;
        let m = (s % 3600) / 60;
        if m > 0 {
            format!("{h}小时{m:02}分")
        } else {
            format!("{h}小时")
        }
    } else if s >= 60 {
        let m = s / 60;
        let rem = s % 60;
        format!("{m}分{rem:02}秒")
    } else {
        format!("{s}秒")
    }
}

fn parse_utc_secs(s: &str) -> Option<i64> {
    NaiveDateTime::parse_from_str(s.trim(), "%Y-%m-%d %H:%M:%S")
        .ok()
        .map(|dt| dt.and_utc().timestamp())
}

fn compute_overdue_secs(hb: &HeartbeatSnapshot, now_utc: DateTime<Utc>) -> i64 {
    let ping_or_create = hb.last_ping_at.as_deref().unwrap_or(&hb.created_at);
    let base_str = if hb.since_at.as_str() > ping_or_create {
        hb.since_at.as_str()
    } else {
        ping_or_create
    };
    let Some(base_ts) = parse_utc_secs(base_str) else {
        return 0;
    };
    (now_utc.timestamp() - base_ts - (hb.interval_secs + hb.grace_secs)).max(0)
}

fn compute_downtime_secs(hb: &HeartbeatSnapshot, now_utc: DateTime<Utc>) -> i64 {
    let base_str = hb
        .last_alert_at
        .as_deref()
        .or(hb.last_ping_at.as_deref())
        .unwrap_or(&hb.since_at);
    let Some(base_ts) = parse_utc_secs(base_str) else {
        return 0;
    };
    (now_utc.timestamp() - base_ts).max(0)
}

fn build_builtin_message(
    hb: &HeartbeatSnapshot,
    kind: HeartbeatAlertKind,
    overdue_secs: i64,
    downtime_secs: i64,
    last_ping_display: &str,
    at_local: &str,
    tz_label: &str,
) -> OutMessage {
    match kind {
        HeartbeatAlertKind::Down => OutMessage {
            title: format!("🔴【失联告警】{} 超时未上报", hb.name),
            body: format!(
                "**监控对象**：{}\n**期望周期**：{}s + 宽限 {}s\n**已超期**：{}\n**上次心跳**：{}\n**检测时间**：{} ({})",
                hb.name,
                hb.interval_secs,
                hb.grace_secs,
                fmt_duration_zh(overdue_secs),
                last_ping_display,
                at_local,
                tz_label,
            ),
            format: MessageFormat::Markdown,
        },
        HeartbeatAlertKind::Recovered => OutMessage {
            title: format!("🟢【恢复通知】{} 已恢复上报", hb.name),
            body: format!(
                "**监控对象**：{}\n**恢复时间**：{} ({})\n**失联时长**：{}",
                hb.name,
                at_local,
                tz_label,
                fmt_duration_zh(downtime_secs),
            ),
            format: MessageFormat::Markdown,
        },
    }
}

/// 构造失联/恢复通知消息（供定时扫描、恢复上报与测试端点共用）
pub fn build_heartbeat_message(
    db: &Db,
    hb: &HeartbeatSnapshot,
    kind: HeartbeatAlertKind,
    now_utc: DateTime<Utc>,
    overdue_override: Option<i64>,
    downtime_override: Option<i64>,
) -> Result<OutMessage, String> {
    let offset_min = noise::load_display_tz_offset_min(db);
    let tz = noise::tz_label(offset_min);
    let at_utc = now_utc.format("%Y-%m-%d %H:%M:%S").to_string();
    let at_local = noise::shift_utc_str(&at_utc, offset_min);

    let last_ping_opt = hb.last_ping_at.as_deref().filter(|s| !s.trim().is_empty());
    let last_ping_utc = last_ping_opt.unwrap_or("从未上报");
    let last_ping_local_bare = last_ping_opt
        .map(|s| noise::shift_utc_str(s, offset_min))
        .unwrap_or_else(|| "从未上报".to_string());
    let last_ping_display = last_ping_opt
        .map(|s| format!("{} ({tz})", noise::shift_utc_str(s, offset_min)))
        .unwrap_or_else(|| "从未上报".to_string());

    let overdue_secs = match kind {
        HeartbeatAlertKind::Down => overdue_override.unwrap_or_else(|| compute_overdue_secs(hb, now_utc)),
        HeartbeatAlertKind::Recovered => 0,
    };
    let downtime_secs = match kind {
        HeartbeatAlertKind::Down => 0,
        HeartbeatAlertKind::Recovered => downtime_override.unwrap_or_else(|| compute_downtime_secs(hb, now_utc)),
    };

    if let Some(tid) = hb.template_id {
        let tpl_row: Option<(String, String, String, String)> = db.with_conn(|conn| {
            conn.query_row(
                "SELECT title_tpl, body_tpl, variables_json, format FROM templates WHERE id = ?1",
                params![tid],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .ok()
        });
        if let Some((title_tpl, body_tpl, vars_json, fmt_str)) = tpl_row {
            let (status, event) = match kind {
                HeartbeatAlertKind::Down => ("down", "heartbeat_down"),
                HeartbeatAlertKind::Recovered => ("recovered", "heartbeat_recovered"),
            };
            let vars = json!({
                "heartbeat": hb.name,
                "status": status,
                "event": event,
                "interval_secs": hb.interval_secs,
                "grace_secs": hb.grace_secs,
                "overdue_secs": overdue_secs,
                "downtime_secs": downtime_secs,
                "last_ping_at": last_ping_utc,
                "at": at_utc,
                "last_ping_at_local": last_ping_local_bare,
                "at_local": at_local,
                "tz_label": tz,
            });
            return tmpl::render_message_with_format(
                &title_tpl,
                &body_tpl,
                &vars_json,
                &vars,
                MessageFormat::from_stored(&fmt_str),
            );
        }
        log::warn!(
            "heartbeat '{}' references missing template #{tid}, falling back to built-in notification",
            hb.name
        );
    }

    Ok(build_builtin_message(
        hb,
        kind,
        overdue_secs,
        downtime_secs,
        &last_ping_display,
        &at_local,
        &tz,
    ))
}

pub fn load_snapshot(db: &Db, id: i64) -> Option<HeartbeatSnapshot> {
    db.with_conn(|conn| {
        conn.query_row(
            "SELECT id, name, template_id, channel_ids_json, fallback_channel_ids_json,
                    interval_secs, grace_secs, since_at, last_ping_at, last_alert_at, created_at,
                    CASE
                        WHEN status = 'down' THEN MAX(
                            0,
                            CAST((julianday('now') - julianday(MAX(COALESCE(last_ping_at, created_at), since_at))) * 86400.0 AS INTEGER)
                            - (interval_secs + grace_secs)
                        )
                        ELSE NULL
                    END AS overdue_secs
             FROM heartbeats WHERE id = ?1",
            params![id],
            |r| {
                let cids: String = r.get(3)?;
                let fb_cids: String = r.get(4)?;
                Ok(HeartbeatSnapshot {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    template_id: r.get(2)?,
                    channel_ids: parse_id_list_json(&cids),
                    fallback_channel_ids: parse_id_list_json(&fb_cids),
                    interval_secs: r.get(5)?,
                    grace_secs: r.get(6)?,
                    since_at: r.get(7)?,
                    last_ping_at: r.get(8)?,
                    last_alert_at: r.get(9)?,
                    created_at: r.get(10)?,
                    overdue_secs: r.get(11)?,
                })
            },
        )
        .ok()
    })
}

pub fn list(db: &Db) -> Vec<Value> {
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(
                "SELECT h.id, h.name, h.enabled, h.token_prefix, h.channel_ids_json,
                        h.fallback_channel_ids_json, h.template_id, tp.name,
                        h.interval_secs, h.grace_secs, h.status, h.since_at,
                        h.last_ping_at, h.last_alert_at, h.created_at, h.updated_at,
                        CASE
                            WHEN h.status = 'down' THEN MAX(
                                0,
                                CAST((julianday('now') - julianday(MAX(COALESCE(h.last_ping_at, h.created_at), h.since_at))) * 86400.0 AS INTEGER)
                                - (h.interval_secs + h.grace_secs)
                            )
                            ELSE NULL
                        END AS overdue_secs
                 FROM heartbeats h
                 LEFT JOIN templates tp ON tp.id = h.template_id
                 ORDER BY h.id",
            )
            .unwrap();
        stmt.query_map([], |r| {
            let cids_raw: String = r.get(4)?;
            let fb_raw: String = r.get(5)?;
            Ok(json!({
                "id": r.get::<_, i64>(0)?,
                "name": r.get::<_, String>(1)?,
                "enabled": r.get::<_, i64>(2)? != 0,
                "token_prefix": r.get::<_, String>(3)?,
                "channel_ids": parse_id_list_json(&cids_raw),
                "fallback_channel_ids": parse_id_list_json(&fb_raw),
                "template_id": r.get::<_, Option<i64>>(6)?,
                "template_name": r.get::<_, Option<String>>(7)?,
                "interval_secs": r.get::<_, i64>(8)?,
                "grace_secs": r.get::<_, i64>(9)?,
                "status": r.get::<_, String>(10)?,
                "since_at": r.get::<_, String>(11)?,
                "last_ping_at": r.get::<_, Option<String>>(12)?,
                "last_alert_at": r.get::<_, Option<String>>(13)?,
                "created_at": r.get::<_, String>(14)?,
                "updated_at": r.get::<_, String>(15)?,
                "overdue_secs": r.get::<_, Option<i64>>(16)?,
            }))
        })
        .unwrap()
        .flatten()
        .collect::<Vec<Value>>()
    })
}

/// 在既有事务内校验并创建独立失联告警（供单资源 API 与配置快照原子导入共用）
pub fn create_in_tx(
    tx: &Transaction<'_>,
    input: HeartbeatCreate<'_>,
) -> Result<(i64, auth::IssuedToken), DomainError> {
    let name = input.name.trim();
    if name.is_empty() {
        return Err(DomainError::BadRequest("name required".into()));
    }
    if !(1..=MAX_INTERVAL_SECS).contains(&input.interval_secs) {
        return Err(DomainError::BadRequest(format!(
            "interval_secs must be 1..={MAX_INTERVAL_SECS}"
        )));
    }
    if !(0..=MAX_GRACE_SECS).contains(&input.grace_secs) {
        return Err(DomainError::BadRequest(format!(
            "grace_secs must be 0..={MAX_GRACE_SECS}"
        )));
    }
    let (primary, fallback) = validate_channels(tx, &input.channel_ids, &input.fallback_channel_ids)?;
    validate_template(tx, input.template_id)?;
    let issued = auth::issue_token();
    let cids_json = json!(primary).to_string();
    let fb_json = json!(fallback).to_string();
    match tx.execute(
        "INSERT INTO heartbeats (user_id, name, enabled, token_hash, token_prefix,
                                 template_id, channel_ids_json, fallback_channel_ids_json,
                                 interval_secs, grace_secs, status, since_at)
         VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'pending', datetime('now'))",
        params![
            name,
            input.enabled as i64,
            issued.hash,
            issued.prefix,
            input.template_id,
            cids_json,
            fb_json,
            input.interval_secs,
            input.grace_secs
        ],
    ) {
        Ok(_) => Ok((tx.last_insert_rowid(), issued)),
        Err(e) if db::is_constraint_err(&e) => {
            Err(DomainError::Conflict("heartbeat name already exists".into()))
        }
        Err(e) => panic!("insert heartbeat: {e}"),
    }
}

pub fn create(
    db: &Db,
    input: HeartbeatCreate<'_>,
) -> Result<(i64, auth::IssuedToken), DomainError> {
    db.with_tx(|tx| create_in_tx(tx, input))
}

pub fn update_in_tx(
    tx: &Transaction<'_>,
    id: i64,
    patch: HeartbeatUpdate<'_>,
) -> Result<(), DomainError> {
    let current: Option<(bool, String, String)> = tx
        .query_row(
            "SELECT enabled, channel_ids_json, fallback_channel_ids_json FROM heartbeats WHERE id = ?1",
            params![id],
            |r| Ok((r.get::<_, i64>(0)? != 0, r.get(1)?, r.get(2)?)),
        )
        .ok();
    let Some((cur_enabled, cur_cids_raw, cur_fb_raw)) = current else {
        return Err(DomainError::NotFound("heartbeat not found".into()));
    };

    if patch.channel_ids.is_some() || patch.fallback_channel_ids.is_some() {
        let next_cids = patch
            .channel_ids
            .unwrap_or_else(|| parse_id_list_json(&cur_cids_raw));
        let next_fb = patch
            .fallback_channel_ids
            .unwrap_or_else(|| parse_id_list_json(&cur_fb_raw));
        let (primary, fallback) = validate_channels(tx, &next_cids, &next_fb)?;
        tx.execute(
            "UPDATE heartbeats SET channel_ids_json = ?1, fallback_channel_ids_json = ?2, updated_at = datetime('now') WHERE id = ?3",
            params![json!(primary).to_string(), json!(fallback).to_string(), id],
        )
        .expect("update heartbeat channels");
    }

    if let Some(tpl_opt) = patch.template_id {
        validate_template(tx, tpl_opt)?;
        tx.execute(
            "UPDATE heartbeats SET template_id = ?1, updated_at = datetime('now') WHERE id = ?2",
            params![tpl_opt, id],
        )
        .expect("update heartbeat template");
    }

    if let Some(name_raw) = patch.name {
        let name = name_raw.trim();
        if name.is_empty() {
            return Err(DomainError::BadRequest("name required".into()));
        }
        match tx.execute(
            "UPDATE heartbeats SET name = ?1, updated_at = datetime('now') WHERE id = ?2",
            params![name, id],
        ) {
            Ok(_) => {}
            Err(e) if db::is_constraint_err(&e) => {
                return Err(DomainError::Conflict("heartbeat name already exists".into()));
            }
            Err(e) => panic!("update heartbeat name: {e}"),
        }
    }
    if let Some(interval_secs) = patch.interval_secs {
        if !(1..=MAX_INTERVAL_SECS).contains(&interval_secs) {
            return Err(DomainError::BadRequest(format!(
                "interval_secs must be 1..={MAX_INTERVAL_SECS}"
            )));
        }
        tx.execute(
            "UPDATE heartbeats SET interval_secs = ?1, updated_at = datetime('now') WHERE id = ?2",
            params![interval_secs, id],
        )
        .expect("update heartbeat interval");
    }
    if let Some(grace_secs) = patch.grace_secs {
        if !(0..=MAX_GRACE_SECS).contains(&grace_secs) {
            return Err(DomainError::BadRequest(format!(
                "grace_secs must be 0..={MAX_GRACE_SECS}"
            )));
        }
        tx.execute(
            "UPDATE heartbeats SET grace_secs = ?1, updated_at = datetime('now') WHERE id = ?2",
            params![grace_secs, id],
        )
        .expect("update heartbeat grace");
    }
    if let Some(enabled) = patch.enabled {
        // 停用 → 重新启用时重置为 pending 并刷新 since_at（保留历史 last_ping_at 不抹除）
        if enabled && !cur_enabled {
            tx.execute(
                "UPDATE heartbeats SET enabled = 1, status = 'pending', since_at = datetime('now'), updated_at = datetime('now') WHERE id = ?1",
                params![id],
            )
            .expect("re-enable heartbeat");
        } else {
            tx.execute(
                "UPDATE heartbeats SET enabled = ?1, updated_at = datetime('now') WHERE id = ?2",
                params![enabled as i64, id],
            )
            .expect("update heartbeat enabled");
        }
    }
    Ok(())
}

pub fn update(db: &Db, id: i64, patch: HeartbeatUpdate<'_>) -> Result<(), DomainError> {
    db.with_tx(|tx| update_in_tx(tx, id, patch))
}

pub fn delete(db: &Db, id: i64) {
    db.with_conn(|conn| {
        conn.execute("DELETE FROM heartbeats WHERE id = ?1", params![id])
            .expect("delete heartbeat");
    });
}

/// 重置心跳上报令牌：同时重置为 pending 并刷新 since_at，保留历史 last_ping_at
pub fn regenerate_token(db: &Db, id: i64) -> Result<auth::IssuedToken, DomainError> {
    let issued = auth::issue_token();
    let updated = db.with_conn(|conn| {
        conn.execute(
            "UPDATE heartbeats
             SET token_hash = ?1, token_prefix = ?2, status = 'pending', since_at = datetime('now'), updated_at = datetime('now')
             WHERE id = ?3",
            params![issued.hash, issued.prefix, id],
        )
        .expect("regenerate heartbeat token")
    });
    if updated == 0 {
        return Err(DomainError::NotFound("heartbeat not found".into()));
    }
    Ok(issued)
}

/// 公开上报端点：GET/POST /hb/<token>（仅接受有效且启用的心跳令牌）
pub fn ping(state: &Arc<AppState>, ctx: &ReqCtx) -> Resp {
    let Some(token) = ctx.path.strip_prefix("/hb/") else {
        return err(404, "not found");
    };
    if token.is_empty() || token.contains('/') {
        return err(400, "bad token path");
    }
    let hash = auth::sha256_hex(token);
    let hit: Option<(String, HeartbeatSnapshot)> = state
        .db
        .with_tx::<_, ()>(|tx| {
            let row = tx
                .query_row(
                    "SELECT id, name, status, template_id, channel_ids_json, fallback_channel_ids_json,
                            interval_secs, grace_secs, since_at, last_ping_at, last_alert_at, created_at
                     FROM heartbeats WHERE token_hash = ?1 AND enabled = 1",
                    params![hash],
                    |r| {
                        let cids: String = r.get(4)?;
                        let fb_cids: String = r.get(5)?;
                        Ok((
                            r.get::<_, String>(2)?,
                            HeartbeatSnapshot {
                                id: r.get(0)?,
                                name: r.get(1)?,
                                template_id: r.get(3)?,
                                channel_ids: parse_id_list_json(&cids),
                                fallback_channel_ids: parse_id_list_json(&fb_cids),
                                interval_secs: r.get(6)?,
                                grace_secs: r.get(7)?,
                                since_at: r.get(8)?,
                                last_ping_at: r.get(9)?,
                                last_alert_at: r.get(10)?,
                                created_at: r.get(11)?,
                                overdue_secs: None,
                            },
                        ))
                    },
                )
                .ok();
            let Some((ref _prev, ref snap)) = row else {
                return Ok(None);
            };
            tx.execute(
                "UPDATE heartbeats
                 SET status = 'up', last_ping_at = datetime('now'), updated_at = datetime('now')
                 WHERE id = ?1",
                params![snap.id],
            )
            .expect("update heartbeat ping");
            Ok(row)
        })
        .unwrap();

    let Some((prev_status, snap)) = hit else {
        return err(401, "invalid heartbeat token");
    };
    let recovered = prev_status == "down";
    if recovered {
        let now_utc = Utc::now();
        match build_heartbeat_message(&state.db, &snap, HeartbeatAlertKind::Recovered, now_utc, None, None) {
            Ok(msg) => {
                let _ = push::deliver_heartbeat_notification(
                    state,
                    snap.template_id,
                    &snap.channel_ids,
                    &snap.fallback_channel_ids,
                    &msg,
                );
            }
            Err(e) => log::warn!("heartbeat '{}' recovered render failed: {e}", snap.name),
        }
    }
    (200, json!({"ok": true, "status": "up", "recovered": recovered}), None)
}

/// 定时线程调用：扫描超时未上报的启用心跳，原子切换为 down 并仅触发一次失联告警
pub fn scan_overdue(state: &Arc<AppState>) -> usize {
    let candidates: Vec<HeartbeatSnapshot> = state.db.with_conn(|conn| {
        conn.prepare(
            "SELECT id, name, template_id, channel_ids_json, fallback_channel_ids_json,
                    interval_secs, grace_secs, since_at, last_ping_at, last_alert_at, created_at
             FROM heartbeats
             WHERE enabled = 1
               AND status != 'down'
               AND (julianday('now') - julianday(MAX(COALESCE(last_ping_at, created_at), since_at))) * 86400.0
                   > (interval_secs + grace_secs)",
        )
        .and_then(|mut stmt| {
            let rows = stmt
                .query_map([], |r| {
                    let cids: String = r.get(3)?;
                    let fb_cids: String = r.get(4)?;
                    Ok(HeartbeatSnapshot {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        template_id: r.get(2)?,
                        channel_ids: parse_id_list_json(&cids),
                        fallback_channel_ids: parse_id_list_json(&fb_cids),
                        interval_secs: r.get(5)?,
                        grace_secs: r.get(6)?,
                        since_at: r.get(7)?,
                        last_ping_at: r.get(8)?,
                        last_alert_at: r.get(9)?,
                        created_at: r.get(10)?,
                        overdue_secs: None,
                    })
                })?
                .flatten()
                .collect();
            Ok(rows)
        })
        .unwrap_or_default()
    });

    let mut alerted = 0usize;
    for snap in candidates {
        let flipped = state.db.with_conn(|conn| {
            conn.execute(
                "UPDATE heartbeats
                 SET status = 'down', last_alert_at = datetime('now'), updated_at = datetime('now')
                 WHERE id = ?1 AND enabled = 1 AND status != 'down'",
                params![snap.id],
            )
            .unwrap_or(0)
                == 1
        });
        if !flipped {
            continue;
        }
        alerted += 1;
        let now_utc = Utc::now();
        match build_heartbeat_message(&state.db, &snap, HeartbeatAlertKind::Down, now_utc, None, None) {
            Ok(msg) => {
                let _ = push::deliver_heartbeat_notification(
                    state,
                    snap.template_id,
                    &snap.channel_ids,
                    &snap.fallback_channel_ids,
                    &msg,
                );
            }
            Err(e) => log::warn!("heartbeat '{}' down render failed: {e}", snap.name),
        }
    }
    alerted
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::TempDb;
    use crate::delivery::test_support::FakeChannelSender;

    fn setup_with_sender(sender: Arc<FakeChannelSender>) -> (TempDb, Arc<AppState>, i64, i64, i64) {
        let tmp = TempDb::new("hb-test");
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
        let (tpl_custom, ch1, ch2) = state.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO templates (user_id, name, title_tpl, body_tpl, variables_json, format)
                 VALUES (1, 'hb-tpl', '{{heartbeat}}', '{{status}}|{{event}}|{{interval_secs}}|{{grace_secs}}|{{overdue_secs}}|{{downtime_secs}}|{{last_ping_at}}|{{at}}|{{last_ping_at_local}}|{{at_local}}|{{tz_label}}', '[]', 'text')",
                [],
            )
            .unwrap();
            let t1 = conn.last_insert_rowid();
            conn.execute(
                "INSERT INTO channels (user_id, type, name, config_json, enabled)
                 VALUES (1, 'webhook', 'pri', '{\"url\":\"http://127.0.0.1:1/x\"}', 1)",
                [],
            )
            .unwrap();
            let c1 = conn.last_insert_rowid();
            conn.execute(
                "INSERT INTO channels (user_id, type, name, config_json, enabled)
                 VALUES (1, 'webhook', 'fb', '{\"url\":\"http://127.0.0.1:2/y\"}', 1)",
                [],
            )
            .unwrap();
            let c2 = conn.last_insert_rowid();
            (t1, c1, c2)
        });
        (tmp, state, tpl_custom, ch1, ch2)
    }

    fn mk_req(path: &str, body: Value) -> ReqCtx {
        ReqCtx {
            method: "POST".into(),
            path: path.into(),
            query: String::new(),
            body,
            body_state: crate::http::BodyState::Json,
            ip: String::new(),
            user_agent: String::new(),
            session_token: None,
            bearer_token: None,
            has_xhr_header: true,
        }
    }

    #[test]
    fn heartbeat_crud_validates_channels_template_and_hides_token() {
        let sender = Arc::new(FakeChannelSender::with_script(vec![]));
        let (_tmp, state, _tpl, ch1, _ch2) = setup_with_sender(sender);

        // 空主渠道、不存在渠道、不存在模板均返回 400
        assert!(matches!(
            create(
                &state.db,
                HeartbeatCreate {
                    name: "empty-ch",
                    enabled: true,
                    channel_ids: vec![],
                    fallback_channel_ids: vec![],
                    template_id: None,
                    interval_secs: 60,
                    grace_secs: 10,
                },
            ),
            Err(DomainError::BadRequest(_))
        ));
        assert!(matches!(
            create(
                &state.db,
                HeartbeatCreate {
                    name: "bad-ch",
                    enabled: true,
                    channel_ids: vec![999],
                    fallback_channel_ids: vec![],
                    template_id: None,
                    interval_secs: 60,
                    grace_secs: 10,
                },
            ),
            Err(DomainError::BadRequest(_))
        ));
        assert!(matches!(
            create(
                &state.db,
                HeartbeatCreate {
                    name: "bad-tpl",
                    enabled: true,
                    channel_ids: vec![ch1],
                    fallback_channel_ids: vec![],
                    template_id: Some(999),
                    interval_secs: 60,
                    grace_secs: 10,
                },
            ),
            Err(DomainError::BadRequest(_))
        ));
        assert!(matches!(
            create(
                &state.db,
                HeartbeatCreate {
                    name: "bad-overlap",
                    enabled: true,
                    channel_ids: vec![ch1],
                    fallback_channel_ids: vec![ch1],
                    template_id: None,
                    interval_secs: 60,
                    grace_secs: 10,
                },
            ),
            Err(DomainError::BadRequest(_))
        ));

        // 正常创建返回一次性 token，列表仅含 prefix 且无 task_id
        let (id, issued) = create(
            &state.db,
            HeartbeatCreate {
                name: "backup",
                enabled: true,
                channel_ids: vec![ch1, ch1],
                fallback_channel_ids: vec![],
                template_id: None,
                interval_secs: 60,
                grace_secs: 10,
            },
        )
        .unwrap();
        let tok = issued.plaintext;
        assert!(tok.starts_with("hb"));

        let listed = json!({"heartbeats": list(&state.db)});
        assert!(!listed.to_string().contains(&tok));
        let row = &listed["heartbeats"][0];
        assert!(row["token_prefix"].is_string());
        assert_eq!(row["channel_ids"], json!([ch1]));
        assert!(row["template_id"].is_null());
        assert!(row.get("task_id").is_none());

        // 伪造令牌返回 401
        assert_eq!(ping(&state, &mk_req("/hb/invalid-token", Value::Null)).0, 401);

        // 支持停用→重开与重置令牌刷新 since_at 且保留 last_ping_at
        ping(&state, &mk_req(&format!("/hb/{tok}"), Value::Null));
        let old_ping = list(&state.db)[0]["last_ping_at"].as_str().unwrap().to_string();
        state.db.with_conn(|conn| {
            conn.execute(
                "UPDATE heartbeats SET status = 'down', last_ping_at = datetime('now', '-300 seconds'), since_at = datetime('now', '-300 seconds') WHERE id = ?1",
                params![id],
            )
            .unwrap();
        });
        let aged_ping = list(&state.db)[0]["last_ping_at"].as_str().unwrap().to_string();
        assert_ne!(old_ping, "");
        update(
            &state.db,
            id,
            HeartbeatUpdate {
                name: None,
                enabled: Some(false),
                channel_ids: None,
                fallback_channel_ids: None,
                template_id: None,
                interval_secs: None,
                grace_secs: None,
            },
        )
        .unwrap();
        update(
            &state.db,
            id,
            HeartbeatUpdate {
                name: None,
                enabled: Some(true),
                channel_ids: None,
                fallback_channel_ids: None,
                template_id: None,
                interval_secs: None,
                grace_secs: None,
            },
        )
        .unwrap();
        let after_enable = &list(&state.db)[0];
        assert_eq!(after_enable["status"], "pending");
        assert_eq!(after_enable["last_ping_at"].as_str().unwrap(), aged_ping);
        assert_eq!(scan_overdue(&state), 0); // 重开后窗口已重置，不会瞬间误报

        // 置 down 后重置令牌也刷新为 pending 并保留 last_ping_at
        state.db.with_conn(|conn| {
            conn.execute("UPDATE heartbeats SET status = 'down' WHERE id = ?1", params![id])
                .unwrap();
        });
        let issued2 = regenerate_token(&state.db, id).unwrap();
        assert_ne!(issued2.plaintext, tok);
        let after_regen = &list(&state.db)[0];
        assert_eq!(after_regen["status"], "pending");
        assert_eq!(after_regen["last_ping_at"].as_str().unwrap(), aged_ping);

        // 部分更新备用渠道与现有主渠道冲突 → 400
        assert!(matches!(
            update(
                &state.db,
                id,
                HeartbeatUpdate {
                    name: None,
                    enabled: None,
                    channel_ids: None,
                    fallback_channel_ids: Some(vec![ch1]),
                    template_id: None,
                    interval_secs: None,
                    grace_secs: None,
                },
            ),
            Err(DomainError::BadRequest(_))
        ));
        assert_eq!(scan_overdue(&state), 0);
    }

    #[test]
    fn builtin_card_timezone_custom_vars_fallback_and_missing_template_fallback() {
        let captured = Arc::new(std::sync::Mutex::new(Vec::<(String, String, MessageFormat)>::new()));
        let cap_cb = Arc::clone(&captured);
        let sender = Arc::new(FakeChannelSender::with_callback(move |_, cfg, msg, _| {
            cap_cb
                .lock()
                .unwrap()
                .push((msg.title.clone(), msg.body.clone(), msg.format));
            // 主渠道 pri (/x) 持续失败以耗尽默认同步重试并触发备用渠道 fb (/y)
            if cfg["url"].as_str().is_some_and(|u| u.ends_with("/x")) {
                FakeChannelSender::fail("pri down")
            } else {
                FakeChannelSender::ok()
            }
        }));
        let (_tmp, state, tpl_custom, ch1, ch2) = setup_with_sender(sender);
        // 内置卡片（从未上报过，配主备渠道）
        let (hb_builtin, issued_b) = create(
            &state.db,
            HeartbeatCreate {
                name: "nightly-db",
                enabled: true,
                channel_ids: vec![ch1],
                fallback_channel_ids: vec![ch2],
                template_id: None,
                interval_secs: 30,
                grace_secs: 10,
            },
        )
        .unwrap();
        state.db.with_conn(|conn| {
            conn.execute(
                "UPDATE heartbeats SET created_at = datetime('now', '-120 seconds'), since_at = datetime('now', '-120 seconds') WHERE id = ?1",
                params![hb_builtin],
            )
            .unwrap();
        });
        assert_eq!(scan_overdue(&state), 1);
        assert_eq!(scan_overdue(&state), 0); // 不重复告警

        // 恢复上报
        let (code, rbody, _) = ping(&state, &mk_req(&format!("/hb/{}", issued_b.plaintext), Value::Null));
        assert_eq!(code, 200);
        assert_eq!(rbody["recovered"], true);

        let msgs = captured.lock().unwrap().clone();
        assert_eq!(msgs[0].0, "🔴【失联告警】nightly-db 超时未上报");
        assert!(msgs[0].1.contains("从未上报"));
        assert!(msgs[0].1.contains("(UTC+8)"));
        assert_eq!(msgs[0].2, MessageFormat::Markdown);
        // 前 4 次为主渠道首发送+3次重试，第 5 次为备用渠道 down 成功，之后主渠道4次失败+备用渠道恢复成功
        let rec_msg = msgs
            .iter()
            .find(|(t, _, _)| t == "🟢【恢复通知】nightly-db 已恢复上报")
            .expect("expected recovered card");
        assert!(rec_msg.1.contains("(UTC+8)"));

        // 核验备用渠道降级写入 task_id = NULL, is_fallback = 1
        let fb_logs: Vec<(Option<i64>, i64, String)> = state.db.with_conn(|conn| {
            conn.prepare("SELECT task_id, is_fallback, status FROM push_logs ORDER BY id")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .unwrap()
                .flatten()
                .collect()
        });
        assert_eq!(fb_logs[0], (None, 0, "failed".into()));
        assert_eq!(fb_logs[1], (None, 1, "ok".into()));

        // 自定义模板携带完整 12 个上下文变量
        let (hb_custom, issued_c) = create(
            &state.db,
            HeartbeatCreate {
                name: "custom-job",
                enabled: true,
                channel_ids: vec![ch2],
                fallback_channel_ids: vec![],
                template_id: Some(tpl_custom),
                interval_secs: 30,
                grace_secs: 10,
            },
        )
        .unwrap();
        ping(&state, &mk_req(&format!("/hb/{}", issued_c.plaintext), Value::Null));
        state.db.with_conn(|conn| {
            conn.execute(
                "UPDATE heartbeats SET last_ping_at = datetime('now', '-120 seconds'), since_at = datetime('now', '-120 seconds') WHERE id = ?1",
                params![hb_custom],
            )
            .unwrap();
        });
        assert_eq!(scan_overdue(&state), 1);
        let custom_body = captured.lock().unwrap().last().unwrap().1.clone();
        let parts: Vec<&str> = custom_body.split('|').collect();
        assert_eq!(parts.len(), 11);
        assert_eq!(parts[0], "down");
        assert_eq!(parts[1], "heartbeat_down");
        assert_eq!(parts[2], "30");
        assert_eq!(parts[3], "10");
        assert!(parts[4].parse::<i64>().unwrap() >= 70);
        assert_eq!(parts[5], "0");
        assert!(NaiveDateTime::parse_from_str(parts[6], "%Y-%m-%d %H:%M:%S").is_ok());
        assert!(NaiveDateTime::parse_from_str(parts[7], "%Y-%m-%d %H:%M:%S").is_ok());
        assert!(NaiveDateTime::parse_from_str(parts[8], "%Y-%m-%d %H:%M:%S").is_ok());
        assert!(NaiveDateTime::parse_from_str(parts[9], "%Y-%m-%d %H:%M:%S").is_ok());
        assert_eq!(parts[10], "UTC+8");

        // 引用的自定义模板意外缺失时回退内置卡片，不丢告警
        let snap = load_snapshot(&state.db, hb_custom).unwrap();
        state.db.with_conn(|conn| {
            conn.execute("UPDATE templates SET id = 999 WHERE id = ?1", params![tpl_custom])
                .ok();
        });
        let fallback_snap = HeartbeatSnapshot {
            template_id: Some(888),
            ..snap
        };
        let fallback_msg = build_heartbeat_message(
            &state.db,
            &fallback_snap,
            HeartbeatAlertKind::Down,
            Utc::now(),
            Some(95),
            None,
        )
        .unwrap();
        assert_eq!(fallback_msg.title, "🔴【失联告警】custom-job 超时未上报");
        assert_eq!(fallback_msg.format, MessageFormat::Markdown);
        assert_eq!(fmt_duration_zh(45), "45秒");
        assert_eq!(fmt_duration_zh(125), "2分05秒");
        assert_eq!(fmt_duration_zh(4500), "1小时15分");
        assert_eq!(fmt_duration_zh(93_600), "1天02小时");
    }
}
