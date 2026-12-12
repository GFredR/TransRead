//! 与 Swift `HashTool.hash(_:)` 逐位一致的哈希实现。
//! Swift 端：SHA256 摘要 → 每字节 `%02x` → 取前 12 个字符。
//! 译文缓存的 key、书签的 paragraph_hash 都依赖此值，改动即导致缓存全部失效。

use sha2::{Digest, Sha256};

/// 与 Swift HashTool.hash 完全一致：SHA256 前 12 位小写十六进制。
pub fn hash(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    let digest = hasher.finalize();
    digest
        .iter()
        .map(|b| format!("{:02x}", b))
        .collect::<String>()
        .chars()
        .take(12)
        .collect()
}

/// 书目指纹：与 Swift `Book.identityHash(title:author:chapters:)` 一致。
/// Swift: hash(title + "\n" + author + "\n" + chapters.joined(separator: "\n"))
pub fn identity_hash(title: &str, author: &str, chapters: &[String]) -> String {
    let joined = format!("{}\n{}\n{}", title, author, chapters.join("\n"));
    hash(&joined)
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
}
