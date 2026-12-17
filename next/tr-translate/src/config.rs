//! 翻译配置与服务商预设，逐字段移植 Swift `OpenAIClient.swift` 上半部分 + `TranslationEngine.swift`。
//!
//! 序列化 key 用 camelCase，与 Swift 落盘/迁移的 UserDefaults JSON 对齐：
//!   endpoint / model / glossary / sourceLanguage / targetLanguage
//! API Key 不参与 serde（Swift 端走 SecretStore 0600 文件），由调用方注入。

use serde::{Deserialize, Serialize};

/// 与 Swift `TranslationConfig` 默认值一致。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranslationConfig {
    #[serde(default = "default_endpoint")]
    pub endpoint: String,
    #[serde(default = "default_model")]
    pub model: String,
    #[serde(default)]
    pub glossary: String,
    #[serde(default = "default_source", rename = "sourceLanguage")]
    pub source_language: String,
    #[serde(default = "default_target", rename = "targetLanguage")]
    pub target_language: String,
    /// 仅内存持有，不序列化（对齐 Swift CodingKeys 不含 apiKey）。
    #[serde(skip)]
    pub api_key: String,
}

fn default_endpoint() -> String { EnginePreset::Zhipu.endpoint().to_string() }
fn default_model() -> String { EnginePreset::Zhipu.model().to_string() }
fn default_source() -> String { "auto".to_string() }
fn default_target() -> String { "zh-CN".to_string() }

impl Default for TranslationConfig {
    fn default() -> Self {
        Self {
            endpoint: default_endpoint(),
            model: default_model(),
            glossary: String::new(),
            source_language: default_source(),
            target_language: default_target(),
            api_key: String::new(),
        }
    }
}

impl TranslationConfig {
    /// 反序列化后填充缺失字段的兜底（Swift init(from:) 用 decodeIfPresent ?? 默认值）。
    pub fn from_json_with_defaults(data: &[u8]) -> serde_json::Result<Self> {
        serde_json::from_slice(data)
    }

    pub fn has_key(&self) -> bool {
        !self.api_key.trim().is_empty()
    }

    /// 智谱官方接口（免费档过载时 4.7-Flash → GLM-4-Flash 降级判定）。
    pub fn is_zhipu_endpoint(&self) -> bool {
        self.endpoint.to_lowercase().contains("bigmodel.cn")
    }
}

/// 服务商预设。预设只是「一键填表」，保存的仍是自由编辑的 config 字段。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnginePreset {
    Zhipu,
    DeepSeek,
    OpenAI,
    Ollama,
    Custom,
}

impl EnginePreset {
    pub fn label(self) -> &'static str {
        match self {
            Self::Zhipu => "智谱 GLM（免费额度）",
            Self::DeepSeek => "DeepSeek",
            Self::OpenAI => "OpenAI",
            Self::Ollama => "Ollama（本机，无需 Key）",
            Self::Custom => "自定义（OpenAI 兼容）",
        }
    }

    pub fn endpoint(self) -> &'static str {
        match self {
            Self::Zhipu => "https://open.bigmodel.cn/api/paas/v4/chat/completions",
            Self::DeepSeek => "https://api.deepseek.com/chat/completions",
            Self::OpenAI => "https://api.openai.com/v1/chat/completions",
            Self::Ollama => "http://localhost:11434/v1/chat/completions",
            Self::Custom => "",
        }
    }

    pub fn model(self) -> &'static str {
        match self {
            Self::Zhipu => "glm-4.7-flash",
            Self::DeepSeek => "deepseek-chat",
            Self::OpenAI => "gpt-4o-mini",
            Self::Ollama => "qwen2.5:7b",
            Self::Custom => "",
        }
    }

    pub fn needs_key(self) -> bool {
        !matches!(self, Self::Ollama)
    }

    /// 依据 endpoint 推断预设（设置界面回显用），对齐 Swift `EnginePreset.detect`。
    pub fn detect(endpoint: &str) -> Self {
        let e = endpoint.to_lowercase();
        if e.contains("bigmodel.cn") { return Self::Zhipu; }
        if e.contains("deepseek") { return Self::DeepSeek; }
        if e.contains("openai.com") { return Self::OpenAI; }
        if e.contains("localhost") || e.contains("127.0.0.1") { return Self::Ollama; }
        Self::Custom
    }
}

/// 语言展示名。源语言 auto = 由模型自动检测。
pub fn language_display_name(code: &str) -> &str {
    match code {
        "auto" => "原文（语言自动检测）",
        "en" => "英语",
        "zh" => "中文",
        "zh-CN" => "简体中文",
        "zh-TW" => "繁体中文",
        "ja" => "日语",
        "ko" => "韩语",
        "fr" => "法语",
        "de" => "德语",
        "es" => "西班牙语",
        "ru" => "俄语",
        "pt" => "葡萄牙语",
        "it" => "意大利语",
        _ => code,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_matches_swift_zhipu() {
        let c = TranslationConfig::default();
        assert_eq!(c.endpoint, EnginePreset::Zhipu.endpoint());
        assert_eq!(c.model, "glm-4.7-flash");
        assert_eq!(c.source_language, "auto");
        assert_eq!(c.target_language, "zh-CN");
        assert!(c.is_zhipu_endpoint());
        assert!(!c.has_key());
    }

    #[test]
    fn serde_uses_camel_case_and_never_writes_key() {
        let c = TranslationConfig {
            api_key: "secret-should-not-leak".into(),
            source_language: "en".into(),
            ..TranslationConfig::default()
        };
        let json = serde_json::to_string(&c).unwrap();
        assert!(json.contains("\"sourceLanguage\":\"en\""), "key 应为 camelCase: {}", json);
        assert!(json.contains("\"targetLanguage\""));
        assert!(!json.contains("apiKey"), "API Key 不得落盘: {}", json);
        assert!(!json.contains("secret-should-not-leak"));
    }

    #[test]
    fn deserialize_tolerates_missing_fields_like_swift() {
        // Swift decodeIfPresent ?? 默认值：缺字段要回落到预设
        let c: TranslationConfig = serde_json::from_str(r#"{"model":"deepseek-chat"}"#).unwrap();
        assert_eq!(c.model, "deepseek-chat");
        assert_eq!(c.endpoint, EnginePreset::Zhipu.endpoint());
        assert_eq!(c.target_language, "zh-CN");
    }

    #[test]
    fn preset_detection_matches_swift() {
        assert_eq!(EnginePreset::detect("https://open.bigmodel.cn/api"), EnginePreset::Zhipu);
        assert_eq!(EnginePreset::detect("http://localhost:11434/v1"), EnginePreset::Ollama);
        assert_eq!(EnginePreset::detect("https://x.example.com/v1"), EnginePreset::Custom);
        assert!(!EnginePreset::Ollama.needs_key());
    }

    #[test]
    fn language_names_cover_auto_and_targets() {
        assert_eq!(language_display_name("auto"), "原文（语言自动检测）");
        assert_eq!(language_display_name("zh-CN"), "简体中文");
        assert_eq!(language_display_name("fr"), "法语");
        assert_eq!(language_display_name("xx-custom"), "xx-custom");
    }
}
