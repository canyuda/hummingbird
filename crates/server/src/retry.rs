// 重试策略 module（#c4）：集中默认值、边界、严格校验、宽松读取、指数退避与状态转移。
// 所有后端默认与边界均由此处单一来源提供，消除跨文件副本与注释约定。

use serde_json::{json, Value};

/// 与 db.rs 任务表默认值共用的规范化 JSON 常量
pub const DEFAULT_JSON: &str = r#"{"enabled":true,"max":3,"mode":"sync","base_ms":1000}"#;

pub const MAX_LIMIT: i64 = 10; // max 边界 0..=10（提案 D5）
pub const BASE_MIN_MS: i64 = 100; // base_ms 边界（提案 D5）
pub const BASE_MAX_MS: i64 = 60_000;
pub const DRAIN_BATCH: usize = 20; // 单次 drain 上限（提案 D7）
pub const STALE_SECS: i64 = 3600; // 异步重试队列滞留过期窗口：1h（提案 D8）
pub const DEFERRED_STALE_SECS: i64 = 86_400; // 静默/限频延后条目滞留过期窗口：24h
pub const KIND_RETRY: &str = "retry";
pub const KIND_DEFERRED: &str = "deferred";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RetryMode {
    Sync,
    Async,
}

impl RetryMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            RetryMode::Sync => "sync",
            RetryMode::Async => "async",
        }
    }
}

/// 任务级重试策略（tasks.retry_json）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetryPolicy {
    pub enabled: bool,
    pub max: u32,
    pub mode: RetryMode,
    pub base_ms: u64,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            max: 3,
            mode: RetryMode::Sync,
            base_ms: 1000,
        }
    }
}

/// 单次发送失败后的策略决策（同步循环与异步 drain 共用）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RetryDecision {
    Wait { delay_ms: u64, next_retry_index: u32 },
    Exhausted { retries: u32 },
}

impl RetryPolicy {
    /// 写入侧严格校验（fail fast，越界返回错误文案供 400 响应）
    pub fn from_input(v: &Value) -> Result<Self, String> {
        let obj = v.as_object().ok_or("retry: object required")?;
        let def = Self::default();
        let enabled = obj.get("enabled").and_then(Value::as_bool).unwrap_or(def.enabled);
        let max = obj.get("max").and_then(Value::as_i64).unwrap_or(def.max as i64);
        if !(0..=MAX_LIMIT).contains(&max) {
            return Err(format!("retry.max must be 0..={MAX_LIMIT}"));
        }
        let mode = match obj.get("mode").and_then(Value::as_str).unwrap_or(def.mode.as_str()) {
            "sync" => RetryMode::Sync,
            "async" => RetryMode::Async,
            _ => return Err("retry.mode must be sync or async".into()),
        };
        let base_ms = obj.get("base_ms").and_then(Value::as_i64).unwrap_or(def.base_ms as i64);
        if !(BASE_MIN_MS..=BASE_MAX_MS).contains(&base_ms) {
            return Err(format!("retry.base_ms must be {BASE_MIN_MS}..={BASE_MAX_MS}"));
        }
        Ok(Self {
            enabled,
            max: max as u32,
            mode,
            base_ms: base_ms as u64,
        })
    }

    /// 读取侧宽松解析：缺省字段或坏数据逐项回退默认并 clamp，推送与列表永不崩溃
    pub fn from_stored(s: &str) -> Self {
        let def = Self::default();
        let v: Value = serde_json::from_str(s).unwrap_or_else(|_| json!({}));
        let mode = match v["mode"].as_str() {
            Some("async") => RetryMode::Async,
            _ => RetryMode::Sync,
        };
        Self {
            enabled: v["enabled"].as_bool().unwrap_or(def.enabled),
            max: v["max"].as_i64().unwrap_or(def.max as i64).clamp(0, MAX_LIMIT) as u32,
            mode,
            base_ms: v["base_ms"]
                .as_i64()
                .unwrap_or(def.base_ms as i64)
                .clamp(BASE_MIN_MS, BASE_MAX_MS) as u64,
        }
    }

    pub fn to_json_value(&self) -> Value {
        json!({
            "enabled": self.enabled,
            "max": self.max,
            "mode": self.mode.as_str(),
            "base_ms": self.base_ms,
        })
    }

    pub fn to_json_string(&self) -> String {
        self.to_json_value().to_string()
    }

    pub fn active(&self) -> bool {
        self.enabled && self.max > 0
    }

    pub fn is_async(&self) -> bool {
        self.mode == RetryMode::Async
    }

    /// 已完成 `attempts_done` 次尝试（含首发）且均失败时，判定继续退避等待或终态耗尽
    pub fn next_after_failure(&self, attempts_done: u32) -> RetryDecision {
        if !self.active() {
            return RetryDecision::Exhausted { retries: 0 };
        }
        if attempts_done <= self.max {
            RetryDecision::Wait {
                delay_ms: backoff_ms(self.base_ms, attempts_done),
                next_retry_index: attempts_done,
            }
        } else {
            RetryDecision::Exhausted { retries: self.max }
        }
    }
}

/// 指数退避：第 n 次重试前的等待毫秒 = base × 2^(n-1)（无 jitter）
pub fn backoff_ms(base_ms: u64, retry_index: u32) -> u64 {
    base_ms.saturating_mul(1u64 << retry_index.saturating_sub(1).min(31))
}

/// 毫秒 → SQLite datetime 修饰符（向上取整到整秒，确保正延迟在 datetime('now') 下严格位于未来，
/// 既避免 base_ms < 1000 退化为 0 秒立即重投，也保证 drain 乐观占位一定改写 next_retry_at）
pub fn ms_modifier(ms: u64) -> String {
    format!("+{} seconds", ms.div_ceil(1000))
}

/// 过期异步重试日志的真实已重试次数（attempts 含首发，因此 retries = attempts - 1）
pub fn expired_retries(attempts: i64) -> i64 {
    (attempts - 1).max(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_matches_default_json() {
        let from_const: Value = serde_json::from_str(DEFAULT_JSON).unwrap();
        assert_eq!(RetryPolicy::default().to_json_value(), from_const);
    }

    #[test]
    fn from_input_valid_and_bounds() {
        // 空对象 → 全默认
        assert_eq!(RetryPolicy::from_input(&json!({})).unwrap(), RetryPolicy::default());

        // 完整合法对象
        let p = RetryPolicy::from_input(&json!({
            "enabled": true,
            "max": 5,
            "mode": "async",
            "base_ms": 2000
        }))
        .unwrap();
        assert_eq!(p.max, 5);
        assert!(p.is_async());
        assert_eq!(p.base_ms, 2000);
        assert!(p.to_json_string().contains("\"max\":5"));

        // 越界 / 非法值 fail fast
        assert!(RetryPolicy::from_input(&json!({"max": 11})).unwrap_err().contains("0..=10"));
        assert!(RetryPolicy::from_input(&json!({"max": -1})).unwrap_err().contains("0..=10"));
        assert!(RetryPolicy::from_input(&json!({"base_ms": 50}))
            .unwrap_err()
            .contains("100..=60000"));
        assert!(RetryPolicy::from_input(&json!({"base_ms": 60_001}))
            .unwrap_err()
            .contains("100..=60000"));
        assert!(RetryPolicy::from_input(&json!({"mode": "later"}))
            .unwrap_err()
            .contains("sync or async"));
        assert!(RetryPolicy::from_input(&json!("x")).is_err());
    }

    #[test]
    fn from_stored_fallback_and_clamp() {
        assert_eq!(RetryPolicy::from_stored("not json"), RetryPolicy::default());
        assert_eq!(RetryPolicy::from_stored("{}"), RetryPolicy::default());

        let clamped = RetryPolicy::from_stored(r#"{"enabled":true,"max":99,"mode":"async","base_ms":5}"#);
        assert_eq!(clamped.max, 10);
        assert_eq!(clamped.mode, RetryMode::Async);
        assert_eq!(clamped.base_ms, 100);

        let disabled = RetryPolicy::from_stored(r#"{"max":0}"#);
        assert!(!disabled.active());
    }

    #[test]
    fn backoff_sequence() {
        assert_eq!(backoff_ms(1000, 1), 1000);
        assert_eq!(backoff_ms(1000, 2), 2000);
        assert_eq!(backoff_ms(1000, 3), 4000);
        assert_eq!(backoff_ms(1000, 10), 512_000);
        assert_eq!(backoff_ms(100, 1), 100);
        assert_eq!(backoff_ms(60_000, 10), 30_720_000);
    }

    #[test]
    fn next_after_failure_transitions() {
        let disabled = RetryPolicy { enabled: false, max: 3, ..Default::default() };
        assert_eq!(disabled.next_after_failure(1), RetryDecision::Exhausted { retries: 0 });

        let zero_max = RetryPolicy { enabled: true, max: 0, ..Default::default() };
        assert_eq!(zero_max.next_after_failure(1), RetryDecision::Exhausted { retries: 0 });

        let one = RetryPolicy { enabled: true, max: 1, base_ms: 200, ..Default::default() };
        assert_eq!(
            one.next_after_failure(1),
            RetryDecision::Wait { delay_ms: 200, next_retry_index: 1 }
        );
        assert_eq!(one.next_after_failure(2), RetryDecision::Exhausted { retries: 1 });

        let three = RetryPolicy { enabled: true, max: 3, base_ms: 100, ..Default::default() };
        assert_eq!(
            three.next_after_failure(2),
            RetryDecision::Wait { delay_ms: 200, next_retry_index: 2 }
        );
        assert_eq!(
            three.next_after_failure(3),
            RetryDecision::Wait { delay_ms: 400, next_retry_index: 3 }
        );
        assert_eq!(three.next_after_failure(4), RetryDecision::Exhausted { retries: 3 });
    }

    #[test]
    fn expired_retries_counts_actual_retries() {
        assert_eq!(expired_retries(1), 0);
        assert_eq!(expired_retries(2), 1);
        assert_eq!(expired_retries(0), 0);
    }

    #[test]
    fn ms_modifier_rounds_subsecond_up_to_whole_seconds() {
        assert_eq!(ms_modifier(0), "+0 seconds");
        assert_eq!(ms_modifier(1), "+1 seconds");
        assert_eq!(ms_modifier(100), "+1 seconds");
        assert_eq!(ms_modifier(999), "+1 seconds");
        assert_eq!(ms_modifier(1000), "+1 seconds");
        assert_eq!(ms_modifier(1001), "+2 seconds");
        assert_eq!(ms_modifier(5000), "+5 seconds");
    }
}
