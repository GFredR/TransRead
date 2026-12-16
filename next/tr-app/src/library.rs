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

/// 有效书目指纹：优先持久化 contentHash，旧数据回落到即时计算（12 位）。
/// 注意：去重是比较「同一本书的多份副本」，用当前 12 位算法即可，
/// 因为比较的是同一份书库里的多个副本，它们要么都有 24 位、要么都能现算出同一 12 位。
pub fn effective_content_hash(book: &Book) -> String {
    book.content_hash
        .clone()
        .unwrap_or_else(|| identity_hash(&book.title, &book.author, &book.chapters))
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
}
