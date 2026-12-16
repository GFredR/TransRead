//! 跨 IPC 的 DTO。字段命名 camelCase，与 Swift JSON / 前端期望一致。
//! 命令层只回 DTO，不直接暴露 tr_core 内部类型，避免内部字段风格泄漏到前端。

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 书架列表项（对齐 Book 元数据 + 计算出的指纹）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BookDto {
    pub id: String,
    pub title: String,
    pub author: String,
    #[serde(rename = "coverHref", skip_serializing_if = "Option::is_none")]
    pub cover_href: Option<String>,
    #[serde(rename = "opfDir")]
    pub opf_dir: String,
    pub chapters: Vec<String>,
    /// Apple reference date 秒（timeIntervalSinceReferenceDate）
    #[serde(rename = "addedAt")]
    pub added_at: f64,
    #[serde(rename = "currentChapter", skip_serializing_if = "Option::is_none")]
    pub current_chapter: Option<usize>,
    /// 书目指纹（持久化的 contentHash 或即时计算的 identity hash）
    #[serde(rename = "contentHash")]
    pub content_hash: String,
    /// 译文段数（书架显示进度用）
    #[serde(rename = "translatedCount")]
    pub translated_count: usize,
}

/// 章节项（开书返回）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChapterDto {
    pub index: usize,
    pub href: String,
    #[serde(rename = "displayName")]
    pub display_name: String,
}

/// 开书结果。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OpenBookDto {
    pub book: BookDto,
    pub chapters: Vec<ChapterDto>,
    #[serde(rename = "currentChapter")]
    pub current_chapter: usize,
    /// 各章节译文段数（供前端进度条）
    #[serde(rename = "translatedByChapter")]
    pub translated_by_chapter: BTreeMap<String, usize>,
}

/// 全书页数结果（翻页命令）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BookPagesDto {
    /// 全书总页数（已缓存章精确 + 未读章按平均估算）
    pub total: usize,
    /// 已精确统计的章数
    pub exact: usize,
    /// 是否含估算
    pub estimated: bool,
    /// 布局指纹（字号-单双页-模式）
    #[serde(rename = "layoutKey")]
    pub layout_key: String,
    /// 当前章页数（若有上报）
    #[serde(rename = "currentPages", skip_serializing_if = "Option::is_none")]
    pub current_pages: Option<usize>,
}

/// 取译文结果：章节 href → 段落序号字符串 → 译文。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranslationsDto {
    #[serde(rename = "bookId")]
    pub book_id: String,
    /// chapters[href][段序号] = 译文
    pub chapters: BTreeMap<String, BTreeMap<String, String>>,
    /// 译文总段数
    pub count: usize,
}
