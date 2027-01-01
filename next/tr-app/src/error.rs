//! 命令层统一错误。Tauri 命令要求返回值可跨 IPC 序列化，
//! 因此 `CommandError` 提供 `to_message()`（正式接入时 `#[tauri::command]` 返回 Err(String)）。

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandError {
    /// 书不存在（id 未命中书库）
    BookNotFound(String),
    /// 命令参数越界（章节号等）
    InvalidArgument(String),
    /// 磁盘 IO / 序列化
    Io(String),
    /// 翻译引擎错误（网络 / 协议 / 解析）
    Translate(String),
    /// 已有翻译任务正在进行（单任务串行）
    Busy(String),
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BookNotFound(id) => write!(f, "书籍不存在: {}", id),
            Self::InvalidArgument(s) => write!(f, "参数无效: {}", s),
            Self::Io(s) => write!(f, "读取失败: {}", s),
            Self::Translate(s) => write!(f, "翻译失败: {}", s),
            Self::Busy(id) => write!(f, "已有翻译任务在进行：{}", id),
        }
    }
}

impl std::error::Error for CommandError {}

/// 供 Tauri 命令层序列化 (`#[tauri::command]` 返回 `Result<T, String>`)。
impl CommandError {
    pub fn to_message(&self) -> String {
        self.to_string()
    }
}

impl From<std::io::Error> for CommandError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e.to_string())
    }
}

impl From<serde_json::Error> for CommandError {
    fn from(e: serde_json::Error) -> Self {
        Self::Io(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, CommandError>;
