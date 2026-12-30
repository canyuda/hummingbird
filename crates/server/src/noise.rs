// 告警降噪 module（openspec expand-gateway-capabilities）：
// 集中承载任务级去重冷却（DedupCache 进程内存表）与静默时段（QuietHours 纯整数偏移计算）。
// 约束：不引入时区数据库 crate，保持 chrono default-features = false（仅 UTC）。

use crate::auth;
use crate::db::Db;
use chrono::{DateTime, Timelike, Utc};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// 与 db.rs tasks.policy_json 默认值保持一致的规范化 JSON 常量
pub const DEFAULT_POLICY_JSON: &str = r#"{"cooldown_secs":0,"quiet_hours":null}"#;
pub const MAX_COOLDOWN_SECS: i64 = 86_400; // 最长去重冷却 24 小时
const MIN_TZ_OFFSET: i64 = -720; // UTC-12:00
const MAX_TZ_OFFSET: i64 = 840; // UTC+14:00
/// 全站显示时区默认偏移（分钟，默认 UTC+8 = 480）
pub const DEFAULT_DISPLAY_TZ_OFFSET_MIN: i64 = 480;
pub const DEFAULT_DISPLAY_TZ_OFFSET_MIN_STR: &str = "480";

/// 校验全局显示时区偏移（整数或数字字符串，单位分钟，-720..=840）
pub fn validate_display_tz_offset(v: &Value) -> Result<String, String> {
    let parsed = match v {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    };
    match parsed {
        Some(m) if (MIN_TZ_OFFSET..=MAX_TZ_OFFSET).contains(&m) => Ok(m.to_string()),
        _ => Err(format!(
            "display_tz_offset_min must be an integer in {MIN_TZ_OFFSET}..={MAX_TZ_OFFSET}"
        )),
    }
}

/// 读取 settings 中的全局显示时区偏移（缺省或损坏回退 DEFAULT_DISPLAY_TZ_OFFSET_MIN）
pub fn load_display_tz_offset_min(db: &Db) -> i64 {
    db.with_conn(|conn| {
        conn.query_row(
            "SELECT value FROM settings WHERE key = 'display_tz_offset_min'",
            [],
            |r| r.get::<_, String>(0),
        )
        .ok()
        .and_then(|s| s.trim().parse::<i64>().ok())
        .filter(|m| (MIN_TZ_OFFSET..=MAX_TZ_OFFSET).contains(m))
        .unwrap_or(DEFAULT_DISPLAY_TZ_OFFSET_MIN)
    })
}

/// 生成时区标签，如 `UTC`、`UTC+8`、`UTC+5:30`、`UTC-5`
pub fn tz_label(offset_min: i64) -> String {
    if offset_min == 0 {
        return "UTC".into();
    }
    let sign = if offset_min > 0 { '+' } else { '-' };
    let abs = offset_min.abs();
    let h = abs / 60;
    let m = abs % 60;
    if m == 0 {
        format!("UTC{sign}{h}")
    } else {
        format!("UTC{sign}{h}:{m:02}")
    }
}

/// 将库内 UTC 时间字符串（`YYYY-MM-DD HH:MM:SS`）按整数分钟偏移转换为本地显示时间字符串
pub fn shift_utc_str(utc_str: &str, offset_min: i64) -> String {
    let Ok(dt) = chrono::NaiveDateTime::parse_from_str(utc_str.trim(), "%Y-%m-%d %H:%M:%S") else {
        return utc_str.to_string();
    };
    (dt + chrono::Duration::minutes(offset_min))
        .format("%Y-%m-%d %H:%M:%S")
        .to_string()
}

/// 将库内 UTC 时间字符串格式化为 `YYYY-MM-DD HH:MM:SS (UTC+8)`
pub fn format_utc_with_tz(utc_str: &str, offset_min: i64) -> String {
    format!("{} ({})", shift_utc_str(utc_str, offset_min), tz_label(offset_min))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuietAction {
    Drop,
    Defer,
}

impl QuietAction {
    pub fn as_str(self) -> &'static str {
        match self {
            QuietAction::Drop => "drop",
            QuietAction::Defer => "defer",
        }
    }
}

/// 静默时段判定结果
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuietOutcome {
    Drop,
    Defer { until_utc: DateTime<Utc> },
}

/// 任务级静默时段配置
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuietHours {
    pub start: String,
    pub end: String,
    pub tz_offset_min: i32,
    pub action: QuietAction,
    start_min: i32,
    end_min: i32,
}

fn parse_hhmm(s: &str) -> Result<(String, i32), String> {
    let bytes = s.as_bytes();
    if bytes.len() != 5 || bytes[2] != b':' {
        return Err(format!("quiet_hours time must be HH:MM, got '{s}'"));
    }
    let hh = s[0..2]
        .parse::<i32>()
        .map_err(|_| format!("quiet_hours invalid hour in '{s}'"))?;
    let mm = s[3..5]
        .parse::<i32>()
        .map_err(|_| format!("quiet_hours invalid minute in '{s}'"))?;
    if !((0..=23).contains(&hh) && (0..=59).contains(&mm)) {
        return Err(format!("quiet_hours time out of range: '{s}'"));
    }
    Ok((format!("{hh:02}:{mm:02}"), hh * 60 + mm))
}

impl QuietHours {
    /// 写入侧严格校验（非法输入返回错误文案供 400 响应）
    pub fn from_input(v: &Value) -> Result<Self, String> {
        let obj = v.as_object().ok_or("quiet_hours must be object or null")?;
        let start_raw = obj
            .get("start")
            .and_then(Value::as_str)
            .ok_or("quiet_hours.start required")?;
        let end_raw = obj
            .get("end")
            .and_then(Value::as_str)
            .ok_or("quiet_hours.end required")?;
        let (start, start_min) = parse_hhmm(start_raw)?;
        let (end, end_min) = parse_hhmm(end_raw)?;
        if start_min == end_min {
            return Err("quiet_hours start and end cannot be equal".into());
        }
        let tz_offset_min = match obj.get("tz_offset_min") {
            None | Some(Value::Null) => 0,
            Some(x) => {
                let n = x
                    .as_i64()
                    .ok_or("quiet_hours.tz_offset_min must be integer")?;
                if !(MIN_TZ_OFFSET..=MAX_TZ_OFFSET).contains(&n) {
                    return Err(format!(
                        "quiet_hours.tz_offset_min must be {MIN_TZ_OFFSET}..={MAX_TZ_OFFSET}"
                    ));
                }
                n as i32
            }
        };
        let action = match obj.get("action") {
            None | Some(Value::Null) => QuietAction::Defer,
            Some(x) => match x.as_str() {
                Some("drop") => QuietAction::Drop,
                Some("defer") => QuietAction::Defer,
                _ => return Err("quiet_hours.action must be drop or defer".into()),
            },
        };
        Ok(Self {
            start,
            end,
            tz_offset_min,
            action,
            start_min,
            end_min,
        })
    }

    pub fn to_json_value(&self) -> Value {
        json!({
            "start": self.start,
            "end": self.end,
            "tz_offset_min": self.tz_offset_min,
            "action": self.action.as_str(),
        })
    }

    /// 判断给定 UTC 时刻是否落在静默时段内；若命中返回 drop 或 defer（精确到窗口结束 UTC 时刻）
    pub fn check_at(&self, now_utc: DateTime<Utc>) -> Option<QuietOutcome> {
        let local = now_utc + chrono::Duration::minutes(self.tz_offset_min as i64);
        let cur_min = (local.hour() as i32) * 60 + (local.minute() as i32);
        let in_window = if self.start_min < self.end_min {
            cur_min >= self.start_min && cur_min < self.end_min
        } else {
            // 跨午夜窗口，例如 23:00 - 07:00
            cur_min >= self.start_min || cur_min < self.end_min
        };
        if !in_window {
            return None;
        }
        match self.action {
            QuietAction::Drop => Some(QuietOutcome::Drop),
            QuietAction::Defer => {
                let mins_left = if cur_min < self.end_min {
                    self.end_min - cur_min
                } else {
                    (1440 - cur_min) + self.end_min
                };
                let wait_secs = (mins_left as i64) * 60 - (local.second() as i64);
                let until_utc = now_utc + chrono::Duration::seconds(wait_secs.max(1));
                Some(QuietOutcome::Defer { until_utc })
            }
        }
    }
}

/// 任务级降噪策略（tasks.policy_json）
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TaskPolicy {
    pub cooldown_secs: u64,
    pub quiet_hours: Option<QuietHours>,
}

impl TaskPolicy {
    /// 写入侧严格校验（fail fast，越界/非法输入返回错误文案供 400 响应）
    pub fn from_input(v: &Value) -> Result<Self, String> {
        let obj = v.as_object().ok_or("policy: object required")?;
        let cooldown_secs = match obj.get("cooldown_secs") {
            None | Some(Value::Null) => 0,
            Some(x) => {
                let n = x.as_i64().ok_or("policy.cooldown_secs must be integer")?;
                if !(0..=MAX_COOLDOWN_SECS).contains(&n) {
                    return Err(format!("policy.cooldown_secs must be 0..={MAX_COOLDOWN_SECS}"));
                }
                n as u64
            }
        };
        let quiet_hours = match obj.get("quiet_hours") {
            None | Some(Value::Null) => None,
            Some(qh) => Some(QuietHours::from_input(qh)?),
        };
        Ok(Self {
            cooldown_secs,
            quiet_hours,
        })
    }

    /// 读取侧宽松解析：损坏数据回退默认，保证推送与列表永不崩溃
    pub fn from_stored(s: &str) -> Self {
        let v: Value = serde_json::from_str(s).unwrap_or_else(|_| json!({}));
        let cooldown_secs = v["cooldown_secs"]
            .as_i64()
            .unwrap_or(0)
            .clamp(0, MAX_COOLDOWN_SECS) as u64;
        let quiet_hours = v
            .get("quiet_hours")
            .filter(|q| !q.is_null())
            .and_then(|q| QuietHours::from_input(q).ok());
        Self {
            cooldown_secs,
            quiet_hours,
        }
    }

    pub fn to_json_value(&self) -> Value {
        json!({
            "cooldown_secs": self.cooldown_secs,
            "quiet_hours": self.quiet_hours.as_ref().map(QuietHours::to_json_value),
        })
    }

    pub fn to_json_string(&self) -> String {
        self.to_json_value().to_string()
    }
}

/// 进程内存去重冷却表：仅记录键 -> 过期时刻，由单定时线程周期清扫过期项
#[derive(Default)]
pub struct DedupCache {
    entries: Mutex<HashMap<String, Instant>>,
}

impl DedupCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// 构造去重键：显式传递 dedup_key 时优先使用；否则对模板 id 与渲染标题/正文取 SHA-256
    pub fn make_key(
        task_id: i64,
        template_id: i64,
        dedup_key: Option<&str>,
        title: &str,
        body: &str,
    ) -> String {
        if let Some(k) = dedup_key.map(str::trim).filter(|k| !k.is_empty()) {
            format!("{task_id}:k:{k}")
        } else {
            let digest = auth::sha256_hex(&format!("{template_id}\0{title}\0{body}"));
            format!("{task_id}:h:{digest}")
        }
    }

    /// 仅检查键是否在冷却窗口内，不写入有效期
    pub fn is_suppressed_at(&self, key: &str, now: Instant) -> bool {
        self.entries
            .lock()
            .unwrap()
            .get(key)
            .is_some_and(|exp| now < *exp)
    }

    /// 写入去重冷却有效期（仅在消息真正进入发送或延迟入队后调用）
    pub fn mark_at(&self, key: &str, cooldown_secs: u64, now: Instant) {
        if cooldown_secs == 0 {
            return;
        }
        self.entries
            .lock()
            .unwrap()
            .insert(key.to_string(), now + Duration::from_secs(cooldown_secs));
    }

    /// 清理过期条目，返回移除数量
    pub fn prune_expired(&self) -> usize {
        self.prune_expired_at(Instant::now())
    }

    pub fn prune_expired_at(&self, now: Instant) -> usize {
        let mut map = self.entries.lock().unwrap();
        let before = map.len();
        map.retain(|_, exp| now < *exp);
        before - map.len()
    }
}

// ---------------------------------------------------------------------------
// 全局维护模式与统一时间参数化抑制判定门
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MaintenanceMode {
    #[default]
    Off,
    Drop,
    Defer,
}

impl MaintenanceMode {
    pub fn from_input(v: &Value) -> Result<Self, String> {
        let s = v.as_str().map(str::trim).unwrap_or("");
        match s {
            "off" => Ok(Self::Off),
            "drop" => Ok(Self::Drop),
            "defer" => Ok(Self::Defer),
            _ => Err("maintenance_mode must be off, drop or defer".into()),
        }
    }

    pub fn from_stored(s: &str) -> Self {
        match s.trim() {
            "drop" => Self::Drop,
            "defer" => Self::Defer,
            _ => Self::Off,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Drop => "drop",
            Self::Defer => "defer",
        }
    }
}

/// 校验并归一化 maintenance_until 为 "" 或 UTC "%Y-%m-%d %H:%M:%S"
pub fn normalize_maintenance_until(v: &Value) -> Result<String, String> {
    let s = match v {
        Value::Null => "",
        Value::String(s) => s.trim(),
        _ => return Err("maintenance_until must be empty or UTC datetime".into()),
    };
    if s.is_empty() {
        return Ok(String::new());
    }
    if let Ok(dt) = chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S") {
        return Ok(dt.format("%Y-%m-%d %H:%M:%S").to_string());
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Ok(dt.with_timezone(&Utc).format("%Y-%m-%d %H:%M:%S").to_string());
    }
    Err("maintenance_until must be 'YYYY-MM-DD HH:MM:SS' or RFC3339 UTC".into())
}

fn parse_stored_utc(raw: &str) -> Option<DateTime<Utc>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(dt) = chrono::NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M:%S") {
        return Some(dt.and_utc());
    }
    DateTime::parse_from_rfc3339(trimmed)
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MaintenanceWindow {
    pub mode: MaintenanceMode,
    pub until: Option<DateTime<Utc>>,
}

impl MaintenanceWindow {
    pub fn from_stored(mode_raw: &str, until_raw: &str) -> Self {
        Self {
            mode: MaintenanceMode::from_stored(mode_raw),
            until: parse_stored_utc(until_raw),
        }
    }

    pub fn load_from_conn(conn: &Connection) -> Self {
        let mode: String = conn
            .query_row("SELECT value FROM settings WHERE key = 'maintenance_mode'", [], |r| r.get(0))
            .unwrap_or_else(|_| "off".into());
        let until: String = conn
            .query_row("SELECT value FROM settings WHERE key = 'maintenance_until'", [], |r| r.get(0))
            .unwrap_or_default();
        Self::from_stored(&mode, &until)
    }

    pub fn load(db: &Db) -> Self {
        db.with_conn(Self::load_from_conn)
    }

    pub fn is_active_at(&self, now_utc: DateTime<Utc>) -> bool {
        self.mode != MaintenanceMode::Off && self.until.is_none_or(|u| u > now_utc)
    }

    /// 维护激活且存在截止时间时，返回距到期唤醒的剩余时长（至少 50ms）；无限期或未激活返回 None
    pub fn remaining_until(&self, now_utc: DateTime<Utc>) -> Option<Duration> {
        if !self.is_active_at(now_utc) {
            return None;
        }
        let until = self.until?;
        let rem = (until - now_utc).to_std().unwrap_or(Duration::ZERO);
        Some(rem.max(Duration::from_millis(50)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuppressionReason {
    Maintenance,
    QuietHours,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SuppressionDecision {
    Deliver,
    Deduped,
    Silenced {
        reason: SuppressionReason,
    },
    Defer {
        until_utc: String,
        reason: SuppressionReason,
    },
}

/// 统一抑制判定门（显式时钟参数化）：
/// 规则顺序与不变量：去重冷却查重 → 全局维护窗口 → 任务静默时段；
/// 维护 drop 与静默 drop 不消耗去重冷却，defer 与 deliver 写入去重冷却。
pub fn evaluate_suppression(
    maint: &MaintenanceWindow,
    policy: &TaskPolicy,
    dedup: &DedupCache,
    dedup_key: Option<&str>,
    now_utc: DateTime<Utc>,
    mono_now: Instant,
) -> SuppressionDecision {
    let active_key = (policy.cooldown_secs > 0)
        .then_some(dedup_key)
        .flatten();
    if let Some(key) = active_key {
        if dedup.is_suppressed_at(key, mono_now) {
            return SuppressionDecision::Deduped;
        }
    }

    if maint.is_active_at(now_utc) {
        match maint.mode {
            MaintenanceMode::Drop => {
                return SuppressionDecision::Silenced {
                    reason: SuppressionReason::Maintenance,
                };
            }
            MaintenanceMode::Defer => {
                if let Some(key) = active_key {
                    dedup.mark_at(key, policy.cooldown_secs, mono_now);
                }
                let until_utc = maint
                    .until
                    .unwrap_or_else(|| now_utc + chrono::Duration::minutes(10))
                    .format("%Y-%m-%d %H:%M:%S")
                    .to_string();
                return SuppressionDecision::Defer {
                    until_utc,
                    reason: SuppressionReason::Maintenance,
                };
            }
            MaintenanceMode::Off => {}
        }
    }

    if let Some(qh) = &policy.quiet_hours {
        match qh.check_at(now_utc) {
            Some(QuietOutcome::Drop) => {
                return SuppressionDecision::Silenced {
                    reason: SuppressionReason::QuietHours,
                };
            }
            Some(QuietOutcome::Defer { until_utc }) => {
                if let Some(key) = active_key {
                    dedup.mark_at(key, policy.cooldown_secs, mono_now);
                }
                return SuppressionDecision::Defer {
                    until_utc: until_utc.format("%Y-%m-%d %H:%M:%S").to_string(),
                    reason: SuppressionReason::QuietHours,
                };
            }
            None => {}
        }
    }

    if let Some(key) = active_key {
        dedup.mark_at(key, policy.cooldown_secs, mono_now);
    }
    SuppressionDecision::Deliver
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn default_policy_matches_constant() {
        let from_const: Value = serde_json::from_str(DEFAULT_POLICY_JSON).unwrap();
        assert_eq!(TaskPolicy::default().to_json_value(), from_const);
    }

    #[test]
    fn dedup_cache_suppresses_within_window_and_isolates_keys() {
        let cache = DedupCache::new();
        let t0 = Instant::now();
        let k_disk = DedupCache::make_key(1, 1, Some("disk"), "t", "b");
        let k_cpu = DedupCache::make_key(1, 1, Some("cpu"), "t", "b");

        assert!(!cache.is_suppressed_at(&k_disk, t0));
        cache.mark_at(&k_disk, 60, t0);
        assert!(cache.is_suppressed_at(&k_disk, t0 + Duration::from_secs(30)));
        // 不同键互不影响
        assert!(!cache.is_suppressed_at(&k_cpu, t0 + Duration::from_secs(30)));
        cache.mark_at(&k_cpu, 60, t0 + Duration::from_secs(30));
        // 过期后重新放行
        assert!(!cache.is_suppressed_at(&k_disk, t0 + Duration::from_secs(60)));
        cache.mark_at(&k_disk, 60, t0 + Duration::from_secs(60));
        assert_eq!(cache.prune_expired_at(t0 + Duration::from_secs(121)), 2);

        // 未传 dedup_key 时按内容哈希区分
        let h1 = DedupCache::make_key(1, 1, None, "A", "body1");
        let h2 = DedupCache::make_key(1, 1, Some(""), "A", "body1");
        let h3 = DedupCache::make_key(1, 1, None, "A", "body2");
        assert_eq!(h1, h2);
        assert_ne!(h1, h3);
    }

    #[test]
    fn maintenance_window_parsing_and_expiry_boundary() {
        assert_eq!(MaintenanceMode::from_input(&json!(" drop ")).unwrap(), MaintenanceMode::Drop);
        assert!(MaintenanceMode::from_input(&json!("invalid")).is_err());
        assert_eq!(normalize_maintenance_until(&json!(null)).unwrap(), "");
        assert_eq!(normalize_maintenance_until(&json!("  ")).unwrap(), "");
        assert_eq!(
            normalize_maintenance_until(&json!("2030-01-01T08:00:00+08:00")).unwrap(),
            "2030-01-01 00:00:00"
        );
        assert!(normalize_maintenance_until(&json!("not-a-date")).is_err());

        let until = Utc.with_ymd_and_hms(2026, 6, 1, 12, 0, 0).unwrap();
        let maint = MaintenanceWindow::from_stored("defer", "2026-06-01 12:00:00");
        assert!(maint.is_active_at(until - chrono::Duration::seconds(1)));
        assert_eq!(
            maint.remaining_until(until - chrono::Duration::seconds(5)),
            Some(Duration::from_secs(5))
        );
        assert!(!maint.is_active_at(until));
        assert!(!maint.is_active_at(until + chrono::Duration::seconds(1)));
        assert_eq!(maint.remaining_until(until), None);

        let open_ended = MaintenanceWindow::from_stored("drop", "");
        assert!(open_ended.is_active_at(until));
        assert_eq!(open_ended.remaining_until(until), None);

        let off = MaintenanceWindow::from_stored("off", "2030-01-01 00:00:00");
        assert!(!off.is_active_at(until));
    }

    #[test]
    fn evaluate_suppression_enforces_drop_and_defer_cooldown_invariants() {
        let now_utc = Utc.with_ymd_and_hms(2026, 1, 1, 18, 0, 0).unwrap(); // 当地 02:00 (+08:00)
        let t0 = Instant::now();
        let policy_drop = TaskPolicy::from_input(&json!({
            "cooldown_secs": 60,
            "quiet_hours": {"start": "23:00", "end": "07:00", "tz_offset_min": 480, "action": "drop"}
        }))
        .unwrap();
        let policy_defer = TaskPolicy::from_input(&json!({
            "cooldown_secs": 60,
            "quiet_hours": {"start": "23:00", "end": "07:00", "tz_offset_min": 480, "action": "defer"}
        }))
        .unwrap();
        let policy_plain = TaskPolicy { cooldown_secs: 60, quiet_hours: None };
        let maint_drop = MaintenanceWindow::from_stored("drop", "2026-01-01 19:00:00");
        let maint_defer = MaintenanceWindow::from_stored("defer", "2026-01-01 18:30:00");
        let maint_off = MaintenanceWindow::default();
        let dedup = DedupCache::new();

        // 1) 维护 drop 不消耗去重冷却
        assert_eq!(
            evaluate_suppression(&maint_drop, &policy_plain, &dedup, Some("k1"), now_utc, t0),
            SuppressionDecision::Silenced { reason: SuppressionReason::Maintenance }
        );
        // 2) 静默 drop 也不消耗去重冷却
        assert_eq!(
            evaluate_suppression(&maint_off, &policy_drop, &dedup, Some("k1"), now_utc, t0),
            SuppressionDecision::Silenced { reason: SuppressionReason::QuietHours }
        );
        // 3) 退出 drop 后立即放行，并消耗冷却
        assert_eq!(
            evaluate_suppression(&maint_off, &policy_plain, &dedup, Some("k1"), now_utc, t0),
            SuppressionDecision::Deliver
        );
        assert_eq!(
            evaluate_suppression(&maint_off, &policy_plain, &dedup, Some("k1"), now_utc, t0 + Duration::from_secs(10)),
            SuppressionDecision::Deduped
        );

        // 4) 维护 defer 消耗冷却，优先级高于任务静默时段
        assert_eq!(
            evaluate_suppression(&maint_defer, &policy_defer, &dedup, Some("k2"), now_utc, t0),
            SuppressionDecision::Defer {
                until_utc: "2026-01-01 18:30:00".into(),
                reason: SuppressionReason::Maintenance,
            }
        );
        assert_eq!(
            evaluate_suppression(&maint_off, &policy_plain, &dedup, Some("k2"), now_utc, t0 + Duration::from_secs(5)),
            SuppressionDecision::Deduped
        );

        // 5) 静默 defer 消耗冷却
        assert_eq!(
            evaluate_suppression(&maint_off, &policy_defer, &dedup, Some("k3"), now_utc, t0),
            SuppressionDecision::Defer {
                until_utc: "2026-01-01 23:00:00".into(),
                reason: SuppressionReason::QuietHours,
            }
        );
        assert_eq!(
            evaluate_suppression(&maint_off, &policy_plain, &dedup, Some("k3"), now_utc, t0 + Duration::from_secs(5)),
            SuppressionDecision::Deduped
        );
    }

    #[test]
    fn quiet_hours_cross_midnight_drop_and_defer() {
        let qh_drop = QuietHours::from_input(&json!({
            "start": "23:00",
            "end": "07:00",
            "tz_offset_min": 480,
            "action": "drop"
        }))
        .unwrap();
        // 当地 2026-01-02 02:00 (+08:00) == UTC 2026-01-01 18:00:00
        let local_02 = Utc.with_ymd_and_hms(2026, 1, 1, 18, 0, 0).unwrap();
        assert_eq!(qh_drop.check_at(local_02), Some(QuietOutcome::Drop));
        // 当地 2026-01-02 07:00 (+08:00) == UTC 2026-01-01 23:00:00（结束时刻已出窗口）
        let local_07 = Utc.with_ymd_and_hms(2026, 1, 1, 23, 0, 0).unwrap();
        assert_eq!(qh_drop.check_at(local_07), None);

        let qh_defer = QuietHours::from_input(&json!({
            "start": "23:00",
            "end": "07:00",
            "tz_offset_min": 480,
            "action": "defer"
        }))
        .unwrap();
        // 当地 02:00 defer 到当日 07:00 (+08:00) == UTC 2026-01-01 23:00:00
        assert_eq!(
            qh_defer.check_at(local_02),
            Some(QuietOutcome::Defer { until_utc: local_07 })
        );
        // 当地 23:30:20 (+08:00) == UTC 2026-01-01 15:30:20 -> 次日 07:00 (+08:00)
        let local_2330 = Utc.with_ymd_and_hms(2026, 1, 1, 15, 30, 20).unwrap();
        assert_eq!(
            qh_defer.check_at(local_2330),
            Some(QuietOutcome::Defer { until_utc: local_07 })
        );
    }

    #[test]
    fn quiet_hours_and_policy_reject_invalid_inputs() {
        assert!(TaskPolicy::from_input(&json!({"cooldown_secs": -1})).is_err());
        assert!(TaskPolicy::from_input(&json!({"cooldown_secs": 86_401})).is_err());
        assert!(TaskPolicy::from_input(&json!({"cooldown_secs": "60"})).is_err());
        assert!(TaskPolicy::from_input(&json!({
            "quiet_hours": {"start": "25:00", "end": "07:00", "tz_offset_min": 480, "action": "drop"}
        }))
        .is_err());
        assert!(TaskPolicy::from_input(&json!({
            "quiet_hours": {"start": "23:00", "end": "23:00", "tz_offset_min": 0, "action": "drop"}
        }))
        .is_err());
        assert!(TaskPolicy::from_input(&json!({
            "quiet_hours": {"start": "23:00", "end": "07:00", "tz_offset_min": 900, "action": "drop"}
        }))
        .is_err());
        assert!(TaskPolicy::from_input(&json!({
            "quiet_hours": {"start": "23:00", "end": "07:00", "tz_offset_min": 0, "action": "mute"}
        }))
        .is_err());
        assert_eq!(TaskPolicy::from_stored("corrupt"), TaskPolicy::default());
    }

    #[test]
    fn display_tz_offset_validation_and_formatting() {
        assert_eq!(validate_display_tz_offset(&json!(480)), Ok("480".into()));
        assert_eq!(validate_display_tz_offset(&json!("0")), Ok("0".into()));
        assert_eq!(validate_display_tz_offset(&json!(-720)), Ok("-720".into()));
        assert_eq!(validate_display_tz_offset(&json!(840)), Ok("840".into()));
        assert!(validate_display_tz_offset(&json!(841)).is_err());
        assert!(validate_display_tz_offset(&json!(-721)).is_err());
        assert!(validate_display_tz_offset(&json!("abc")).is_err());
        assert_eq!(tz_label(0), "UTC");
        assert_eq!(tz_label(480), "UTC+8");
        assert_eq!(tz_label(330), "UTC+5:30");
        assert_eq!(tz_label(-300), "UTC-5");
        assert_eq!(
            format_utc_with_tz("2026-12-29 09:52:43", 480),
            "2026-12-29 17:52:43 (UTC+8)"
        );
        assert_eq!(shift_utc_str("not-a-date", 480), "not-a-date");
    }
}
