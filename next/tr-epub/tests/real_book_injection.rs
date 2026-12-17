//! 用真实书库数据验证译文注入：真实章节 HTML + 真实译文缓存 → Rust 注入结果。
//!
//! 验证点：
//!   1. 段落序号与真实译文缓存 key 对得上（等价 Swift HtmlTool.paragraphs 的编号）
//!   2. 双语注入的 span 结构、位置、HTML 转义与 Swift 规则一致
//!   3. 原文标签/CSS/图片引用零改动
//!   4. 纯译文模式段内替换正确
//!
//! 环境缺书时跳过。

use std::collections::BTreeMap;
use std::path::Path;

use tr_core::{DisplayMode, StoredTranslation, TranslationFile};
use tr_epub::html::{self, TransformOptions};
use tr_epub::{chapter_path, parse_unpacked};

fn library_root() -> std::path::PathBuf {
    Path::new("/Users/guofengrui/Library/Application Support/TransRead/Library").to_path_buf()
}

#[test]
fn real_translation_injection_matches_swift_rules() {
    // c41bc039 是已翻译的 Rust 书（有 6000+ 段译文）
    let root = library_root().join("c41bc039");
    let book_json = root.join("book.json");
    let trans_json = root.join(".transread/translations.json");
    if !book_json.exists() || !trans_json.exists() {
        eprintln!("SKIP 已翻译书库不可用，跳过真实注入验证");
        return;
    }

    let swift_book: tr_core::Book =
        serde_json::from_str(&std::fs::read_to_string(&book_json).unwrap()).unwrap();
    let tf: TranslationFile =
        serde_json::from_str(&std::fs::read_to_string(&trans_json).unwrap()).unwrap();

    let meta = parse_unpacked(&root, "fallback").unwrap();
    assert_eq!(meta.chapters, swift_book.chapters);

    // 找第一个有译文且在磁盘上存在的章节
    let mut checked = 0;
    for href in &swift_book.chapters {
        let map = match tf.chapters.get(href) {
            Some(m) if !m.is_empty() => m,
            _ => continue,
        };
        let path = chapter_path(&root, &swift_book.opf_dir, href);
        let html = match std::fs::read_to_string(&path) {
            Ok(s) => s,
            Err(_) => continue,
        };
        let paras = html::paragraphs(&html);
        if paras.is_empty() {
            continue;
        }

        // 找到至少一个「段落序号在译文缓存里」的段，验证真实 key 对齐
        let hit = paras
            .iter()
            .find(|p| map.contains_key(&p.index.to_string()))
            .unwrap_or_else(|| panic!("章节 {} 的段落序号与译文 key 完全不匹配", href));
        let stored: &StoredTranslation = map.get(&hit.index.to_string()).unwrap();

        // 兼容匹配：旧缓存是 24 位，当前 Swift 源码算 12 位（见 tr_core::hash 注释）
        assert!(
            tr_core::hash_matches(&stored.hash, &hit.plain_text),
            "译文缓存 hash 与真实原文不匹配: href={} idx={} hash={}",
            href,
            hit.index,
            stored.hash
        );

        let zh_map: BTreeMap<String, String> = map
            .iter()
            .map(|(k, v)| (k.clone(), v.zh.clone()))
            .collect();

        // 双语注入
        let bilingual = html::transform(&html, &paras, &TransformOptions {
            translations: &zh_map,
            mode: DisplayMode::Bilingual,
            full_css: false,
        });
        let zh_escaped = html::escape_html(&stored.zh);
        assert!(
            bilingual.contains(&format!("<span class=\"tr-zh\">{}</span>", zh_escaped)),
            "双语注入缺少真实译文: href={} idx={}",
            href,
            hit.index
        );
        assert!(
            bilingual.contains("<style>.tr-zh{display:block;color:#1e63c4"),
            "双语模式必须注入译文样式"
        );
        // 图片引用零改动（从原文里取一个 img src 比对）
        if let Some(pos) = html.find("<img") {
            let original_tag = &html[pos..html[pos..].find('>').map(|i| pos + i + 1).unwrap_or(html.len())];
            assert!(
                bilingual.contains(original_tag),
                "原文 img 标签被改动: href={}",
                href
            );
        }

        // 纯译文注入
        let translated = html::transform(&html, &paras, &TransformOptions {
            translations: &zh_map,
            mode: DisplayMode::Translated,
            full_css: false,
        });
        assert!(
            translated.contains(&format!("<{}", hit.tag)),
            "纯译文模式必须保留块标签"
        );
        assert!(
            !translated.contains("<style>.tr-zh"),
            "纯译文模式不应注入双语样式"
        );

        println!(
            "PASS 真实注入: {} | {} 段 | 命中 idx={} hash={} | 译文={}...",
            href,
            paras.len(),
            hit.index,
            &stored.hash[..12],
            stored.zh.chars().take(20).collect::<String>()
        );
        checked += 1;
        if checked >= 3 {
            break;
        }
    }

    assert!(checked > 0, "至少应验证一个章节，实际 0");
    println!("PASS 共 {} 章真实译文注入规则验证通过", checked);
}
