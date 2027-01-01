//! 阅读器相关 Tauri 命令（阶段 4A）：应用信息、阅读进度、页数账本、书签、批注。
//!
//! 只做参数接收、调用 `tr_app::reader` 纯逻辑、错误转 String；业务与落盘格式全在 `tr-app`。

use serde::Serialize;
use tauri::State;

use tr_app::dto::BookPagesDto;
use tr_app::reader::{BookmarkInput, NewAnnotationInput};
use tr_app::AppState;
use tr_core::{AnnotationFile, BookmarkFile};

use crate::view_protocol::protocol_base;

/// 前端启动时读取的环境信息（书库根目录、协议基地址、版本）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfoDto {
    pub library_root: String,
    pub protocol_base: String,
    pub app_version: String,
}

/// 应用信息：书库路径 + `trbook://` 协议基地址（前端拼 iframe URL 用）。
#[tauri::command]
pub fn app_info(state: State<'_, AppState>) -> AppInfoDto {
    AppInfoDto {
        library_root: state.root().display().to_string(),
        protocol_base: protocol_base().to_string(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
    }
}

// ---------------------------------------------------------------------------
// 阅读进度 / 页数账本
// ---------------------------------------------------------------------------

#[tauri::command]
pub fn set_current_chapter(
    state: State<'_, AppState>,
    book_id: String,
    chapter_index: usize,
) -> Result<(), String> {
    tr_app::reader::set_current_chapter(state.inner(), &book_id, chapter_index)
        .map_err(|e| e.to_message())
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn record_book_pages(
    state: State<'_, AppState>,
    book_id: String,
    font_scale: f64,
    dual_page: bool,
    mode: String,
    chapter_href: String,
    pages: usize,
) -> Result<BookPagesDto, String> {
    tr_app::reader::record_book_pages(
        state.inner(),
        &book_id,
        font_scale,
        dual_page,
        &mode,
        &chapter_href,
        pages,
    )
    .map_err(|e| e.to_message())
}

// ---------------------------------------------------------------------------
// 书签
// ---------------------------------------------------------------------------

#[tauri::command]
pub fn get_bookmarks(state: State<'_, AppState>, book_id: String) -> Result<BookmarkFile, String> {
    tr_app::reader::get_bookmarks(state.inner(), &book_id).map_err(|e| e.to_message())
}

#[tauri::command]
pub fn add_bookmark(
    state: State<'_, AppState>,
    book_id: String,
    input: BookmarkInput,
) -> Result<BookmarkFile, String> {
    tr_app::reader::add_bookmark(state.inner(), &book_id, &input).map_err(|e| e.to_message())
}

#[tauri::command]
pub fn delete_bookmark(
    state: State<'_, AppState>,
    book_id: String,
    bookmark_id: String,
) -> Result<BookmarkFile, String> {
    tr_app::reader::delete_bookmark(state.inner(), &book_id, &bookmark_id)
        .map_err(|e| e.to_message())
}

// ---------------------------------------------------------------------------
// 批注
// ---------------------------------------------------------------------------

#[tauri::command]
pub fn get_annotations(state: State<'_, AppState>, book_id: String) -> Result<AnnotationFile, String> {
    tr_app::reader::get_annotations(state.inner(), &book_id).map_err(|e| e.to_message())
}

#[tauri::command]
pub fn add_annotation(
    state: State<'_, AppState>,
    book_id: String,
    input: NewAnnotationInput,
) -> Result<AnnotationFile, String> {
    tr_app::reader::add_annotation(state.inner(), &book_id, &input).map_err(|e| e.to_message())
}

#[tauri::command]
pub fn update_annotation_note(
    state: State<'_, AppState>,
    book_id: String,
    id: String,
    note: String,
) -> Result<AnnotationFile, String> {
    tr_app::reader::update_annotation_note(state.inner(), &book_id, &id, &note)
        .map_err(|e| e.to_message())
}

#[tauri::command]
pub fn set_annotation_color(
    state: State<'_, AppState>,
    book_id: String,
    id: String,
    color: String,
) -> Result<AnnotationFile, String> {
    tr_app::reader::set_annotation_color(state.inner(), &book_id, &id, &color)
        .map_err(|e| e.to_message())
}

#[tauri::command]
pub fn delete_annotation(
    state: State<'_, AppState>,
    book_id: String,
    id: String,
) -> Result<AnnotationFile, String> {
    tr_app::reader::delete_annotation(state.inner(), &book_id, &id).map_err(|e| e.to_message())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_base_matches_platform() {
        #[cfg(target_os = "windows")]
        assert_eq!(protocol_base(), "http://trbook.localhost");
        #[cfg(not(target_os = "windows"))]
        assert_eq!(protocol_base(), "trbook://localhost");
    }

    #[test]
    fn app_version_is_not_empty() {
        assert!(!env!("CARGO_PKG_VERSION").is_empty());
    }
}
