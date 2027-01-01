//! 跨端共享数据 schema v1。
//!
//! 设计原则：**字段名与 Swift 端实际落盘的 JSON 完全一致**，不做"统一风格"的重构。
//! 原因：迁移期必须能零改动读取已有书库（11 个目录、6000+ 段译文缓存）。
//! 已知的两处风格差异是历史事实，Rust 端照单全收：
//!   - book.json / annotations.json → camelCase
//!   - bookmarks.json / page-ledger.json → snake_case
//!
//! 日期用 f64（Swift Date 默认编码为 timeIntervalSinceReferenceDate，2001-01-01 起算的秒），
//! 不擅自转成 RFC3339 —— 那会让旧数据解析失败。

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 当前 schema 版本。与 Swift `BookmarkFile.schema` / `PageLedger.schema` 对齐。
pub const SCHEMA_VERSION: u32 = 1;

// ---------------------------------------------------------------------------
// 书籍元数据：<书目录>/book.json （camelCase）
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Book {
    pub id: String,
    pub title: String,
    pub author: String,
    #[serde(rename = "coverHref", skip_serializing_if = "Option::is_none")]
    pub cover_href: Option<String>,
    #[serde(rename = "opfDir")]
    pub opf_dir: String,
    /// spine 顺序，相对 opfDir，已做百分号解码
    pub chapters: Vec<String>,
    /// Swift Date: timeIntervalSinceReferenceDate 秒数
    #[serde(rename = "addedAt")]
    pub added_at: f64,
    #[serde(rename = "currentChapter", skip_serializing_if = "Option::is_none")]
    pub current_chapter: Option<usize>,
    /// 书目指纹（标题+作者+章节序列），防重复导入
    #[serde(rename = "contentHash", skip_serializing_if = "Option::is_none")]
    pub content_hash: Option<String>,
}

// ---------------------------------------------------------------------------
// 译文缓存：<书目录>/.transread/translations.json
// 结构：chapters[章节href][段序号字符串] = { hash, zh }
// 段序号在 Swift 是 [Int: Stored]，JSON 序列化后 key 变成字符串，Rust 用 String 原样承接。
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TranslationFile {
    pub chapters: BTreeMap<String, BTreeMap<String, StoredTranslation>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredTranslation {
    /// 原文 SHA256 前缀，用于识别原文是否变化。
    /// 当前写入为前 12 位，历史书库多为前 24 位 —— 读取请用 `hash_matches` 兼容两种位数。
    pub hash: String,
    pub zh: String,
}

// ---------------------------------------------------------------------------
// 页级书签：<书目录>/.transread/bookmarks.json （snake_case，schema v1）
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BookmarkFile {
    #[serde(default = "default_schema")]
    pub schema: u32,
    pub bookmarks: Vec<Bookmark>,
}

fn default_schema() -> u32 {
    SCHEMA_VERSION
}

impl Default for BookmarkFile {
    fn default() -> Self {
        Self {
            schema: SCHEMA_VERSION,
            bookmarks: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bookmark {
    pub id: String,
    pub kind: BookmarkKind,
    pub anchor: BookmarkAnchor,
    pub note: String,
    #[serde(rename = "created_at")]
    pub created_at: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BookmarkKind {
    Auto,
    Manual,
}

/// 稳定锚点：章节 href + 段序号 + 段落文本哈希。
/// 页码只是展示快照，不作为恢复依据（字号/布局变化后页码会变，锚点不变）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BookmarkAnchor {
    #[serde(rename = "chapter_href")]
    pub chapter_href: String,
    #[serde(rename = "paragraph_index")]
    pub paragraph_index: usize,
    #[serde(rename = "paragraph_hash")]
    pub paragraph_hash: String,
    #[serde(rename = "page_snapshot")]
    pub page_snapshot: usize,
    #[serde(rename = "total_pages_snapshot")]
    pub total_pages_snapshot: usize,
}

// ---------------------------------------------------------------------------
// 批注：<书目录>/.transread/annotations.json （camelCase）
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AnnotationFile {
    pub items: Vec<Annotation>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Annotation {
    pub id: String,
    #[serde(rename = "chapterHref")]
    pub chapter_href: String,
    pub text: String,
    pub prefix: String,
    pub suffix: String,
    pub color: HighlightColor,
    pub note: String,
    #[serde(rename = "createdAt")]
    pub created_at: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HighlightColor {
    Yellow,
    Green,
    Blue,
    Pink,
}

// ---------------------------------------------------------------------------
// 全书页数账本：<书目录>/.transread/page-ledger.json （snake_case，schema v1）
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageLedger {
    #[serde(default = "default_schema")]
    pub schema: u32,
    /// layoutKey → (章节 href → 该章总页数)
    pub layouts: BTreeMap<String, BTreeMap<String, usize>>,
}

impl Default for PageLedger {
    fn default() -> Self {
        Self {
            schema: SCHEMA_VERSION,
            layouts: BTreeMap::new(),
        }
    }
}

// ---------------------------------------------------------------------------
// 阅读偏好（Tauri 新增，Swift 端暂无对应文件）
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DisplayMode {
    Original,
    Bilingual,
    Translated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PageLayout {
    Single,
    Dual,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReadingPrefs {
    pub display_mode: DisplayMode,
    pub page_layout: PageLayout,
    pub font_scale: f64,
    pub theme: String,
}

impl Default for ReadingPrefs {
    fn default() -> Self {
        Self {
            display_mode: DisplayMode::Bilingual,
            page_layout: PageLayout::Single,
            font_scale: 1.0,
            theme: "follow".to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bookmark_file_uses_snake_case_fields() {
        let json = r#"{"bookmarks":[{"id":"auto","kind":"auto","note":"","created_at":818665235.007414,"anchor":{"total_pages_snapshot":44,"page_snapshot":30,"chapter_href":"xhtml/chapter4.xhtml","paragraph_hash":"a17aa39c835c1b9b79c2cfd0","paragraph_index":147}}],"schema":1}"#;
        let file: BookmarkFile = serde_json::from_str(json).expect("解析书签失败");
        assert_eq!(file.schema, 1);
        assert_eq!(file.bookmarks.len(), 1);
        let b = &file.bookmarks[0];
        assert_eq!(b.kind, BookmarkKind::Auto);
        assert_eq!(b.anchor.paragraph_index, 147);
        assert_eq!(b.anchor.chapter_href, "xhtml/chapter4.xhtml");
        assert!((b.created_at - 818665235.007414).abs() < 1e-9);
    }

    #[test]
    fn annotation_uses_camel_case_fields() {
        let json = r#"{"items":[{"createdAt":817693904.473034,"id":"selftest-ann-1","note":"自检测试笔记","suffix":" LICENSE AND TERMS","color":"yellow","prefix":"","chapterHref":"5355060849472244396_24098-0-1.txt.html","text":"THE FULL PROJECT GUTENBERG"}]}"#;
        let file: AnnotationFile = serde_json::from_str(json).expect("解析批注失败");
        assert_eq!(file.items.len(), 1);
        assert_eq!(file.items[0].color, HighlightColor::Yellow);
        assert_eq!(file.items[0].chapter_href, "5355060849472244396_24098-0-1.txt.html");
    }

    #[test]
    fn book_uses_camel_case_and_skips_absent_optional() {
        let json = r#"{"opfDir":"OEBPS","author":"Steve Klabnik","id":"8a017bc5","title":"The Rust Programming Language, 3rd Edition","currentChapter":0,"chapters":["xhtml/cover.xhtml","xhtml/chapter1.xhtml"],"addedAt":817693904.473034,"contentHash":"abc123"}"#;
        let book: Book = serde_json::from_str(json).expect("解析 book.json 失败");
        assert_eq!(book.opf_dir, "OEBPS");
        assert_eq!(book.current_chapter, Some(0));
        assert_eq!(book.cover_href, None);
        assert_eq!(book.content_hash.as_deref(), Some("abc123"));
        let out = serde_json::to_string(&book).unwrap();
        assert!(!out.contains("coverHref"), "缺失的可选字段不应写成 null");
    }

    #[test]
    fn translation_numeric_string_keys_roundtrip() {
        let json = r#"{"chapters":{"xhtml/copyright.xhtml":{"5":{"zh":"测试译文","hash":"6c3b0d5fb22860250afd6007"},"13":{"hash":"82c8bcac4521754f7a42a594","zh":"第二段"}}}}"#;
        let file: TranslationFile = serde_json::from_str(json).expect("解析译文缓存失败");
        let ch = &file.chapters["xhtml/copyright.xhtml"];
        assert_eq!(ch["5"].zh, "测试译文");
        assert_eq!(ch["13"].hash, "82c8bcac4521754f7a42a594");
        let out = serde_json::to_string(&file).unwrap();
        let back: TranslationFile = serde_json::from_str(&out).unwrap();
        assert_eq!(back, file);
    }

    #[test]
    fn page_ledger_roundtrip() {
        let json = r#"{"schema":1,"layouts":{"160-single-bilingual":{"xhtml/chapter4.xhtml":66},"160-dual-translated":{"xhtml/chapter2.xhtml":31}}}"#;
        let ledger: PageLedger = serde_json::from_str(json).expect("解析页数账本失败");
        assert_eq!(ledger.layouts["160-single-bilingual"]["xhtml/chapter4.xhtml"], 66);
        let out = serde_json::to_string(&ledger).unwrap();
        let back: PageLedger = serde_json::from_str(&out).unwrap();
        assert_eq!(back, ledger);
    }
}
