//! 导入 / 导出（阶段 4B）：移植 Swift `EpubParser.importEpub` 与 `EpubExporter` 的命令层。
//!
//! - 导入：先从 EPUB 文件解析元数据与书目指纹；指纹与书架已有书一致时直接返回已有书
//!   （防重复导入，不做无用解包）；否则解包到书库新目录并写 `book.json`（字段与 Swift 一致）。
//!   与 Swift 的差异仅一处：Swift 先解包再比对、发现重复后删掉刚解包的副本；
//!   这里改为先比对后解包，行为等价且省去一次大文件解包。
//! - 导出：复用 `tr_epub::export_book`（注入译文、`mimetype` 首个条目 STORED），
//!   `.original` 按双语处理（与 Swift 既有行为一致）。
//!
//! 边界：导入只新建自己的书库目录，绝不触碰其他书的磁盘副本；
//! 导出只写用户指定的目标路径（`fs::File::create` 覆盖语义，与 Swift「先删后移」等价）。

use std::path::Path;

use serde::Serialize;
use tr_core::{identity_hash, DisplayMode};

use crate::commands::{book_dto_with_count, find_book, read_translations};
use crate::dto::BookDto;
use crate::error::{CommandError, Result};
use crate::library::{effective_content_hash, load_shelf};
use crate::reader::write_atomic;
use crate::state::AppState;

/// 导入结果 DTO（camelCase）。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ImportOutcomeDto {
    pub book: BookDto,
    /// true 表示书架已有同指纹书，未重复导入
    pub duplicated: bool,
}

/// 生成 8 位小写十六进制随机 id（对应 Swift `UUID().uuidString.prefix(8)`）。
/// xorshift 种子取纳秒时钟 + 进程 id，碰撞概率极低；目录已存在时调用方重试。
fn random_book_id() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let mut x = nanos ^ ((std::process::id() as u64) << 32);
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    format!("{:08x}", x & 0xffff_ffff)
}

/// 导入 EPUB：解析 → 防重复 → 解包入书库 → 写 book.json。
pub fn import_book(state: &AppState, source: &str) -> Result<ImportOutcomeDto> {
    let src = Path::new(source);
    if !src.is_file() {
        return Err(CommandError::InvalidArgument(format!(
            "EPUB 文件不存在: {}",
            source
        )));
    }
    let fallback_title = src
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "未命名书籍".to_string());

    // 1. 解析元数据（不解包），拿到书目指纹
    let meta = tr_epub::parse_epub_file(src, &fallback_title)
        .map_err(|e| CommandError::InvalidArgument(format!("EPUB 解析失败: {}", e)))?;
    let fingerprint = identity_hash(&meta.title, &meta.author, &meta.chapters);

    // 2. 防重复：书目指纹与书架已有书一致则直接返回（Swift 行为：提示已存在并选中）
    let existing = load_shelf(state)?
        .into_iter()
        .find(|b| effective_content_hash(b) == fingerprint);
    if let Some(existing) = existing {
        let count = read_translations(state, &existing.id)
            .map(|f| f.chapters.values().map(|m| m.len()).sum())
            .unwrap_or(0);
        return Ok(ImportOutcomeDto {
            book: book_dto_with_count(&existing, count),
            duplicated: true,
        });
    }

    // 3. 解包到书库新目录（id 冲突时换一个再试）
    let mut book_id = random_book_id();
    let root = loop {
        let dir = state.book_dir(&book_id);
        if !dir.exists() {
            break dir;
        }
        book_id = random_book_id();
    };
    if let Err(e) = tr_epub::unpack(src, &root) {
        // 解包失败：清掉自己刚建的目录，不留残骸
        let _ = std::fs::remove_dir_all(&root);
        return Err(CommandError::InvalidArgument(format!(
            "EPUB 解包失败（可能是 DRM 加密文件）: {}",
            e
        )));
    }

    // 4. 写 book.json（字段与 Swift JSONEncoder 输出一致，格式差异不影响互读）
    let book = meta.into_book(book_id, tr_core::date::now_reference());
    let json = serde_json::to_vec(&book)?;
    write_atomic(&root.join("book.json"), &json)?;

    Ok(ImportOutcomeDto {
        book: book_dto_with_count(&book, 0),
        duplicated: false,
    })
}

/// 把前端传来的模式字符串解析为导出模式（`.original` 按双语处理，与 Swift 一致）。
fn parse_export_mode(raw: &str) -> DisplayMode {
    match raw.trim().to_ascii_lowercase().as_str() {
        "original" => DisplayMode::Original,
        "translated" => DisplayMode::Translated,
        _ => DisplayMode::Bilingual,
    }
}

/// 导出翻译后的 EPUB（注入译文、mimetype 首位 STORED）。返回实际写出的目标路径。
pub fn export_book(state: &AppState, book_id: &str, mode: &str, dest: &str) -> Result<String> {
    let book = find_book(state, book_id)?;
    if dest.trim().is_empty() {
        return Err(CommandError::InvalidArgument("导出路径为空".to_string()));
    }
    let dest_path = std::path::Path::new(dest);
    if dest_path.is_dir() {
        return Err(CommandError::InvalidArgument(format!(
            "导出目标是目录，请指定文件路径: {}",
            dest
        )));
    }
    let translations = read_translations(state, &book.id).unwrap_or_default();
    tr_epub::export_book(
        &book,
        &state.book_dir(&book.id),
        &translations,
        parse_export_mode(mode),
        dest_path,
    )
    .map_err(|e| CommandError::Io(format!("导出失败: {}", e)))?;
    Ok(dest.to_string())
}
