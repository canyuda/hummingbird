// 单定时线程调度 module（openspec expand-gateway-capabilities）：
// 进程内至多维护 1 条轻量后台线程，基于 (Mutex<SchedulerSignal>, Condvar) 休眠与提前唤醒，
// 零忙轮询，支持按最近到期时刻 wait_timeout 与优雅停机 join 收口。

use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

#[derive(Default)]
struct SchedulerSignal {
    wake: bool,
    stop: bool,
}

/// 定时线程共享控制句柄：业务线程入队/手动触发时调用 wake()，退出时调用 stop()。
#[derive(Default)]
pub struct SchedulerControl {
    signal: Mutex<SchedulerSignal>,
    cvar: Condvar,
}

impl SchedulerControl {
    pub fn new() -> Self {
        Self::default()
    }

    /// 提前唤醒定时线程（幂等，非阻塞）
    pub fn wake(&self) {
        let mut sig = self.signal.lock().unwrap();
        sig.wake = true;
        self.cvar.notify_all();
    }

    /// 通知定时线程停止（幂等，非阻塞）
    pub fn stop(&self) {
        let mut sig = self.signal.lock().unwrap();
        sig.stop = true;
        self.cvar.notify_all();
    }

    pub fn is_stopping(&self) -> bool {
        self.signal.lock().unwrap().stop
    }

    /// 阻塞等待 timeout 或被 wake/stop 提前唤醒；返回 true 表示已收到停机信号。
    pub fn wait_or_timeout(&self, timeout: Duration) -> bool {
        let mut sig = self.signal.lock().unwrap();
        if sig.stop {
            return true;
        }
        if sig.wake {
            sig.wake = false;
            return false;
        }
        let (guard, _) = self.cvar.wait_timeout(sig, timeout).unwrap();
        sig = guard;
        if sig.stop {
            return true;
        }
        sig.wake = false;
        false
    }
}

/// 定时线程持有句柄；Drop 自动发送 stop 并 join，避免线程泄漏。
pub struct SchedulerHandle {
    control: Arc<SchedulerControl>,
    thread: Option<JoinHandle<()>>,
}

impl SchedulerHandle {
    pub fn stop_and_join(mut self) {
        self.shutdown_inner();
    }

    fn shutdown_inner(&mut self) {
        self.control.stop();
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for SchedulerHandle {
    fn drop(&mut self) {
        self.shutdown_inner();
    }
}

/// 启动唯一单定时线程：每次 tick 返回建议的下一次最长等待时长，并受 max_wait 约束。
pub fn spawn<F>(control: Arc<SchedulerControl>, max_wait: Duration, mut on_tick: F) -> SchedulerHandle
where
    F: FnMut() -> Duration + Send + 'static,
{
    let ctrl = Arc::clone(&control);
    let handle = thread::Builder::new()
        .name("hb-scheduler".into())
        .spawn(move || loop {
            if ctrl.is_stopping() {
                break;
            }
            let suggested = on_tick();
            if ctrl.is_stopping() {
                break;
            }
            let wait = suggested.min(max_wait);
            if ctrl.wait_or_timeout(wait) {
                break;
            }
        })
        .expect("spawn scheduler thread");
    SchedulerHandle {
        control,
        thread: Some(handle),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Instant;

    #[test]
    fn wake_triggers_tick_promptly_and_stop_joins_quickly() {
        let ctrl = Arc::new(SchedulerControl::new());
        let ticks = Arc::new(AtomicUsize::new(0));
        let ticks_bg = Arc::clone(&ticks);

        let handle = spawn(Arc::clone(&ctrl), Duration::from_secs(60), move || {
            ticks_bg.fetch_add(1, Ordering::SeqCst);
            Duration::from_secs(60)
        });

        // 等待首次 tick 执行完成并进入 wait_timeout
        let wait_start = Instant::now();
        while ticks.load(Ordering::SeqCst) < 1 {
            assert!(wait_start.elapsed() < Duration::from_secs(2), "first tick timed out");
            thread::sleep(Duration::from_millis(5));
        }
        thread::sleep(Duration::from_millis(20));

        // 验证 wake() 在 200ms 内提前唤醒
        let wake_start = Instant::now();
        ctrl.wake();
        while ticks.load(Ordering::SeqCst) < 2 {
            assert!(
                wake_start.elapsed() < Duration::from_millis(200),
                "wake did not trigger tick within 200ms"
            );
            thread::sleep(Duration::from_millis(5));
        }

        // 验证 stop + join 在 300ms 内干净退出
        let stop_start = Instant::now();
        handle.stop_and_join();
        assert!(
            stop_start.elapsed() < Duration::from_millis(300),
            "stop_and_join exceeded 300ms"
        );
    }
}
