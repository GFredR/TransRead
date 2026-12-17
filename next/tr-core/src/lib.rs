//! TransRead 跨端共享核心（Rust 侧）。
//!
//! 目标：让 Swift 版与未来的 Rust+Tauri 版共享**同一份数据契约**，
//! 已有书库（译文缓存、书签、批注、页数账本）零改动直接可读。
//!
//! 本 crate 只含跨 crate 共享的数据层：
//!   - schema：四份持久化 JSON 的 serde 精确复刻
//!   - hash：SHA256 哈希（12 位当前格式 + 24 位历史格式 + 兼容匹配）
//!   - date：Apple reference date 互操作
//!
//! 其余能力在各自 crate：`tr-epub`（解析/注入/导出）、`tr-translate`（翻译引擎）、
//! `tr-app`（Tauri 命令层纯逻辑内核）。迁移进度见 ../../docs/MIGRATION-PLAN.md。

pub mod date;
pub mod hash;
pub mod schema;

pub use hash::{
    hash, hash_24, hash_matches, identity_hash, identity_hash_24, identity_hash_matches,
};
pub use schema::{
    Annotation, AnnotationFile, Book, Bookmark, BookmarkAnchor, BookmarkFile, BookmarkKind,
    DisplayMode, HighlightColor, PageLayout, PageLedger, ReadingPrefs, StoredTranslation,
    TranslationFile, SCHEMA_VERSION,
};
