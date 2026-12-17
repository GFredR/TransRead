//! EPUB 导出：复制解包目录 → 注入译文 → zip 打包。
//!
//! 与 Swift `EpubExporter` 对齐：
//!   1. 复制解包目录，剔除 `.transread` 与 `book.json`
//!   2. 未翻译章节保持原样；有译文的章节按模式重写
//!   3. `mimetype` 必须是第一个条目且 STORED（epub 规范要求）
//!   4. .original 按双语处理（与 Swift 一致）
//!
//! 注：zip 二进制含时间戳，逐字节比对基线取「解压后的章节 XHTML」，而非 zip 本身。

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use tr_core::{Book, DisplayMode, TranslationFile};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::error::{EpubError, Result};
use crate::html::{self, TransformOptions};
use crate::parser::chapter_path;

/// 递归复制目录，跳过指定顶层条目名。
fn copy_tree_filtered(src: &Path, dst: &Path, skip: &[&str]) -> Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        if skip.iter().any(|s| name.to_string_lossy() == *s) {
            continue;
        }
        let from = entry.path();
        let to = dst.join(&name);
        let ty = entry.file_type()?;
        if ty.is_dir() {
            copy_tree_filtered(&from, &to, skip)?;
        } else if ty.is_file() {
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

/// 收集目录下所有文件的相对路径（用 `/` 分隔，符合 zip 规范）。
fn collect_files(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    let mut entries: Vec<_> = fs::read_dir(dir)?.collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        let ty = entry.file_type()?;
        if ty.is_dir() {
            collect_files(root, &path, out)?;
        } else if ty.is_file() {
            let rel = path
                .strip_prefix(root)
                .map_err(|e| EpubError::Invalid(format!("路径不在根目录内: {} ({})", path.display(), e)))?
                .to_path_buf();
            out.push(rel);
        }
    }
    Ok(())
}

/// 导出翻译后的 EPUB。
///
/// - `source_root`：已解包的书目录（含 book.json / .transread）
/// - `translations`：译文缓存，按章节 href 索引
pub fn export_book(
    book: &Book,
    source_root: &Path,
    translations: &TranslationFile,
    requested_mode: DisplayMode,
    dest: &Path,
) -> Result<()> {
    if !source_root.is_dir() {
        return Err(EpubError::Invalid(format!("书目录不存在: {}", source_root.display())));
    }
    // .original 导出按双语处理（Swift 既有行为）
    let mode = if requested_mode == DisplayMode::Original {
        DisplayMode::Bilingual
    } else {
        requested_mode
    };

    // 临时目录：用进程 id + 时间戳避免并发冲突
    let tmp = std::env::temp_dir().join(format!(
        "transread-export-{}-{}",
        std::process::id(),
        tr_core::date::now_reference()
    ));
    if tmp.exists() {
        fs::remove_dir_all(&tmp)?;
    }
    let result = (|| -> Result<()> {
        copy_tree_filtered(source_root, &tmp, &[".transread", "book.json"])?;

        // 注入译文：只重写有译文的章节
        for href in &book.chapters {
            let map = match translations.chapters.get(href) {
                Some(m) if !m.is_empty() => m,
                _ => continue,
            };
            let path = chapter_path(&tmp, &book.opf_dir, href);
            let html = match fs::read_to_string(&path) {
                Ok(s) => s,
                Err(_) => continue, // 与 Swift 一致：读不到就跳过
            };
            let paras = html::paragraphs(&html);
            let zh_map: std::collections::BTreeMap<String, String> = map
                .iter()
                .map(|(k, v)| (k.clone(), v.zh.clone()))
                .collect();
            let out = html::transform(&html, &paras, &TransformOptions {
                translations: &zh_map,
                mode,
                full_css: false,
            });
            fs::write(&path, out)?;
        }

        // 打包：mimetype 首个条目且不压缩
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = fs::File::create(dest)?;
        let mut zip = ZipWriter::new(file);
        zip.start_file(
            "mimetype",
            SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
        )?;
        zip.write_all(b"application/epub+zip")?;

        let mut files = Vec::new();
        collect_files(&tmp, &tmp, &mut files)?;
        for rel in files {
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            if rel_str == "mimetype" {
                continue;
            }
            zip.start_file(
                &rel_str,
                SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
            )?;
            let mut buf = Vec::new();
            fs::File::open(tmp.join(&rel))?.read_to_end(&mut buf)?;
            zip.write_all(&buf)?;
        }
        zip.finish()?;
        Ok(())
    })();
    let _ = fs::remove_dir_all(&tmp);
    result
}

/// 校验导出包符合 epub 规范：mimetype 是首个条目、STORED、内容正确。
pub fn validate_export(path: &Path) -> Result<()> {
    let mut archive = ZipArchive::new(fs::File::open(path)?)?;
    if archive.is_empty() {
        return Err(EpubError::Invalid("导出包为空".into()));
    }
    let mut first = archive.by_index(0)?;
    if first.name() != "mimetype" {
        return Err(EpubError::Invalid(format!("首个条目不是 mimetype: {}", first.name())));
    }
    if first.compression() != CompressionMethod::Stored {
        return Err(EpubError::Invalid("mimetype 必须 STORED（未压缩）".into()));
    }
    let mut content = String::new();
    first.read_to_string(&mut content)?;
    if content != "application/epub+zip" {
        return Err(EpubError::Invalid(format!("mimetype 内容错误: {}", content)));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_book() -> Book {
        Book {
            id: "test".into(),
            title: "T".into(),
            author: "A".into(),
            cover_href: None,
            opf_dir: "OEBPS".into(),
            chapters: vec!["xhtml/ch1.xhtml".into()],
            added_at: 0.0,
            current_chapter: Some(0),
            content_hash: None,
        }
    }

    #[test]
    fn copy_tree_skips_internal_files() {
        let tmp = std::env::temp_dir().join(format!("tr-epub-copy-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let src = tmp.join("src");
        fs::create_dir_all(src.join(".transread")).unwrap();
        fs::write(src.join("book.json"), "{}").unwrap();
        fs::write(src.join(".transread/translations.json"), "{}").unwrap();
        fs::create_dir_all(src.join("OEBPS")).unwrap();
        fs::write(src.join("OEBPS/ch1.xhtml"), "<p>x</p>").unwrap();
        let dst = tmp.join("dst");
        copy_tree_filtered(&src, &dst, &[".transread", "book.json"]).unwrap();
        assert!(!dst.join("book.json").exists());
        assert!(!dst.join(".transread").exists());
        assert!(dst.join("OEBPS/ch1.xhtml").exists());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn export_and_validate_mimetype_stored() {
        let tmp = std::env::temp_dir().join(format!("tr-epub-export-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let root = tmp.join("book");
        fs::create_dir_all(root.join("OEBPS/xhtml")).unwrap();
        fs::create_dir_all(root.join("META-INF")).unwrap();
        fs::write(root.join("mimetype"), "application/epub+zip").unwrap();
        fs::write(root.join("META-INF/container.xml"), "<container/>").unwrap();
        fs::write(root.join("OEBPS/xhtml/ch1.xhtml"), "<html><head></head><body><p>Hello world</p></body></html>").unwrap();
        fs::write(root.join("book.json"), "{}").unwrap();

        let mut tf = TranslationFile::default();
        tf.chapters.insert(
            "xhtml/ch1.xhtml".into(),
            [("0".into(), tr_core::StoredTranslation { hash: "abc".into(), zh: "你好世界".into() })]
                .into_iter()
                .collect(),
        );
        let out = tmp.join("out.epub");
        export_book(&sample_book(), &root, &tf, DisplayMode::Bilingual, &out).unwrap();
        validate_export(&out).unwrap();

        // 内部文件不应进入导出包
        let mut archive = ZipArchive::new(fs::File::open(&out).unwrap()).unwrap();
        let names: Vec<String> = (0..archive.len())
            .map(|i| archive.by_index(i).unwrap().name().to_string())
            .collect();
        assert!(!names.iter().any(|n| n.contains("book.json") || n.contains(".transread")));
        assert!(names.contains(&"OEBPS/xhtml/ch1.xhtml".to_string()));

        // 章节已注入译文
        let mut entry = archive.by_name("OEBPS/xhtml/ch1.xhtml").unwrap();
        let mut body = String::new();
        entry.read_to_string(&mut body).unwrap();
        assert!(body.contains("<span class=\"tr-zh\">你好世界</span>"));

        let _ = fs::remove_dir_all(&tmp);
    }
}
