//! tr-translate 集成测试。
//!
//! 核心目标（迁移期硬约束）：
//!   1. 真实书库的 24 位译文缓存必须被判定为「已翻译」，不能重译 6502 段；
//!   2. 用 mock Transport / 内存 store 跑通「读章节 → 分批 → 翻译 → 落盘 → 再跑命中缓存」全流程；
//!   3. 缺行只补译 / 空译文不落盘 / 取消 等分支可离线验证。
//!
//! 真实书库只读不写；写盘测试用内存 mock store。

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use tr_core::schema::{Book, StoredTranslation, TranslationFile};
use tr_core::{hash, hash_24};
use tr_epub::html::paragraphs;
use tr_translate::engine::{
    make_batches, missing_indices, run_job, BatchTranslator, CancelToken, ChapterSource,
    Job, JobOutcome, Progress, Scope, Sleeper, TranslationStore, TranslateQueue,
};
use tr_translate::{Result, TranslateError};

fn library_root() -> PathBuf {
    let home = std::env::var("HOME").expect("HOME 未设置");
    PathBuf::from(home).join("Library/Application Support/TransRead/Library")
}

fn english_chapter() -> String {
    // 5 段英文，都会被提取（每段 >=2 字符且含字母）
    "<html><head></head><body>\
     <p>The first paragraph of the chapter.</p>\
     <p>The second paragraph continues here.</p>\
     <p>A third paragraph with some content.</p>\
     <p>Fourth paragraph text goes here.</p>\
     <p>The fifth and final paragraph here.</p>\
     </body></html>".to_string()
}

fn sample_book() -> Book {
    Book {
        id: "abcd1234".into(),
        title: "测试书".into(),
        author: "作者".into(),
        cover_href: None,
        opf_dir: "OEBPS".into(),
        chapters: vec!["xhtml/ch1.xhtml".into()],
        added_at: 817693904.0,
        current_chapter: Some(0),
        content_hash: None,
    }
}

// ---------------------------------------------------------------------------
// 1. 兼容哈希：本轮核心
// ---------------------------------------------------------------------------

#[test]
fn legacy_24_hash_cache_is_considered_translated() {
    let text = "The quick brown fox jumps over the lazy dog.";
    // 用真实段落结构（index 0）
    let paras = paragraphs(&format!("<p>{}</p>", text));
    assert_eq!(paras.len(), 1);
    assert_eq!(paras[0].plain_text, text);

    // 旧版 24 位缓存（真实书库就是这个位数）
    let mut old = BTreeMap::new();
    old.insert("0".to_string(), StoredTranslation {
        hash: hash_24(text),
        zh: "敏捷的棕色狐狸跳过懒狗。".to_string(),
    });
    assert!(
        missing_indices(&paras, Some(&old)).is_empty(),
        "24 位旧缓存必须命中，不能触发重译"
    );

    // 当前 Swift 源码的 12 位缓存也要命中
    let mut new = BTreeMap::new();
    new.insert("0".to_string(), StoredTranslation { hash: hash(text), zh: "译文".into() });
    assert!(missing_indices(&paras, Some(&new)).is_empty());

    // 原文变了 → 必须重译
    let mut stale = BTreeMap::new();
    stale.insert("0".to_string(), StoredTranslation {
        hash: hash_24("完全不同的原文 some other text"),
        zh: "旧译文".into(),
    });
    assert_eq!(missing_indices(&paras, Some(&stale)), vec![0]);

    // 完全没有缓存 → 重译
    assert_eq!(missing_indices(&paras, None), vec![0]);
}

#[test]
fn mixed_12_and_24_in_same_chapter_both_hit() {
    let html = "<p>Paragraph alpha content here.</p><p>Paragraph bravo content here.</p>";
    let paras = paragraphs(html);
    assert_eq!(paras.len(), 2);
    let mut m = BTreeMap::new();
    m.insert("0".to_string(), StoredTranslation {
        hash: hash_24(&paras[0].plain_text), zh: "甲".into(),
    });
    m.insert("1".to_string(), StoredTranslation {
        hash: hash(&paras[1].plain_text), zh: "乙".into(),
    });
    assert!(missing_indices(&paras, Some(&m)).is_empty());
}

#[test]
fn real_library_caches_are_legacy_24_format() {
    let root = library_root();
    if !root.is_dir() {
        eprintln!("跳过：本机无 TransRead 书库 {}", root.display());
        return;
    }
    let mut total = 0usize;
    let mut legacy_24 = 0usize;
    for dir in std::fs::read_dir(&root).expect("读书库失败").filter_map(std::result::Result::ok) {
        let path = dir.path().join(".transread/translations.json");
        let data = match std::fs::read(&path) { Ok(d) => d, Err(_) => continue };
        let file: TranslationFile = match serde_json::from_slice(&data) { Ok(f) => f, Err(_) => continue };
        for segs in file.chapters.values() {
            for stored in segs.values() {
                total += 1;
                if stored.hash.len() == 24 { legacy_24 += 1; }
            }
        }
    }
    eprintln!("真实缓存 {} 段，其中 24 位旧格式 {} 段", total, legacy_24);
    assert!(legacy_24 > 1000, "真实书库应有大量 24 位缓存，实测 {}", legacy_24);
}

// ---------------------------------------------------------------------------
// 2. 内存 mock：章节源 / 缓存存储 / 翻译器 / 睡眠
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct MemSource {
    chapters: BTreeMap<String, String>,
}
impl ChapterSource for MemSource {
    fn read_chapter(&self, href: &str) -> Result<String> {
        self.chapters.get(href).cloned().ok_or_else(|| {
            TranslateError::Io(format!("no chapter {}", href))
        })
    }
}

#[derive(Clone)]
struct MemStore {
    file: Arc<Mutex<TranslationFile>>,
    saves: Arc<Mutex<usize>>,
}
impl MemStore {
    fn new() -> Self {
        Self {
            file: Arc::new(Mutex::new(TranslationFile::default())),
            saves: Arc::new(Mutex::new(0)),
        }
    }
    fn snapshot(&self) -> TranslationFile { self.file.lock().unwrap().clone() }
    fn save_count(&self) -> usize { *self.saves.lock().unwrap() }
}
impl TranslationStore for MemStore {
    fn load(&self) -> Result<TranslationFile> { Ok(self.file.lock().unwrap().clone()) }
    fn save(&self, f: &TranslationFile) -> Result<()> {
        *self.file.lock().unwrap() = f.clone();
        *self.saves.lock().unwrap() += 1;
        Ok(())
    }
}

struct NoopSleeper;
impl Sleeper for NoopSleeper {
    fn sleep_ms(&self, _ms: u64) -> bool { true }
}

/// mock 翻译器：按 script 顺序返回；用完最后一条后重复最后一条。记录调用次数。
struct MockTranslator {
    calls: Arc<Mutex<usize>>,
    script: Vec<BTreeMap<usize, String>>,
}
impl MockTranslator {
    fn always(map: BTreeMap<usize, String>) -> Self {
        Self { calls: Arc::new(Mutex::new(0)), script: vec![map] }
    }
    fn scripted(script: Vec<BTreeMap<usize, String>>) -> Self {
        Self { calls: Arc::new(Mutex::new(0)), script }
    }
    fn call_count(&self) -> usize { *self.calls.lock().unwrap() }
}
impl BatchTranslator for MockTranslator {
    fn translate_batch(
        &self, _items: &[(usize, String)], _source: &str, _target: &str,
    ) -> Result<BTreeMap<usize, String>> {
        let mut c = self.calls.lock().unwrap();
        let n = *c;
        *c += 1;
        drop(c);
        let idx = n.min(self.script.len() - 1);
        Ok(self.script[idx].clone())
    }
    fn downgrade_on_overload(&mut self) -> bool { false }
}

fn all_translated_reply() -> BTreeMap<usize, String> {
    (0..5).map(|i| (i, format!("第{}段译文", i + 1))).collect()
}

// ---------------------------------------------------------------------------
// 3. 全流程
// ---------------------------------------------------------------------------

#[test]
fn full_flow_translates_then_hits_cache_on_second_run() {
    let book = sample_book();
    let src = MemSource {
        chapters: BTreeMap::from([("xhtml/ch1.xhtml".to_string(), english_chapter())]),
    };
    let store = MemStore::new();
    let mut translator = MockTranslator::always(all_translated_reply());
    let events = Arc::new(Mutex::new(Vec::new()));
    let e = events.clone();

    let out: JobOutcome = run_job(
        &Job::new(book.clone(), Scope::WholeBook, 0),
        &mut translator,
        &NoopSleeper,
        &src,
        &store,
        &CancelToken::default(),
        "en", "zh-CN",
        &move |ev| { e.lock().unwrap().push(ev); },
    );
    assert_eq!(out.newly_translated, 5, "应新翻译 5 段");
    assert_eq!(out.failed_batches, 0);
    assert_eq!(translator.call_count(), 1, "5 段一批，1 次调用");

    let saved = store.snapshot();
    let segs = &saved.chapters["xhtml/ch1.xhtml"];
    assert_eq!(segs.len(), 5);
    assert_eq!(segs["0"].hash.len(), 12, "新写入必须是 12 位（与当前 Swift 源码一致）");
    assert_eq!(segs["0"].zh, "第1段译文");
    assert!(store.save_count() >= 1);

    // 第二遍：同样输入，缓存已命中，不应再调用翻译器
    let mut translator2 = MockTranslator::always(BTreeMap::new());
    let out2 = run_job(
        &Job::new(book, Scope::WholeBook, 0),
        &mut translator2, &NoopSleeper, &src, &store, &CancelToken::default(),
        "en", "zh-CN", &|_| {},
    );
    assert_eq!(out2.newly_translated, 0, "第二遍应全部命中缓存");
    assert_eq!(translator2.call_count(), 0, "缓存命中不应发请求");
}

#[test]
fn legacy_24_cache_segment_not_overwritten_while_missing_ones_filled() {
    let book = sample_book();
    let html = english_chapter();
    let src = MemSource {
        chapters: BTreeMap::from([("xhtml/ch1.xhtml".to_string(), html.clone())]),
    };
    let store = MemStore::new();
    // 预置缓存：第 0 段用 24 位旧格式，模拟旧书库（应立即命中）
    {
        let paras = paragraphs(&html);
        let mut m = BTreeMap::new();
        m.insert("0".to_string(), StoredTranslation {
            hash: hash_24(&paras[0].plain_text), zh: "旧译文".into(),
        });
        store.file.lock().unwrap().chapters.insert("xhtml/ch1.xhtml".into(), m);
    }
    // 翻译器：第一次只回第 1 段；第二次补 2/3/4（模拟缺行重试只补缺失）
    let mut first = BTreeMap::new();
    first.insert(1usize, "译1".into());
    let mut second = BTreeMap::new();
    for i in 2..5 { second.insert(i, format!("译{}", i)); }
    let mut translator = MockTranslator::scripted(vec![first, second]);

    let out: JobOutcome = run_job(
        &Job::new(book.clone(), Scope::WholeBook, 0),
        &mut translator,
        &NoopSleeper,
        &src,
        &store,
        &CancelToken::default(),
        "en", "zh-CN",
        &|_| {},
    );
    assert_eq!(out.newly_translated, 4, "只补译缺失的 4 段");

    let saved = store.snapshot();
    let segs = &saved.chapters["xhtml/ch1.xhtml"];
    assert_eq!(segs["0"].zh, "旧译文", "旧 24 位缓存段落不得被覆盖/重译");
    assert_eq!(segs["1"].zh, "译1");
    assert_eq!(segs["4"].zh, "译4");
    assert!(translator.call_count() >= 2, "缺行后应补译");
}

#[test]
fn retry_only_sends_still_missing_paragraphs() {
    let book = sample_book();
    let src = MemSource {
        chapters: BTreeMap::from([("xhtml/ch1.xhtml".to_string(), english_chapter())]),
    };
    let store = MemStore::new();
    let mut first = BTreeMap::new();
    first.insert(0usize, "译0".into());
    first.insert(1usize, "译1".into());
    let mut second = BTreeMap::new();
    for i in 2..5 { second.insert(i, format!("译{}", i)); }
    let mut translator = MockTranslator::scripted(vec![first, second]);

    let out = run_job(
        &Job::new(book.clone(), Scope::WholeBook, 0),
        &mut translator, &NoopSleeper, &src, &store, &CancelToken::default(),
        "en", "zh-CN", &|_| {},
    );
    assert_eq!(out.newly_translated, 5);
    assert_eq!(translator.call_count(), 2, "分两次补齐");
}

#[test]
fn empty_translation_never_persisted_as_done() {
    let book = sample_book();
    let src = MemSource {
        chapters: BTreeMap::from([("xhtml/ch1.xhtml".to_string(), english_chapter())]),
    };
    let store = MemStore::new();
    let mut translator = MockTranslator::always(BTreeMap::from([(0usize, "   ".to_string())]));
    let out = run_job(
        &Job::new(book.clone(), Scope::WholeBook, 0),
        &mut translator, &NoopSleeper, &src, &store, &CancelToken::default(),
        "en", "zh-CN", &|_| {},
    );
    assert_eq!(out.newly_translated, 0);
    let saved = store.snapshot();
    match saved.chapters.get("xhtml/ch1.xhtml") {
        None => {}
        Some(m) => assert!(m.is_empty(), "空白译文不得写入缓存，否则后续伪装成已翻译"),
    }
}

#[test]
fn cancellation_stops_before_translation() {
    let book = sample_book();
    let src = MemSource {
        chapters: BTreeMap::from([("xhtml/ch1.xhtml".to_string(), english_chapter())]),
    };
    let store = MemStore::new();
    let mut translator = MockTranslator::always(BTreeMap::from([(0usize, "x".into())]));
    let token = CancelToken::default();
    token.cancel();
    let out = run_job(
        &Job::new(book.clone(), Scope::WholeBook, 0),
        &mut translator, &NoopSleeper, &src, &store, &token,
        "en", "zh-CN", &|_| {},
    );
    assert!(out.cancelled);
    assert_eq!(out.newly_translated, 0);
    assert_eq!(translator.call_count(), 0);
}

// ---------------------------------------------------------------------------
// 4. 分批 & 队列 & 进度
// ---------------------------------------------------------------------------

#[test]
fn batching_respects_count_and_char_limits() {
    let paras: Vec<_> = (0..20).map(|i| tr_epub::html::HtmlParagraph {
        index: i, plain_text: "x".repeat(400), block: (0, 0), inner: (0, 0), tag: "p".into(),
    }).collect();
    let batches = make_batches(&paras, 8, 3500);
    assert_eq!(batches.len(), 3);
    assert_eq!(batches[0].len(), 8);
    assert_eq!(batches[2].len(), 4);

    let paras2: Vec<_> = (0..20).map(|i| tr_epub::html::HtmlParagraph {
        index: i, plain_text: "y".repeat(800), block: (0, 0), inner: (0, 0), tag: "p".into(),
    }).collect();
    let batches2 = make_batches(&paras2, 8, 3500);
    assert!(batches2.iter().all(|b| b.len() <= 4), "800*5>3500，每批最多 4 段");
}

#[test]
fn queue_deduplicates_same_book_scope() {
    let mut q = TranslateQueue::default();
    let b = sample_book();
    assert!(q.enqueue(Job::new(b.clone(), Scope::WholeBook, 0)));
    assert!(!q.enqueue(Job::new(b.clone(), Scope::WholeBook, 5)), "整本书不看章节号");
    assert!(q.enqueue(Job::new(b.clone(), Scope::CurrentChapter, 2)));
    assert!(!q.enqueue(Job::new(b.clone(), Scope::CurrentChapter, 2)));
    assert_eq!(q.pending.len(), 2);
    let mut b2 = sample_book();
    b2.id = "wxyz5678".into();
    assert!(q.enqueue(Job::new(b2, Scope::WholeBook, 0)));
    assert_eq!(q.pending.len(), 3);
}

#[test]
fn progress_reports_skip_and_done_events() {
    let book = sample_book();
    let src = MemSource {
        chapters: BTreeMap::from([("xhtml/ch1.xhtml".to_string(), english_chapter())]),
    };
    let store = MemStore::new();
    // 预置：把 5 段全部按 24 位旧格式缓存 → 应走 ChapterSkipped
    {
        let paras = paragraphs(&english_chapter());
        let mut m = BTreeMap::new();
        for p in &paras {
            m.insert(p.index.to_string(), StoredTranslation {
                hash: hash_24(&p.plain_text), zh: "已译".into(),
            });
        }
        store.file.lock().unwrap().chapters.insert("xhtml/ch1.xhtml".into(), m);
    }
    let mut translator = MockTranslator::always(BTreeMap::new());
    let events = Arc::new(Mutex::new(Vec::<Progress>::new()));
    let e = events.clone();
    let _: JobOutcome = run_job(
        &Job::new(book.clone(), Scope::WholeBook, 0),
        &mut translator, &NoopSleeper, &src, &store, &CancelToken::default(),
        "en", "zh-CN", &move |ev| { e.lock().unwrap().push(ev); },
    );
    let evs = events.lock().unwrap();
    assert!(evs.iter().any(|e| matches!(e, Progress::ChapterSkipped { .. })));
    assert!(evs.iter().any(|e| matches!(e, Progress::Done { .. })));
    assert_eq!(translator.call_count(), 0, "全部命中缓存不发请求");
}
