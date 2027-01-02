//! TransRead Tauri 命令层内核（阶段 3 骨架；阶段 3B 的 Tauri 包装在 `tr-desktop`）。
//!
//! 本 crate 只做命令层的纯逻辑：AppState + 四个只读命令
//!   - list_books    列书（扫描 + 显示层去重 + 降序）
//!   - open_book     开书（章节 DTO + 各章译文进度）
//!   - get_book_pages 翻页（PageLedger 全书页数估算）
//!   - get_translations 取译文（段落译文，不改缓存）
//!
//! 另有 get_chapter_html 供阅读器渲染（只读）。
//!
//! 边界：本 crate 坚持不依赖 tauri/reqwest、不做前端、不改 Swift 版；
//! 所有返回都是可序列化 DTO。`#[tauri::command]` 薄包装在 `next/tr-desktop/src/commands.rs`，
//! 详见 ../../docs/MIGRATION-PLAN.md。

pub mod commands;
pub mod dto;
pub mod error;
pub mod import_export;
pub mod library;
pub mod reader;
pub mod settings;
pub mod state;
pub mod translate;

pub use commands::{
    book_pages, get_book_pages, get_chapter_html, get_translations, layout_key, list_books,
    load_page_ledger, open_book, read_translations,
};
pub use dto::{BookDto, BookPagesDto, ChapterDto, OpenBookDto, TranslationsDto};
pub use error::{CommandError, Result};
pub use import_export::{export_book as export_book_epub, import_book as import_book_epub, ImportOutcomeDto};
pub use library::{chapter_display_name, deduplicated, effective_content_hash, load_shelf, scan_books};
pub use reader::{
    add_annotation, add_bookmark, delete_annotation, delete_bookmark, get_annotations,
    get_bookmarks, highlight_item, record_book_pages, render_chapter_view, set_annotation_color,
    set_current_chapter, update_annotation_note, BookmarkInput, NewAnnotationInput,
    RenderedChapter,
};
pub use settings::{
    load_config, load_settings, save_settings, SaveSettingsInput, SettingsPaths,
    TranslationSettingsDto,
};
pub use state::AppState;
pub use translate::{
    execute_translation, prepare_translation, progress_to_dto, run_translation, run_translation_job,
    run_translation_with, test_connection, PreparedTranslation, TranslateProgressDto,
    TranslateRegistry, TranslateRequest,
};