//! tr-translate 统一错误类型。对齐 Swift `AppError` 的语义分类，
//! 让引擎层能精确区分「Key 缺失 / HTTP 401·403·429 / 解析失败 / IO / 取消」。
//!
//! 遵循项目规范：不使用 unwrap / expect。

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TranslateError {
    /// 尚未配置 API Key
    MissingKey,
    /// HTTP 非 200。code 用于 401/403 终止、429 降级/退避判定
    Http { code: u16, message: String },
    /// 响应结构不合法 / 接口地址无效 / 无译文内容
    Parse(String),
    /// 文件系统读写错误（translations.json）
    Io(String),
    /// 网络传输失败（连接拒绝 / 超时 / TLS 等）——引擎按可重试处理
    Network(String),
    /// 任务被取消（对应 Swift CancellationError）
    Cancelled,
}

impl fmt::Display for TranslateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingKey => write!(f, "尚未配置 API Key"),
            Self::Http { code, message } => write!(f, "接口错误 ({}): {}", code, message),
            Self::Parse(s) => write!(f, "解析失败: {}", s),
            Self::Io(s) => write!(f, "文件读写错误: {}", s),
            Self::Network(s) => write!(f, "网络错误: {}", s),
            Self::Cancelled => write!(f, "任务已取消"),
        }
    }
}

impl std::error::Error for TranslateError {}

impl From<std::io::Error> for TranslateError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e.to_string())
    }
}

impl From<serde_json::Error> for TranslateError {
    fn from(e: serde_json::Error) -> Self {
        Self::Parse(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, TranslateError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_error_carries_code_for_retry_decision() {
        let e = TranslateError::Http { code: 429, message: "overload".into() };
        match e {
            TranslateError::Http { code, .. } => assert_eq!(code, 429),
            _ => panic!("类型匹配失败"),
        }
    }

    #[test]
    fn io_from_std_error() {
        let e = std::io::Error::new(std::io::ErrorKind::NotFound, "no file");
        let t: TranslateError = e.into();
        assert!(matches!(t, TranslateError::Io(_)));
    }
}
