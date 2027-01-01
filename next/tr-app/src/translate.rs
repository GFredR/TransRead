//! 翻译任务命令层（阶段 3C）：把 `tr-translate` 引擎接进命令层。
//!
//! 只做纯逻辑编排：校验参数 → 定位书籍 → 构造 `Job` → 跑 `run_job` → 进度回调。
//! 线程调度、Tauri 事件发射、配置/密钥持久化在 `tr-desktop` 薄包装；
//! 本模块用可注入的 translator/sleeper 保证离线可测。

use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex, MutexGuard};

use tr_translate::engine::{BatchTranslator, Job, JobOutcome, Progress, Scope, Sleeper};
use tr_translate::{
    run_job, translations_path, CancelToken, FsChapterSource, FsTranslationStore, OpenAIClient,
    RealSleeper, ReqwestTransport, TranslateError, TranslationConfig,
};

use crate::commands::find_book;
use crate::error::{CommandError, Result};
use crate::settings::{load_config, SettingsPaths};
use crate::state::AppState;

/// 一次翻译请求（前端 invoke 参数）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TranslateRequest {
    #[serde(rename = "bookId")]
    pub book_id: String,
    /// 当前章节（单章翻译用；整本翻译时忽略）
    #[serde(rename = "chapterIndex")]
    pub chapter_index: usize,
    /// true = 整本；false = 仅当前章
    #[serde(rename = "wholeBook")]
    pub whole_book: bool,
}

/// 翻译进度事件（发往前端，字段 camelCase）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TranslateProgressDto {
    /// readingChapter / chapterSkipped / batchTranslating / missingRetry /
    /// attemptFailed / batchIncomplete / progress / done / cancelled / failed
    pub kind: String,
    #[serde(rename = "statusText")]
    pub status_text: String,
    /// 0..=1；仅 progress 事件携带
    pub progress: Option<f64>,
    pub detail: Option<String>,
}

/// Progress → 可序列化进度事件。文案对齐 Swift `TranslateEngine.statusText`。
pub fn progress_to_dto(book_title: &str, p: &Progress) -> TranslateProgressDto {
    let t = book_title;
    match p {
        Progress::ReadingChapter { title, chapter_no, display } => TranslateProgressDto {
            kind: "readingChapter".into(),
            status_text: format!("《{}》读取章节 {}：{}", title, chapter_no, display),
            progress: None,
            detail: None,
        },
        Progress::ChapterSkipped { done, total, display } => TranslateProgressDto {
            kind: "chapterSkipped".into(),
            status_text: format!("《{}》({}/{}) {} 已有译文，跳过", t, done, total, display),
            progress: None,
            detail: None,
        },
        Progress::BatchTranslating { done_chapters, total_chapters, done_batches, total_batches, count } => {
            TranslateProgressDto {
                kind: "batchTranslating".into(),
                status_text: format!(
                    "《{}》({}/{} 章) 第 {}/{} 批，翻译 {} 段…",
                    t, done_chapters + 1, total_chapters, done_batches + 1, total_batches, count
                ),
                progress: None,
                detail: None,
            }
        }
        Progress::MissingRetry { pending, delay_secs } => TranslateProgressDto {
            kind: "missingRetry".into(),
            status_text: format!("《{}》本批还缺 {} 段，{} 秒后只补译缺失段…", t, pending, delay_secs),
            progress: None,
            detail: None,
        },
        Progress::AttemptFailed { attempt, max, suffix, delay_secs } => TranslateProgressDto {
            kind: "attemptFailed".into(),
            status_text: format!(
                "《{}》第 {}/{} 次尝试失败{}，{} 秒后自动重试…",
                t, attempt, max, suffix, delay_secs
            ),
            progress: None,
            detail: None,
        },
        Progress::BatchIncomplete { pending } => TranslateProgressDto {
            kind: "batchIncomplete".into(),
            status_text: format!(
                "《{}》本批仍有 {} 段未译出（已保存其余译文，稍后重试会自动补齐这些段）",
                t, pending
            ),
            progress: None,
            detail: None,
        },
        Progress::ProgressValue(v) => TranslateProgressDto {
            kind: "progress".into(),
            status_text: String::new(),
            progress: Some(*v),
            detail: None,
        },
        Progress::Done { newly_translated, failed_batches } => {
            let failed_note = if *failed_batches > 0 {
                format!("，{} 批不完整", failed_batches)
            } else {
                String::new()
            };
            TranslateProgressDto {
                kind: "done".into(),
                status_text: format!("《{}》完成 ✓（新翻译 {} 段{}）", t, newly_translated, failed_note),
                progress: Some(1.0),
                detail: Some(format!("newlyTranslated={};failedBatches={}", newly_translated, failed_batches)),
            }
        }
        Progress::Cancelled => TranslateProgressDto {
            kind: "cancelled".into(),
            status_text: format!("已取消《{}》（已完成部分已保存，可随时续翻）", t),
            progress: None,
            detail: None,
        },
        Progress::Failed { message } => TranslateProgressDto {
            kind: "failed".into(),
            status_text: format!("《{}》出错，已完成部分已保存", t),
            progress: None,
            detail: Some(message.clone()),
        },
    }
}

/// 用注入的 translator / sleeper 执行翻译任务（离线可测）。
/// - 书籍解析走 `find_book`（隐藏副本会映射到保留副本，译文写入保留副本目录）
/// - 章节源 = `<书目录>/<opfDir>`；缓存 = `<书目录>/.transread/translations.json`
#[allow(clippy::too_many_arguments)]
pub fn run_translation_with<C, S>(
    state: &AppState,
    request: &TranslateRequest,
    source: &str,
    target: &str,
    client: &mut C,
    sleeper: &S,
    cancel: &CancelToken,
    on_progress: &dyn Fn(Progress),
) -> Result<JobOutcome>
where
    C: BatchTranslator,
    S: Sleeper,
{
    let book = find_book(state, &request.book_id)?;
    let scope = if request.whole_book { Scope::WholeBook } else { Scope::CurrentChapter };
    let chapter_index = request.chapter_index.min(book.chapters.len().saturating_sub(1));
    let job = Job::new(book.clone(), scope, chapter_index);

    let book_dir = state.book_dir(&book.id);
    let chapters = FsChapterSource { book_dir: book_dir.join(&book.opf_dir) };
    let store = FsTranslationStore { path: translations_path(&book_dir) };

    Ok(run_job(&job, client, sleeper, &chapters, &store, cancel, source, target, on_progress))
}

/// 使用真实 HTTP 传输（reqwest）执行翻译。**阻塞调用**：Tauri 侧必须放到后台线程，
/// 回调 `on_progress` 里发事件。
pub fn run_translation(
    state: &AppState,
    request: &TranslateRequest,
    config: &TranslationConfig,
    api_key: &str,
    cancel: &CancelToken,
    on_progress: &dyn Fn(Progress),
) -> Result<JobOutcome> {
    let mut cfg = config.clone();
    cfg.api_key = api_key.trim().to_string();
    let transport = ReqwestTransport::new(&cfg.endpoint, &cfg.api_key)
        .map_err(|e| CommandError::Translate(e.to_string()))?;
    let mut client = OpenAIClient::new(cfg.clone(), transport);
    let source = cfg.source_language.clone();
    let target = cfg.target_language.clone();
    run_translation_with(state, request, &source, &target, &mut client, &RealSleeper, cancel, on_progress)
}

/// 连通性测试：翻译一句样例，返回译文（阻塞，需后台线程调用）。
pub fn test_connection(config: &TranslationConfig, api_key: &str) -> Result<String> {
    let mut cfg = config.clone();
    cfg.api_key = api_key.trim().to_string();
    let transport = ReqwestTransport::new(&cfg.endpoint, &cfg.api_key)
        .map_err(|e| CommandError::Translate(e.to_string()))?;
    let client = OpenAIClient::new(cfg, transport);
    client.test_connection().map_err(|e| CommandError::Translate(e.to_string()))
}

// ---------------------------------------------------------------------------
// 任务注册表：同一时间只允许一个翻译任务；取消与并发保护
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct ActiveJob {
    book_id: String,
    cancel: CancelToken,
}

/// 正在运行的翻译任务注册表（内部 `Arc`，便于克隆进后台线程）。
/// 对齐 Swift：翻译进行中禁用再次开始，取消只作用于当前任务。
#[derive(Debug, Clone, Default)]
pub struct TranslateRegistry {
    active: Arc<Mutex<Option<ActiveJob>>>,
}

impl TranslateRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, Option<ActiveJob>> {
        // 锁中毒时继续使用内部数据（里面只有 book_id 与原子取消令牌，不会处于半更新状态）
        self.active.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 占位开始任务，返回该任务的取消令牌。已有任务时返回 `CommandError::Busy`。
    pub fn begin(&self, book_id: &str) -> Result<CancelToken> {
        let mut guard = self.lock();
        if let Some(job) = guard.as_ref() {
            return Err(CommandError::Busy(job.book_id.clone()));
        }
        let cancel = CancelToken::default();
        *guard = Some(ActiveJob { book_id: book_id.to_string(), cancel: cancel.clone() });
        Ok(cancel)
    }

    /// 结束任务并释放占位（仅当 book_id 匹配当前任务时）。
    pub fn finish(&self, book_id: &str) {
        let mut guard = self.lock();
        let matches = guard.as_ref().map(|j| j.book_id == book_id).unwrap_or(false);
        if matches {
            *guard = None;
        }
    }

    /// 请求取消当前任务；有任务被取消时返回 true。
    pub fn cancel_active(&self) -> bool {
        let guard = self.lock();
        match guard.as_ref() {
            Some(job) => {
                job.cancel.cancel();
                true
            }
            None => false,
        }
    }

    pub fn is_running(&self) -> bool {
        self.lock().is_some()
    }

    pub fn active_book(&self) -> Option<String> {
        self.lock().as_ref().map(|j| j.book_id.clone())
    }
}

/// 通过预检的任务：已占用注册表并持有取消令牌、书名与配置。
#[derive(Debug)]
pub struct PreparedTranslation {
    pub cancel: CancelToken,
    pub book_title: String,
    pub config: TranslationConfig,
}

/// 预检并占位（同步、不阻塞）：书存在 → 配置与 Key 就绪 → 无并发任务。
/// 返回后需调用 `execute_translation` 执行；若放弃执行需自行 `registry.finish(book_id)`。
pub fn prepare_translation(
    state: &AppState,
    registry: &TranslateRegistry,
    settings: &SettingsPaths,
    request: &TranslateRequest,
) -> Result<PreparedTranslation> {
    let book = find_book(state, &request.book_id)?;
    let config = load_config(settings)?;
    if config.endpoint.trim().is_empty() {
        return Err(CommandError::Translate("接口地址（endpoint）为空".to_string()));
    }
    if !config.has_key() {
        return Err(CommandError::Translate(TranslateError::MissingKey.to_string()));
    }
    let cancel = registry.begin(&request.book_id)?;
    Ok(PreparedTranslation { cancel, book_title: book.title, config })
}

/// 在 Drop 时释放注册表占位，保证即使执行体 panic 也不会卡死后续任务。
struct RegistryGuard<'a> {
    registry: &'a TranslateRegistry,
    book_id: &'a str,
}

impl Drop for RegistryGuard<'_> {
    fn drop(&mut self) {
        self.registry.finish(self.book_id);
    }
}

/// 执行已完成预检的任务（阻塞）。进度以 `TranslateProgressDto` 回调；
/// 结束（含取消 / 失败 / panic）自动释放注册表占位。
pub fn execute_translation(
    state: &AppState,
    registry: &TranslateRegistry,
    request: &TranslateRequest,
    prepared: PreparedTranslation,
    on_progress: &(dyn Fn(TranslateProgressDto) + Send + Sync),
) -> Result<JobOutcome> {
    let _guard = RegistryGuard { registry, book_id: &request.book_id };
    let title = prepared.book_title;
    let cancel = prepared.cancel;
    let config = prepared.config;
    run_translation(
        state,
        request,
        &config,
        &config.api_key,
        &cancel,
        &|p: Progress| on_progress(progress_to_dto(&title, &p)),
    )
}

/// 一步完成「预检 + 执行」（阻塞）。进度回调收到的是已带文案的 DTO。
pub fn run_translation_job(
    state: &AppState,
    registry: &TranslateRegistry,
    settings: &SettingsPaths,
    request: &TranslateRequest,
    on_progress: &(dyn Fn(TranslateProgressDto) + Send + Sync),
) -> Result<JobOutcome> {
    let prepared = prepare_translation(state, registry, settings, request)?;
    execute_translation(state, registry, request, prepared, on_progress)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{save_settings, SaveSettingsInput};
    use std::collections::BTreeMap;
    use std::path::PathBuf;
    use tr_core::hash_24;
    use tr_translate::error::{Result as TResult, TranslateError};

    struct EchoTranslator;
    impl BatchTranslator for EchoTranslator {
        fn translate_batch(
            &self,
            items: &[(usize, String)],
            _source: &str,
            _target: &str,
        ) -> TResult<BTreeMap<usize, String>> {
            Ok(items.iter().map(|(i, t)| (*i, format!("译:{}", t))).collect())
        }
        fn downgrade_on_overload(&mut self) -> bool { false }
    }

    struct NoopSleeper;
    impl Sleeper for NoopSleeper {
        fn sleep_ms(&self, _ms: u64) -> bool { true }
    }

    fn temp_library(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir()
            .join(format!("tr-app-translate-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_book(library: &std::path::Path, id: &str, chapter_html: &str) -> (PathBuf, PathBuf) {
        let book_dir = library.join(id);
        let chap_dir = book_dir.join("OEBPS/xhtml");
        std::fs::create_dir_all(&chap_dir).unwrap();
        let chap_file = chap_dir.join("ch1.xhtml");
        std::fs::write(&chap_file, chapter_html).unwrap();
        let book = tr_core::schema::Book {
            id: id.to_string(),
            title: "Test Book".into(),
            author: "Tester".into(),
            cover_href: None,
            opf_dir: "OEBPS".into(),
            chapters: vec!["xhtml/ch1.xhtml".into()],
            added_at: 0.0,
            current_chapter: Some(0),
            content_hash: None,
        };
        std::fs::write(book_dir.join("book.json"), serde_json::to_vec(&book).unwrap()).unwrap();
        (book_dir, chap_file)
    }

    const CHAPTER: &str = r#"<html><head><title>t</title></head><body>
<h1 id="t">Title</h1>
<p>Hello world.</p>
<p>Second paragraph.</p>
</body></html>"#;

    #[test]
    fn run_translation_writes_translations_with_12_char_hash() {
        test_body();
    }

    fn test_body() {
        let library = temp_library("writes");
        let (book_dir, _) = write_book(&library, "b1", CHAPTER);
        let state = AppState::new(&library);
        let req = TranslateRequest { book_id: "b1".into(), chapter_index: 0, whole_book: true };
        let cancel = CancelToken::default();
        let mut translator = EchoTranslator;
        let events = std::cell::Cell::new(0usize);
        let outcome = run_translation_with(
            &state, &req, "en", "zh-CN", &mut translator, &NoopSleeper, &cancel,
            &|p| {
                events.set(events.get() + 1);
                assert!(!matches!(p, Progress::Failed { .. }), "不应失败: {:?}", p);
            },
        )
        .expect("整本翻译应成功");
        assert_eq!(outcome.newly_translated, 3, "h1 + 2 p 共 3 段");
        assert!(events.get() >= 3, "应上报若干进度事件");

        let path = book_dir.join(".transread/translations.json");
        let file: tr_core::schema::TranslationFile =
            serde_json::from_slice(&std::fs::read(&path).expect("译文缓存应落盘")).unwrap();
        let ch = file.chapters.get("xhtml/ch1.xhtml").expect("章节 key 应为 href");
        assert_eq!(ch.len(), 3);
        let stored = ch.get("1").expect("第二段 index=1");
        assert_eq!(stored.zh, "译:Hello world.");
        assert_eq!(stored.hash.len(), 12, "新写入为 12 位哈希（对齐 Swift）");
        assert_eq!(stored.hash, tr_core::hash("Hello world."));

        let _ = std::fs::remove_dir_all(&library);
    }

    #[test]
    fn legacy_24_hash_cache_is_not_retranslated() {
        let library = temp_library("legacy");
        let (book_dir, _) = write_book(&library, "b2", CHAPTER);
        let cache_dir = book_dir.join(".transread");
        std::fs::create_dir_all(&cache_dir).unwrap();
        let mut chapters = BTreeMap::new();
        let mut segs = BTreeMap::new();
        // 第一段（h1 index=0）用旧 24 位缓存；其余两段缺失
        segs.insert(
            "0".to_string(),
            tr_core::schema::StoredTranslation { hash: hash_24("Title"), zh: "旧译标题".into() },
        );
        chapters.insert("xhtml/ch1.xhtml".to_string(), segs);
        let file = tr_core::schema::TranslationFile { chapters };
        std::fs::write(cache_dir.join("translations.json"), serde_json::to_vec(&file).unwrap()).unwrap();

        let state = AppState::new(&library);
        let req = TranslateRequest { book_id: "b2".into(), chapter_index: 0, whole_book: true };
        let cancel = CancelToken::default();
        let mut translator = EchoTranslator;
        let outcome = run_translation_with(
            &state, &req, "en", "zh-CN", &mut translator, &NoopSleeper, &cancel, &|_| {},
        )
        .expect("翻译应成功");
        assert_eq!(outcome.newly_translated, 2, "24 位旧缓存命中，只补译缺失的 2 段");

        let saved: tr_core::schema::TranslationFile =
            serde_json::from_slice(&std::fs::read(cache_dir.join("translations.json")).unwrap()).unwrap();
        let ch = saved.chapters.get("xhtml/ch1.xhtml").unwrap();
        assert_eq!(ch.get("0").unwrap().zh, "旧译标题", "旧缓存不得被覆盖");
        let _ = std::fs::remove_dir_all(&library);
    }

    #[test]
    fn engine_error_does_not_write_cache() {
        // translator 返回 MissingKey → 引擎内部走重试后 outcome.newly_translated=0，不能写出坏缓存
        let library = temp_library("nokey");
        let (book_dir, _) = write_book(&library, "b3", CHAPTER);
        let state = AppState::new(&library);
        let req = TranslateRequest { book_id: "b3".into(), chapter_index: 0, whole_book: false };
        let cancel = CancelToken::default();
        struct ErrTranslator;
        impl BatchTranslator for ErrTranslator {
            fn translate_batch(&self, _: &[(usize, String)], _: &str, _: &str) -> TResult<BTreeMap<usize, String>> {
                Err(TranslateError::MissingKey)
            }
            fn downgrade_on_overload(&mut self) -> bool { false }
        }
        let mut err_translator = ErrTranslator;
        let outcome = run_translation_with(
            &state, &req, "en", "zh-CN", &mut err_translator, &NoopSleeper, &cancel, &|_| {},
        )
        .expect("引擎内部错误走 outcome，不抛 CommandError");
        assert_eq!(outcome.newly_translated, 0);
        assert!(!book_dir.join(".transread/translations.json").exists(), "失败不应写出缓存");
        let _ = std::fs::remove_dir_all(&library);
    }

    #[test]
    fn missing_book_returns_error() {
        let library = temp_library("nobook");
        let state = AppState::new(&library);
        let req = TranslateRequest { book_id: "nope".into(), chapter_index: 0, whole_book: true };
        let cancel = CancelToken::default();
        let mut translator = EchoTranslator;
        let err = run_translation_with(
            &state, &req, "en", "zh-CN", &mut translator, &NoopSleeper, &cancel, &|_| {},
        )
        .unwrap_err();
        assert!(matches!(err, CommandError::BookNotFound(_)), "err={:?}", err);
        let _ = std::fs::remove_dir_all(&library);
    }

    #[test]
    fn progress_dto_maps_done_and_progress() {
        let dto = progress_to_dto("书", &Progress::ProgressValue(0.5));
        assert_eq!(dto.kind, "progress");
        assert_eq!(dto.progress, Some(0.5));
        let dto = progress_to_dto("书", &Progress::Done { newly_translated: 7, failed_batches: 0 });
        assert_eq!(dto.kind, "done");
        assert!(dto.status_text.contains("新翻译 7 段"));
        let dto = progress_to_dto("书", &Progress::Failed { message: "boom".into() });
        assert_eq!(dto.kind, "failed");
        assert_eq!(dto.detail.as_deref(), Some("boom"));
        let dto = progress_to_dto("书", &Progress::BatchTranslating {
            done_chapters: 0, total_chapters: 2, done_batches: 1, total_batches: 3, count: 8,
        });
        assert!(dto.status_text.contains("第 2/3 批"));
        assert!(dto.status_text.contains("(1/2 章)"));
    }

    fn write_settings(dir: &std::path::Path, endpoint: &str, key: &str) {
        let paths = SettingsPaths::new(dir);
        let input = SaveSettingsInput {
            endpoint: endpoint.to_string(),
            model: "glm-4.7-flash".into(),
            glossary: String::new(),
            source_language: "en".into(),
            target_language: "zh-CN".into(),
            api_key: key.into(),
        };
        save_settings(&paths, &input).expect("保存设置失败");
    }

    /// 应答一次 chat/completions 的本地服务：读完整个请求后返回固定 JSON。
    fn one_shot_completion(body: &'static str) -> (String, std::thread::JoinHandle<String>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("绑定失败");
        let addr = listener.local_addr().expect("地址失败");
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept 失败");
            let mut raw: Vec<u8> = Vec::new();
            let mut buf = [0u8; 4096];
            let mut header_end: Option<usize> = None;
            loop {
                match stream.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        raw.extend_from_slice(&buf[..n]);
                        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                            header_end = Some(pos + 4);
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            if let Some(end) = header_end {
                let head = String::from_utf8_lossy(&raw[..end]).to_lowercase();
                let content_length = head
                    .lines()
                    .find_map(|l| {
                        l.strip_prefix("content-length:")
                            .and_then(|v| v.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                while raw.len() < end + content_length {
                    match stream.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => raw.extend_from_slice(&buf[..n]),
                        Err(_) => break,
                    }
                }
            }
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.flush();
            String::from_utf8_lossy(&raw).into_owned()
        });
        (format!("http://{}/v4/chat/completions", addr), handle)
    }

    #[test]
    fn registry_serializes_jobs_and_cancels_active() {
        let reg = TranslateRegistry::new();
        let cancel = reg.begin("b1").expect("首次占位应成功");
        assert!(reg.is_running());
        assert_eq!(reg.active_book().as_deref(), Some("b1"));
        let err = reg.begin("b2").expect_err("并发应被拒绝");
        assert!(matches!(err, CommandError::Busy(_)), "err={:?}", err);
        assert!(!cancel.is_cancelled());
        assert!(reg.cancel_active());
        assert!(cancel.is_cancelled());
        reg.finish("b2"); // book_id 不匹配，不应释放
        assert!(reg.is_running());
        reg.finish("b1");
        assert!(!reg.is_running());
        assert!(!reg.cancel_active());
        let c2 = reg.begin("b2").expect("释放后应可再占位");
        assert!(!c2.is_cancelled());
    }

    #[test]
    fn prepare_translation_rejects_missing_key_and_unknown_book() {
        let library = temp_library("pre");
        write_book(&library, "ok", CHAPTER);
        let state = AppState::new(&library);
        let settings = SettingsPaths::new(temp_library("pre-settings"));
        let registry = TranslateRegistry::new();
        let req = TranslateRequest { book_id: "ok".into(), chapter_index: 0, whole_book: false };
        let err = prepare_translation(&state, &registry, &settings, &req).unwrap_err();
        assert!(matches!(err, CommandError::Translate(_)), "err={:?}", err);
        assert!(!registry.is_running(), "预检失败不应占用");

        write_settings(settings.dir(), "http://127.0.0.1:9/v4", "k");
        let miss = TranslateRequest { book_id: "nope".into(), chapter_index: 0, whole_book: false };
        let err = prepare_translation(&state, &registry, &settings, &miss).unwrap_err();
        assert!(matches!(err, CommandError::BookNotFound(_)), "err={:?}", err);
        let _ = std::fs::remove_dir_all(&library);
        let _ = std::fs::remove_dir_all(settings.dir());
    }

    #[test]
    fn run_translation_job_end_to_end_with_local_server() {
        let library = temp_library("e2e");
        let (book_dir, _) = write_book(&library, "e2e", CHAPTER);
        let state = AppState::new(&library);
        let settings = SettingsPaths::new(temp_library("e2e-settings"));

        let body = r#"{"choices":[{"message":{"content":"0|标题\n1|你好世界\n2|第二段"}}]}"#;
        let (endpoint, server) = one_shot_completion(body);
        write_settings(settings.dir(), &endpoint, "test-key");

        let registry = TranslateRegistry::new();
        let req = TranslateRequest { book_id: "e2e".into(), chapter_index: 0, whole_book: true };
        let events: std::sync::Mutex<Vec<TranslateProgressDto>> = std::sync::Mutex::new(Vec::new());
        let outcome = run_translation_job(&state, &registry, &settings, &req, &|dto| {
            if let Ok(mut v) = events.lock() {
                v.push(dto);
            }
        })
        .expect("本地服务翻译应成功");

        assert_eq!(outcome.newly_translated, 3);
        assert!(!registry.is_running(), "任务结束应释放占位");
        let raw = server.join().expect("服务线程异常");
        assert!(raw.to_lowercase().contains("bearer test-key"), "raw={}", raw);

        let collected = events.lock().map(|v| v.clone()).unwrap_or_default();
        assert!(collected.iter().any(|e| e.kind == "done"), "应有 done 事件: {:?}", collected);

        let path = book_dir.join(".transread/translations.json");
        let file: tr_core::schema::TranslationFile =
            serde_json::from_slice(&std::fs::read(path).expect("译文应落盘")).unwrap();
        let ch = file.chapters.get("xhtml/ch1.xhtml").expect("章节译文");
        assert_eq!(ch.get("1").map(|s| s.zh.as_str()), Some("你好世界"));
        assert_eq!(ch.get("1").map(|s| s.hash.len()), Some(12));

        let _ = std::fs::remove_dir_all(&library);
        let _ = std::fs::remove_dir_all(settings.dir());
    }
}
