//! 真实书库端到端导出验证：解包目录 + 译文缓存 → EPUB 产物。
//!
//! 验证：mimetype STORED、内部文件剔除、译文注入、原文资源保留、章节数完整。
//! 环境缺书时跳过。

use std::path::Path;

use tr_core::{DisplayMode, TranslationFile};
use tr_epub::{export_book, validate_export};
use zip::ZipArchive;

fn library_root() -> std::path::PathBuf {
    Path::new("/Users/guofengrui/Library/Application Support/TransRead/Library").to_path_buf()
}

#[test]
fn export_real_book_valid_epub_structure() {
    let root = library_root().join("c41bc039");
    let book_json = root.join("book.json");
    let trans_json = root.join(".transread/translations.json");
    if !book_json.exists() || !trans_json.exists() {
        eprintln!("SKIP 已翻译书库不可用，跳过导出集成验证");
        return;
    }

    let book: tr_core::Book =
        serde_json::from_str(&std::fs::read_to_string(&book_json).unwrap()).unwrap();
    let tf: TranslationFile =
        serde_json::from_str(&std::fs::read_to_string(&trans_json).unwrap()).unwrap();

    let out = std::env::temp_dir().join(format!("tr-epub-real-export-{}.epub", std::process::id()));
    let _ = std::fs::remove_file(&out);
    export_book(&book, &root, &tf, DisplayMode::Bilingual, &out)
        .unwrap_or_else(|e| panic!("真实书导出失败: {}", e));

    // 1. epub 规范校验
    validate_export(&out).unwrap();

    // 2. 产物结构
    let mut archive = ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
    let names: Vec<String> = (0..archive.len())
        .map(|i| archive.by_index(i).unwrap().name().to_string())
        .collect();
    assert!(!names.iter().any(|n| n.contains("book.json") || n.contains(".transread")));
    assert!(names.iter().any(|n| n.ends_with("container.xml")));
    // OPF 文件名不固定（这本书是 package.opf，其他书可能是 content.opf）
    assert!(
        names.iter().any(|n| n.to_lowercase().ends_with(".opf")),
        "导出包应包含 OPF 文件"
    );
    // 图片资源保留
    let img_count = names.iter().filter(|n| {
        let l = n.to_lowercase();
        l.ends_with(".jpg") || l.ends_with(".jpeg") || l.ends_with(".png") || l.ends_with(".svg")
    }).count();
    assert!(img_count > 0, "导出包应保留原书图片资源");

    // 3. 有译文的章节必须注入 span，且样式块存在
    let mut injected = 0;
    for href in &book.chapters {
        let map = match tf.chapters.get(href) {
            Some(m) if !m.is_empty() => m,
            _ => continue,
        };
        let rel = if book.opf_dir.is_empty() {
            href.clone()
        } else {
            format!("{}/{}", book.opf_dir, href)
        };
        let mut entry = match archive.by_name(&rel) {
            Ok(e) => e,
            Err(_) => continue,
        };
        use std::io::Read;
        let mut body = String::new();
        entry.read_to_string(&mut body).unwrap();
        assert!(body.contains("<span class=\"tr-zh\">"), "章节未注入译文: {}", href);
        assert!(body.contains("<style>.tr-zh{"), "章节未注入译文样式: {}", href);
        // 译文内容非空
        let first_zh = map.values().next().map(|v| v.zh.as_str()).unwrap_or("");
        if !first_zh.is_empty() {
            assert!(
                body.contains(&tr_epub::escape_html(first_zh)),
                "章节未包含真实译文内容: {}",
                href
            );
        }
        injected += 1;
    }
    assert!(injected > 0, "至少应有一个章节注入译文");

    println!(
        "PASS 真实书导出: {} 条目 / {} 图片 / {} 章注入译文 / {} 字节",
        names.len(),
        img_count,
        injected,
        std::fs::metadata(&out).unwrap().len()
    );
    let _ = std::fs::remove_file(&out);
}
