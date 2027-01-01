//! 翻译相关 Tauri 命令（阶段 3C）：设置读写、连通性测试、后台翻译 + 进度事件。
//!
//! 这一层只做参数搬运、线程调度与事件发射；纯逻辑全在 `tr-app`
//! （`settings` 配置/Key 存储、`translate` 预检/执行/注册表），可离线单元测试。
//!
//! 前端调用示例：
//! ```js
//! const { invoke } = window.__TAURI__.core;
//! const { listen } = window.__TAURI__.event;
//! await invoke("get_translation_config");
//! await invoke("save_translation_config", { input: { endpoint, model, glossary, sourceLanguage, targetLanguage, apiKey } });
//! await invoke("test_connection");
//! await invoke("translate_book", { request: { bookId, chapterIndex: 0, wholeBook: true } });
//! await invoke("cancel_translation");
//! await listen("translate://progress", (event) => { /* event.payload = { bookId, kind, statusText, progress, detail } */ });
//! ```

use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use tr_app::settings::{
    load_settings, save_settings, SaveSettingsInput, SettingsPaths, TranslationSettingsDto,
};
use tr_app::translate::{
    execute_translation, prepare_translation, test_connection as translate_test_connection,
    TranslateProgressDto, TranslateRegistry, TranslateRequest,
};
use tr_app::AppState;

/// 翻译进度事件名（只允许字母数字与 `- / : _`）。
pub const PROGRESS_EVENT: &str = "translate://progress";

/// 发往前端的进度事件载荷：`{ bookId, kind, statusText, progress, detail }`。
#[derive(Debug, Clone, Serialize)]
pub struct ProgressEvent {
    #[serde(rename = "bookId")]
    pub book_id: String,
    #[serde(flatten)]
    pub progress: TranslateProgressDto,
}

// ---------------------------------------------------------------------------
// 设置读写
// ---------------------------------------------------------------------------

/// 读取翻译设置（不返回 Key 明文，只给 `hasKey`）。
#[tauri::command]
pub fn get_translation_config(
    settings: State<'_, SettingsPaths>,
) -> Result<TranslationSettingsDto, String> {
    load_settings(settings.inner()).map_err(|e| e.to_message())
}

/// 保存翻译设置；`apiKey` 留空表示沿用已保存的 Key。
#[tauri::command]
pub fn save_translation_config(
    settings: State<'_, SettingsPaths>,
    input: SaveSettingsInput,
) -> Result<TranslationSettingsDto, String> {
    save_settings(settings.inner(), &input).map_err(|e| e.to_message())
}

// ---------------------------------------------------------------------------
// 连通性测试（阻塞 HTTP → 放后台线程，不卡主线程）
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn test_connection(settings: State<'_, SettingsPaths>) -> Result<String, String> {
    let paths = settings.inner().clone();
    let join = tauri::async_runtime::spawn_blocking(move || -> Result<String, String> {
        let config = tr_app::settings::load_config(&paths).map_err(|e| e.to_message())?;
        translate_test_connection(&config, &config.api_key).map_err(|e| e.to_message())
    });
    match join.await {
        Ok(result) => result,
        Err(err) => Err(format!("测试任务异常终止: {err}")),
    }
}

// ---------------------------------------------------------------------------
// 翻译任务：同步预检（书存在 / Key 已配置 / 无并发任务）→ 后台线程执行 → 进度事件
// ---------------------------------------------------------------------------

#[tauri::command]
pub fn translate_book(
    app: AppHandle,
    state: State<'_, AppState>,
    registry: State<'_, TranslateRegistry>,
    settings: State<'_, SettingsPaths>,
    request: TranslateRequest,
) -> Result<(), String> {
    let state = state.inner().clone();
    let registry = registry.inner().clone();
    // 预检同步完成：失败立刻以 Err 返回前端（缺 Key / 书不存在 / 已有任务）
    let prepared =
        prepare_translation(&state, &registry, settings.inner(), &request).map_err(|e| e.to_message())?;

    std::thread::spawn(move || {
        let cb_app = app.clone();
        let cb_book = request.book_id.clone();
        let result = execute_translation(&state, &registry, &request, prepared, &move |dto| {
            let payload = ProgressEvent { book_id: cb_book.clone(), progress: dto };
            let _ = cb_app.emit(PROGRESS_EVENT, payload);
        });
        // 引擎内部错误会走 Progress::Failed（事件已发），这里只兜底执行前/传输层构造错误
        if let Err(err) = result {
            let payload = ProgressEvent {
                book_id: request.book_id.clone(),
                progress: TranslateProgressDto {
                    kind: "failed".into(),
                    status_text: "翻译任务出错".into(),
                    progress: None,
                    detail: Some(err.to_message()),
                },
            };
            let _ = app.emit(PROGRESS_EVENT, payload);
        }
    });
    Ok(())
}

/// 请求取消当前翻译任务；返回是否确有任务被取消。
#[tauri::command]
pub fn cancel_translation(registry: State<'_, TranslateRegistry>) -> bool {
    registry.cancel_active()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_event_serializes_camel_case_with_book_id() {
        let event = ProgressEvent {
            book_id: "b1".into(),
            progress: TranslateProgressDto {
                kind: "done".into(),
                status_text: "完成".into(),
                progress: Some(1.0),
                detail: None,
            },
        };
        let json = serde_json::to_string(&event).unwrap();
        assert!(json.contains("\"bookId\":\"b1\""), "json={}", json);
        assert!(json.contains("\"statusText\":\"完成\""), "json={}", json);
        assert!(json.contains("\"kind\":\"done\""), "json={}", json);
    }

    #[test]
    fn progress_event_name_is_valid_for_tauri() {
        assert!(PROGRESS_EVENT
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '/' | ':' | '_')));
    }
}
