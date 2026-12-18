//! 应用状态。Swift `AppStore` 里与书库路径相关的部分下沉到这里，
//! UI 状态（选中书/当前章/弹窗开关）属于前端，不在命令层内核。

use std::path::{Path, PathBuf};

/// 命令层唯一状态：书库根目录。所有命令以此解析 <书id>/book.json 等。
#[derive(Debug, Clone, PartialEq)]
pub struct AppState {
    pub library_root: PathBuf,
}

impl AppState {
    pub fn new(library_root: impl Into<PathBuf>) -> Self {
        Self { library_root: library_root.into() }
    }

    ///  macOS 默认书库路径：~/Library/Application Support/TransRead/Library。
    ///  Tauri 阶段可由前端/config 覆盖，故这里只提供便利构造，不硬编码进命令。
    pub fn default_macos_library() -> Option<Self> {
        std::env::var("HOME").ok().map(|home| {
            Self::new(PathBuf::from(home).join("Library/Application Support/TransRead/Library"))
        })
    }

    /// 解析默认书库根目录：`TRANSREAD_LIBRARY` 环境变量优先（便于测试/多书库），
    /// 否则按平台约定：macOS 沿用 Swift 版路径以直接复用现有书库；
    /// Windows 用 %APPDATA%\TransRead\Library；其余用 $XDG_DATA_HOME 或 ~/.local/share/TransRead/Library。
    /// 都取不到时回落到当前目录下的 `library`。
    pub fn resolve_default() -> Self {
        Self::resolve(
            std::env::var("TRANSREAD_LIBRARY").ok().as_deref(),
            std::env::var("HOME").ok().as_deref(),
            std::env::var("APPDATA").ok().as_deref(),
            std::env::var("XDG_DATA_HOME").ok().as_deref(),
        )
    }

    /// `resolve_default` 的纯函数版，便于单元测试。
    pub fn resolve(
        env_override: Option<&str>,
        home: Option<&str>,
        appdata: Option<&str>,
        xdg_data_home: Option<&str>,
    ) -> Self {
        if let Some(path) = env_override.filter(|s| !s.is_empty()) {
            return Self::new(path);
        }

        #[cfg(target_os = "macos")]
        if let Some(home) = home.filter(|s| !s.is_empty()) {
            return Self::new(PathBuf::from(home).join("Library/Application Support/TransRead/Library"));
        }

        #[cfg(target_os = "windows")]
        if let Some(appdata) = appdata.filter(|s| !s.is_empty()) {
            return Self::new(PathBuf::from(appdata).join("TransRead").join("Library"));
        }

        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            if let Some(xdg) = xdg_data_home.filter(|s| !s.is_empty()) {
                return Self::new(PathBuf::from(xdg).join("TransRead").join("Library"));
            }
            if let Some(home) = home.filter(|s| !s.is_empty()) {
                return Self::new(
                    PathBuf::from(home)
                        .join(".local")
                        .join("share")
                        .join("TransRead")
                        .join("Library"),
                );
            }
        }
        // 非目标平台分支用不到的变量，避免未使用参数警告
        let _ = (home, appdata, xdg_data_home);

        Self::new(PathBuf::from("library"))
    }

    pub fn book_dir(&self, id: &str) -> PathBuf {
        self.library_root.join(id)
    }

    pub fn book_json(&self, id: &str) -> PathBuf {
        self.book_dir(id).join("book.json")
    }

    pub fn transread_dir(&self, id: &str) -> PathBuf {
        self.book_dir(id).join(".transread")
    }

    pub fn exists(&self) -> bool {
        self.library_root.is_dir()
    }

    pub fn root(&self) -> &Path {
        &self.library_root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_override_wins() {
        let s = AppState::resolve(Some("/custom/library"), Some("/home/u"), None, None);
        assert_eq!(s.root(), Path::new("/custom/library"));
    }

    #[test]
    fn empty_override_falls_back_to_platform_default() {
        let s = AppState::resolve(Some(""), Some("/home/u"), None, None);
        #[cfg(target_os = "macos")]
        assert_eq!(
            s.root(),
            Path::new("/home/u/Library/Application Support/TransRead/Library")
        );
    }

    #[test]
    fn no_override_no_home_falls_back_to_relative_library() {
        let s = AppState::resolve(None, None, None, None);
        assert_eq!(s.root(), Path::new("library"));
    }
}
