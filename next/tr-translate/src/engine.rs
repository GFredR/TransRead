//! 翻译引擎：多书串行队列 + 逐章分批 + 重试退避 + 断点续翻，移植 Swift `TranslateEngine`。
//!
//! ⚠️ 迁移期最重要的兼容点（本轮核心）：
//!   Swift 旧版 `TranslateEngine.swift:166` 用 `HashTool.hash`（12 位）比对缓存，
//!   而真实书库缓存全是 24 位 → 误判「原文已变」→ 重译全部。
//!   本实现改用 `tr_core::hash_matches`（12/24 位都认），旧缓存不会被重译。
//!   新写入仍用 12 位 `hash()`，与当前 Swift 源码一致。
//!
//! 设计取舍：无 async runtime（沙箱拉不到 tokio/reqwest），因此执行体是同步的，
//!   IO / 睡眠 / 网络全部抽象为 trait 以便离线注入；Tauri 阶段把整个 `run_job`
//!   放进 `spawn_blocking`，并把 `Transport` 换成 reqwest 实现即可，业务代码不动。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;

use tr_core::schema::{Book, StoredTranslation, TranslationFile};
use tr_core::{hash, hash_matches};
use tr_epub::html::{paragraphs, HtmlParagraph};

use crate::client::{HttpOutcome, OpenAIClient};
use crate::error::{Result, TranslateError};

// ---------------------------------------------------------------------------
// 可注入的依赖：网络 / 章节读取 / 缓存读写 / 睡眠
// ---------------------------------------------------------------------------

/// 批翻译能力。OpenAIClient 实现它；测试用 mock 实现。
pub trait BatchTranslator {
    fn translate_batch(
        &self,
        items: &[(usize, String)],
        source: &str,
        target: &str,
    ) -> Result<BTreeMap<usize, String>>;

    /// 429 过载时降级模型（智谱 4.7-Flash → GLM-4-Flash），返回是否真的降级。
    fn downgrade_on_overload(&mut self) -> bool;
}

impl<T: crate::client::Transport> BatchTranslator for OpenAIClient<T> {
    fn translate_batch(
        &self,
        items: &[(usize, String)],
        source: &str,
        target: &str,
    ) -> Result<BTreeMap<usize, String>> {
        OpenAIClient::translate_batch(self, items, source, target)
    }

    fn downgrade_on_overload(&mut self) -> bool {
        if self.config.is_zhipu_endpoint() && self.config.model != "glm-4-flash" {
            self.config.model = "glm-4-flash".to_string();
            true
        } else {
            false
        }
    }
}

/// 章节 HTML 来源。
pub trait ChapterSource {
    fn read_chapter(&self, href: &str) -> Result<String>;
}

/// 默认章节来源：书目录下按 href 读文件。
pub struct FsChapterSource {
    pub book_dir: PathBuf,
}

impl ChapterSource for FsChapterSource {
    fn read_chapter(&self, href: &str) -> Result<String> {
        let path = self.book_dir.join(href);
        let bytes = std::fs::read(&path).map_err(|e| {
            TranslateError::Io(format!("读取章节 {} 失败: {}", path.display(), e))
        })?;
        String::from_utf8(bytes)
            .map_err(|e| TranslateError::Parse(format!("章节不是 UTF-8: {}", e)))
    }
}

/// 译文缓存读写。
pub trait TranslationStore {
    fn load(&self) -> Result<TranslationFile>;
    fn save(&self, file: &TranslationFile) -> Result<()>;
}

/// 默认缓存存储：<书>/.transread/translations.json，原子写入。
pub struct FsTranslationStore {
    pub path: PathBuf,
}

impl TranslationStore for FsTranslationStore {
    fn load(&self) -> Result<TranslationFile> {
        let data = match std::fs::read(&self.path) {
            Ok(d) => d,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(TranslationFile::default()),
            Err(e) => return Err(TranslateError::Io(format!("读取译文缓存失败: {}", e))),
        };
        serde_json::from_slice(&data).map_err(TranslateError::from)
    }

    fn save(&self, file: &TranslationFile) -> Result<()> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| TranslateError::Io(format!("创建缓存目录失败: {}", e)))?;
        }
        let data = serde_json::to_vec(file)?;
        // 原子写：写临时文件再 rename，避免中断留下半个 JSON
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, &data)
            .map_err(|e| TranslateError::Io(format!("写临时缓存失败: {}", e)))?;
        std::fs::rename(&tmp, &self.path)
            .map_err(|e| TranslateError::Io(format!("替换缓存失败: {}", e)))?;
        Ok(())
    }
}

/// 睡眠抽象。测试用 NoopSleeper 跳过真实的 3/8/15 秒退避。
pub trait Sleeper {
    /// 睡指定毫秒；返回 false 表示期间被取消。
    fn sleep_ms(&self, ms: u64) -> bool;
}

pub struct RealSleeper;

impl Sleeper for RealSleeper {
    fn sleep_ms(&self, ms: u64) -> bool {
        // 分片睡，便于取消及时生效
        let mut left = ms;
        while left > 0 {
            let step = left.min(100);
            thread::sleep(std::time::Duration::from_millis(step));
            left -= step;
        }
        true
    }
}

#[derive(Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn cancel(&self) { self.0.store(true, Ordering::SeqCst); }
    pub fn reset(&self) { self.0.store(false, Ordering::SeqCst); }
    pub fn is_cancelled(&self) -> bool { self.0.load(Ordering::SeqCst) }
}

// ---------------------------------------------------------------------------
// 纯逻辑：兼容哈希判定 / 分批
// ---------------------------------------------------------------------------

/// 需要翻译的段落序号。
/// **核心兼容点**：`hash_matches` 同时认 12 位（当前 Swift）与 24 位（旧缓存），
/// 旧书库的 6502 段译文不会被误判为「原文已变」而重译。
pub fn missing_indices(
    paras: &[HtmlParagraph],
    existing: Option<&BTreeMap<String, StoredTranslation>>,
) -> Vec<usize> {
    paras.iter()
        .filter(|p| match existing.and_then(|m| m.get(&p.index.to_string())) {
            None => true,
            Some(stored) => !hash_matches(&stored.hash, &p.plain_text),
        })
        .map(|p| p.index)
        .collect()
}

/// 分批：最多 8 段 / 3500 字符（对齐 Swift makeBatches）。
pub fn make_batches(paras: &[HtmlParagraph], max_count: usize, max_chars: usize) -> Vec<Vec<HtmlParagraph>> {
    let mut batches: Vec<Vec<HtmlParagraph>> = Vec::new();
    let mut current: Vec<HtmlParagraph> = Vec::new();
    let mut chars = 0usize;
    for p in paras {
        let len = p.plain_text.chars().count();
        if !current.is_empty() && (current.len() >= max_count || chars + len > max_chars) {
            batches.push(std::mem::take(&mut current));
            chars = 0;
        }
        chars += len;
        current.push(p.clone());
    }
    if !current.is_empty() {
        batches.push(current);
    }
    batches
}

// ---------------------------------------------------------------------------
// 进度事件（对齐 Swift 的 @Published 状态）
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum Progress {
    /// 正在读章节：statusText
    ReadingChapter { title: String, chapter_no: usize, display: String },
    /// 已有译文跳过
    ChapterSkipped { done: usize, total: usize, display: String },
    /// 正在翻译第 n 批
    BatchTranslating { done_chapters: usize, total_chapters: usize, done_batches: usize, total_batches: usize, count: usize },
    /// 本批还缺若干段，退避后只补译缺失段
    MissingRetry { pending: usize, delay_secs: u64 },
    /// 第 attempt 次尝试失败，退避重试
    AttemptFailed { attempt: usize, max: usize, suffix: String, delay_secs: u64 },
    /// 本批仍有段落未译出
    BatchIncomplete { pending: usize },
    /// 进度值更新（0...1）
    ProgressValue(f64),
    /// 整本完成
    Done { newly_translated: usize, failed_batches: usize },
    /// 取消
    Cancelled,
    /// 出错（已完成部分已落盘）
    Failed { message: String },
}

pub type ProgressFn<'a> = &'a dyn Fn(Progress);

// ---------------------------------------------------------------------------
// 队列：多书串行 + 去重
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    CurrentChapter,
    WholeBook,
}

impl Scope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CurrentChapter => "currentChapter",
            Self::WholeBook => "wholeBook",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    pub id: String,
    pub book: Book,
    pub scope: Scope,
    /// 入队时固定，不受之后阅读位置变化影响
    pub chapter_index: usize,
}

impl Job {
    pub fn new(book: Book, scope: Scope, chapter_index: usize) -> Self {
        let id = format!("{}:{}-{}", book.id, scope.as_str(), chapter_index);
        Self { id, book, scope, chapter_index }
    }

    /// 同书 + 同范围视为重复；wholeBook 不看章节号。
    pub fn is_duplicate_of(&self, other: &Job) -> bool {
        self.book.id == other.book.id
            && self.scope == other.scope
            && (self.scope == Scope::WholeBook || self.chapter_index == other.chapter_index)
    }
}

#[derive(Debug, Default)]
pub struct TranslateQueue {
    pub pending: Vec<Job>,
    pub current: Option<Job>,
}

impl TranslateQueue {
    /// 入队；重复返回 false（对齐 Swift enqueue）。
    pub fn enqueue(&mut self, job: Job) -> bool {
        let dup_current = self.current.as_ref().map(|c| job.is_duplicate_of(c)).unwrap_or(false);
        if dup_current || self.pending.iter().any(|p| job.is_duplicate_of(p)) {
            return false;
        }
        self.pending.push(job);
        true
    }

    pub fn take_next(&mut self) -> Option<Job> {
        if self.current.is_some() { return None; }
        let job = self.pending.remove(0);
        self.current = Some(job.clone());
        Some(job)
    }

    /// 取消并清空队列（已完成部分已落盘，可续翻）。
    pub fn cancel_all(&mut self) {
        self.pending.clear();
        self.current = None;
    }
}

// ---------------------------------------------------------------------------
// 单本执行
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq)]
pub struct JobOutcome {
    pub newly_translated: usize,
    pub failed_batches: usize,
    pub cancelled: bool,
}

const BACKOFF_SECS: [u64; 3] = [3, 8, 15];
const MAX_ATTEMPTS: usize = 4;

/// 翻译一批段落。返回 (已译 best, 仍缺的序号)。
/// 最多 4 次尝试；只补译缺失段；401/403 直接终止；429 智谱降级；空译文不落 best。
fn translate_batch_with_retry<C: BatchTranslator, S: Sleeper>(
    client: &mut C,
    sleeper: &S,
    cancel: &CancelToken,
    batch: &[HtmlParagraph],
    source: &str,
    target: &str,
    on_progress: ProgressFn<'_>,
) -> Result<(BTreeMap<usize, String>, Vec<usize>)> {
    let mut best: BTreeMap<usize, String> = BTreeMap::new();
    let mut pending: Vec<usize> = batch.iter().map(|p| p.index).collect();

    for attempt in 1..=MAX_ATTEMPTS {
        if cancel.is_cancelled() { return Err(TranslateError::Cancelled); }

        let items: Vec<(usize, String)> = batch.iter()
            .filter(|p| pending.contains(&p.index))
            .map(|p| (p.index, p.plain_text.clone()))
            .collect();

        match client.translate_batch(&items, source, target) {
            Ok(result) => {
                for (idx, zh) in result {
                    best.insert(idx, zh);
                }
                pending.retain(|idx| !best.contains_key(idx));
                if pending.is_empty() { break; }
                if attempt < MAX_ATTEMPTS {
                    let delay = BACKOFF_SECS[(attempt - 1).min(BACKOFF_SECS.len() - 1)];
                    on_progress(Progress::MissingRetry { pending: pending.len(), delay_secs: delay });
                    if !sleeper.sleep_ms(delay * 1000) { return Err(TranslateError::Cancelled); }
                }
            }
            Err(TranslateError::Cancelled) => return Err(TranslateError::Cancelled),
            Err(e @ TranslateError::Http { code: 401 | 403, .. }) => return Err(e),
            Err(e) => {
                let mut suffix = String::new();
                if matches!(e, TranslateError::Http { code: 429, .. }) && client.downgrade_on_overload() {
                    suffix = "，已自动降级为 GLM-4-Flash".to_string();
                }
                if attempt < MAX_ATTEMPTS {
                    let delay = BACKOFF_SECS[(attempt - 1).min(BACKOFF_SECS.len() - 1)];
                    on_progress(Progress::AttemptFailed {
                        attempt, max: MAX_ATTEMPTS, suffix, delay_secs: delay,
                    });
                    if !sleeper.sleep_ms(delay * 1000) { return Err(TranslateError::Cancelled); }
                }
            }
        }
    }

    Ok((best, pending))
}

/// 执行一个任务（单本书）。所有 IO / 网络 / 睡眠可注入，离线可测。
/// 参数多是因为依赖注入（job/client/sleeper/chapters/store/cancel/source/target/cb），
/// 刻意保持显式，便于 Tauri 阶段逐一替换实现，不做 Bundle 结构体隐藏。
#[allow(clippy::too_many_arguments)]
pub fn run_job<C, S, CS, TS>(
    job: &Job,
    client: &mut C,
    sleeper: &S,
    chapters: &CS,
    store: &TS,
    cancel: &CancelToken,
    source: &str,
    target: &str,
    on_progress: ProgressFn<'_>,
) -> JobOutcome
where
    C: BatchTranslator,
    S: Sleeper,
    CS: ChapterSource,
    TS: TranslationStore,
{
    let book = &job.book;
    let chapter_indices: Vec<usize> = match job.scope {
        Scope::CurrentChapter => {
            let max = book.chapters.len().saturating_sub(1);
            vec![job.chapter_index.min(max)]
        }
        Scope::WholeBook => (0..book.chapters.len()).collect(),
    };
    let total_chapters = chapter_indices.len();
    let mut outcome = JobOutcome::default();
    let mut file = match store.load() {
        Ok(f) => f,
        Err(e) => {
            on_progress(Progress::Failed { message: e.to_string() });
            return outcome;
        }
    };

    for (done_before, &chapter_idx) in chapter_indices.iter().enumerate() {
        if cancel.is_cancelled() {
            outcome.cancelled = true;
            on_progress(Progress::Cancelled);
            return outcome;
        }
        let href = &book.chapters[chapter_idx];
        let display = chapter_display_name(book, chapter_idx);
        on_progress(Progress::ReadingChapter {
            title: book.title.clone(), chapter_no: chapter_idx + 1, display: display.clone(),
        });

        let html = match chapters.read_chapter(href) {
            Ok(h) => h,
            Err(e) => {
                on_progress(Progress::Failed { message: e.to_string() });
                return outcome;
            }
        };
        let paras = paragraphs(&html);
        let existing = file.chapters.get(href);
        let missing = missing_indices(&paras, existing);

        if missing.is_empty() {
            on_progress(Progress::ChapterSkipped { done: done_before + 1, total: total_chapters, display });
            on_progress(Progress::ProgressValue((done_before + 1) as f64 / total_chapters.max(1) as f64));
            continue;
        }

        let missing_paras: Vec<HtmlParagraph> = paras.into_iter()
            .filter(|p| missing.contains(&p.index))
            .collect();
        let batches = make_batches(&missing_paras, 8, 3500);
        let total_batches = batches.len();
        let mut chapter_map = existing.cloned().unwrap_or_default();
        let mut done_batches = 0usize;

        for batch in &batches {
            if cancel.is_cancelled() {
                outcome.cancelled = true;
                on_progress(Progress::Cancelled);
                return outcome;
            }
            on_progress(Progress::BatchTranslating {
                done_chapters: done_before, total_chapters,
                done_batches, total_batches, count: batch.len(),
            });

            let (best, pending) = match translate_batch_with_retry(
                client, sleeper, cancel, batch, source, target, on_progress,
            ) {
                Ok(v) => v,
                Err(TranslateError::Cancelled) => {
                    outcome.cancelled = true;
                    on_progress(Progress::Cancelled);
                    return outcome;
                }
                Err(e) => {
                    // 401/403/致命错误：整本终止，已完成部分已落盘
                    on_progress(Progress::Failed { message: e.to_string() });
                    return outcome;
                }
            };

            if !best.is_empty() {
                for (idx, zh) in &best {
                    let para = match batch.iter().find(|p| &p.index == idx) {
                        Some(p) => p,
                        None => continue,
                    };
                    // 空译文不落盘：否则会伪装成「已翻译」导致后续跳过
                    if zh.trim().is_empty() { continue; }
                    chapter_map.insert(idx.to_string(), StoredTranslation {
                        hash: hash(&para.plain_text), // 新写入 12 位，与当前 Swift 源码一致
                        zh: zh.clone(),
                    });
                    outcome.newly_translated += 1;
                }
                file.chapters.insert(href.clone(), chapter_map.clone());
                if let Err(e) = store.save(&file) {
                    on_progress(Progress::Failed { message: e.to_string() });
                    return outcome;
                }
                done_batches += 1;
                let frac = done_before as f64 / total_chapters.max(1) as f64
                    + done_batches as f64 / total_batches.max(1) as f64 / total_chapters.max(1) as f64;
                on_progress(Progress::ProgressValue(frac.min(1.0)));
            }

            if !pending.is_empty() {
                outcome.failed_batches += 1;
                on_progress(Progress::BatchIncomplete { pending: pending.len() });
            }

            // 免费接口限流保护：批间固定 500ms（对齐 Swift）
            if !sleeper.sleep_ms(500) {
                outcome.cancelled = true;
                on_progress(Progress::Cancelled);
                return outcome;
            }
        }

        on_progress(Progress::ProgressValue((done_before + 1) as f64 / total_chapters.max(1) as f64));
    }

    on_progress(Progress::Done {
        newly_translated: outcome.newly_translated,
        failed_batches: outcome.failed_batches,
    });
    outcome
}

/// 章节显示名：取 href 去掉扩展名后的文件名（对齐 Swift chapterDisplayName 的简化版）。
fn chapter_display_name(book: &Book, idx: usize) -> String {
    match book.chapters.get(idx) {
        Some(href) => Path::new(href)
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| href.clone()),
        None => format!("第 {} 章", idx + 1),
    }
}

/// 构造某本书的默认缓存路径（Tauri 阶段调用；与 Swift `<书>/.transread/translations.json` 一致）。
pub fn translations_path(book_dir: &Path) -> PathBuf {
    book_dir.join(".transread").join("translations.json")
}

// 让闭包式 Transport 也能直接塞进 OpenAIClient——仅用于测试便利，无运行时开销。
#[allow(dead_code)]
fn _assert_http_outcome_used(_: &HttpOutcome) {}
