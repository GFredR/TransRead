//! XHTML 段落提取与译文注入，逐逻辑移植 Swift `HtmlTool`。
//!
//! 阶段 1 只保证**导出模式**（full_css=false, paged=false）与 Swift 逐字节一致：
//!   - 双语：段尾插入 `<span class="tr-zh">译文</span>`
//!   - 纯译文：段内 HTML 整体替换为转义后的译文
//!   - 只注入一小段 .tr-zh 样式到 <head> 之后
//!
//! 阅读器的分页 CSS / JS / 主题覆盖属于阶段 4，这里保留接口但不注入。
//!
//! 注意：Rust `regex` 不支持反向引用 `</\1>`，Swift 的块级正则用
//! 按标签拆分的多条等价正则实现（p / h1..h6 / li 各自闭合），行为一致。

use std::sync::OnceLock;

use regex::Regex;
use tr_core::DisplayMode;

/// 提取到的可翻译段落。字节偏移（UTF-8），与 Swift 的 NSRange 语义等价。
#[derive(Debug, Clone, PartialEq)]
pub struct HtmlParagraph {
    pub index: usize,
    pub plain_text: String,
    /// `<p ...>...</p>` 整体字节范围
    pub block: (usize, usize),
    /// 开标签内部内容字节范围
    pub inner: (usize, usize),
    pub tag: String,
}

struct Candidate {
    block: (usize, usize),
    inner: (usize, usize),
    tag: String,
}

fn block_patterns() -> &'static [(Regex, String)] {
    static CACHE: OnceLock<Vec<(Regex, String)>> = OnceLock::new();
    CACHE.get_or_init(|| {
        let mut out = Vec::new();
        let tags: Vec<String> = std::iter::once("p".to_string())
            .chain((1..=6).map(|n| format!("h{}", n)))
            .chain(std::iter::once("li".to_string()))
            .collect();
        for tag in tags {
            let pattern = format!(r"(?is)<{}(\s[^>]*)?>([\s\S]*?)</{}>", tag, tag);
            let re = Regex::new(&pattern).unwrap_or_else(|e| {
                panic!("无效块级正则 {}: {}", pattern, e)
            });
            out.push((re, tag));
        }
        out
    })
}

fn nested_block_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)<(p|h[1-6]|li|ul|ol|pre|table|div)[\s>/]").unwrap())
}

fn inline_code_patterns() -> &'static [Regex] {
    static CACHE: OnceLock<Vec<Regex>> = OnceLock::new();
    CACHE.get_or_init(|| {
        ["code", "pre"]
            .iter()
            .map(|t| Regex::new(&format!(r"(?is)<{}(\s[^>]*)?>([\s\S]*?)</{}>", t, t)).unwrap())
            .collect()
    })
}

fn br_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)<br\s*/?>").unwrap())
}

fn any_tag_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"<[^>]+>").unwrap())
}

fn whitespace_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\s+").unwrap())
}

fn numeric_entity_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"&#(\d+);").unwrap())
}

fn hex_entity_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"&#x([0-9a-fA-F]+);").unwrap())
}

fn head_open_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)<head[^>]*>").unwrap())
}

/// 提取可翻译段落（p、h1-h6、li；含块级子元素的 li 跳过；pre/table 不动）。
pub fn paragraphs(html: &str) -> Vec<HtmlParagraph> {
    let mut candidates: Vec<Candidate> = Vec::new();

    for (re, tag) in block_patterns() {
        for m in re.captures_iter(html) {
            let whole = m.get(0).unwrap();
            let inner = m.get(2).unwrap();
            // Match::start()/end() 直接给出 haystack 中的绝对字节偏移（UTF-8 字符边界）
            candidates.push(Candidate {
                block: (whole.start(), whole.end()),
                inner: (inner.start(), inner.end()),
                tag: tag.clone(),
            });
        }
    }

    candidates.sort_by_key(|c| c.block.0);

    let mut result: Vec<HtmlParagraph> = Vec::new();
    for c in candidates {
        // li 若含块级子元素则跳过（其内部的 p/h 会被单独提取，避免重复翻译）
        if c.tag == "li" {
            let inner_html = &html[c.inner.0..c.inner.1];
            if nested_block_regex().is_match(inner_html) {
                continue;
            }
        }
        let text = plain_text(&html[c.inner.0..c.inner.1]);
        let trimmed = text.trim();
        // 不能要求 ASCII：纯中文/日文/俄文段落必须保留（多语言互译）
        // is_alphabetic 覆盖「至少一个字母文字」，足以排除纯数字页码与纯标点
        if trimmed.chars().count() < 2 || !trimmed.chars().any(|c| c.is_alphabetic()) {
            continue;
        }
        result.push(HtmlParagraph {
            index: result.len(),
            plain_text: trimmed.to_string(),
            block: c.block,
            inner: c.inner,
            tag: c.tag,
        });
    }
    result
}

/// 从标签内部 HTML 提取纯文本（行内 code 用反引号包裹；br 转空格）。
pub fn plain_text(inner: &str) -> String {
    let mut s = inner.to_string();
    for re in inline_code_patterns() {
        s = re
            .replace_all(&s, |caps: &regex::Captures| {
                format!("`{}`", caps.get(2).map(|m| m.as_str()).unwrap_or(""))
            })
            .into_owned();
    }
    s = br_regex().replace_all(&s, " ").into_owned();
    s = any_tag_regex().replace_all(&s, "").into_owned();
    s = decode_entities(&s);
    s = whitespace_regex().replace_all(&s, " ").into_owned();
    s.trim().to_string()
}

fn decode_entities(input: &str) -> String {
    let mut s = input.to_string();
    // 数字实体（&#123; / &#x1F600;），Swift 从后往前替换，这里用闭包等价
    s = numeric_entity_regex()
        .replace_all(&s, |caps: &regex::Captures| {
            let digits = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            match digits.parse::<u32>().ok().and_then(char::from_u32) {
                Some(ch) => ch.to_string(),
                None => caps.get(0).unwrap().as_str().to_string(),
            }
        })
        .into_owned();
    s = hex_entity_regex()
        .replace_all(&s, |caps: &regex::Captures| {
            let digits = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            match u32::from_str_radix(digits, 16).ok().and_then(char::from_u32) {
                Some(ch) => ch.to_string(),
                None => caps.get(0).unwrap().as_str().to_string(),
            }
        })
        .into_owned();
    // 命名实体；&amp; 必须最后处理
    for (ent, ch) in [
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&apos;", "'"),
        ("&nbsp;", " "),
        ("&#39;", "'"),
        ("&#34;", "\""),
    ] {
        s = s.replace(ent, ch);
    }
    s.replace("&amp;", "&")
}

/// HTML 转义（& < >），与 Swift `escapeHTML` 一致。
pub fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// 按模式注入译文 + 样式。
/// `translations` 的 key 是段落序号（十进制字符串或整数均可）。
pub struct TransformOptions<'a> {
    pub translations: &'a std::collections::BTreeMap<String, String>,
    pub mode: DisplayMode,
    /// 阅读器内完整排版（阶段 4）；导出时为 false
    pub full_css: bool,
}

/// 导出模式的核心 transform。返回注入后的 XHTML。
pub fn transform(html: &str, paragraphs: &[HtmlParagraph], opts: &TransformOptions<'_>) -> String {
    struct Edit {
        start: usize,
        end: usize,
        text: String,
    }
    let mut edits: Vec<Edit> = Vec::new();

    if opts.mode != DisplayMode::Original {
        for para in paragraphs {
            let zh = match opts.translations.get(&para.index.to_string()) {
                Some(z) if !z.is_empty() => z,
                _ => continue,
            };
            match opts.mode {
                DisplayMode::Original => {}
                DisplayMode::Bilingual => {
                    edits.push(Edit {
                        start: para.inner.1,
                        end: para.inner.1,
                        text: format!("<span class=\"tr-zh\">{}</span>", escape_html(zh)),
                    });
                }
                DisplayMode::Translated => {
                    edits.push(Edit {
                        start: para.inner.0,
                        end: para.inner.1,
                        text: escape_html(zh),
                    });
                }
            }
        }
    }

    // 阅读器锚点：阶段 4 用；导出不注入
    if opts.full_css {
        for para in paragraphs {
            let block = &html[para.block.0..para.block.1];
            if block.contains("data-pidx") {
                continue;
            }
            if let Some(gt) = block.find('>') {
                edits.push(Edit {
                    start: para.block.0 + gt,
                    end: para.block.0 + gt + 1,
                    text: format!(" data-pidx=\"{}\">", para.index),
                });
            }
        }
    }

    // 从后往前替换，偏移不会失效
    edits.sort_by_key(|e| std::cmp::Reverse(e.start));
    let mut out = html.to_string();
    for e in edits {
        out.replace_range(e.start..e.end, &e.text);
    }

    out = inject_assets(&out, opts);
    out
}

fn inject_assets(html: &str, opts: &TransformOptions<'_>) -> String {
    let mut assets = String::new();

    // 导出（full=false）时只注入译文样式，与 Swift injectAssets 的 needsTranslationStyle 分支一致
    if opts.mode == DisplayMode::Bilingual {
        assets.push_str(concat!(
            "<style>.tr-zh{display:block;color:#1e63c4;background:rgba(30,99,196,.07);",
            "border-left:3px solid rgba(30,99,196,.45);",
            "padding:3px 12px;margin:8px 0 16px;line-height:1.8;}</style>"
        ));
    }

    if assets.is_empty() {
        return html.to_string();
    }
    if let Some(m) = head_open_regex().find(html) {
        let mut out = String::with_capacity(html.len() + assets.len());
        out.push_str(&html[..m.end()]);
        out.push_str(&assets);
        out.push_str(&html[m.end()..]);
        out
    } else {
        format!("{}{}", assets, html)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_handles_code_br_and_entities() {
        let inner = r"Hello <code>x &lt; y</code><br/>  world &amp; &#x4E2D; &#39;";
        assert_eq!(plain_text(inner), "Hello `x < y` world & 中 '");
    }

    #[test]
    fn escape_html_matches_swift() {
        assert_eq!(escape_html("a&b<c>d"), "a&amp;b&lt;c&gt;d");
    }

    #[test]
    fn paragraphs_skip_pure_number_and_keep_chinese() {
        let html = "<p>12</p><p>中文段落内容</p><pre>let x = 1;\nlet y = 2;</pre><li>列表项文字</li>";
        let ps = paragraphs(html);
        assert_eq!(ps.len(), 2);
        assert_eq!(ps[0].tag, "p");
        assert_eq!(ps[0].plain_text, "中文段落内容");
        assert_eq!(ps[1].tag, "li");
        assert_eq!(ps[1].plain_text, "列表项文字");
    }

    #[test]
    fn paragraphs_li_with_block_child_is_skipped() {
        let html = "<li><p>内层段落文字</p></li>";
        let ps = paragraphs(html);
        assert_eq!(ps.len(), 1);
        assert_eq!(ps[0].tag, "p");
    }

    #[test]
    fn transform_bilingual_inserts_span_at_inner_end() {
        let html = "<html><head><title>T</title></head><body><p class=\"normal\">Hello <em>world</em></p></body></html>";
        let ps = paragraphs(html);
        let map = std::collections::BTreeMap::from([("0".to_string(), "你好 <世界>".to_string())]);
        let out = transform(html, &ps, &TransformOptions {
            translations: &map,
            mode: DisplayMode::Bilingual,
            full_css: false,
        });
        assert!(out.contains("Hello <em>world</em><span class=\"tr-zh\">你好 &lt;世界&gt;</span>"));
        assert!(out.contains("<style>.tr-zh{display:block;color:#1e63c4"));
        // 原文标签与属性不动
        assert!(out.contains("<p class=\"normal\">"));
    }

    #[test]
    fn transform_translated_replaces_inner_only() {
        let html = "<html><head></head><body><p><strong>Original text</strong></p></body></html>";
        let ps = paragraphs(html);
        let map = std::collections::BTreeMap::from([("0".to_string(), "译文 & 内容".to_string())]);
        let out = transform(html, &ps, &TransformOptions {
            translations: &map,
            mode: DisplayMode::Translated,
            full_css: false,
        });
        assert!(out.contains("<p>译文 &amp; 内容</p>"));
        assert!(!out.contains("<style>.tr-zh"));
        assert!(!out.contains("Original text"));
    }

    #[test]
    fn transform_original_is_noop_except_assets() {
        let html = "<html><head></head><body><p>Some text</p></body></html>";
        let ps = paragraphs(html);
        let map = std::collections::BTreeMap::new();
        let out = transform(html, &ps, &TransformOptions {
            translations: &map,
            mode: DisplayMode::Original,
            full_css: false,
        });
        assert_eq!(out, html);
    }
}
