//! 阶段 3 命令层集成测试：读本机真实书库，验证四个只读命令产出。
//!
//! 只读磁盘，不写任何文件。书库不存在时跳过（CI 无本机数据）。
//! 断言保持鲁棒：不写死可能随用户操作变化的精确值，但验证关键语义。

use std::path::PathBuf;

use tr_app::commands::{
    book_pages, get_book_pages, get_chapter_html, get_translations, layout_key, list_books,
    load_page_ledger, open_book, read_translations,
};
use tr_app::error::CommandError;
use tr_app::library::{chapter_display_name, load_shelf};
use tr_app::AppState;

fn library_state() -> Option<AppState> {
    let home = std::env::var("HOME").ok()?;
    let root = PathBuf::from(home).join("Library/Application Support/TransRead/Library");
    if root.is_dir() { Some(AppState::new(root)) } else { None }
}

#[test]
fn list_books_reads_real_library_with_dedup_and_sort() {
    let state = match library_state() { Some(s) => s, None => { eprintln!("跳过：无书库"); return; } };
    let books = list_books(&state).expect("列书失败");
    assert!(!books.is_empty(), "书库不应为空");

    // 书架已去重：同一 effectiveContentHash 只出现一次
    let mut hashes = std::collections::BTreeSet::new();
    for b in &books {
        assert!(hashes.insert(b.content_hash.clone()), "书架出现重复指纹 {}", b.content_hash);
    }
    // 按 addedAt 降序
    for pair in books.windows(2) {
        assert!(pair[0].added_at >= pair[1].added_at, "书架未按 addedAt 降序");
    }
    // 指纹非占位（真实数据）
    assert!(books.iter().all(|b| b.content_hash.len() == 12 || b.content_hash.len() == 24));
    eprintln!("列书: {} 本（去重后），{} 个不同指纹", load_shelf(&state).unwrap().len(), hashes.len());
}

#[test]
fn open_book_returns_chapters_and_translation_progress() {
    let state = match library_state() { Some(s) => s, None => { eprintln!("跳过"); return; } };
    // c41bc039 = 有完整译文 + 页数账本的 Rust 书
    let info = open_book(&state, "c41bc039").expect("开书失败");
    assert_eq!(info.book.id, "c41bc039");
    assert_eq!(info.chapters.len(), 37);
    assert!(info.current_chapter < info.chapters.len(), "当前章号应越界保护");
    // 章节序号连续、displayName 非空
    for (i, ch) in info.chapters.iter().enumerate() {
        assert_eq!(ch.index, i);
        assert!(!ch.display_name.is_empty());
        assert_eq!(ch.display_name, chapter_display_name(&ch.href));
    }
    // 各章译文段数之和 = 译文总段数
    let sum: usize = info.translated_by_chapter.values().sum();
    assert!(sum > 1000, "该书应有大量译文，实测 {}", sum);
    eprintln!("开书: {} 章 / 译文分段合计 {}", info.chapters.len(), sum);
}

#[test]
fn get_translations_returns_segment_map() {
    let state = match library_state() { Some(s) => s, None => { eprintln!("跳过"); return; } };
    let t = get_translations(&state, "c41bc039").expect("取译文失败");
    assert_eq!(t.book_id, "c41bc039");
    assert!(t.count > 1000, "译文段数应可观，实测 {}", t.count);
    let total_map: usize = t.chapters.values().map(|m| m.len()).sum();
    assert_eq!(t.count, total_map);
    // 段序号是字符串 key，译文非空
    let first = t.chapters.values().find(|m| !m.is_empty()).unwrap();
    let (idx, zh) = first.iter().next().unwrap();
    assert!(idx.parse::<usize>().is_ok(), "段序号应是数字字符串: {}", idx);
    assert!(!zh.is_empty());
    eprintln!("取译文: {} 段", t.count);
}

#[test]
fn get_book_pages_uses_ledger_and_estimates() {
    let state = match library_state() { Some(s) => s, None => { eprintln!("跳过"); return; } };
    // 真实账本有 160-single-translated 桶
    let key = layout_key(1.6, false, "translated");
    assert_eq!(key, "160-single-translated");
    let ledger = load_page_ledger(&state, "c41bc039").expect("读账本失败");
    assert!(ledger.layouts.contains_key(&key), "账本应有桶 {}", key);

    let pages = get_book_pages(&state, "c41bc039", 1.6, false, "translated", "", 0)
        .expect("翻页命令失败");
    assert_eq!(pages.layout_key, key);
    assert!(pages.total > 0);
    assert!(pages.exact > 0, "应至少有精确章");
    assert!(pages.estimated, "37 章中大量未读，应标记估算");
    assert!(pages.current_pages.is_none());

    // 纯函数级断言：空账本 → total=章数，estimated=true
    let empty = tr_core::schema::PageLedger::default();
    let chs = vec!["a".to_string(), "b".to_string()];
    assert_eq!(book_pages(&empty, &chs, "160-single-original", "", 0), (2, 0, true));
    eprintln!("页数: total={} exact={} estimated={}", pages.total, pages.exact, pages.estimated);
}

#[test]
fn get_chapter_html_reads_real_xhtml() {
    let state = match library_state() { Some(s) => s, None => { eprintln!("跳过"); return; } };
    let html = get_chapter_html(&state, "c41bc039", 0).expect("读章节失败");
    assert!(html.contains("html") || html.contains("HTML") || html.contains("<?xml"), "应是 XHTML");
    assert!(html.len() > 100);
}

#[test]
fn error_paths_are_well_typed() {
    let state = match library_state() { Some(s) => s, None => { eprintln!("跳过"); return; } };
    // 不存在的书 → BookNotFound（可序列化为稳定消息）
    assert!(matches!(open_book(&state, "__no_such_book__"), Err(CommandError::BookNotFound(_))));
    let msg = open_book(&state, "__no_such_book__").unwrap_err().to_message();
    assert!(msg.contains("__no_such_book__"));

    // 章节越界 → InvalidArgument
    assert!(matches!(
        get_chapter_html(&state, "c41bc039", 9999),
        Err(CommandError::InvalidArgument(_))
    ));

    // 非法 book_id（路径穿越 / 空串 / 点目录）→ InvalidArgument，绝不拼路径
    for bad in ["../etc/passwd", "..", ".", "a/b", ""] {
        let err = open_book(&state, bad).unwrap_err();
        assert!(matches!(err, CommandError::InvalidArgument(_)), "bad={} → {:?}", bad, err);
    }

    // 被去重隐藏的副本 id → 映射到保留副本（数据最全的那本），不再返回空壳
    let retained = get_translations(&state, "c41bc039").expect("保留副本取译文失败");
    let hidden = get_translations(&state, "8a017bc5").expect("隐藏副本应映射到保留副本");
    assert_eq!(hidden.book_id, "c41bc039", "隐藏副本应解析为保留副本 id");
    assert_eq!(hidden.count, retained.count, "隐藏副本应返回保留副本的译文");
    assert!(hidden.count > 1000);
    let open_hidden = open_book(&state, "8a017bc5").expect("隐藏副本开书应映射");
    assert_eq!(open_hidden.book.id, "c41bc039");
    let hidden_pages = get_book_pages(&state, "8a017bc5", 1.6, false, "translated", "", 0)
        .expect("隐藏副本翻页应映射");
    let retained_pages = get_book_pages(&state, "c41bc039", 1.6, false, "translated", "", 0).unwrap();
    assert_eq!(hidden_pages.total, retained_pages.total);

    // 无译文缓存的书 → 空译文但不报错
    let empty = get_translations(&state, "9c658081").expect("无缓存应返回空而非报错");
    assert_eq!(empty.count, 0);
    assert!(empty.chapters.is_empty());
}

#[test]
fn book_pages_ignores_empty_current_href() {
    let mut layouts = std::collections::BTreeMap::new();
    let mut bucket = std::collections::BTreeMap::new();
    bucket.insert("a".to_string(), 10usize);
    layouts.insert("160-single-translated".to_string(), bucket);
    let ledger = tr_core::schema::PageLedger { schema: 1, layouts };
    let chapters = vec!["a".to_string(), "b".to_string()];
    // 空 href 不得被当作一章写入，否则 exact 会多算 1
    let (total, exact, estimated) = book_pages(&ledger, &chapters, "160-single-translated", "", 5);
    assert_eq!(exact, 1, "空 href 不应写入页数桶");
    assert_eq!(total, 20, "已知 10 页 + 缺失 1 章按均值 10 估算");
    assert!(estimated);
}

#[test]
fn update_book_progress_is_read_only_here() {
    let state = match library_state() { Some(s) => s, None => { eprintln!("跳过"); return; } };
    // 阶段 3 只做只读命令：读取前后缓存内容一致，命令不写盘
    let before = read_translations(&state, "c41bc039").expect("读译文失败");
    let _ = list_books(&state).unwrap();
    let _ = get_translations(&state, "c41bc039").unwrap();
    let after = read_translations(&state, "c41bc039").expect("读译文失败");
    assert_eq!(before, after, "只读命令不得修改译文缓存");
}

#[test]
fn empty_library_returns_empty_shelf() {
    let state = AppState::new(PathBuf::from("/nonexistent/tr-app-library-path"));
    assert!(list_books(&state).unwrap().is_empty());
    assert!(load_shelf(&state).unwrap().is_empty());
    assert!(read_translations(&state, "whatever").unwrap().chapters.is_empty());
}
