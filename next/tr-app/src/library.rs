//! 书架扫描与去重，移植 Swift `AppStore.loadLibrary` + `LibraryDeduplicator`。
//!
//! 铁律（用户反复强调）：同指纹多副本只在**显示层**保留数据最全的一本，
//! 绝不删除或修改任何副本目录 —— 已翻译缓存零影响。

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use tr_core::schema::{AnnotationFile, Book, TranslationFile};
use tr_core::identity_hash;

use crate::error::{CommandError, Result};
use crate::state::AppState;

/// 有效书目指纹：优先持久化 contentHash，空/缺失回落到即时计算；统一归一化为前 12 位。
///
/// ⚠️ 历史坑：真实书库的 contentHash 是旧版 24 位（SHA256 前 24 位），当前 `identity_hash`
/// 产出 12 位（两者前 12 位相同）。若直接拿原串做分组 key，「旧 24 位副本」与「新导入
/// 12 位副本」会被当成两本不同书 → 书架重复、防重复导入失效。归一化后跨位数一致。
pub fn effective_content_hash(book: &Book) -> String {
    let raw = match book.content_hash.as_deref() {
        Some(h) if !h.is_empty() => h.to_string(),
        _ => identity_hash(&book.title, &book.author, &book.chapters),
    };
    raw.chars().take(12).collect()
}

/// 扫描书库下所有可解析的 book.json（不去重、不排序）。
pub fn scan_books(state: &AppState) -> Result<Vec<Book>> {
    if !state.exists() {
        return Ok(Vec::new());
    }
    let mut found = Vec::new();
    for entry in fs::read_dir(state.root())
        .map_err(|e| CommandError::Io(format!("读取书库目录失败: {}", e)))?
        .filter_map(std::result::Result::ok)
    {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let book_json = path.join("book.json");
        let data = match fs::read(&book_json) {
            Ok(d) => d,
            Err(_) => continue, // 非书籍目录，跳过（对齐 Swift 静默跳过）
        };
        if let Ok(book) = serde_json::from_slice::<Book>(&data) {
            found.push(book);
        }
    }
    Ok(found)
}

/// 数据完整度评分：译文段数 > 批注数 > 阅读进度（对齐 Swift dataRichness）。
fn data_richness(state: &AppState, book: &Book) -> (usize, usize, usize) {
    let dir = state.transread_dir(&book.id);
    let translated = fs::read(dir.join("translations.json"))
        .ok()
        .and_then(|d| serde_json::from_slice::<TranslationFile>(&d).ok())
        .map(|f| f.chapters.values().map(|m| m.len()).sum())
        .unwrap_or(0);
    let annotations = fs::read(dir.join("annotations.json"))
        .ok()
        .and_then(|d| serde_json::from_slice::<AnnotationFile>(&d).ok())
        .map(|f| f.items.len())
        .unwrap_or(0);
    (translated, annotations, book.current_chapter.unwrap_or(0))
}

/// 显示层去重：同指纹只留数据最全的一本，不删磁盘副本。
pub fn deduplicated(state: &AppState, books: Vec<Book>) -> Vec<Book> {
    let mut best_by_hash: BTreeMap<String, Book> = BTreeMap::new();
    for book in books {
        let key = effective_content_hash(&book);
        match best_by_hash.get(&key) {
            None => { best_by_hash.insert(key, book); }
            Some(current) => {
                if data_richness(state, &book) > data_richness(state, current) {
                    best_by_hash.insert(key, book);
                }
            }
        }
    }
    best_by_hash.into_values().collect()
}

/// 书架最终列表：去重 + 按 addedAt 降序（对齐 Swift `books = visible.sorted { $0.addedAt > $1.addedAt }`）。
pub fn load_shelf(state: &AppState) -> Result<Vec<Book>> {
    let found = scan_books(state)?;
    let mut visible = deduplicated(state, found);
    visible.sort_by(|a, b| b.added_at.partial_cmp(&a.added_at).unwrap_or(std::cmp::Ordering::Equal));
    Ok(visible)
}

/// 章节显示名：取 href 最后一段去掉扩展名（对齐 Swift chapterDisplayName）。
pub fn chapter_display_name(href: &str) -> String {
    Path::new(href)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| href.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book(id: &str, title: &str, ch: Option<usize>) -> Book {
        Book {
            id: id.into(), title: title.into(), author: "A".into(),
            cover_href: None, opf_dir: "OEBPS".into(),
            chapters: vec!["xhtml/c1.xhtml".into()],
            added_at: 100.0, current_chapter: ch, content_hash: Some("samehash".into()),
        }
    }

    #[test]
    fn dedup_keeps_richer_copy_without_deleting_others() {
        let tmp = std::env::temp_dir().join(format!("tr-app-dedup-{}", std::process::id()));
        let state = AppState::new(&tmp);
        // 两本同指纹：第二本阅读进度更高 → 应保留第二本
        let kept = deduplicated(&state, vec![book("a", "T", Some(0)), book("b", "T", Some(7))]);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].id, "b");
        // 磁盘副本不受影响（这里没有写盘，只验证没有 side effect 到这里）
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn chapter_display_name_strips_extension() {
        assert_eq!(chapter_display_name("xhtml/chapter4.xhtml"), "chapter4");
        assert_eq!(chapter_display_name("Text/part-01.html"), "part-01");
    }

    #[test]
    fn effective_hash_falls_back_to_identity() {
        let mut b = book("a", "T", None);
        b.content_hash = None;
        let h = effective_content_hash(&b);
        assert_eq!(h.len(), 12);
        assert_eq!(h, identity_hash("T", "A", &b.chapters));
    }

    #[test]
    fn legacy_24_and_fresh_12_hash_dedup_as_same_book() {
        let tmp = std::env::temp_dir().join(format!("tr-app-dedup24-{}", std::process::id()));
        let state = AppState::new(&tmp);
        // 同一份 payload：旧副本存 24 位、新导入存 12 位（真实书库正是 24 位）
        let mut old = book("old", "T", None);
        let chapters = old.chapters.clone();
        old.content_hash = Some(tr_core::identity_hash_24("T", "A", &chapters));
        let mut fresh = old.clone();
        fresh.id = "fresh".into();
        fresh.content_hash = Some(identity_hash("T", "A", &chapters));
        old.current_chapter = None;
        fresh.current_chapter = Some(7); // 新副本数据更全 → 保留新副本
        assert_eq!(old.content_hash.as_ref().map(String::len), Some(24));
        assert_eq!(fresh.content_hash.as_ref().map(String::len), Some(12));

        let kept = deduplicated(&state, vec![old, fresh]);
        assert_eq!(kept.len(), 1, "24 位旧指纹与 12 位新指纹必须归为同一本");
        assert_eq!(kept[0].id, "fresh");
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn empty_content_hash_falls_back_to_identity() {
        let mut b = book("a", "T", None);
        b.content_hash = Some(String::new());
        assert_eq!(effective_content_hash(&b), identity_hash("T", "A", &b.chapters));
    }
}
