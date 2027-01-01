//! 翻译配置与 API Key 的本地存储（阶段 3C，纯文件逻辑、可离线测试）。
//!
//! 与 Swift 版的对齐关系：
//! - 应用支持目录：macOS `~/Library/Application Support/TransRead`（与 Swift `AppPaths.appSupport` 相同）；
//! - API Key 文件：`<应用支持目录>/glm-api-key`，权限 0600（与 Swift `SecretStore` 共用同一文件）；
//! - 配置文件：`<应用支持目录>/translation-config.json`（camelCase，字段同 Swift `TranslationConfig`，
//!   不含 `apiKey`）。Swift 版配置存 UserDefaults（`transread.glm.config`），Rust 版暂不读取
//!   UserDefaults 二进制 plist，改用独立 JSON 文件；Key 文件与书库完全共享。
//!
//! 目录可用环境变量 `TRANSREAD_APP_SUPPORT` 覆盖（测试 / 多环境）。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tr_translate::TranslationConfig;

use crate::error::{CommandError, Result};

/// 配置文件与 Key 文件的目录集合。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsPaths {
    dir: PathBuf,
}

impl SettingsPaths {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// 解析默认应用支持目录：`TRANSREAD_APP_SUPPORT` 优先，否则按平台约定。
    pub fn resolve_default() -> Self {
        Self::resolve(
            std::env::var("TRANSREAD_APP_SUPPORT").ok().as_deref(),
            std::env::var("HOME").ok().as_deref(),
            std::env::var("APPDATA").ok().as_deref(),
            std::env::var("XDG_CONFIG_HOME").ok().as_deref(),
        )
    }

    /// `resolve_default` 的纯函数版，便于单元测试。
    pub fn resolve(
        env_override: Option<&str>,
        home: Option<&str>,
        appdata: Option<&str>,
        xdg_config_home: Option<&str>,
    ) -> Self {
        if let Some(path) = env_override.filter(|s| !s.is_empty()) {
            return Self::new(path);
        }

        #[cfg(target_os = "macos")]
        if let Some(home) = home.filter(|s| !s.is_empty()) {
            return Self::new(PathBuf::from(home).join("Library/Application Support/TransRead"));
        }

        #[cfg(target_os = "windows")]
        if let Some(appdata) = appdata.filter(|s| !s.is_empty()) {
            return Self::new(PathBuf::from(appdata).join("TransRead"));
        }

        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            if let Some(xdg) = xdg_config_home.filter(|s| !s.is_empty()) {
                return Self::new(PathBuf::from(xdg).join("TransRead"));
            }
            if let Some(home) = home.filter(|s| !s.is_empty()) {
                return Self::new(PathBuf::from(home).join(".config").join("TransRead"));
            }
        }
        let _ = (home, appdata, xdg_config_home);

        Self::new(PathBuf::from("TransRead"))
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn config_file(&self) -> PathBuf {
        self.dir.join("translation-config.json")
    }

    pub fn key_file(&self) -> PathBuf {
        self.dir.join("glm-api-key")
    }

    /// 读取 API Key 文件（去首尾空白；空文件视为未配置）。
    pub fn read_key(&self) -> Option<String> {
        let content = fs::read_to_string(self.key_file()).ok()?;
        let trimmed = content.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    }

    /// 写入 API Key（0600）。传入空白字符串等同于删除 Key 文件。
    pub fn write_key(&self, key: &str) -> Result<()> {
        let trimmed = key.trim();
        if trimmed.is_empty() {
            return match fs::remove_file(self.key_file()) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(CommandError::Io(e.to_string())),
            };
        }
        fs::create_dir_all(&self.dir)?;
        write_private_file(&self.key_file(), trimmed.as_bytes())
    }

    /// 写入配置 JSON（自动跳过 apiKey）。先写临时文件再改名，避免写一半损坏。
    pub fn save_config(&self, config: &TranslationConfig) -> Result<()> {
        fs::create_dir_all(&self.dir)?;
        let json = serde_json::to_vec_pretty(config)?;
        let tmp = self.dir.join("translation-config.json.tmp");
        fs::write(&tmp, json)?;
        fs::rename(&tmp, self.config_file())
            .map_err(|e| CommandError::Io(format!("保存配置失败: {}", e)))?;
        Ok(())
    }
}

/// 0600 权限写文件（非 Unix 平台退化为普通写入）。
fn write_private_file(path: &Path, bytes: &[u8]) -> Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)
            .map_err(|e| CommandError::Io(e.to_string()))?;
        file.write_all(bytes).map_err(|e| CommandError::Io(e.to_string()))?;
        // 文件已存在时 mode() 不会收紧旧权限，这里显式 set_permissions
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
            .map_err(|e| CommandError::Io(e.to_string()))?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        fs::write(path, bytes).map_err(|e| CommandError::Io(e.to_string()))
    }
}

/// 读取完整配置（含 API Key 注入，仅供内核使用，不直接回传前端）。
/// 配置缺失或损坏时回落默认值（对齐 Swift 的容错加载）。
pub fn load_config(paths: &SettingsPaths) -> Result<TranslationConfig> {
    let mut config = match fs::read(paths.config_file()) {
        Ok(bytes) => serde_json::from_slice::<TranslationConfig>(&bytes).unwrap_or_default(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => TranslationConfig::default(),
        Err(e) => return Err(CommandError::Io(e.to_string())),
    };
    if let Some(key) = paths.read_key() {
        config.api_key = key;
    }
    Ok(config)
}

/// 回传前端的设置视图：不含 Key 明文，仅给 `hasKey`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranslationSettingsDto {
    pub endpoint: String,
    pub model: String,
    pub glossary: String,
    #[serde(rename = "sourceLanguage")]
    pub source_language: String,
    #[serde(rename = "targetLanguage")]
    pub target_language: String,
    #[serde(rename = "hasKey")]
    pub has_key: bool,
}

impl TranslationSettingsDto {
    pub fn from_config(config: &TranslationConfig) -> Self {
        Self {
            endpoint: config.endpoint.clone(),
            model: config.model.clone(),
            glossary: config.glossary.clone(),
            source_language: config.source_language.clone(),
            target_language: config.target_language.clone(),
            has_key: config.has_key(),
        }
    }
}

/// 保存设置的入参。`apiKey` 留空表示沿用已保存的 Key（不覆盖）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SaveSettingsInput {
    pub endpoint: String,
    pub model: String,
    #[serde(default)]
    pub glossary: String,
    #[serde(rename = "sourceLanguage", default = "default_source")]
    pub source_language: String,
    #[serde(rename = "targetLanguage", default = "default_target")]
    pub target_language: String,
    /// 留空表示不改动已保存的 Key
    #[serde(rename = "apiKey", default)]
    pub api_key: String,
}

fn default_source() -> String {
    "auto".to_string()
}

fn default_target() -> String {
    "zh-CN".to_string()
}

/// 读取设置视图（含 hasKey）。
pub fn load_settings(paths: &SettingsPaths) -> Result<TranslationSettingsDto> {
    let config = load_config(paths)?;
    Ok(TranslationSettingsDto::from_config(&config))
}

/// 保存设置：非空 Key 写入 0600 文件，其余字段写 JSON；返回最新视图。
pub fn save_settings(paths: &SettingsPaths, input: &SaveSettingsInput) -> Result<TranslationSettingsDto> {
    let key = input.api_key.trim();
    if !key.is_empty() {
        paths.write_key(key)?;
    }
    let source = input.source_language.trim();
    let target = input.target_language.trim();
    let config = TranslationConfig {
        endpoint: input.endpoint.trim().to_string(),
        model: input.model.trim().to_string(),
        glossary: input.glossary.clone(),
        source_language: if source.is_empty() { default_source() } else { source.to_string() },
        target_language: if target.is_empty() { default_target() } else { target.to_string() },
        api_key: String::new(),
    };
    paths.save_config(&config)?;
    load_settings(paths)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tr_translate::EnginePreset;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir()
            .join(format!("tr-app-settings-{}-{}", tag, std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn missing_files_fall_back_to_default_config() {
        let dir = temp_dir("missing");
        let paths = SettingsPaths::new(&dir);
        let dto = load_settings(&paths).unwrap();
        assert_eq!(dto.endpoint, EnginePreset::Zhipu.endpoint());
        assert_eq!(dto.model, "glm-4.7-flash");
        assert_eq!(dto.source_language, "auto");
        assert_eq!(dto.target_language, "zh-CN");
        assert!(!dto.has_key);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_and_load_roundtrip_writes_key_separately() {
        let dir = temp_dir("roundtrip");
        let paths = SettingsPaths::new(&dir);
        let input = SaveSettingsInput {
            endpoint: " https://api.deepseek.com/chat/completions ".into(),
            model: " deepseek-chat ".into(),
            glossary: "LLM=大语言模型".into(),
            source_language: "en".into(),
            target_language: "zh-CN".into(),
            api_key: " sk-secret ".into(),
        };
        let dto = save_settings(&paths, &input).unwrap();
        assert_eq!(dto.endpoint, "https://api.deepseek.com/chat/completions");
        assert_eq!(dto.model, "deepseek-chat");
        assert!(dto.has_key);

        // 配置 JSON 不含 Key；Key 在独立文件
        let raw = fs::read_to_string(paths.config_file()).unwrap();
        assert!(!raw.contains("sk-secret"), "配置不得写入 Key: {}", raw);
        assert!(!raw.contains("apiKey"));
        assert_eq!(paths.read_key().as_deref(), Some("sk-secret"));

        let config = load_config(&paths).unwrap();
        assert_eq!(config.api_key, "sk-secret");
        assert_eq!(config.glossary, "LLM=大语言模型");
        assert_eq!(config.source_language, "en");
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn key_file_is_0600() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir("perm");
        let paths = SettingsPaths::new(&dir);
        paths.write_key("k-123").unwrap();
        let mode = fs::metadata(paths.key_file()).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "Key 文件权限应为 0600，实际 {:o}", mode);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn empty_key_in_input_keeps_existing_key() {
        let dir = temp_dir("keepkey");
        let paths = SettingsPaths::new(&dir);
        paths.write_key("existing-key").unwrap();
        let input = SaveSettingsInput {
            endpoint: EnginePreset::OpenAI.endpoint().into(),
            model: "gpt-4o-mini".into(),
            glossary: String::new(),
            source_language: String::new(), // 空回落 auto
            target_language: String::new(), // 空回落 zh-CN
            api_key: "   ".into(),
        };
        let dto = save_settings(&paths, &input).unwrap();
        assert!(dto.has_key);
        assert_eq!(dto.source_language, "auto");
        assert_eq!(dto.target_language, "zh-CN");
        assert_eq!(paths.read_key().as_deref(), Some("existing-key"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn empty_key_file_is_treated_as_missing() {
        let dir = temp_dir("emptykey");
        let paths = SettingsPaths::new(&dir);
        fs::write(paths.key_file(), "  \n").unwrap();
        assert!(paths.read_key().is_none());
        assert!(!load_settings(&paths).unwrap().has_key);
        // 空白写 key = 删除文件
        paths.write_key("   ").unwrap();
        assert!(!paths.key_file().exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_config_file_falls_back_to_defaults() {
        let dir = temp_dir("corrupt");
        let paths = SettingsPaths::new(&dir);
        fs::write(paths.config_file(), b"{not json").unwrap();
        let dto = load_settings(&paths).unwrap();
        assert_eq!(dto.endpoint, EnginePreset::Zhipu.endpoint());
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_default_path_matches_swift_app_support() {
        let p = SettingsPaths::resolve(None, Some("/Users/u"), None, None);
        assert_eq!(p.dir(), Path::new("/Users/u/Library/Application Support/TransRead"));
        assert_eq!(p.key_file(), Path::new("/Users/u/Library/Application Support/TransRead/glm-api-key"));
        let env = SettingsPaths::resolve(Some("/custom"), Some("/Users/u"), None, None);
        assert_eq!(env.dir(), Path::new("/custom"));
    }
}
