//! 阅读器状态命令层（阶段 4A）：章节视图渲染、阅读进度、页数账本、书签、批注。
//!
//! 全部为纯逻辑 + 可序列化 DTO，Tauri 命令包装在 `tr-desktop`。
//! 落盘格式与 Swift 端**完全一致**（book.json / page-ledger.json / bookmarks.json / annotations.json），
//! 迁移期两端可交替打开同一本书，不覆盖彼此的阅读状态与批注。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use tr_core::{
    date, hash, Annotation, AnnotationFile, Book, Bookmark, BookmarkAnchor, BookmarkFile,
    BookmarkKind, DisplayMode, HighlightColor, PageLedger,
};
use tr_epub::view::{render_view, HighlightItem, ViewOptions};

use crate::commands::{book_pages, find_book, layout_key, load_page_ledger, read_translations};
use crate::dto::BookPagesDto;
use crate::error::{CommandError, Result};
use crate::state::AppState;

// ---------------------------------------------------------------------------
// 原子写与 id 生成
// ---------------------------------------------------------------------------

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn unique_id(prefix: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    format!("{}-{:x}-{:x}", prefix, nanos, seq)
}

pub(crate) fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let seq = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("tmp-{}-{}", std::process::id(), seq));
    fs::write(&tmp, data)?;
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(CommandError::Io(e.to_string()));
    }
    Ok(())
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let data = serde_json::to_vec(value)?;
    write_atomic(path, &data)
}

fn read_json_or_default<T: serde::de::DeserializeOwned + Default>(path: &Path) -> Result<T> {
    match fs::read(path) {
        Ok(data) => serde_json::from_slice(&data).map_err(CommandError::from),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(CommandError::Io(e.to_string())),
    }
}

fn transread_file(state: &AppState, book: &Book, name: &str) -> PathBuf {
    state.transread_dir(&book.id).join(name)
}

fn chapter_html(state: &AppState, book: &Book, chapter_index: usize) -> Result<(String, String)> {
    let href = book
        .chapters
        .get(chapter_index)
        .cloned()
        .ok_or_else(|| CommandError::InvalidArgument(format!("章节号越界: {}", chapter_index)))?;
    let path = tr_epub::chapter_path(&state.book_dir(&book.id), &book.opf_dir, &href);
    let bytes = fs::read(&path)
        .map_err(|e| CommandError::Io(format!("读取章节 {} 失败: {}", path.display(), e)))?;
    let html = String::from_utf8(bytes)
        .map_err(|e| CommandError::Io(format!("章节不是 UTF-8: {}", e)))?;
    Ok((href, html))
}

// ---------------------------------------------------------------------------
// 章节视图渲染
// ---------------------------------------------------------------------------

/// 渲染结果（协议 handler 直接返回 `html`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RenderedChapter {
    pub html: String,
    #[serde(rename = "chapterHref")]
    pub chapter_href: String,
}

fn color_str(c: HighlightColor) -> &'static str {
    match c {
        HighlightColor::Yellow => "yellow",
        HighlightColor::Green => "green",
        HighlightColor::Blue => "blue",
        HighlightColor::Pink => "pink",
    }
}

fn parse_color(raw: &str) -> Result<HighlightColor> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "yellow" => Ok(HighlightColor::Yellow),
        "green" => Ok(HighlightColor::Green),
        "blue" => Ok(HighlightColor::Blue),
        "pink" => Ok(HighlightColor::Pink),
        other => Err(CommandError::InvalidArgument(format!("未知高亮颜色: {}", other))),
    }
}

/// 生成批注回注载荷（JS `transreadApply` 的单项）。
pub fn highlight_item(a: &Annotation) -> HighlightItem {
    HighlightItem {
        id: a.id.clone(),
        text: a.text.clone(),
        prefix: a.prefix.clone(),
        suffix: a.suffix.clone(),
        color: color_str(a.color).to_string(),
    }
}

/// 渲染某章完整视图 HTML（包含译文、批注高亮、链接改写、分页/主题样式与 JS 桥）。
pub fn render_chapter_view(
    state: &AppState,
    book_id: &str,
    chapter_index: usize,
    opts: &ViewOptions,
) -> Result<RenderedChapter> {
    let book = find_book(state, book_id)?;
    let (href, html) = chapter_html(state, &book, chapter_index)?;

    let mut translations: BTreeMap<String, String> = BTreeMap::new();
    if opts.mode != DisplayMode::Original {
        let file = read_translations(state, &book.id).unwrap_or_default();
        if let Some(chapters) = file.chapters.get(&href) {
            for (idx, stored) in chapters {
                translations.insert(idx.clone(), stored.zh.clone());
            }
        }
    }

    let annotations = read_annotations_for(state, &book)?;
    let highlights: Vec<HighlightItem> = annotations
        .items
        .iter()
        .filter(|a| a.chapter_href == href)
        .map(highlight_item)
        .collect();

    // 资源路径按书根解析：章节相对书根的目录 = opfDir + 章节 href 的目录部分
    let chapter_dir = href.rsplit_once('/').map(|(dir, _)| dir).unwrap_or("");
    let base_dir = if book.opf_dir.is_empty() {
        chapter_dir.to_string()
    } else if chapter_dir.is_empty() {
        book.opf_dir.clone()
    } else {
        format!("{}/{}", book.opf_dir, chapter_dir)
    };
    let out = render_view(
        &html,
        &base_dir,
        &href,
        &book.chapters,
        &translations,
        &highlights,
        opts,
    );
    Ok(RenderedChapter { html: out, chapter_href: href })
}

// ---------------------------------------------------------------------------
// 阅读进度（book.json.currentChapter）
// ---------------------------------------------------------------------------

/// 更新当前章节（写入 book.json，其余字段原样保留）。
pub fn set_current_chapter(state: &AppState, book_id: &str, chapter_index: usize) -> Result<()> {
    let mut book = find_book(state, book_id)?;
    if book.chapters.get(chapter_index).is_none() {
        return Err(CommandError::InvalidArgument(format!(
            "章节号越界: {}",
            chapter_index
        )));
    }
    if book.current_chapter == Some(chapter_index) {
        return Ok(());
    }
    book.current_chapter = Some(chapter_index);
    write_json(&state.book_json(&book.id), &book)
}

// ---------------------------------------------------------------------------
// 页数账本（page-ledger.json）
// ---------------------------------------------------------------------------

/// 记录某章在当前布局下的页数，返回最新全书页数信息（与 Swift PageLedger 一致）。
pub fn record_book_pages(
    state: &AppState,
    book_id: &str,
    font_scale: f64,
    dual_page: bool,
    mode: &str,
    chapter_href: &str,
    pages: usize,
) -> Result<BookPagesDto> {
    let book = find_book(state, book_id)?;
    let key = layout_key(font_scale, dual_page, mode);
    let mut ledger: PageLedger = load_page_ledger(state, &book.id)?;
    let mut changed = false;
    if pages > 0 && !chapter_href.is_empty() {
        let bucket = ledger.layouts.entry(key.clone()).or_default();
        if bucket.get(chapter_href) != Some(&pages) {
            bucket.insert(chapter_href.to_string(), pages);
            changed = true;
        }
    }
    if changed {
        write_json(&transread_file(state, &book, "page-ledger.json"), &ledger)?;
    }
    let (total, exact, estimated) =
        book_pages(&ledger, &book.chapters, &key, chapter_href, pages);
    Ok(BookPagesDto {
        total,
        exact,
        estimated,
        layout_key: key,
        current_pages: if pages > 0 { Some(pages) } else { None },
    })
}

// ---------------------------------------------------------------------------
// 书签（bookmarks.json，snake_case schema v1）
// ---------------------------------------------------------------------------

fn read_bookmarks_for(state: &AppState, book: &Book) -> Result<BookmarkFile> {
    read_json_or_default(&transread_file(state, book, "bookmarks.json"))
}

fn write_bookmarks_for(state: &AppState, book: &Book, file: &BookmarkFile) -> Result<()> {
    write_json(&transread_file(state, book, "bookmarks.json"), file)
}

/// 读取整本书的书签文件（自动 + 手动）。
pub fn get_bookmarks(state: &AppState, book_id: &str) -> Result<BookmarkFile> {
    let book = find_book(state, book_id)?;
    read_bookmarks_for(state, &book)
}

/// 新增/更新书签的入参（前端传 camelCase）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BookmarkInput {
    /// auto（唯一，id 固定为 "auto"）或 manual（每次新增一条）
    pub kind: BookmarkKind,
    pub chapter_index: usize,
    pub paragraph_index: usize,
    pub page_snapshot: usize,
    pub total_pages_snapshot: usize,
    #[serde(default)]
    pub note: String,
}

/// 新建书签：Rust 侧读章节算段落文本哈希（与 Swift 同算法 hash 12 位）。
pub fn add_bookmark(
    state: &AppState,
    book_id: &str,
    input: &BookmarkInput,
) -> Result<BookmarkFile> {
    let book = find_book(state, book_id)?;
    let (href, html) = chapter_html(state, &book, input.chapter_index)?;
    let paras = tr_epub::paragraphs(&html);
    let para = paras.get(input.paragraph_index).ok_or_else(|| {
        CommandError::InvalidArgument(format!("段落号越界: {}", input.paragraph_index))
    })?;
    let paragraph_hash = hash(&para.plain_text);

    let (id, note) = match input.kind {
        BookmarkKind::Auto => ("auto".to_string(), String::new()),
        BookmarkKind::Manual => {
            let note = if input.note.trim().is_empty() {
                format!(
                    "第 {} 章 · 第 {} 页",
                    input.chapter_index + 1,
                    input.page_snapshot
                )
            } else {
                input.note.clone()
            };
            (unique_id("bm"), note)
        }
    };

    let bookmark = Bookmark {
        id,
        kind: input.kind,
        anchor: BookmarkAnchor {
            chapter_href: href,
            paragraph_index: input.paragraph_index,
            paragraph_hash,
            page_snapshot: input.page_snapshot,
            total_pages_snapshot: input.total_pages_snapshot,
        },
        note,
        created_at: date::now_reference(),
    };

    let mut file = read_bookmarks_for(state, &book)?;
    match file.bookmarks.iter_mut().find(|b| b.id == bookmark.id) {
        Some(existing) => *existing = bookmark,
        None => file.bookmarks.push(bookmark),
    }
    write_bookmarks_for(state, &book, &file)?;
    Ok(file)
}

/// 删除书签。
pub fn delete_bookmark(state: &AppState, book_id: &str, bookmark_id: &str) -> Result<BookmarkFile> {
    let book = find_book(state, book_id)?;
    let mut file = read_bookmarks_for(state, &book)?;
    file.bookmarks.retain(|b| b.id != bookmark_id);
    write_bookmarks_for(state, &book, &file)?;
    Ok(file)
}

// ---------------------------------------------------------------------------
// 批注（annotations.json，camelCase）
// ---------------------------------------------------------------------------

fn read_annotations_for(state: &AppState, book: &Book) -> Result<AnnotationFile> {
    read_json_or_default(&transread_file(state, book, "annotations.json"))
}

fn write_annotations_for(state: &AppState, book: &Book, file: &AnnotationFile) -> Result<()> {
    write_json(&transread_file(state, book, "annotations.json"), file)
}

/// 读取整本书的批注。
pub fn get_annotations(state: &AppState, book_id: &str) -> Result<AnnotationFile> {
    let book = find_book(state, book_id)?;
    read_annotations_for(state, &book)
}

/// 新建批注入参（前端传 camelCase）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewAnnotationInput {
    pub chapter_href: String,
    pub text: String,
    #[serde(default)]
    pub prefix: String,
    #[serde(default)]
    pub suffix: String,
    pub color: String,
    #[serde(default)]
    pub note: String,
}

/// 新建批注（划线 / 划线+笔记）。
pub fn add_annotation(
    state: &AppState,
    book_id: &str,
    input: &NewAnnotationInput,
) -> Result<AnnotationFile> {
    let book = find_book(state, book_id)?;
    if !book.chapters.iter().any(|h| h == &input.chapter_href) {
        return Err(CommandError::InvalidArgument(format!(
            "章节不存在: {}",
            input.chapter_href
        )));
    }
    if input.text.trim().is_empty() {
        return Err(CommandError::InvalidArgument("批注文本为空".into()));
    }
    let ann = Annotation {
        id: unique_id("ann"),
        chapter_href: input.chapter_href.clone(),
        text: input.text.clone(),
        prefix: input.prefix.clone(),
        suffix: input.suffix.clone(),
        color: parse_color(&input.color)?,
        note: input.note.clone(),
        created_at: date::now_reference(),
    };
    let mut file = read_annotations_for(state, &book)?;
    file.items.push(ann);
    write_annotations_for(state, &book, &file)?;
    Ok(file)
}

fn with_annotation_mut<F: FnOnce(&mut Annotation)>(
    state: &AppState,
    book_id: &str,
    id: &str,
    apply: F,
) -> Result<AnnotationFile> {
    let book = find_book(state, book_id)?;
    let mut file = read_annotations_for(state, &book)?;
    let target = file
        .items
        .iter_mut()
        .find(|a| a.id == id)
        .ok_or_else(|| CommandError::InvalidArgument(format!("批注不存在: {}", id)))?;
    apply(target);
    write_annotations_for(state, &book, &file)?;
    Ok(file)
}

/// 更新批注笔记。
pub fn update_annotation_note(
    state: &AppState,
    book_id: &str,
    id: &str,
    note: &str,
) -> Result<AnnotationFile> {
    with_annotation_mut(state, book_id, id, |a| a.note = note.to_string())
}

/// 更换批注颜色。
pub fn set_annotation_color(
    state: &AppState,
    book_id: &str,
    id: &str,
    color: &str,
) -> Result<AnnotationFile> {
    let parsed = parse_color(color)?;
    with_annotation_mut(state, book_id, id, |a| a.color = parsed)
}

/// 删除批注（划线连同笔记）。
pub fn delete_annotation(state: &AppState, book_id: &str, id: &str) -> Result<AnnotationFile> {
    let book = find_book(state, book_id)?;
    let mut file = read_annotations_for(state, &book)?;
    file.items.retain(|a| a.id != id);
    write_annotations_for(state, &book, &file)?;
    Ok(file)
}

// ---------------------------------------------------------------------------
// 测试（全部使用临时书库目录，不碰真实数据）
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_library(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "tr-app-reader-{}-{}-{:x}",
            tag,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn seed_book(root: &Path) -> AppState {
        let book_dir = root.join("b1");
        fs::create_dir_all(book_dir.join("OEBPS/xhtml")).unwrap();
        fs::create_dir_all(book_dir.join(".transread")).unwrap();
        let book = tr_core::Book {
            id: "b1".into(),
            title: "测试书".into(),
            author: "作者".into(),
            cover_href: None,
            opf_dir: "OEBPS".into(),
            chapters: vec!["xhtml/c1.xhtml".into(), "xhtml/c2.xhtml".into()],
            added_at: 0.0,
            current_chapter: Some(0),
            content_hash: None,
        };
        fs::write(book_dir.join("book.json"), serde_json::to_vec(&book).unwrap()).unwrap();
        let ch1 = r#"<html><head><link href="../css/a.css"/></head><body>
<p>First paragraph here.</p>
<p>Second <a href="c2.xhtml#sec">link</a> para.</p>
<p><img src="../images/pic.png"/></p></body></html>"#;
        fs::write(book_dir.join("OEBPS/xhtml/c1.xhtml"), ch1).unwrap();
        let ch2 = r#"<html><head></head><body><p id="sec">Chapter two text.</p></body></html>"#;
        fs::write(book_dir.join("OEBPS/xhtml/c2.xhtml"), ch2).unwrap();
        let translations = tr_core::TranslationFile {
            chapters: BTreeMap::from([(
                "xhtml/c1.xhtml".to_string(),
                BTreeMap::from([
                    (
                        "0".to_string(),
                        tr_core::StoredTranslation { hash: hash("First paragraph here."), zh: "第一段。".into() },
                    ),
                    (
                        "1".to_string(),
                        tr_core::StoredTranslation { hash: hash("x"), zh: "第二段。".into() },
                    ),
                ]),
            )]),
        };
        fs::write(
            book_dir.join(".transread/translations.json"),
            serde_json::to_vec(&translations).unwrap(),
        )
        .unwrap();
        AppState::new(root)
    }

    #[test]
    fn render_chapter_view_injects_everything() {
        let root = temp_library("render");
        let state = seed_book(&root);
        let opts = ViewOptions {
            mode: DisplayMode::Bilingual,
            font_scale: 1.2,
            paged: true,
            dual_page: false,
            theme: "light".into(),
            initial_page: 0,
            anchor_index: -1,
            link_anchor: String::new(),
        };
        let out = render_chapter_view(&state, "b1", 0, &opts).unwrap();
        assert_eq!(out.chapter_href, "xhtml/c1.xhtml");
        assert!(out.html.contains("First paragraph here.<span class=\"tr-zh\">第一段。</span>"), "html={}", out.html);
        assert!(out.html.contains("data-pidx=\"0\""), "html={}", out.html);
        assert!(out.html.contains(r#"href="../raw/OEBPS/css/a.css""#), "html={}", out.html);
        assert!(out.html.contains(r#"src="../raw/OEBPS/images/pic.png""#), "html={}", out.html);
        assert!(out.html.contains(r#"href="transread://chapter/1#sec""#), "html={}", out.html);
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn render_chapter_view_includes_chapter_highlights_only() {
        let root = temp_library("hl");
        let state = seed_book(&root);
        let ann = Annotation {
            id: "a1".into(),
            chapter_href: "xhtml/c1.xhtml".into(),
            text: "First".into(),
            prefix: String::new(),
            suffix: " paragraph".into(),
            color: HighlightColor::Yellow,
            note: String::new(),
            created_at: 1.0,
        };
        let other = Annotation { id: "a2".into(), chapter_href: "xhtml/c2.xhtml".into(), ..ann.clone() };
        let file = AnnotationFile { items: vec![ann, other] };
        fs::write(
            root.join("b1/.transread/annotations.json"),
            serde_json::to_vec(&file).unwrap(),
        )
        .unwrap();
        let opts = ViewOptions { mode: DisplayMode::Original, paged: false, ..ViewOptions::default() };
        let out = render_chapter_view(&state, "b1", 0, &opts).unwrap();
        assert!(out.html.contains("window.__trHighlights = ["), "html={}", out.html);
        assert!(out.html.contains("\"id\":\"a1\""), "html={}", out.html);
        assert!(!out.html.contains("\"id\":\"a2\""), "其他章节的批注不应注入");
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn set_current_chapter_updates_book_json_and_keeps_fields() {
        let root = temp_library("chapter");
        let state = seed_book(&root);
        set_current_chapter(&state, "b1", 1).unwrap();
        let raw = fs::read_to_string(root.join("b1/book.json")).unwrap();
        let book: Book = serde_json::from_str(&raw).unwrap();
        assert_eq!(book.current_chapter, Some(1));
        assert_eq!(book.title, "测试书");
        assert_eq!(book.chapters.len(), 2);
        assert!(set_current_chapter(&state, "b1", 9).is_err());
        assert!(set_current_chapter(&state, "nope", 0).is_err());
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn record_book_pages_writes_ledger_and_reports_totals() {
        let root = temp_library("ledger");
        let state = seed_book(&root);
        let dto = record_book_pages(&state, "b1", 1.0, false, "bilingual", "xhtml/c1.xhtml", 4).unwrap();
        // 未读章按均值估算：known=4, avg=4, missing=1 → 4 + 4 = 8
        assert_eq!(dto.total, 8);
        assert_eq!(dto.exact, 1);
        assert!(dto.estimated);
        let ledger: PageLedger = serde_json::from_str(
            &fs::read_to_string(root.join("b1/.transread/page-ledger.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(ledger.layouts["100-single-bilingual"]["xhtml/c1.xhtml"], 4);
        // 重复写入同值不报错
        let dto2 = record_book_pages(&state, "b1", 1.0, false, "bilingual", "xhtml/c1.xhtml", 4).unwrap();
        assert_eq!(dto, dto2);
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn bookmarks_roundtrip_and_schema_fields() {
        let root = temp_library("bm");
        let state = seed_book(&root);
        let manual = BookmarkInput {
            kind: BookmarkKind::Manual,
            chapter_index: 0,
            paragraph_index: 1,
            page_snapshot: 2,
            total_pages_snapshot: 5,
            note: String::new(),
        };
        let file = add_bookmark(&state, "b1", &manual).unwrap();
        assert_eq!(file.bookmarks.len(), 1);
        assert_eq!(file.bookmarks[0].kind, BookmarkKind::Manual);
        assert_eq!(file.bookmarks[0].note, "第 1 章 · 第 2 页");
        assert_eq!(file.bookmarks[0].anchor.paragraph_hash, hash("Second link para."));
        let manual_id = file.bookmarks[0].id.clone();

        let auto = BookmarkInput {
            kind: BookmarkKind::Auto,
            chapter_index: 0,
            paragraph_index: 0,
            page_snapshot: 1,
            total_pages_snapshot: 5,
            note: String::new(),
        };
        let file = add_bookmark(&state, "b1", &auto).unwrap();
        assert_eq!(file.bookmarks.len(), 2);
        assert!(file.bookmarks.iter().any(|b| b.id == "auto" && b.kind == BookmarkKind::Auto));
        // 再次写 auto 不应新增
        let file = add_bookmark(&state, "b1", &auto).unwrap();
        assert_eq!(file.bookmarks.len(), 2);

        // 落盘 JSON 是 snake_case
        let raw = fs::read_to_string(root.join("b1/.transread/bookmarks.json")).unwrap();
        assert!(raw.contains("\"chapter_href\""), "raw={}", raw);
        assert!(raw.contains("\"page_snapshot\""), "raw={}", raw);
        assert!(raw.contains("\"created_at\""), "raw={}", raw);

        let file = delete_bookmark(&state, "b1", &manual_id).unwrap();
        assert_eq!(file.bookmarks.len(), 1);
        assert_eq!(file.bookmarks[0].id, "auto");

        // 段落号越界
        let bad = BookmarkInput { paragraph_index: 99, ..manual };
        assert!(add_bookmark(&state, "b1", &bad).is_err());
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn annotations_crud_and_camel_case_file() {
        let root = temp_library("ann");
        let state = seed_book(&root);
        let input = NewAnnotationInput {
            chapter_href: "xhtml/c1.xhtml".into(),
            text: "First".into(),
            prefix: String::new(),
            suffix: " paragraph".into(),
            color: "yellow".into(),
            note: String::new(),
        };
        let file = add_annotation(&state, "b1", &input).unwrap();
        assert_eq!(file.items.len(), 1);
        let id = file.items[0].id.clone();
        assert_eq!(file.items[0].color, HighlightColor::Yellow);

        let file = update_annotation_note(&state, "b1", &id, "我的笔记").unwrap();
        assert_eq!(file.items[0].note, "我的笔记");
        let file = set_annotation_color(&state, "b1", &id, "blue").unwrap();
        assert_eq!(file.items[0].color, HighlightColor::Blue);

        let raw = fs::read_to_string(root.join("b1/.transread/annotations.json")).unwrap();
        assert!(raw.contains("\"chapterHref\""), "raw={}", raw);
        assert!(raw.contains("\"createdAt\""), "raw={}", raw);

        let file = delete_annotation(&state, "b1", &id).unwrap();
        assert!(file.items.is_empty());

        // 非法颜色 / 不存在章节 / 空文本
        let bad_color = NewAnnotationInput { color: "black".into(), ..input.clone() };
        assert!(add_annotation(&state, "b1", &bad_color).is_err());
        let bad_chapter = NewAnnotationInput { chapter_href: "xhtml/none.xhtml".into(), ..input.clone() };
        assert!(add_annotation(&state, "b1", &bad_chapter).is_err());
        let empty = NewAnnotationInput { text: "   ".into(), ..input };
        assert!(add_annotation(&state, "b1", &empty).is_err());
        fs::remove_dir_all(&root).ok();
    }
}
