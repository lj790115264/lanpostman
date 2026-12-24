//! 动态变量（技术文档 5.2 的支持清单，LP1-07）。
//!
//! 同一次发送内同名动态变量取同一个值，由会话层的缓存保证；
//! 本模块只负责生成单个值。

use crate::vars::MAX_DEPTH;
use std::time::{SystemTime, UNIX_EPOCH};

/// 尝试生成一个动态变量的值。清单之外的名称返回 `None`。
pub fn generate(name: &str) -> Option<String> {
    let mut rng = Rng::new();
    match name {
        "$timestamp" => Some(unix_seconds().to_string()),
        "$isoTimestamp" => Some(iso_utc(unix_seconds())),
        "$randomUUID" | "$guid" => Some(uuid_v4(&mut rng)),
        "$randomInt" => Some((rng.next() % 1001).to_string()),
        "$randomAlphaNumeric" => Some(random_alphanumeric(&mut rng, 16)),
        "$randomEmail" => Some(random_email(&mut rng)),
        _ => None,
    }
}

fn unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// xorshift64*：不引依赖的伪随机源。种子混入时间与地址布局，
/// 仅供动态变量使用，不用于任何安全场景。
struct Rng(u64);

impl Rng {
    fn new() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9E3779B97F4A7C15);
        let addr = &nanos as *const u64 as u64;
        Rng(nanos ^ addr.rotate_left(17) | 1)
    }

    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545F4914F6CDD1D)
    }
}

/// RFC 4122 版本 4 UUID（技术文档 5.2）。
fn uuid_v4(rng: &mut Rng) -> String {
    let a = rng.next();
    let b = rng.next();
    let bytes = [
        (a >> 56) as u8,
        (a >> 48) as u8,
        (a >> 40) as u8,
        (a >> 32) as u8,
        (a >> 24) as u8,
        (a >> 16) as u8,
        // 字节 6 高位半字节：版本 4
        (((a >> 8) as u8) & 0x0F) | 0x40,
        a as u8,
        // 字节 8 高位两位：变体 10xx
        (((b >> 56) as u8) & 0x3F) | 0x80,
        (b >> 48) as u8,
        (b >> 40) as u8,
        (b >> 32) as u8,
        (b >> 24) as u8,
        (b >> 16) as u8,
        (b >> 8) as u8,
        b as u8,
    ];
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

const ALPHANUMERIC: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";

fn random_alphanumeric(rng: &mut Rng, len: usize) -> String {
    (0..len)
        .map(|_| ALPHANUMERIC[(rng.next() % ALPHANUMERIC.len() as u64) as usize] as char)
        .collect()
}

fn random_email(rng: &mut Rng) -> String {
    format!(
        "{}{}@example.com",
        random_alphanumeric(rng, 8),
        rng.next() % 1000
    )
}

/// Unix 秒转 UTC 的 ISO 8601 表示（`YYYY-MM-DDTHH:MM:SSZ`）。
/// 用 Howard Hinnant 的 civil_from_days 算法做日历换算。
pub fn iso_utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// 当前时间的 ISO 8601（UTC）表示，供历史记录等使用。
pub fn now_iso() -> String {
    iso_utc(unix_seconds())
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

// 引用 MAX_DEPTH 以便文档里的深度上限与常量定义对应（模块级约定）。
const _: () = {
    assert!(MAX_DEPTH == 10);
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_epoch_is_1970() {
        assert_eq!(iso_utc(0), "1970-01-01T00:00:00Z");
    }

    #[test]
    fn iso_known_dates() {
        // 2026-12-23 00:00:00 UTC = 1797984000
        assert_eq!(iso_utc(1_797_984_000), "2026-12-23T00:00:00Z");
        // 润日：2024-02-29 = 1709164800
        assert_eq!(iso_utc(1_709_164_800), "2024-02-29T00:00:00Z");
    }

    #[test]
    fn uuid_v4_shape_and_bits() {
        let mut rng = Rng::new();
        for _ in 0..100 {
            let u = uuid_v4(&mut rng);
            assert_eq!(u.len(), 36);
            let chars: Vec<char> = u.chars().collect();
            assert_eq!(chars[8], '-');
            assert_eq!(chars[13], '-');
            assert_eq!(chars[18], '-');
            assert_eq!(chars[23], '-');
            assert_eq!(chars[14], '4', "版本位");
            assert!(matches!(chars[19], '8' | '9' | 'a' | 'b'), "变体位");
        }
    }

    #[test]
    fn unknown_names_return_none() {
        assert!(generate("$nope").is_none());
        assert!(generate("timestamp").is_none());
        assert!(generate("$TIMESTAMP").is_none(), "动态变量区分大小写");
    }

    #[test]
    fn rng_is_deterministic_per_seed() {
        let mut a = Rng(42);
        let mut b = Rng(42);
        assert_eq!(a.next(), b.next());
        assert_ne!(
            Rng::new().next(),
            0,
            "种子为 0 会使 xorshift 停摆，构造时强制 | 1"
        );
    }
}
