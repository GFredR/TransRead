//! EPUB 结构解析：container.xml → OPF → manifest / spine / 元数据。
//!
//! 与 Swift `EpubParser` 逐字段对齐：
//!   - href 做百分号解码（Swift `removingPercentEncoding`）
//!   - 章节只取 spine 中 media-type 含 "xhtml" 的 item
//!   - cover 优先 properties 含 "cover-image"，其次 meta[name=cover]
//!   - contentHash = SHA256(title \n author \n chapters.join("\n")) 前 12 位
//!
//! 本模块只读取 zip 内的两个小 XML，不解压整本书；

use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use quick_xml::events::Event;
use quick_xml::reader::Reader;
use tr_core::identity_hash;
use zip::ZipArchive;

use crate::error::{EpubError, Result};

/// 解析出的书目元数据（不含运行时字段 id / addedAt / currentChapter）。
/// 调用方按需要组装 `tr_core::Book`：
/// `meta.into_book(id, added_at)`。
#[derive(Debug, Clone, PartialEq)]
pub struct EpubMeta {
    pub title: String,
    pub author: String,
    /// 相对书根，如 "OEBPS"；扁平 EPUB 为空串
    pub opf_dir: String,
    /// 相对 opf_dir 的章节 href，已百分号解码，spine 顺序
    pub chapters: Vec<String>,
    /// 相对书根的封面路径，如 "OEBPS/images/cover.jpg"
    pub cover_href: Option<String>,
    /// 与 Swift Book.identityHash 一致
    pub content_hash: String,
}

impl EpubMeta {
    pub fn into_book(self, id: String, added_at: f64) -> tr_core::Book {
        tr_core::Book {
            id,
            title: self.title,
            author: self.author,
            cover_href: self.cover_href,
            opf_dir: self.opf_dir,
            chapters: self.chapters,
            added_at,
            current_chapter: Some(0),
            content_hash: Some(self.content_hash),
        }
    }
}

#[derive(Debug, Clone)]
struct ManifestItem {
    href: String,
    media_type: String,
    properties: String,
}

/// 从 EPUB 文件直接解析元数据（不落盘解包）。
/// `fallback_title` 通常是源文件名去扩展名，与 Swift 一致。
pub fn parse_epub_file(source: &Path, fallback_title: &str) -> Result<EpubMeta> {
    let mut archive = ZipArchive::new(File::open(source)?)?;

    let container = read_text(&mut archive, "META-INF/container.xml")?;
    let opf_rel = parse_container(&container)?;
    let opf = read_text(&mut archive, &opf_rel)?;

    parse_opf(&opf, &opf_rel, fallback_title)
}

/// 解包 EPUB 到目标目录（对应 Swift `ditto -x -k`）。
/// `mimetype` 等所有条目原样解出，不做任何改写。
pub fn unpack(source: &Path, dest: &Path) -> Result<()> {
    std::fs::create_dir_all(dest)?;
    let mut archive = ZipArchive::new(File::open(source)?)?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let name = entry.name().to_string();
        // 防 zip-slip：拒绝绝对路径与向上穿越
        let rel = Path::new(&name);
        if rel.is_absolute() || rel.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
            return Err(EpubError::Invalid(format!("不安全的 zip 条目路径: {}", name)));
        }
        let out = dest.join(rel);
        if entry.is_dir() {
            std::fs::create_dir_all(&out)?;
        } else {
            if let Some(parent) = out.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut buf = Vec::new();
            entry.read_to_end(&mut buf)?;
            std::fs::write(&out, &buf)?;
        }
    }
    Ok(())
}

/// 从已解包目录解析（对应 Swift importEpub 的解包后流程）。
pub fn parse_unpacked(root: &Path, fallback_title: &str) -> Result<EpubMeta> {
    let container = std::fs::read_to_string(root.join("META-INF/container.xml"))?;
    let opf_rel = parse_container(&container)?;
    let opf = std::fs::read_to_string(root.join(percent_decode(&opf_rel)))?;
    parse_opf(&opf, &opf_rel, fallback_title)
}

/// 章节文件相对书根的完整路径（root / opfDir / href）。
/// 接受 opf_dir 字符串而非 EpubMeta，这样 Book 与 EpubMeta 都能复用。
pub fn chapter_path(root: &Path, opf_dir: &str, href: &str) -> PathBuf {
    if opf_dir.is_empty() {
        root.join(href)
    } else {
        root.join(opf_dir).join(href)
    }
}

fn read_text(archive: &mut ZipArchive<File>, name: &str) -> Result<String> {
    let mut entry = archive.by_name(name)?;
    let mut buf = Vec::new();
    entry.read_to_end(&mut buf)?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// 从 container.xml 提取 OPF 的 full-path。
fn parse_container(xml: &str) -> Result<String> {
    let mut reader = Reader::from_str(xml);
    let mut opf_path: Option<String> = None;
    loop {
        match reader.read_event() {
            // 自闭合标签（<rootfile .../>）由 quick-xml 派发为 Empty，不是 Start
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) if e.name().as_ref() == b"rootfile" => {
                for attr in e.attributes() {
                    let attr = attr?;
                    if attr.key.as_ref() == b"full-path" {
                        opf_path = Some(String::from_utf8_lossy(&attr.value).into_owned());
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(EpubError::Xml(e)),
            _ => {}
        }
    }
    opf_path.ok_or_else(|| EpubError::Invalid("container.xml 缺少 rootfile full-path".into()))
}

/// 解析 OPF：manifest、spine、dc:title / dc:creator、cover meta。
fn parse_opf(xml: &str, opf_rel: &str, fallback_title: &str) -> Result<EpubMeta> {
    let mut reader = Reader::from_str(xml);
    // Swift XMLParser 的 foundCharacters 会保留原文空白，这里不裁剪文本
    reader.config_mut().trim_text(false);

    let mut items: HashMap<String, ManifestItem> = HashMap::new();
    let mut spine: Vec<String> = Vec::new();
    let mut title: Option<String> = None;
    let mut author: Option<String> = None;
    let mut cover_meta_id: Option<String> = None;
    let mut text_buffer = String::new();

    loop {
        match reader.read_event() {
            // OPF 的 <item/>、<itemref/>、<meta/> 通常都是自闭合，必须同时处理 Empty
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                let qname = e.name();
                let name = qname.as_ref();
                if name == b"item" {
                    let mut id = String::new();
                    let mut href = String::new();
                    let mut media_type = String::new();
                    let mut properties = String::new();
                    for attr in e.attributes() {
                        let attr = attr?;
                        let value = String::from_utf8_lossy(&attr.value).into_owned();
                        match attr.key.as_ref() {
                            b"id" => id = value,
                            b"href" => href = value,
                            b"media-type" => media_type = value,
                            b"properties" => properties = value,
                            _ => {}
                        }
                    }
                    if !id.is_empty() {
                        items.insert(
                            id,
                            ManifestItem {
                                href,
                                media_type,
                                properties,
                            },
                        );
                    }
                } else if name == b"itemref" {
                    for attr in e.attributes() {
                        let attr = attr?;
                        if attr.key.as_ref() == b"idref" {
                            spine.push(String::from_utf8_lossy(&attr.value).into_owned());
                        }
                    }
                } else if name == b"meta" {
                    let mut is_cover = false;
                    for attr in e.attributes() {
                        let attr = attr?;
                        if attr.key.as_ref() == b"name" && attr.value.as_ref() == b"cover" {
                            is_cover = true;
                        }
                        if is_cover && attr.key.as_ref() == b"content" {
                            cover_meta_id = Some(String::from_utf8_lossy(&attr.value).into_owned());
                        }
                    }
                } else if name == b"title" || name == b"dc:title" {
                    text_buffer.clear();
                } else if name == b"creator" || name == b"dc:creator" {
                    text_buffer.clear();
                }
            }
            Ok(Event::Text(e)) => {
                text_buffer.push_str(&e.unescape()?);
            }
            Ok(Event::End(e)) => {
                let qname = e.name();
                let name = qname.as_ref();
                if name == b"title" || name == b"dc:title" {
                    let t = text_buffer.trim().to_string();
                    if title.is_none() && !t.is_empty() {
                        title = Some(t);
                    }
                } else if name == b"creator" || name == b"dc:creator" {
                    let a = text_buffer.trim().to_string();
                    if author.is_none() && !a.is_empty() {
                        author = Some(a);
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(EpubError::Xml(e)),
            _ => {}
        }
    }

    let opf_dir = Path::new(opf_rel)
        .parent()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    let opf_dir = if opf_dir == "." {
        String::new()
    } else {
        opf_dir
    };

    // spine → chapters：只取 xhtml，href 百分号解码
    let mut chapters = Vec::new();
    for idref in &spine {
        if let Some(item) = items.get(idref) {
            if item.media_type.contains("xhtml") {
                chapters.push(percent_decode(&item.href));
            }
        }
    }
    if chapters.is_empty() {
        return Err(EpubError::Invalid("spine 中没有可读章节".into()));
    }

    // cover：properties 含 cover-image 优先，其次 meta[name=cover] 指向的 id
    let cover_item = items
        .values()
        .find(|i| i.properties.contains("cover-image"))
        .or_else(|| cover_meta_id.as_deref().and_then(|id| items.get(id)));
    let cover_href = cover_item.map(|item| {
        let href = percent_decode(&item.href);
        if opf_dir.is_empty() {
            href
        } else {
            format!("{}/{}", opf_dir, href)
        }
    });

    let title = title.unwrap_or_else(|| fallback_title.to_string());
    let author = author.unwrap_or_else(|| "未知作者".to_string());
    let content_hash = identity_hash(&title, &author, &chapters);

    Ok(EpubMeta {
        title,
        author,
        opf_dir,
        chapters,
        cover_href,
        content_hash,
    })
}

/// 百分号解码，与 Swift `removingPercentEncoding` 对齐（UTF-8）。
fn percent_decode(input: &str) -> String {
    fn hex(b: u8) -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    }
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn container_extracts_opf_path() {
        let xml = r#"<?xml version="1.0"?><container version="1.0"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#;
        assert_eq!(parse_container(xml).unwrap(), "OEBPS/content.opf");
    }

    #[test]
    fn percent_decode_handles_utf8_and_plus() {
        assert_eq!(percent_decode("chapter%201.xhtml"), "chapter 1.xhtml");
        assert_eq!(percent_decode("%E4%B8%AD%E6%96%87.xhtml"), "中文.xhtml");
        assert_eq!(percent_decode("a+b.xhtml"), "a+b.xhtml");
    }

    #[test]
    fn opf_parses_spine_title_author_and_cover() {
        let opf = r#"<?xml version="1.0"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>Test Book</dc:title>
    <dc:creator>Jane Doe</dc:creator>
    <meta name="cover" content="coverimg"/>
  </metadata>
  <manifest>
    <item id="c1" href="xhtml/ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="c2" href="xhtml/ch%202.xhtml" media-type="application/xhtml+xml"/>
    <item id="css" href="style.css" media-type="text/css"/>
    <item id="coverimg" href="images/cover.jpg" media-type="image/jpeg" properties="cover-image"/>
  </manifest>
  <spine><itemref idref="c1"/><itemref idref="css"/><itemref idref="c2"/></spine>
</package>"#;
        let meta = parse_opf(opf, "OEBPS/package.opf", "fallback").unwrap();
        assert_eq!(meta.title, "Test Book");
        assert_eq!(meta.author, "Jane Doe");
        assert_eq!(meta.opf_dir, "OEBPS");
        assert_eq!(meta.chapters, vec!["xhtml/ch1.xhtml", "xhtml/ch 2.xhtml"]);
        assert_eq!(meta.cover_href.as_deref(), Some("OEBPS/images/cover.jpg"));
        assert_eq!(meta.content_hash, identity_hash("Test Book", "Jane Doe", &meta.chapters));
    }

    #[test]
    fn opf_falls_back_to_filename_and_unknown_author() {
        let opf = r#"<package><manifest><item id="c" href="c.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c"/></spine></package>"#;
        let meta = parse_opf(opf, "content.opf", "MyBook").unwrap();
        assert_eq!(meta.title, "MyBook");
        assert_eq!(meta.author, "未知作者");
        assert!(meta.opf_dir.is_empty());
        assert_eq!(meta.chapters, vec!["c.xhtml"]);
    }
}
