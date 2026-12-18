//! TransRead Tauri 桌面壳入口（阶段 3B）。
//!
//! 启动流程：解析书库根目录 → 注册 AppState → 挂载 5 个 `#[tauri::command]` → 运行事件循环。
//! 书库路径优先读环境变量 `TRANSREAD_LIBRARY`，否则按平台默认（macOS 复用 Swift 版书库）。

// 发布构建在 Windows 上不弹控制台窗口
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;

use tr_app::AppState;

fn main() {
    let state = AppState::resolve_default();
    let builder = tauri::Builder::default()
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            commands::list_books,
            commands::open_book,
            commands::get_book_pages,
            commands::get_translations,
            commands::get_chapter_html,
        ]);

    if let Err(err) = builder.run(tauri::generate_context!()) {
        eprintln!("启动 TransRead 失败: {err}");
        std::process::exit(1);
    }
}
