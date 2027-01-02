//! TransRead Tauri 桌面壳入口（阶段 3B + 3C + 4A）。
//!
//! 启动流程：解析书库根目录与设置目录 → 注册 AppState / SettingsPaths / TranslateRegistry
//! → 注册 `trbook://` 自定义协议（阅读视图与书内资源）
//! → 挂载只读命令、翻译命令、阅读器状态命令 → 运行事件循环。
//! 书库路径优先读环境变量 `TRANSREAD_LIBRARY`，否则按平台默认（macOS 复用 Swift 版书库）；
//! 设置目录优先 `TRANSREAD_APP_SUPPORT`（Key 文件与 Swift 版共用 `glm-api-key`）。

// 发布构建在 Windows 上不弹控制台窗口
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod library_commands;
mod reader_commands;
mod translate_commands;
mod view_protocol;

use tr_app::settings::SettingsPaths;
use tr_app::translate::TranslateRegistry;
use tr_app::AppState;

fn main() {
    let state = AppState::resolve_default();
    let settings = SettingsPaths::resolve_default();
    let registry = TranslateRegistry::new();

    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(state)
        .manage(settings)
        .manage(registry)
        .register_uri_scheme_protocol(view_protocol::PROTOCOL, |ctx, request| {
            view_protocol::handle(ctx.app_handle(), request)
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_books,
            commands::open_book,
            commands::get_book_pages,
            commands::get_translations,
            commands::get_chapter_html,
            library_commands::import_book,
            library_commands::export_book,
            reader_commands::app_info,
            reader_commands::set_current_chapter,
            reader_commands::record_book_pages,
            reader_commands::get_bookmarks,
            reader_commands::add_bookmark,
            reader_commands::delete_bookmark,
            reader_commands::get_annotations,
            reader_commands::add_annotation,
            reader_commands::update_annotation_note,
            reader_commands::set_annotation_color,
            reader_commands::delete_annotation,
            translate_commands::get_translation_config,
            translate_commands::save_translation_config,
            translate_commands::test_connection,
            translate_commands::translate_book,
            translate_commands::cancel_translation,
        ]);

    if let Err(err) = builder.run(tauri::generate_context!()) {
        eprintln!("启动 TransRead 失败: {err}");
        std::process::exit(1);
    }
}
