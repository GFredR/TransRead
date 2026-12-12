//! 真实书库兼容性测试。
//!
//! 直接读取 macOS 端 TransRead 已落盘的书库，验证 Rust schema 能无损解析。
//! 这是迁移的硬性前提：6000+ 段译文缓存、书签、批注都不能丢。
//! 测试只读磁盘，不写任何文件；书库不存在时跳过（CI 上无本机数据）。

use std::fs;
use std::path::{Path, PathBuf};
use tr_core::schema::{
    AnnotationFile, Book, BookmarkFile, PageLedger, TranslationFile,
};

fn library_root() -> PathBuf {
    let home = std::env::var("HOME").expect("HOME 未设置");
    PathBuf::from(home)
        .join("Library/Application Support/TransRead/Library")
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    let data = fs::read(path).ok()?;
    serde_json::from_slice(&data).ok()
}

#[test]
fn all_books_parse_with_rust_schema() {
    let root = library_root();
    if !root.is_dir() {
        eprintln!("跳过：本机无 TransRead 书库 {}", root.display());
        return;
    }

    let mut books = 0usize;
    let mut books_with_translations = 0usize;
    let mut total_paragraphs = 0usize;
    let mut files_checked = 0usize;
    let mut failures = Vec::new();

    let entries: Vec<_> = fs::read_dir(&root)
        .expect("读取书库目录失败")
        .filter_map(Result::ok)
        .filter(|e| e.path().is_dir())
        .collect();

    for entry in entries {
        let dir = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();

        // book.json
        let book_path = dir.join("book.json");
        let book: Book = match read_json(&book_path) {
            Some(b) => b,
            None => {
                failures.push(format!("{}/book.json 解析失败", name));
                continue;
            }
        };
        assert_eq!(book.id.len(), 8, "{} book.id 应为 8 位十六进制", name);
        books += 1;
        files_checked += 1;

        // .transread/ 下的四份数据
        let tr = dir.join(".transread");
        if tr.is_dir() {
            for file in [
                "bookmarks.json",
                "annotations.json",
                "page-ledger.json",
                "translations.json",
            ] {
                let path = tr.join(file);
                if !path.exists() {
                    continue;
                }
                let ok = match file {
                    "bookmarks.json" => read_json::<BookmarkFile>(&path).is_some(),
                    "annotations.json" => read_json::<AnnotationFile>(&path).is_some(),
                    "page-ledger.json" => read_json::<PageLedger>(&path).is_some(),
                    "translations.json" => {
                        match read_json::<TranslationFile>(&path) {
                            Some(tf) => {
                                let n: usize = tf.chapters.values().map(|c| c.len()).sum();
                                total_paragraphs += n;
                                if n > 0 {
                                    books_with_translations += 1;
                                }
                                true
                            }
                            None => false,
                        }
                    }
                    _ => unreachable!(),
                };
                if ok {
                    files_checked += 1;
                } else {
                    failures.push(format!("{}/.transread/{} 解析失败", name, file));
                }
            }
        }
    }

    assert!(failures.is_empty(), "兼容性失败:\n{}", failures.join("\n"));
    assert!(books > 0, "书库目录存在但未找到任何 book.json");

    println!(
        "PASS 真实书库兼容: {} 本书 / {} 个 JSON 文件 / {} 本有译文 / 共 {} 段译文缓存",
        books, files_checked, books_with_translations, total_paragraphs
    );

    // 实测基线：当前书库应有 6000+ 段译文缓存，低于此值说明解析漏了数据
    assert!(
        total_paragraphs >= 6000,
        "译文缓存段数异常: {}（期望 ≥6000，可能解析丢失）",
        total_paragraphs
    );
}

#[test]
fn translation_roundtrip_is_lossless() {
    let root = library_root();
    let candidates: Vec<_> = fs::read_dir(&root)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path().join(".transread/translations.json"))
        .filter(|p| p.exists())
        .collect();

    let Some(path) = candidates.first() else {
        eprintln!("跳过：本机无译文缓存");
        return;
    };

    let raw = fs::read(path).expect("读取译文缓存失败");
    let file: TranslationFile = serde_json::from_slice(&raw).expect("解析译文缓存失败");
    let out = serde_json::to_vec(&file).expect("序列化译文缓存失败");
    let back: TranslationFile = serde_json::from_slice(&out).expect("回读译文缓存失败");
    assert_eq!(back, file, "译文缓存 roundtrip 必须无损");

    // 逐段核对：key 与内容都不能变
    for (href, paragraphs) in &file.chapters {
        for (idx, stored) in paragraphs {
            assert_eq!(back.chapters[href][idx], *stored, "{} 第 {} 段丢失", href, idx);
            assert_eq!(stored.hash.len(), 24, "{} 第 {} 段 hash 应为 SHA256 前 24 位", href, idx);
        }
    }
    println!("PASS 译文缓存 roundtrip 无损: {} 章", file.chapters.len());
}
