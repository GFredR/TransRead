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
