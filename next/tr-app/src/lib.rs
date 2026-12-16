//! TransRead Tauri 命令层内核（阶段 3 骨架，**非正式迁移**）。
//!
//! 本 crate 只做命令层的纯逻辑：AppState + 四个只读命令
//!   - list_books    列书（扫描 + 显示层去重 + 降序）
//!   - open_book     开书（章节 DTO + 各章译文进度）
//!   - get_book_pages 翻页（PageLedger 全书页数估算）
//!   - get_translations 取译文（段落译文，不改缓存）
//!
//! 另有 get_chapter_html 供阅读器渲染（只读）。
//!
//! 边界：不引入 tauri/reqwest 依赖、不做前端、不改 Swift 版。
//! 所有返回都是可序列化 DTO，正式接入时套一层 `#[tauri::command]` 即可。
//! 详见 commands.rs 末尾的包装示意与 ../../docs/MIGRATION-PLAN.md。

pub mod commands;
pub mod dto;
pub mod error;
pub mod library;
pub mod state;

pub use commands::{
    book_pages, get_book_pages, get_chapter_html, get_translations, layout_key, list_books,
    load_page_ledger, open_book, read_translations,
};
pub use dto::{BookDto, BookPagesDto, ChapterDto, OpenBookDto, TranslationsDto};
pub use error::{CommandError, Result};
pub use library::{chapter_display_name, deduplicated, effective_content_hash, load_shelf, scan_books};
pub use state::AppState;
