//! OpenAI 兼容 chat/completions 客户端，移植 Swift `OpenAIClient`。
//!
//! 关键设计：**传输层抽象为 `Transport` trait**。
//!   - 协议构造、system prompt、响应解析、HTTP 状态判定都在此层，离线可完整测试；
//!   - 真实 HTTP 请求由外部注入（Tauri 阶段接 reqwest/tokio 时实现 trait 即可），
//!     当前沙箱无法拉新 crate，故不直接依赖任何网络库；
//!   - mock Transport 让「429 降级 / 401 终止 / 缺行重试」等分支全部可离线验证。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::config::{language_display_name, TranslationConfig};
use crate::error::{Result, TranslateError};
use crate::reply::parse_numbered_reply;

/// 发给服务端的 chat/completions 请求体（字段逐字对齐 Swift ChatRequest）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatRequest {
    pub model: String,
    pub messages: Vec<ChatMessage>,
    pub temperature: f64,
    /// 显式抬高输出上限：一批 8 段译文默认 1024 会被截断导致丢行
    pub max_tokens: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

/// 传输层返回的原始 HTTP 结果。code 供引擎做 401/403/429 判定。
#[derive(Debug, Clone, PartialEq)]
pub struct HttpOutcome {
    pub status: u16,
    pub body: String,
}

/// 网络传输抽象。真实实现（reqwest）在 Tauri 阶段提供，测试注入 mock。
pub trait Transport {
    fn send(&self, request: &ChatRequest) -> Result<HttpOutcome>;
}

// ---- 响应解析结构（对齐 Swift ChatResponse，全部可选字段容错） ----

#[derive(Debug, Deserialize)]
struct ChatResponse {
    choices: Option<Vec<Choice>>,
    error: Option<ApiError>,
}

#[derive(Debug, Deserialize)]
struct Choice {
    message: Option<ResponseMessage>,
}

#[derive(Debug, Deserialize)]
struct ResponseMessage {
    content: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ApiError {
    message: Option<String>,
}

/// 引擎侧客户端。持有可变 config（429 时降级 model）。
pub struct OpenAIClient<T: Transport> {
    pub config: TranslationConfig,
    transport: T,
}

impl<T: Transport> OpenAIClient<T> {
    pub fn new(config: TranslationConfig, transport: T) -> Self {
        Self { config, transport }
    }

    /// system prompt 以当次语言方向为准（配置可在运行中被降级逻辑临时调整）。
    fn system_prompt(&self, source: &str, target: &str) -> String {
        let source_name = if source == "auto" {
            "原文（语言自动检测）".to_string()
        } else {
            language_display_name(source).to_string()
        };
        let target_name = language_display_name(target);

        let mut prompt = format!(
            "你是一位专业译者，负责把{}翻译成{}。\n\
             用户会给出若干行，每行格式为 `编号|原文段落`。\n\
             翻译规则：\n\
             1. 逐段翻译，输出的每一行必须严格保持 `编号|译文` 格式，编号与输入一一对应，不得增删行、不得合并或拆分段落。\n\
             2. **无论原文是什么语言（即使与目标语言不同系），每一段都必须翻译成{}**，禁止保留原文语言输出。\n\
             3. 代码、命令行、API 名称、类名、函数名、文件路径、URL、配置项、专有产品名保持原样，不翻译。\n\
             4. 反引号 `...` 内的内容原样保留，不翻译。\n\
             5. 译文准确流畅、符合{}的表达习惯；标点使用{}惯用规范（代码与引号内内容除外）。\n\
             6. 只输出翻译结果，不要输出任何解释、评论或额外内容。",
            source_name, target_name, target_name, target_name, target_name
        );
        let glossary = self.config.glossary.trim();
        if !glossary.is_empty() {
            prompt.push_str("\n\n术语表（必须遵守）：\n");
            prompt.push_str(glossary);
        }
        prompt
    }

    /// 构造请求体（不含传输）。公开以便离线断言参数与 Swift 一致。
    pub fn build_request(&self, user_content: &str, source: &str, target: &str) -> ChatRequest {
        ChatRequest {
            model: self.config.model.clone(),
            messages: vec![
                ChatMessage { role: "system".into(), content: self.system_prompt(source, target) },
                ChatMessage { role: "user".into(), content: user_content.to_string() },
            ],
            temperature: 0.15,
            max_tokens: 4095,
        }
    }

    /// 批量翻译：items = (段落序号, 原文) → 序号 → 译文。
    pub fn translate_batch(
        &self,
        items: &[(usize, String)],
        source: &str,
        target: &str,
    ) -> Result<BTreeMap<usize, String>> {
        if !self.config.has_key() {
            return Err(TranslateError::MissingKey);
        }
        if items.is_empty() {
            return Ok(BTreeMap::new());
        }

        let user_content = items
            .iter()
            .map(|(idx, text)| format!("{}|{}", idx, text))
            .collect::<Vec<_>>()
            .join("\n");
        let request = self.build_request(&user_content, source, target);

        let outcome = self.transport.send(&request)?;
        let decoded: Option<ChatResponse> = serde_json::from_str(&outcome.body).ok();

        if outcome.status != 200 {
            let msg = decoded
                .as_ref()
                .and_then(|d| d.error.as_ref())
                .and_then(|e| e.message.clone())
                .unwrap_or_else(|| {
                    let body: String = outcome.body.chars().take(300).collect();
                    if body.is_empty() { "未知错误".to_string() } else { body }
                });
            return Err(TranslateError::Http { code: outcome.status, message: msg });
        }

        let content = decoded
            .as_ref()
            .and_then(|d| d.choices.as_ref())
            .and_then(|c| c.first())
            .and_then(|c| c.message.as_ref())
            .and_then(|m| m.content.clone())
            .ok_or_else(|| TranslateError::Parse("响应中没有译文内容".to_string()))?;

        let expected: Vec<usize> = items.iter().map(|(i, _)| *i).collect();
        Ok(parse_numbered_reply(&content, &expected))
    }

    /// 连接测试：翻译一条样例，返回译文（对齐 Swift testConnection）。
    pub fn test_connection(&self) -> Result<String> {
        let reply = self.translate_batch(&[(1, "Hello, world.".to_string())], "en", &self.config.target_language.clone())?;
        reply.get(&1).cloned().ok_or_else(|| TranslateError::Parse("接口返回内容为空".to_string()))
    }
}

// 若调用方想在单测里直接传入闭包作为传输，提供函数式适配器。
/// 用闭包构造一个 Transport。
pub struct FnTransport<F> {
    f: F,
}

impl<F> FnTransport<F>
where
    F: Fn(&ChatRequest) -> Result<HttpOutcome>,
{
    pub fn new(f: F) -> Self {
        Self { f }
    }
}

impl<F> Transport for FnTransport<F>
where
    F: Fn(&ChatRequest) -> Result<HttpOutcome>,
{
    fn send(&self, request: &ChatRequest) -> Result<HttpOutcome> {
        (self.f)(request)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::EnginePreset;

    fn body(content: &str) -> String {
        serde_json::json!({
            "choices": [{ "message": { "content": content } }]
        })
        .to_string()
    }

    fn client<F>(mut cfg: TranslationConfig, f: F) -> OpenAIClient<FnTransport<F>>
    where
        F: Fn(&ChatRequest) -> Result<HttpOutcome>,
    {
        cfg.api_key = "test-key".into();
        OpenAIClient::new(cfg, FnTransport::new(f))
    }

    #[test]
    fn request_params_match_swift() {
        let c = client(TranslationConfig::default(), |_| {
            Ok(HttpOutcome { status: 200, body: body("0|你好") })
        });
        let req = c.build_request("0|Hello", "auto", "zh-CN");
        assert_eq!(req.model, "glm-4.7-flash");
        assert_eq!(req.temperature, 0.15);
        assert_eq!(req.max_tokens, 4095);
        assert_eq!(req.messages.len(), 2);
        assert_eq!(req.messages[0].role, "system");
        assert_eq!(req.messages[1].role, "user");
        assert_eq!(req.messages[1].content, "0|Hello");
        let sp = &req.messages[0].content;
        assert!(sp.contains("原文（语言自动检测）"), "prompt={}", sp);
        assert!(sp.contains("简体中文"), "prompt={}", sp);
        assert!(sp.contains("不得增删行"));
        assert!(!sp.contains("术语表"));
    }

    #[test]
    fn glossary_appended_to_prompt() {
        let cfg = TranslationConfig {
            glossary: "GLM: 不翻译".into(),
            ..TranslationConfig::default()
        };
        let c = client(cfg, |_| Ok(HttpOutcome { status: 200, body: body("0|x") }));
        let sp = c.build_request("0|x", "auto", "zh-CN").messages[0].content.clone();
        assert!(sp.contains("术语表（必须遵守）：\nGLM: 不翻译"));
    }

    #[test]
    fn translate_batch_parses_numbered_reply() {
        let c = client(TranslationConfig::default(), |_| {
            Ok(HttpOutcome { status: 200, body: body("0|你好\n1|世界") })
        });
        let items = vec![(0usize, "Hello".to_string()), (1, "World".to_string())];
        let m = c.translate_batch(&items, "en", "zh-CN").unwrap();
        assert_eq!(m.get(&0).map(String::as_str), Some("你好"));
        assert_eq!(m.get(&1).map(String::as_str), Some("世界"));
    }

    #[test]
    fn missing_key_short_circuits_before_transport() {
        let c = OpenAIClient::new(TranslationConfig::default(), FnTransport::new(|_| {
            panic!("无 Key 时不应发起请求")
        }));
        let err = c.translate_batch(&[(0, "x".into())], "en", "zh-CN").unwrap_err();
        assert_eq!(err, TranslateError::MissingKey);
    }

    #[test]
    fn http_non_200_maps_to_http_error_with_message() {
        let c = client(TranslationConfig::default(), |_| {
            Ok(HttpOutcome { status: 429, body: r#"{"error":{"message":"overload"}}"#.into() })
        });
        let err = c.translate_batch(&[(0, "x".into())], "en", "zh-CN").unwrap_err();
        match err {
            TranslateError::Http { code, message } => {
                assert_eq!(code, 429);
                assert_eq!(message, "overload");
            }
            e => panic!("期望 Http 错误，得到 {:?}", e),
        }
    }

    #[test]
    fn non_200_without_json_falls_back_to_body() {
        let c = client(TranslationConfig::default(), |_| {
            Ok(HttpOutcome { status: 500, body: "gateway exploded".into() })
        });
        let err = c.translate_batch(&[(0, "x".into())], "en", "zh-CN").unwrap_err();
        assert!(matches!(err, TranslateError::Http { code: 500, .. }));
        assert!(err.to_string().contains("gateway exploded"));
    }

    #[test]
    fn empty_choices_maps_to_parse_error() {
        let c = client(TranslationConfig::default(), |_| {
            Ok(HttpOutcome { status: 200, body: r#"{"choices":[]}"#.into() })
        });
        let err = c.translate_batch(&[(0, "x".into())], "en", "zh-CN").unwrap_err();
        assert!(matches!(err, TranslateError::Parse(_)));
    }

    #[test]
    fn empty_items_return_empty_without_request() {
        let c = client(TranslationConfig::default(), |_| {
            panic!("空批次不应发请求")
        });
        assert!(c.translate_batch(&[], "en", "zh-CN").unwrap().is_empty());
    }

    #[test]
    fn endpoint_preset_defaults_are_used_in_config() {
        let cfg = TranslationConfig::default();
        assert_eq!(EnginePreset::detect(&cfg.endpoint), EnginePreset::Zhipu);
    }
}
