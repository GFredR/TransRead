//! TransRead 跨端共享核心（Rust 侧）。
//!
//! 目标：让 Swift 版与未来的 Rust+Tauri 版共享**同一份数据契约**，
//! 已有书库（译文缓存、书签、批注、页数账本）零改动直接可读。
//!
//! 当前范围（迁移准备阶段）：
//!   - schema：四份持久化 JSON 的 serde 精确复刻
//!   - hash：与 Swift 逐位一致的 SHA256-12 哈希
//!   - date：Apple reference date 互操作
//!
//! 不在当前范围：EPUB 解析、分页引擎、翻译引擎、Tauri 命令层。
//! 这些按迁移方案分阶段推进，见 ../../docs/MIGRATION-PLAN.md。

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
