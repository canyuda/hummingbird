// 告警降噪 module（openspec expand-gateway-capabilities）：
// 集中承载任务级去重冷却（DedupCache 进程内存表）与静默时段（QuietHours 纯整数偏移计算）。
// 约束：不引入时区数据库 crate，保持 chrono default-features = false（仅 UTC）。

use crate::auth;
use chrono::{DateTime, Timelike, Utc};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// 与 db.rs tasks.policy_json 默认值保持一致的规范化 JSON 常量
pub const DEFAULT_POLICY_JSON: &str = r#"{"cooldown_secs":0,"quiet_hours":null}"#;
pub const MAX_COOLDOWN_SECS: i64 = 86_400; // 最长去重冷却 24 小时
const MIN_TZ_OFFSET: i64 = -720; // UTC-12:00
const MAX_TZ_OFFSET: i64 = 840; // UTC+14:00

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
    pub fn is_suppressed(&self, key: &str) -> bool {
        let now = Instant::now();
        self.entries
            .lock()
            .unwrap()
            .get(key)
            .is_some_and(|exp| now < *exp)
    }

    /// 写入去重冷却有效期（仅在消息真正进入发送或入队后调用）
    pub fn mark(&self, key: &str, cooldown_secs: u64) {
        if cooldown_secs == 0 {
            return;
        }
        self.entries
            .lock()
            .unwrap()
            .insert(key.to_string(), Instant::now() + Duration::from_secs(cooldown_secs));
    }

    /// 判断键是否在冷却窗口内；未命中时立即写入新有效期并返回 false。
    #[allow(dead_code)]
    pub fn check_and_mark(&self, key: &str, cooldown_secs: u64) -> bool {
        self.check_and_mark_at(key, cooldown_secs, Instant::now())
    }

    pub fn check_and_mark_at(&self, key: &str, cooldown_secs: u64, now: Instant) -> bool {
        if cooldown_secs == 0 {
            return false;
        }
        let mut map = self.entries.lock().unwrap();
        if let Some(exp) = map.get(key) {
            if now < *exp {
                return true;
            }
        }
        map.insert(key.to_string(), now + Duration::from_secs(cooldown_secs));
        false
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

        assert!(!cache.check_and_mark_at(&k_disk, 60, t0));
        assert!(cache.check_and_mark_at(&k_disk, 60, t0 + Duration::from_secs(30)));
        // 不同键互不影响
        assert!(!cache.check_and_mark_at(&k_cpu, 60, t0 + Duration::from_secs(30)));
        // 过期后重新放行
        assert!(!cache.check_and_mark_at(&k_disk, 60, t0 + Duration::from_secs(60)));
        assert_eq!(cache.prune_expired_at(t0 + Duration::from_secs(121)), 2);

        // 未传 dedup_key 时按内容哈希区分
        let h1 = DedupCache::make_key(1, 1, None, "A", "body1");
        let h2 = DedupCache::make_key(1, 1, Some(""), "A", "body1");
        let h3 = DedupCache::make_key(1, 1, None, "A", "body2");
        assert_eq!(h1, h2);
        assert_ne!(h1, h3);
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
}
