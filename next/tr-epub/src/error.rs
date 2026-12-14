//! tr-epub 统一错误类型。不使用 unwrap / expect（遵循项目规范五.1）。

use std::fmt;

#[derive(Debug)]
pub enum EpubError {
    Io(std::io::Error),
    Zip(zip::result::ZipError),
    Xml(quick_xml::Error),
    XmlAttr(quick_xml::events::attributes::AttrError),
    /// 结构不合法或缺少必需条目
    Invalid(String),
}

impl fmt::Display for EpubError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "I/O 错误: {}", e),
            Self::Zip(e) => write!(f, "ZIP 错误: {}", e),
            Self::Xml(e) => write!(f, "XML 错误: {}", e),
            Self::XmlAttr(e) => write!(f, "XML 属性错误: {}", e),
            Self::Invalid(s) => write!(f, "EPUB 结构错误: {}", s),
        }
    }
}

impl std::error::Error for EpubError {}

impl From<std::io::Error> for EpubError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<zip::result::ZipError> for EpubError {
    fn from(e: zip::result::ZipError) -> Self {
        Self::Zip(e)
    }
}

impl From<quick_xml::Error> for EpubError {
    fn from(e: quick_xml::Error) -> Self {
        Self::Xml(e)
    }
}

impl From<quick_xml::events::attributes::AttrError> for EpubError {
    fn from(e: quick_xml::events::attributes::AttrError) -> Self {
        Self::XmlAttr(e)
    }
}

pub type Result<T> = std::result::Result<T, EpubError>;
