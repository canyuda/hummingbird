// 渠道投递 module（#c1）：统一短锁读渠道、锁外网络发送、同步退避重试与结果 JSON 组装。
// seam 挂在 AppState.sender：生产接 RealChannelSender，测试接 FakeChannelSender。

use crate::channels::{self, OutMessage, Receipt};
use crate::db::Db;
use crate::retry::{RetryDecision, RetryPolicy};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

pub const MISSING_CHANNEL_ERR: &str = "channel missing/disabled";

/// 渠道发送接缝：两个真实 adapter（生产 HTTP / 测试脚本假发送）
pub trait ChannelSender: Send + Sync {
    fn send(&self, channel_type: &str, config: &Value, msg: &OutMessage) -> Receipt;
}

/// 生产 adapter：直接转调 channels::send
pub struct RealChannelSender;

impl ChannelSender for RealChannelSender {
    fn send(&self, channel_type: &str, config: &Value, msg: &OutMessage) -> Receipt {
        channels::send(channel_type, config, msg)
    }
}

/// 短锁读取出的渠道快照，网络发送时不再持有 DB 锁
pub struct LoadedChannel {
    pub id: i64,
    pub name: String,
    pub ctype: String,
    pub config: Value,
}

/// 单渠道投递结果（统一 push 与 test 响应序列化）
#[derive(Debug, Clone)]
pub struct DeliveryOutcome {
    pub channel_id: i64,
    pub channel_name: String,
    pub ok: bool,
    pub via_proxy: bool,
    pub error: Option<String>,
    pub cost_ms: u64,
    pub retries: u32,
    pub missing: bool,
}

impl DeliveryOutcome {
    pub fn missing(channel_id: i64) -> Self {
        Self {
            channel_id,
            channel_name: format!("#{channel_id}"),
            ok: false,
            via_proxy: false,
            error: Some(MISSING_CHANNEL_ERR.into()),
            cost_ms: 0,
            retries: 0,
            missing: true,
        }
    }

    pub fn to_push_result_json(&self, msg_idx: usize, template_ref: &str) -> Value {
        if self.missing {
            return json!({
                "msg": msg_idx,
                "template": template_ref,
                "channel": self.channel_name,
                "status": "failed",
                "retries": 0,
                "error": self.error,
            });
        }
        json!({
            "msg": msg_idx,
            "template": template_ref,
            "channel": self.channel_name,
            "status": if self.ok { "ok" } else { "failed" },
            "via_proxy": self.via_proxy,
            "retries": self.retries,
            "error": self.error,
            "cost_ms": self.cost_ms,
        })
    }

    pub fn to_test_result_json(&self, template_name: &str) -> Value {
        if self.missing {
            return json!({
                "template": template_name,
                "channel": self.channel_name,
                "status": "failed",
                "error": self.error,
            });
        }
        json!({
            "template": template_name,
            "channel": self.channel_name,
            "status": if self.ok { "ok" } else { "failed" },
            "via_proxy": self.via_proxy,
            "error": self.error,
            "cost_ms": self.cost_ms,
        })
    }
}

/// 短锁读取渠道配置（立即释放 SQLite Mutex）
pub fn load_channel(db: &Db, channel_id: i64, include_disabled: bool) -> Option<LoadedChannel> {
    let sql = if include_disabled {
        "SELECT id, name, type, config_json FROM channels WHERE id = ?1"
    } else {
        "SELECT id, name, type, config_json FROM channels WHERE id = ?1 AND enabled = 1"
    };
    db.with_conn(|conn| {
        conn.query_row(sql, [channel_id], |r| {
            let cfg_raw: String = r.get(3)?;
            Ok(LoadedChannel {
                id: r.get(0)?,
                name: r.get(1)?,
                ctype: r.get(2)?,
                config: serde_json::from_str(&cfg_raw).unwrap_or(json!({})),
            })
        })
        .ok()
    })
}

/// 单次锁外发送（channels_test / tasks_test 共用：绝不在网络发送期间持锁）
pub fn send_once(
    db: &Db,
    sender: &dyn ChannelSender,
    channel_id: i64,
    include_disabled: bool,
    msg: &OutMessage,
) -> DeliveryOutcome {
    let Some(ch) = load_channel(db, channel_id, include_disabled) else {
        return DeliveryOutcome::missing(channel_id);
    };
    let receipt = sender.send(&ch.ctype, &ch.config, msg);
    DeliveryOutcome {
        channel_id: ch.id,
        channel_name: ch.name,
        ok: receipt.ok,
        via_proxy: receipt.via_proxy,
        error: receipt.error,
        cost_ms: receipt.cost_ms,
        retries: 0,
        missing: false,
    }
}

/// 在渠道短命线程内执行投递；sync 模式按 RetryPolicy 指数退避重试，async 模式仅执行首发
pub fn deliver_sync(
    sender: &dyn ChannelSender,
    ch: LoadedChannel,
    msg: &OutMessage,
    policy: &RetryPolicy,
) -> DeliveryOutcome {
    let started = Instant::now();
    let mut receipt = sender.send(&ch.ctype, &ch.config, msg);
    let mut attempts_done: u32 = 1;
    let mut retries: u32 = 0;

    if !receipt.ok && policy.active() && !policy.is_async() {
        loop {
            match policy.next_after_failure(attempts_done) {
                RetryDecision::Wait { delay_ms, .. } => {
                    std::thread::sleep(Duration::from_millis(delay_ms));
                    receipt = sender.send(&ch.ctype, &ch.config, msg);
                    attempts_done += 1;
                    if receipt.ok {
                        retries = attempts_done - 1;
                        break;
                    }
                }
                RetryDecision::Exhausted { retries: r } => {
                    retries = r;
                    break;
                }
            }
        }
    }

    DeliveryOutcome {
        channel_id: ch.id,
        channel_name: ch.name,
        ok: receipt.ok,
        via_proxy: receipt.via_proxy,
        error: receipt.error,
        cost_ms: started.elapsed().as_millis() as u64,
        retries,
        missing: false,
    }
}

#[cfg(test)]
pub mod test_support {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    type Callback = Box<dyn Fn(&str, &Value, &OutMessage, usize) -> Receipt + Send + Sync>;

    /// 测试假 adapter：按预设序列返回 Receipt，或执行自定义回调（如并发/无锁断言）
    pub struct FakeChannelSender {
        script: Mutex<VecDeque<Receipt>>,
        callback: Option<Callback>,
        calls: AtomicUsize,
    }

    impl FakeChannelSender {
        pub fn with_script(receipts: Vec<Receipt>) -> Self {
            Self {
                script: Mutex::new(VecDeque::from(receipts)),
                callback: None,
                calls: AtomicUsize::new(0),
            }
        }

        pub fn with_callback(
            f: impl Fn(&str, &Value, &OutMessage, usize) -> Receipt + Send + Sync + 'static,
        ) -> Self {
            Self {
                script: Mutex::new(VecDeque::new()),
                callback: Some(Box::new(f)),
                calls: AtomicUsize::new(0),
            }
        }

        pub fn calls(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }

        pub fn ok() -> Receipt {
            Receipt { ok: true, via_proxy: false, error: None, cost_ms: 1 }
        }

        pub fn fail(msg: &str) -> Receipt {
            Receipt {
                ok: false,
                via_proxy: false,
                error: Some(msg.into()),
                cost_ms: 1,
            }
        }
    }

    impl ChannelSender for FakeChannelSender {
        fn send(&self, channel_type: &str, config: &Value, msg: &OutMessage) -> Receipt {
            let call_idx = self.calls.fetch_add(1, Ordering::SeqCst);
            if let Some(cb) = &self.callback {
                return cb(channel_type, config, msg, call_idx);
            }
            self.script
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| Self::fail("script exhausted"))
        }
    }
}
