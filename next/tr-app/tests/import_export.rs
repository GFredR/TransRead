//! 导入 / 导出集成测试（阶段 4B）：全程使用临时书库，不触碰真实书库。
//!
//! 流程：手工搭一个最小解包书目录 → `tr_epub::export_book` 打成 EPUB（当作"外部文件"）
//! → `import_book` 导入 → 断言 book.json 与防重复 → 写译文缓存 → `export_book` 导出
//! → `validate_export` + 解回验证译文注入。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use tr_app::import_export::{export_book, import_book};
use tr_app::{load_shelf, AppState};
use tr_core::{Book, DisplayMode, StoredTranslation, TranslationFile};

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("tr-app-io-{}-{}", name, std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("创建临时目录");
    dir
}

/// 搭一个最小解包书目录：1 章两段。
fn make_source_book(root: &Path) {
    fs::create_dir_all(root.join("META-INF")).expect("META-INF");
    fs::create_dir_all(root.join("OEBPS")).expect("OEBPS");
    fs::write(root.join("mimetype"), b"application/epub+zip").expect("mimetype");
    fs::write(
        root.join("META-INF/container.xml"),
        r#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
    )
    .expect("container.xml");
    fs::write(
        root.join("OEBPS/content.opf"),
        r#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>测试之书</dc:title><dc:creator>测试者</dc:creator><dc:identifier id="uid">test-uid</dc:identifier></metadata><manifest><item id="c1" href="chapter1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#,
    )
    .expect("content.opf");
    fs::write(
        root.join("OEBPS/chapter1.xhtml"),
        r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>t</title></head><body><p>Hello world paragraph one.</p><p>Second paragraph text.</p></body></html>"#,
    )
    .expect("chapter1.xhtml");
}

/// 把解包书目录打成 EPUB（无译文），作为"外部 EPUB 文件"。
fn make_epub(source_root: &Path, dest: &Path) -> Book {
    let book = Book {
        id: "src".to_string(),
        title: "测试之书".to_string(),
        author: "测试者".to_string(),
        cover_href: None,
        opf_dir: "OEBPS".to_string(),
        chapters: vec!["chapter1.xhtml".to_string()],
        added_at: 800_000_000.0,
        current_chapter: Some(0),
        content_hash: None,
    };
    tr_epub::export_book(
        &book,
        source_root,
        &TranslationFile::default(),
        DisplayMode::Bilingual,
        dest,
    )
    .expect("打包 EPUB");
    book
}

#[test]
fn import_creates_book_json_and_dedups() {
    let tmp = temp_dir("import");
    let state = AppState::new(tmp.join("lib"));
    make_source_book(&tmp.join("src"));
    let epub = tmp.join("sample.epub");
    make_epub(&tmp.join("src"), &epub);

    let out = import_book(&state, epub.to_str().expect("路径")).expect("导入");
    assert!(!out.duplicated);
    assert_eq!(out.book.title, "测试之书");
    assert_eq!(out.book.author, "测试者");
    assert_eq!(out.book.chapters, vec!["chapter1.xhtml".to_string()]);
    assert_eq!(out.book.translated_count, 0);

    // book.json 落盘且与 Swift 字段一致
    let dir = state.book_dir(&out.book.id);
    let raw = fs::read_to_string(dir.join("book.json")).expect("book.json");
    assert!(raw.contains("\"currentChapter\":0"), "raw={}", raw);
    assert!(raw.contains("\"contentHash\""), "raw={}", raw);
    assert!(raw.contains("\"opfDir\":\"OEBPS\""), "raw={}", raw);

    // 同一文件再导一次 → 防重复命中，书库仍只有一本书
    let again = import_book(&state, epub.to_str().expect("路径")).expect("再次导入");
    assert!(again.duplicated);
    assert_eq!(again.book.id, out.book.id);
    assert_eq!(load_shelf(&state).expect("书架").len(), 1);

    // 导入不存在的文件 → 报错
    assert!(import_book(&state, tmp.join("missing.epub").to_str().unwrap()).is_err());
}

#[test]
fn export_injects_translations_and_validates() {
    let tmp = temp_dir("export");
    let state = AppState::new(tmp.join("lib"));
    make_source_book(&tmp.join("src"));
    let epub = tmp.join("sample.epub");
    make_epub(&tmp.join("src"), &epub);
    let out = import_book(&state, epub.to_str().expect("路径")).expect("导入");
    let book_id = out.book.id.clone();

    // 写一段译文缓存（导出按段序号直接注入，hash 不参与导出判定）
    let dir = state.book_dir(&book_id);
    fs::create_dir_all(dir.join(".transread")).expect(".transread");
    let mut chapters: BTreeMap<String, BTreeMap<String, StoredTranslation>> = BTreeMap::new();
    let mut segs: BTreeMap<String, StoredTranslation> = BTreeMap::new();
    segs.insert(
        "0".to_string(),
        StoredTranslation {
            hash: "whatever".to_string(),
            zh: "你好，世界。".to_string(),
        },
    );
    chapters.insert("chapter1.xhtml".to_string(), segs);
    let tf = TranslationFile { chapters };
    fs::write(
        dir.join(".transread/translations.json"),
        serde_json::to_vec(&tf).expect("序列化译文"),
    )
    .expect("写译文缓存");

    // 双语导出：译文注入 + 原文保留 + epub 规范校验
    let dest = tmp.join("out.epub");
    let ret = export_book(&state, &book_id, "bilingual", dest.to_str().expect("路径"))
        .expect("导出");
    assert_eq!(ret, dest.to_str().expect("路径"));
    tr_epub::validate_export(&dest).expect("validate_export");
    let back = tmp.join("back");
    tr_epub::unpack(&dest, &back).expect("解回");
    let html = fs::read_to_string(back.join("OEBPS/chapter1.xhtml")).expect("章节");
    assert!(html.contains("你好，世界。"), "双语导出缺译文");
    assert!(html.contains("Hello world paragraph one."), "双语导出缺原文");
    assert!(html.contains("Second paragraph text."), "未翻译段保持原样");

    // original 模式按双语处理（与 Swift 一致）
    let dest2 = tmp.join("out2.epub");
    export_book(&state, &book_id, "original", dest2.to_str().expect("路径")).expect("导出");
    tr_epub::unpack(&dest2, &tmp.join("back2")).expect("解回");
    let html2 = fs::read_to_string(tmp.join("back2/OEBPS/chapter1.xhtml")).expect("章节");
    assert!(html2.contains("你好，世界。"), "original 应按双语导出");

    // 错误路径：导出到目录路径 / 空路径
    assert!(export_book(&state, &book_id, "bilingual", tmp.to_str().unwrap()).is_err());
    assert!(export_book(&state, &book_id, "bilingual", "  ").is_err());
}
