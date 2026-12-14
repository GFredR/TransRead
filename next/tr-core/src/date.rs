//! Swift `Date` 编码互操作。
//!
//! `JSONEncoder` 默认把 Date 编码成 `timeIntervalSinceReferenceDate`
//! —— 从 2001-01-01 00:00:00 UTC 起算的秒数（Double），不是 Unix 时间戳，也不是 RFC3339。
//! 实测样本：`created_at: 818665235.007414` ≈ 2026 年。
//!
//! 迁移期**不做格式转换**，原样用 f64 读写；仅在需要展示/比较时提供转换函数。

/// Apple reference date (2001-01-01T00:00:00Z) 到 Unix epoch (1970-01-01) 的秒数。
pub const APPLE_EPOCH_OFFSET: f64 = 978_307_200.0;

/// Swift timeIntervalSinceReferenceDate → Unix 时间戳（秒）。
pub fn to_unix(reference_seconds: f64) -> f64 {
    reference_seconds + APPLE_EPOCH_OFFSET
}

/// Unix 时间戳（秒）→ Swift timeIntervalSinceReferenceDate。
pub fn from_unix(unix_seconds: f64) -> f64 {
    unix_seconds - APPLE_EPOCH_OFFSET
}

/// 当前时刻，以 Swift timeIntervalSinceReferenceDate 表示。
/// 用于生成与 Swift 同语义的时间戳（如临时目录名）。
pub fn now_reference() -> f64 {
    let unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    from_unix(unix)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_date_offset() {
        // 2001-01-01 00:00:00Z 在 Unix 时间戳是 978307200
        assert!((to_unix(0.0) - 978_307_200.0).abs() < 1e-6);
        assert!((from_unix(978_307_200.0)).abs() < 1e-6);
    }

    #[test]
    fn real_sample_converts_to_2026() {
        // 实测书库样本 818665235.007414 → Unix 1796972435 ≈ 2026-12
        let unix = to_unix(818_665_235.007414);
        assert!(unix > 1_796_000_000.0 && unix < 1_800_000_000.0);
        let back = from_unix(unix);
        assert!((back - 818_665_235.007414).abs() < 1e-6);
    }
}
