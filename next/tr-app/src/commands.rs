//! Tauri 命令层的纯逻辑内核：四个只读命令 + 章节 HTML。
//!
//! 本 crate 刻意不引入 tauri 依赖，保证核心逻辑离线可测、与 UI 框架解耦；
//! `#[tauri::command]` 薄包装与桌面壳在 `next/tr-desktop`（阶段 3B）。
//!
//! 四个命令（对齐迁移方案阶段 3）：
//!   1. list_books      — 列书（书架去重 + 排序）
//!   2. open_book       — 开书（章节列表 + 当前章）
//!   3. get_book_pages  — 翻页（全书页数账本：layoutKey + 精确/估算）
//!   4. get_translations— 取译文（translations.json 段落译文）

use std::collections::BTreeMap;
use std::fs;

use tr_core::schema::{Book, PageLedger, TranslationFile};
use tr_epub::parser::chapter_path;

use crate::dto::{BookDto, BookPagesDto, ChapterDto, OpenBookDto, TranslationsDto};
use crate::error::{CommandError, Result};
use crate::library::{
    chapter_display_name, deduplicated, effective_content_hash, load_shelf, scan_books,
};
use crate::state::AppState;

// ---------------------------------------------------------------------------
// 命令 1：列书
// ---------------------------------------------------------------------------

/// 列出书架（只读）。返回去重、按 addedAt 降序的书目 DTO。
pub fn list_books(state: &AppState) -> Result<Vec<BookDto>> {
    let books = load_shelf(state)?;
    Ok(books.iter().map(|b| to_book_dto(state, b)).collect())
}

fn to_book_dto(state: &AppState, book: &Book) -> BookDto {
    let translated = translated_count(state, &book.id);
    book_dto_with_count(book, translated)
}

fn translated_count(state: &AppState, book_id: &str) -> usize {
    read_translations(state, book_id)
        .map(|f| f.chapters.values().map(|m| m.len()).sum())
        .unwrap_or(0)
}

pub(crate) fn book_dto_with_count(book: &Book, translated_count: usize) -> BookDto {
    BookDto {
        id: book.id.clone(),
        title: book.title.clone(),
        author: book.author.clone(),
        cover_href: book.cover_href.clone(),
        opf_dir: book.opf_dir.clone(),
        chapters: book.chapters.clone(),
        added_at: book.added_at,
        current_chapter: book.current_chapter,
        content_hash: effective_content_hash(book),
        translated_count,
    }
}

// ---------------------------------------------------------------------------
// 命令 2：开书
// ---------------------------------------------------------------------------

/// 打开一本书（只读）：按 id 找书，返回章节列表与当前章。
/// 传入被去重隐藏的副本 id 时，自动映射到保留副本（避免打开空壳目录）。
pub fn open_book(state: &AppState, book_id: &str) -> Result<OpenBookDto> {
    let book = find_book(state, book_id)?;
    let chapters = book.chapters.iter().enumerate()
        .map(|(index, href)| ChapterDto {
            index,
            href: href.clone(),
            display_name: chapter_display_name(href),
        })
        .collect();
    let max = book.chapters.len().saturating_sub(1);
    let current = book.current_chapter.unwrap_or(0).min(max);

    // 只读一次译文缓存：同时用于「各章进度」和 book.translatedCount
    let translations = read_translations(state, &book.id).unwrap_or_default();
    let translated_by_chapter = translations
        .chapters
        .iter()
        .map(|(href, m)| (href.clone(), m.len()))
        .collect();
    let count: usize = translations.chapters.values().map(|m| m.len()).sum();

    Ok(OpenBookDto {
        book: book_dto_with_count(&book, count),
        chapters,
        current_chapter: current,
        translated_by_chapter,
    })
}

/// 校验书籍 id：只允许字母数字、下划线、连字符，长度 1..=64。
/// 拒绝 `.` / `..` / 路径分隔符 —— 命令接收前端输入，杜绝路径穿越。
fn validate_book_id(book_id: &str) -> Result<()> {
    let valid = !book_id.is_empty()
        && book_id.len() <= 64
        && book_id != "."
        && book_id != ".."
        && book_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if valid {
        Ok(())
    } else {
        Err(CommandError::InvalidArgument(format!("非法书籍 id: {}", book_id)))
    }
}

/// 按 id 查找书籍（只读）。
///
/// 1. 校验 id 字符集（防路径穿越）
/// 2. 扫描书库找到该 id 对应的原始副本；不存在 → BookNotFound
/// 3. 若该副本在显示层去重中被隐藏，**映射到同指纹的保留副本**（数据最全的那本），
///    保证隐藏副本的 id 也能读到真实译文/页数账本，而不是指向空目录。
pub(crate) fn find_book(state: &AppState, book_id: &str) -> Result<Book> {
    validate_book_id(book_id)?;
    let found = scan_books(state)?;
    let raw = found
        .iter()
        .find(|b| b.id == book_id)
        .cloned()
        .ok_or_else(|| CommandError::BookNotFound(book_id.to_string()))?;

    // 只在同指纹组内选保留副本，避免为无关书籍读译文缓存
    let target = effective_content_hash(&raw);
    let group: Vec<Book> = found
        .into_iter()
        .filter(|b| effective_content_hash(b) == target)
        .collect();
    Ok(deduplicated(state, group).into_iter().next().unwrap_or(raw))
}

// ---------------------------------------------------------------------------
// 命令 3：翻页（全书页数）
// ---------------------------------------------------------------------------

/// 布局指纹：字号 + 单双页 + 显示模式。移植 Swift PageLedger.layoutKey。
pub fn layout_key(font_scale: f64, dual_page: bool, mode: &str) -> String {
    format!("{}-{}-{}", (font_scale * 100.0) as usize, if dual_page { "dual" } else { "single" }, mode)
}

/// 读取页数账本（不存在返回默认）。
pub fn load_page_ledger(state: &AppState, book_id: &str) -> Result<PageLedger> {
    let path = state.transread_dir(book_id).join("page-ledger.json");
    match fs::read(&path) {
        Ok(data) => serde_json::from_slice(&data).map_err(CommandError::from),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(PageLedger::default()),
        Err(e) => Err(CommandError::Io(e.to_string())),
    }
}

/// 全书页数：已缓存章用精确值，未读章按已读章平均页数估算。
/// 移植 Swift PageLedger.bookPages。
pub fn book_pages(ledger: &PageLedger, chapters: &[String], key: &str, current_href: &str, current_pages: usize) -> (usize, usize, bool) {
    let mut bucket = ledger.layouts.get(key).cloned().unwrap_or_default();
    // 空 href 不写入，否则会往桶里塞空 key，把 exact 计数算多
    if current_pages > 0 && !current_href.is_empty() {
        bucket.insert(current_href.to_string(), current_pages);
    }
    if bucket.is_empty() {
        return (chapters.len(), 0, true);
    }
    let known: usize = bucket.values().sum();
    let average = known / bucket.len();
    let missing = chapters.iter().filter(|h| !bucket.contains_key(*h)).count();
    (known + missing * average, bucket.len(), missing > 0)
}

/// 翻页命令：返回全书页数信息（只读）。
pub fn get_book_pages(
    state: &AppState,
    book_id: &str,
    font_scale: f64,
    dual_page: bool,
    mode: &str,
    current_href: &str,
    current_pages: usize,
) -> Result<BookPagesDto> {
    let book = find_book(state, book_id)?;
    let key = layout_key(font_scale, dual_page, mode);
    let ledger = load_page_ledger(state, &book.id)?;
    let (total, exact, estimated) = book_pages(&ledger, &book.chapters, &key, current_href, current_pages);
    Ok(BookPagesDto {
        total,
        exact,
        estimated,
        layout_key: key,
        current_pages: if current_pages > 0 { Some(current_pages) } else { None },
    })
}

// ---------------------------------------------------------------------------
// 命令 4：取译文
// ---------------------------------------------------------------------------

/// 读取译文缓存（不存在返回默认），纯读。
pub fn read_translations(state: &AppState, book_id: &str) -> Result<TranslationFile> {
    let path = state.transread_dir(book_id).join("translations.json");
    match fs::read(&path) {
        Ok(data) => serde_json::from_slice(&data).map_err(CommandError::from),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(TranslationFile::default()),
        Err(e) => Err(CommandError::Io(e.to_string())),
    }
}

/// 取译文命令：返回 chapters[href][段序号] = 译文（只读，不改缓存）。
/// 传入被去重隐藏的副本 id 时返回保留副本的译文（`book_id` 字段为实际保留副本 id）。
pub fn get_translations(state: &AppState, book_id: &str) -> Result<TranslationsDto> {
    let book = find_book(state, book_id)?;
    let file = read_translations(state, &book.id)?;
    let mut chapters: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut count = 0usize;
    for (href, segs) in file.chapters {
        let mut out = BTreeMap::new();
        for (idx, stored) in segs {
            out.insert(idx, stored.zh);
            count += 1;
        }
        chapters.insert(href, out);
    }
    Ok(TranslationsDto { book_id: book.id, chapters, count })
}

// ---------------------------------------------------------------------------
// 章节 HTML 读取（阅读器内容源，供前端渲染，只读）
// ---------------------------------------------------------------------------

/// 取某章原始 XHTML（只读）。前端据此做 CSS 分栏 + 注入译文。
pub fn get_chapter_html(state: &AppState, book_id: &str, chapter_index: usize) -> Result<String> {
    let book = find_book(state, book_id)?;
    let href = book.chapters.get(chapter_index)
        .ok_or_else(|| CommandError::InvalidArgument(format!("章节号越界: {}", chapter_index)))?;
    let path = chapter_path(&state.book_dir(&book.id), &book.opf_dir, href);
    let bytes = fs::read(&path)
        .map_err(|e| CommandError::Io(format!("读取章节 {} 失败: {}", path.display(), e)))?;
    String::from_utf8(bytes)
        .map_err(|e| CommandError::Io(format!("章节不是 UTF-8: {}", e)))
}

// ---------------------------------------------------------------------------
// Tauri 包装说明（阶段 3B 已实现，见 next/tr-desktop/src/commands.rs）：
//
//   #[tauri::command]
//   fn list_books_cmd(state: tauri::State<'_, AppState>) -> Result<Vec<BookDto>, String> {
//       tr_app::commands::list_books(state.inner()).map_err(|e| e.to_message())
//   }
//
// `#[tauri::command]` 要求 T/R 可 Serialize/Deserialize，DTO 已满足；
// AppState 由 tauri::Builder::manage() 注入，业务逻辑仍留在本 crate。
// ---------------------------------------------------------------------------
