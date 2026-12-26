// 认证原语：argon2id（按设计 §2 调参 m=8MiB/t=2/p=1——默认 19MiB 参数
// 每次登录瞬时吃 20MB+ 内存）、token 生成与哈希、内存态防爆破锁定
//（失败 5 次 -> 锁 15 分钟，按用户名与 IP 双维度计数）。

use argon2::password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use rand::Rng;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const ARGON2_M_KIB: u32 = 8 * 1024; // 8 MiB
const ARGON2_T: u32 = 2;
const ARGON2_P: u32 = 1;

const LOCK_THRESHOLD: u32 = 5;
const LOCK_WINDOW: Duration = Duration::from_secs(15 * 60);

pub fn hash_password(password: &str) -> String {
    let salt = SaltString::generate(&mut OsRng);
    let params = argon2::Params::new(ARGON2_M_KIB, ARGON2_T, ARGON2_P, None).expect("argon2 params");
    let argon = Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
    argon
        .hash_password(password.as_bytes(), &salt)
        .expect("argon2 hash")
        .to_string()
}

pub fn verify_password(password: &str, hash: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(hash) else { return false };
    let params = argon2::Params::new(ARGON2_M_KIB, ARGON2_T, ARGON2_P, None).expect("argon2 params");
    let argon = Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
    argon.verify_password(password.as_bytes(), &parsed).is_ok()
}

/// 随机字母数字串（密码、会话 id 用；字符表去掉了易混淆的 0O1lI）。
pub fn gen_random_string(len: usize) -> String {
    const CHARSET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnpqrstuvwxyz23456789";
    let mut rng = rand::thread_rng();
    (0..len)
        .map(|_| CHARSET[rng.gen_range(0..CHARSET.len()) as usize] as char)
        .collect()
}

/// 任务 token："hb" + 32 字节随机数的十六进制（192 比特熵）。
pub fn gen_task_token() -> String {
    let mut rng = rand::thread_rng();
    let bytes: Vec<u8> = (0..32).map(|_| rng.gen::<u8>()).collect();
    format!("hb{}", to_hex(&bytes))
}

/// 一次性签发令牌：明文仅在创建或轮换时返回一次，库内仅存 SHA-256 哈希与前 8 位前缀
#[derive(Debug, Clone)]
pub struct IssuedToken {
    pub plaintext: String,
    pub hash: String,
    pub prefix: String,
}

pub fn issue_token() -> IssuedToken {
    let plaintext = gen_task_token();
    let hash = sha256_hex(&plaintext);
    let prefix = plaintext.chars().take(8).collect();
    IssuedToken { plaintext, hash, prefix }
}

pub fn sha256_hex(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    to_hex(&hasher.finalize())
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// 防爆破锁定：按 `username` 和 `ip` 双维度计数（设计 §8）——
/// 攻击者既不能只靠用户名把受害者锁死，也不能换 IP 绕开单名计数。
#[derive(Default)]
pub struct Lockout {
    failures: Mutex<HashMap<String, (u32, Option<Instant>)>>,
}

impl Lockout {
    pub fn is_locked(&self, username: &str, ip: &str) -> bool {
        self.locked_at(&format!("u:{username}")) || self.locked_at(&format!("i:{ip}"))
    }

    fn locked_at(&self, key: &str) -> bool {
        let map = self.failures.lock().unwrap();
        map.get(key)
            .and_then(|(_, until)| *until)
            .is_some_and(|u| Instant::now() < u)
    }

    pub fn record_failure(&self, username: &str, ip: &str) {
        let mut map = self.failures.lock().unwrap();
        for key in [format!("u:{username}"), format!("i:{ip}")] {
            let entry = map.entry(key).or_insert((0, None));
            entry.0 += 1;
            if entry.0 >= LOCK_THRESHOLD {
                *entry = (0, Some(Instant::now() + LOCK_WINDOW));
                log::warn!("login locked for 15min: {username} from {ip}");
            }
        }
    }

    pub fn reset(&self, username: &str, ip: &str) {
        let mut map = self.failures.lock().unwrap();
        map.remove(&format!("u:{username}"));
        map.remove(&format!("i:{ip}"));
    }

    /// 清理已过期的锁定条目，防止长期暴露公网被扫描时内存持续增长
    pub fn prune_expired(&self) -> usize {
        self.prune_expired_at(Instant::now())
    }

    pub fn prune_expired_at(&self, now: Instant) -> usize {
        let mut map = self.failures.lock().unwrap();
        let before = map.len();
        map.retain(|_, (_, until)| match until {
            Some(u) => now < *u,
            None => true,
        });
        before - map.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lockout_locks_after_five_failures_and_resets_on_success() {
        let lockout = Lockout::default();
        for _ in 0..4 {
            lockout.record_failure("admin", "10.0.0.1");
            assert!(!lockout.is_locked("admin", "10.0.0.1"));
        }
        // 第 5 次触发 15 分钟双维度锁定
        lockout.record_failure("admin", "10.0.0.1");
        assert!(lockout.is_locked("admin", "10.0.0.1"));
        // 仅换 IP 仍被用户名锁定；仅换用户名仍被 IP 锁定
        assert!(lockout.is_locked("admin", "10.0.0.2"));
        assert!(lockout.is_locked("other", "10.0.0.1"));
        assert!(!lockout.is_locked("other", "10.0.0.2"));

        // 成功登录后清除对应维度锁定
        lockout.reset("admin", "10.0.0.1");
        assert!(!lockout.is_locked("admin", "10.0.0.1"));
        assert!(!lockout.is_locked("admin", "10.0.0.2"));
        assert!(!lockout.is_locked("other", "10.0.0.1"));
    }

    #[test]
    fn issue_token_returns_hb_prefix_and_matching_sha256() {
        let issued = issue_token();
        assert!(issued.plaintext.starts_with("hb"));
        assert_eq!(issued.plaintext.len(), 66);
        assert_eq!(issued.prefix, &issued.plaintext[..8]);
        assert_eq!(issued.hash, sha256_hex(&issued.plaintext));
    }

    #[test]
    fn lockout_prune_expired_removes_only_elapsed_locks() {
        let lockout = Lockout::default();
        for _ in 0..5 {
            lockout.record_failure("expired_user", "10.0.0.9");
        }
        lockout.record_failure("counting_user", "10.0.0.8");
        assert_eq!(lockout.prune_expired_at(Instant::now()), 0);
        // 超过 15 分钟窗口后，过期锁定被移除，未锁定计数项保留
        let removed = lockout.prune_expired_at(Instant::now() + LOCK_WINDOW + Duration::from_secs(1));
        assert_eq!(removed, 2); // u:expired_user + i:10.0.0.9
        assert!(lockout.failures.lock().unwrap().contains_key("u:counting_user"));
    }
}
