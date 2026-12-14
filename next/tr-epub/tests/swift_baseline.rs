//! 用本机真实书库的 book.json（Swift 版生成）作为基线，验证 Rust 解析器逐字段一致。
//!
//! 这是阶段 1 最重要的验证：不跑 Swift App，直接用它落盘的数据做对照。
//! 样本：Rust 书（37 章 / OEBPS / 有 contentHash）、AI Agents（15 章 / EPUB）、
//!       AI Driven Swift（16 章 / OEBPS）。
//! 环境缺书时跳过并打印说明，不误报失败。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use tr_core::{identity_hash_24, identity_hash_matches};
use tr_epub::parse_epub_file;

/// 只反序列化比对所需字段，避免依赖 tr_core::Book 的完整字段顺序。
#[derive(Debug, Deserialize)]
struct SwiftBook {
    title: String,
    author: String,
    #[serde(rename = "opfDir")]
    opf_dir: String,
    chapters: Vec<String>,
    #[serde(rename = "contentHash")]
    content_hash: Option<String>,
}

fn library_root() -> PathBuf {
    Path::new("/Users/guofengrui/Library/Application Support/TransRead/Library").to_path_buf()
}

fn load_swift_books() -> Vec<SwiftBook> {
    let root = library_root();
    let mut out = Vec::new();
    let entries = match std::fs::read_dir(&root) {
        Ok(e) => e,
        Err(_) => return out,
    };
    for entry in entries.flatten() {
        let path = entry.path().join("book.json");
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Ok(book) = serde_json::from_str::<SwiftBook>(&text) {
                out.push(book);
            }
        }
    }
    out
}

/// 用例：EPUB 源文件 → 期望的 Swift book.json 字段。
fn samples() -> Vec<(&'static str, &'static str)> {
    vec![
        (
            "/Users/guofengrui/bookOfSoftware/The.Rust.Programming.Language.3rd.2026.2.epub",
            "The Rust Programming Language, 3rd Edition",
        ),
        (
            "/Users/guofengrui/bookOfSoftware/AI.Agents.&.Harnesses.Foundations.2026.9.epub",
            "AI agents & Harnesses foundations",
        ),
        (
            "/Users/guofengrui/bookOfSoftware/AI.Driven.Swift.Architecture.2026.4.epub",
            "AI Driven Swift Architecture",
        ),
    ]
}

#[test]
fn parsed_metadata_matches_swift_book_json() {
    let swift_books = load_swift_books();
    if swift_books.is_empty() {
        eprintln!("SKIP 真实书库不可用，跳过 Swift 基线比对");
        return;
    }

    // 按 title 索引（书库有 5 个重复的 Rust 副本，取任一份，字段相同）
    let by_title: HashMap<&str, &SwiftBook> = swift_books
        .iter()
        .map(|b| (b.title.as_str(), b))
        .collect();

    let mut checked = 0;
    for (epub_path, title) in samples() {
        let path = Path::new(epub_path);
        if !path.exists() {
            eprintln!("SKIP 源文件不存在: {}", epub_path);
            continue;
        }
        let swift = match by_title.get(title) {
            Some(b) => *b,
            None => {
                eprintln!("SKIP 书库无对应 book.json: {}", title);
                continue;
            }
        };

        let fallback = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let meta = parse_epub_file(path, &fallback)
            .unwrap_or_else(|e| panic!("解析 {} 失败: {}", epub_path, e));

        assert_eq!(meta.title, swift.title, "title 不一致: {}", epub_path);
        assert_eq!(meta.author, swift.author, "author 不一致: {}", epub_path);
        assert_eq!(meta.opf_dir, swift.opf_dir, "opfDir 不一致: {}", epub_path);
        assert_eq!(meta.chapters, swift.chapters, "chapters 不一致: {}", epub_path);

        // 旧版 book.json 没有 contentHash；有则必须一致。
        // 注意：现有书库存的是 SHA256 前 24 位（旧版实现），当前 Swift 源码算 12 位，
        // 所以用兼容匹配；并额外验证它确实是 24 位格式，防止真正的指纹漂移被掩盖。
        if let Some(expected) = &swift.content_hash {
            assert!(
                identity_hash_matches(expected, &meta.title, &meta.author, &meta.chapters),
                "contentHash 不兼容（译文缓存 key 会漂移）: {} stored={} computed24={}",
                epub_path,
                expected,
                identity_hash_24(&meta.title, &meta.author, &meta.chapters)
            );
            if expected.len() == 24 {
                assert_eq!(
                    expected.as_str(),
                    identity_hash_24(&meta.title, &meta.author, &meta.chapters),
                    "24 位 contentHash 必须逐位一致: {}",
                    epub_path
                );
            }
        }

        println!(
            "PASS Swift 基线一致: {} | {} 章 | opfDir={} | hash={}",
            meta.title,
            meta.chapters.len(),
            meta.opf_dir,
            meta.content_hash
        );
        checked += 1;
    }

    assert!(checked > 0, "至少应比对一本书，实际 0");
    println!("PASS 共 {} 本书 metadata 与 Swift book.json 逐字段一致", checked);
}
