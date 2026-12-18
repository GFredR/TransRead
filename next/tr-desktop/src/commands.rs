//! Tauri 命令包装层（阶段 3B）：把 `tr_app::commands` 的纯逻辑接到 IPC。
//!
//! 这一层只做三件事：接收前端参数、调用 `tr_app` 纯函数、把错误转成可跨 IPC 的字符串。
//! 业务逻辑一律留在 `tr-app`，保证不依赖 Tauri 运行时也能离线测试。
//!
//! 前端调用示例（`withGlobalTauri: true`）：
//! ```js
//! const { invoke } = window.__TAURI__.core;
//! await invoke("list_books");
//! await invoke("open_book", { bookId: "c41bc039" });
//! await invoke("get_book_pages", { bookId, fontScale: 1.6, dualPage: false, mode: "translated", currentHref: "", currentPages: 0 });
//! await invoke("get_translations", { bookId });
//! await invoke("get_chapter_html", { bookId, chapterIndex: 0 });
//! ```

use tr_app::dto::{BookDto, BookPagesDto, OpenBookDto, TranslationsDto};
use tr_app::AppState;

// ---------------------------------------------------------------------------
// IPC 纯函数：参数与命令一一对应，便于脱离 Tauri 运行时做单元测试
// ---------------------------------------------------------------------------

pub fn ipc_list_books(state: &AppState) -> Result<Vec<BookDto>, String> {
    tr_app::commands::list_books(state).map_err(|e| e.to_message())
}

pub fn ipc_open_book(state: &AppState, book_id: &str) -> Result<OpenBookDto, String> {
    tr_app::commands::open_book(state, book_id).map_err(|e| e.to_message())
}

pub fn ipc_get_book_pages(
    state: &AppState,
    book_id: &str,
    font_scale: f64,
    dual_page: bool,
    mode: &str,
    current_href: &str,
    current_pages: usize,
) -> Result<BookPagesDto, String> {
    tr_app::commands::get_book_pages(
        state,
        book_id,
        font_scale,
        dual_page,
        mode,
        current_href,
        current_pages,
    )
    .map_err(|e| e.to_message())
}

pub fn ipc_get_translations(state: &AppState, book_id: &str) -> Result<TranslationsDto, String> {
    tr_app::commands::get_translations(state, book_id).map_err(|e| e.to_message())
}

pub fn ipc_get_chapter_html(
    state: &AppState,
    book_id: &str,
    chapter_index: usize,
) -> Result<String, String> {
    tr_app::commands::get_chapter_html(state, book_id, chapter_index)
        .map_err(|e| e.to_message())
}

// ---------------------------------------------------------------------------
// Tauri 命令：薄包装。参数名在前端按 camelCase 传递（Tauri v2 默认行为）
// ---------------------------------------------------------------------------

/// 列书：书架去重 + 按 addedAt 降序。
#[tauri::command]
pub fn list_books(state: tauri::State<'_, AppState>) -> Result<Vec<BookDto>, String> {
    ipc_list_books(state.inner())
}

/// 开书：章节列表 + 当前章 + 各章译文进度。
#[tauri::command]
pub fn open_book(state: tauri::State<'_, AppState>, book_id: String) -> Result<OpenBookDto, String> {
    ipc_open_book(state.inner(), &book_id)
}

/// 翻页：全书页数账本（layoutKey 精确 + 估算）。
#[tauri::command]
pub fn get_book_pages(
    state: tauri::State<'_, AppState>,
    book_id: String,
    font_scale: f64,
    dual_page: bool,
    mode: String,
    current_href: String,
    current_pages: usize,
) -> Result<BookPagesDto, String> {
    ipc_get_book_pages(
        state.inner(),
        &book_id,
        font_scale,
        dual_page,
        &mode,
        &current_href,
        current_pages,
    )
}

/// 取译文：chapters[href][段序号] = 译文（只读）。
#[tauri::command]
pub fn get_translations(
    state: tauri::State<'_, AppState>,
    book_id: String,
) -> Result<TranslationsDto, String> {
    ipc_get_translations(state.inner(), &book_id)
}

/// 取章节原始 XHTML（只读）。
#[tauri::command]
pub fn get_chapter_html(
    state: tauri::State<'_, AppState>,
    book_id: String,
    chapter_index: usize,
) -> Result<String, String> {
    ipc_get_chapter_html(state.inner(), &book_id, chapter_index)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn real_library() -> Option<AppState> {
        let home = std::env::var("HOME").ok()?;
        let root = PathBuf::from(home).join("Library/Application Support/TransRead/Library");
        if root.is_dir() { Some(AppState::new(root)) } else { None }
    }

    #[test]
    fn ipc_list_books_returns_empty_for_missing_library() {
        let state = AppState::new("/nonexistent/tr-desktop-library");
        let books = ipc_list_books(&state).expect("缺书库应返回空列表而非报错");
        assert!(books.is_empty());
    }

    #[test]
    fn ipc_errors_are_plain_strings() {
        let state = AppState::new("/nonexistent/tr-desktop-library");
        let err = ipc_open_book(&state, "c41bc039").unwrap_err();
        assert!(err.contains("书籍不存在"), "err={}", err);
        let err = ipc_open_book(&state, "../etc/passwd").unwrap_err();
        assert!(err.contains("参数无效"), "err={}", err);
    }

    #[test]
    fn ipc_real_library_roundtrip() {
        let state = match real_library() {
            Some(s) => s,
            None => { eprintln!("跳过：无真实书库"); return; }
        };
        let books = ipc_list_books(&state).expect("列书失败");
        assert!(!books.is_empty(), "真实书库不应为空");

        let first = &books[0];
        let opened = ipc_open_book(&state, &first.id).expect("开书失败");
        assert_eq!(opened.book.id, first.id);
        assert_eq!(opened.chapters.len(), first.chapters.len());

        let pages = ipc_get_book_pages(&state, &first.id, 1.6, false, "translated", "", 0)
            .expect("翻页失败");
        assert!(pages.total > 0);

        let translations = ipc_get_translations(&state, &first.id).expect("取译文失败");
        assert_eq!(translations.book_id, first.id);

        let html = ipc_get_chapter_html(&state, &first.id, 0).expect("读章节失败");
        assert!(!html.is_empty());
    }
}
