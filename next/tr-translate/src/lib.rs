//! TransRead 翻译引擎（跨端共用）。
//!
//! 阶段 2 目标：把 Swift `Translation/` 下的配置、协议、客户端、引擎、缓存
//! 移植为与平台无关的 Rust crate，并用真实书库验证「旧缓存不会被重译」。
//!
//! 架构（依赖全部可注入，便于离线测试；网络 IO 留给 Tauri 阶段）：
//!   - `config`：TranslationConfig / EnginePreset / LanguageCatalog
//!   - `reply`：`编号|译文` 容错解析
//!   - `client`：OpenAI 兼容 client + `Transport` trait（mock/未来 reqwest）
//!   - `engine`：兼容哈希缓存判定 + 分批重试 + 多书串行队列 + 断点续翻
//!
//! ⚠️ 本轮硬要求：缓存命中判定用 `tr_core::hash_matches`（12/24 位都认），
//!   否则真实书库的 6502 段译文（24 位）会被误判过期而全部重译。
//!   详见 ../../docs/MIGRATION-PLAN.md 风险清单。

pub mod client;
pub mod config;
pub mod engine;
pub mod error;
pub mod http;
pub mod reply;

pub use client::{ChatMessage, ChatRequest, FnTransport, HttpOutcome, OpenAIClient, Transport};
pub use config::{language_display_name, EnginePreset, TranslationConfig};
pub use http::ReqwestTransport;
pub use engine::{
    missing_indices, make_batches, run_job, translations_path, BatchTranslator, CancelToken,
    ChapterSource, FsChapterSource, FsTranslationStore, Job, JobOutcome, Progress, Scope,
    Sleeper, TranslationStore, TranslateQueue, RealSleeper,
};
pub use error::{Result, TranslateError};
pub use reply::parse_numbered_reply;
