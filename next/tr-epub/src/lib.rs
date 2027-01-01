//! TransRead EPUB 领域层：解析 / 段落提取与译文注入 / 导出。
//!
//! 阶段 1 目标：把 Swift 版三个文件（EpubParser / HtmlTool / EpubExporter）
//! 中与「数据契约 + 纯文本处理」有关的部分移植到 Rust，并用本机真实书库的
//! book.json 作为 Swift 基线做逐字段比对。
//!
//! 阅读器专用 CSS / 分页 JS / 主题覆盖属于阶段 4，尚未移植。

pub mod error;
pub mod exporter;
pub mod html;
pub mod parser;
pub mod view;

pub use error::{EpubError, Result};
pub use exporter::{export_book, validate_export};
pub use html::{escape_html, paragraphs, plain_text, transform, HtmlParagraph, TransformOptions};
pub use parser::{chapter_path, parse_epub_file, parse_unpacked, unpack, EpubMeta};
pub use view::{
    js_string_literal, render_view, resolve_asset_path, rewrite_asset_paths, rewrite_internal_links,
    HighlightItem, ViewOptions, ASSET_PREFIX,
};
