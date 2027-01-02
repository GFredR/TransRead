//! 导入 / 导出 Tauri 命令（阶段 4B）：文件对话框（tauri-plugin-dialog 由前端调用）
//! + 阻塞解包/打包放后台线程。纯逻辑全在 `tr_app::import_export`。
//!
//! 前端调用示例：
//! ```js
//! const path = await window.__TAURI__.dialog.open({ multiple: false, filters: [{ name: "EPUB", extensions: ["epub"] }] });
//! const out = await invoke("import_book", { sourcePath: path }); // { book, duplicated }
//! const dest = await window.__TAURI__.dialog.save({ defaultPath: "书名-双语.epub", filters: [{ name: "EPUB", extensions: ["epub"] }] });
//! await invoke("export_book", { bookId, mode: "bilingual", dest });
//! ```

use tauri::State;
use tr_app::import_export::{export_book as export_book_epub, import_book as import_book_epub, ImportOutcomeDto};
use tr_app::AppState;

/// 导入 EPUB（解包可能较慢 → `spawn_blocking`）。
#[tauri::command]
pub async fn import_book(state: State<'_, AppState>, source_path: String) -> Result<ImportOutcomeDto, String> {
    let app = state.inner().clone();
    let join = tauri::async_runtime::spawn_blocking(move || -> Result<ImportOutcomeDto, String> {
        import_book_epub(&app, &source_path).map_err(|e| e.to_message())
    });
    match join.await {
        Ok(result) => result,
        Err(err) => Err(format!("导入任务异常终止: {err}")),
    }
}

/// 导出翻译后的 EPUB（打包可能较慢 → `spawn_blocking`）。
#[tauri::command]
pub async fn export_book(
    state: State<'_, AppState>,
    book_id: String,
    mode: String,
    dest: String,
) -> Result<String, String> {
    let app = state.inner().clone();
    let join = tauri::async_runtime::spawn_blocking(move || -> Result<String, String> {
        export_book_epub(&app, &book_id, &mode, &dest).map_err(|e| e.to_message())
    });
    match join.await {
        Ok(result) => result,
        Err(err) => Err(format!("导出任务异常终止: {err}")),
    }
}
