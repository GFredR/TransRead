//! 与 Swift 哈希实现逐位兼容。
//!
//! ⚠️ 历史坑（2026-12-14 用真实书库基线发现）：
//!   - 当前 Swift 源码 `HashTool.hash` = SHA256 前 **12** 位
//!   - 但现有书库的 6502 段译文缓存、书签 paragraph_hash、book.json contentHash
//!     全部是前 **24** 位（旧版实现，代码后来改成 12 位但数据未迁移）
//!   - Swift `TranslateEngine` 用 12 位去比对 24 位缓存 → 判定"原文已变"，会重译全部
//!
//! 因此本模块提供两个位数 + 兼容匹配函数：新写入用 `hash`（跟当前 Swift 源码一致），
//! 读取旧缓存用 `hash_matches`（两种位数都认），避免迁移后译文全部作废。

use sha2::{Digest, Sha256};

fn sha256_hex(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    let digest = hasher.finalize();
    digest.iter().map(|b| format!("{:02x}", b)).collect()
}

/// 当前 Swift `HashTool.hash`：SHA256 前 12 位小写十六进制。
pub fn hash(text: &str) -> String {
    sha256_hex(text).chars().take(12).collect()
}

/// 旧版实现：SHA256 前 24 位。现有书库全部是这种位数。
pub fn hash_24(text: &str) -> String {
    sha256_hex(text).chars().take(24).collect()
}

/// 兼容匹配：旧缓存（24 位）与新代码（12 位）都算原文未变。
/// 迁移期读取译文缓存 / 书签时必须用这个，而不是直接 == hash(text)。
pub fn hash_matches(stored: &str, text: &str) -> bool {
    stored == hash(text) || stored == hash_24(text)
}

/// 书目指纹（当前 Swift 源码）：前 12 位。
/// Swift: hash(title + "\n" + author + "\n" + chapters.joined(separator: "\n"))
pub fn identity_hash(title: &str, author: &str, chapters: &[String]) -> String {
    hash(&identity_payload(title, author, chapters))
}

/// 旧版书目指纹：前 24 位。现有 book.json 里的 contentHash 是这种。
pub fn identity_hash_24(title: &str, author: &str, chapters: &[String]) -> String {
    hash_24(&identity_payload(title, author, chapters))
}

/// 兼容匹配旧 book.json 的 contentHash（可能是 24 位）。
pub fn identity_hash_matches(stored: &str, title: &str, author: &str, chapters: &[String]) -> bool {
    stored == identity_hash(title, author, chapters)
        || stored == identity_hash_24(title, author, chapters)
}

fn identity_payload(title: &str, author: &str, chapters: &[String]) -> String {
    format!("{}\n{}\n{}", title, author, chapters.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_prefix_12_lowercase() {
        // 用系统 shasum 交叉验证：printf 'abc' | shasum -a 256
        // = ba7816bf8f01cfea... → 前 12 位 ba7816bf8f01
        assert_eq!(hash("abc"), "ba7816bf8f01");
        assert_eq!(hash("").len(), 12);
        assert!(hash("The Rust Programming Language").chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn identity_hash_matches_swift_concatenation() {
        let chapters = vec!["xhtml/cover.xhtml".to_string(), "xhtml/chapter1.xhtml".to_string()];
        let expected = hash("Title\nAuthor\nxhtml/cover.xhtml\nxhtml/chapter1.xhtml");
        assert_eq!(identity_hash("Title", "Author", &chapters), expected);
    }

    #[test]
    fn legacy_24_and_compatibility_matching() {
        // 真实书库：Rust 书 contentHash = 完整 SHA256 前 24 位
        let chapters: Vec<String> = (0..37).map(|_| "x".to_string()).collect();
        let _ = &chapters; // 仅验证位数与匹配语义，真实值在 swift_baseline 集成测试中比对
        assert_eq!(hash("abc").len(), 12);
        assert_eq!(hash_24("abc").len(), 24);
        assert_eq!(hash_24("abc"), "ba7816bf8f01cfea414140de");
        assert!(hash_24("abc").starts_with(&hash("abc")));
        assert!(hash_matches(&hash("abc"), "abc"));
        assert!(hash_matches(&hash_24("abc"), "abc"));
        assert!(!hash_matches("deadbeefdead", "abc"));
    }
}
