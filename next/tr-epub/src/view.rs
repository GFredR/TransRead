//! 阅读器视图渲染（阶段 4A）：逐逻辑移植 Swift `HtmlTool` 的阅读器部分。
//!
//! 与 `html.rs`（导出模式，逐字节对齐 Swift）不同，本模块负责**阅读器内**的完整渲染：
//!   1. 资源路径改写：章节相对路径 → `../raw/<书根相对路径>`（由 Tauri `trbook` 协议提供）
//!   2. 正文内链改写：`<a href>` → `transread://chapter/<idx>[#anchor]`
//!   3. 译文注入（原文 / 双语 / 译文）+ `data-pidx` 段落锚点
//!   4. 注入阅读 CSS：基础排版、分页（CSS 多列）、深色主题覆盖、批注 mark 样式
//!   5. 注入 JS 桥：分页/翻页/锚点、链接拦截、批注、高亮回注、宿主消息监听
//!
//! 与 Swift 的差异只有一处：JS 上报改走 `window.parent.postMessage`（带 `source: 'transread'`），
//! 控制器改为接收 `{source: 'transread-host', cmd, ...}` 的 `message` 事件；
//! WKWebView 的 `window.webkit.messageHandlers.transread` 是 Swift 专属通道，Tauri 里没有。

use std::collections::BTreeMap;
use std::sync::OnceLock;

use regex::Regex;
use serde::Serialize;

use tr_core::DisplayMode;

use crate::html::{escape_html, paragraphs, HtmlParagraph};

/// 图片在视图中的前缀：视图 URL 为 `trbook://<host>/book/<id>/view/<n>`，
/// `../raw/<书根相对路径>` 解析为 `trbook://<host>/book/<id>/raw/<书根相对路径>`。
pub const ASSET_PREFIX: &str = "../raw/";

/// 视图渲染参数（对应 Swift `HtmlTool.transform` 的阅读器选项）。
#[derive(Debug, Clone, PartialEq)]
pub struct ViewOptions {
    pub mode: DisplayMode,
    pub font_scale: f64,
    /// 翻页模式（CSS 多列 + 分页 JS）；false 为滚动模式
    pub paged: bool,
    /// 双页摊开（列宽减半、gap 不变，两列铺满一屏）
    pub dual_page: bool,
    /// 阅读主题：follow / light / dark
    pub theme: String,
    /// 章节内页码记忆（1-based，Swift savePage 存 currentPage）
    pub initial_page: usize,
    /// 恢复用的段落锚点（-1 表示无）
    pub anchor_index: i32,
    /// 正文内链跳转的目标元素锚点（空表示无）
    pub link_anchor: String,
}

impl Default for ViewOptions {
    fn default() -> Self {
        Self {
            mode: DisplayMode::Bilingual,
            font_scale: 1.0,
            paged: true,
            dual_page: false,
            theme: "follow".to_string(),
            initial_page: 0,
            anchor_index: -1,
            link_anchor: String::new(),
        }
    }
}

/// 批注回注载荷（JS `transreadApply` 的输入项）。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HighlightItem {
    pub id: String,
    pub text: String,
    pub prefix: String,
    pub suffix: String,
    pub color: String,
}

// ---------------------------------------------------------------------------
// 资源路径改写
// ---------------------------------------------------------------------------

fn img_src_double() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"(?i)(<img\b[^>]*\bsrc=")([^"]+)(")"#).unwrap())
}
fn img_src_single() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"(?i)(<img\b[^>]*\bsrc=')([^']+)(')"#).unwrap())
}
fn svg_image_href() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"(?i)(<image\b[^>]*\b(?:xlink:)?href=")([^"]+)(")"#).unwrap())
}
fn link_href_double() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"(?i)(<link\b[^>]*\bhref\s*=\s*")([^"]+)(")"#).unwrap())
}
fn link_href_single() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"(?i)(<link\b[^>]*\bhref\s*=\s*')([^']+)(')"#).unwrap())
}

/// 解析单个资源地址：拼上 base_dir 后消解 `.`/`..`，加 `../raw/` 前缀。
/// 远程地址（含 `://`）、`data:`、`#` 锚点、`/` 开头原样返回（与 Swift 一致）。
pub fn resolve_asset_path(raw: &str, base_dir: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains("://")
        || trimmed.starts_with("data:")
        || trimmed.starts_with('#')
        || trimmed.starts_with('/')
    {
        return raw.to_string();
    }
    let clean = trimmed.split(['#', '?']).next().unwrap_or(trimmed);
    let combined = if base_dir.is_empty() {
        clean.to_string()
    } else {
        format!("{}/{}", base_dir, clean)
    };
    let mut stack: Vec<&str> = Vec::new();
    for part in combined.split('/') {
        match part {
            "." | "" => {}
            ".." => {
                stack.pop();
            }
            other => stack.push(other),
        }
    }
    format!("{}{}", ASSET_PREFIX, stack.join("/"))
}

fn rewrite_regex(raw_html: &str, re: &Regex, base_dir: &str) -> String {
    re.replace_all(raw_html, |caps: &regex::Captures| {
        let pre = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        let val = caps.get(2).map(|m| m.as_str()).unwrap_or("");
        let post = caps.get(3).map(|m| m.as_str()).unwrap_or("");
        let fixed = resolve_asset_path(val, base_dir);
        format!("{}{}{}", pre, fixed, post)
    })
    .into_owned()
}

/// 把 img/image 的相对 src、link 的 href 改写为相对视图 URL 的 `../raw/<书根相对路径>`。
/// - Parameter base_dir: 当前章节文件相对书籍根目录的目录（如 "OEBPS/xhtml"）
pub fn rewrite_asset_paths(html: &str, base_dir: &str) -> String {
    let mut out = rewrite_regex(html, img_src_double(), base_dir);
    out = rewrite_regex(&out, img_src_single(), base_dir);
    out = rewrite_regex(&out, svg_image_href(), base_dir);
    out = rewrite_regex(&out, link_href_double(), base_dir);
    out = rewrite_regex(&out, link_href_single(), base_dir);
    out
}

// ---------------------------------------------------------------------------
// 正文内部链接改写（移植 Swift HtmlTool.rewriteInternalLinks）
// ---------------------------------------------------------------------------

fn anchor_href_patterns() -> &'static [Regex] {
    static CACHE: OnceLock<Vec<Regex>> = OnceLock::new();
    CACHE.get_or_init(|| {
        vec![
            Regex::new(r#"(?i)(<a\b[^>]*?\bhref\s*=\s*")([^"]+)(")"#).unwrap(),
            Regex::new(r#"(?i)(<a\b[^>]*?\bhref\s*=\s*')([^']+)(')"#).unwrap(),
        ]
    })
}

fn scheme_prefix_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[a-zA-Z][a-zA-Z0-9+.-]*:").unwrap())
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// 解析单条 href 的目标：spine 内链 → `transread://chapter/<idx>[#anchor]`；
/// 不在 spine 的本地文件 → `transread://missing`；外链/同文档锚点 → None（不改写）。
fn chapter_link_target(raw: &str, chapter_dir: &str, chapters: &[String]) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    if scheme_prefix_regex().is_match(trimmed) {
        return None;
    }
    let (path_part, anchor) = match trimmed.split_once('#') {
        Some((p, a)) => (p, a),
        None => (trimmed, ""),
    };
    if path_part.is_empty() {
        return None;
    }
    let clean_path = path_part.split('?').next().unwrap_or(path_part);
    let decoded = percent_decode(clean_path);
    let combined = if chapter_dir.is_empty() {
        decoded
    } else {
        format!("{}/{}", chapter_dir, decoded)
    };
    let mut stack: Vec<&str> = Vec::new();
    for part in combined.split('/') {
        match part {
            "." | "" => {}
            ".." => {
                stack.pop();
            }
            other => stack.push(other),
        }
    }
    let resolved = stack.join("/");
    let found = chapters
        .iter()
        .position(|h| h == &resolved)
        .or_else(|| chapters.iter().position(|h| h.eq_ignore_ascii_case(&resolved)));
    match found {
        Some(idx) => Some(format!(
            "transread://chapter/{}{}",
            idx,
            if anchor.is_empty() {
                String::new()
            } else {
                format!("#{}", anchor)
            }
        )),
        None => Some("transread://missing".to_string()),
    }
}

/// 把章节正文 `<a href>` 的内部链接改写为 `transread://chapter/<idx>#<anchor>`。
/// 外链（带 scheme）与同文档锚点 `#xxx` 保持原样，由页面 JS 点击拦截另行处理。
pub fn rewrite_internal_links(html: &str, chapter_href: &str, chapters: &[String]) -> String {
    let chapter_dir = chapter_href
        .rsplit_once('/')
        .map(|(dir, _)| dir)
        .unwrap_or("");
    let mut out = html.to_string();
    for re in anchor_href_patterns() {
        out = re
            .replace_all(&out, |caps: &regex::Captures| {
                let pre = caps.get(1).map(|m| m.as_str()).unwrap_or("");
                let raw = caps.get(2).map(|m| m.as_str()).unwrap_or("");
                let post = caps.get(3).map(|m| m.as_str()).unwrap_or("");
                match chapter_link_target(raw, chapter_dir, chapters) {
                    Some(target) if target != raw => format!("{}{}{}", pre, target, post),
                    _ => format!("{}{}{}", pre, raw, post),
                }
            })
            .into_owned();
    }
    out
}

// ---------------------------------------------------------------------------
// 入口：完整视图渲染
// ---------------------------------------------------------------------------

/// 渲染一整个章节视图（阅读器 iframe 的完整 HTML 文档）。
///
/// 顺序与 Swift `prepareRenderURL` 一致：资源改写 → 内链改写 → 段落提取 → 译文/锚点注入 → 资产注入。
/// - Parameter base_dir: 章节文件相对书籍根目录的目录（如 "OEBPS/xhtml"，即 `opf_dir` + 章节目录）
pub fn render_view(
    html: &str,
    base_dir: &str,
    chapter_href: &str,
    chapters: &[String],
    translations: &BTreeMap<String, String>,
    highlights: &[HighlightItem],
    opts: &ViewOptions,
) -> String {
    let html = rewrite_asset_paths(html, base_dir);
    let html = rewrite_internal_links(&html, chapter_href, chapters);
    let paras = paragraphs(&html);
    inject_reading(&html, &paras, translations, highlights, opts)
}

fn inject_reading(
    html: &str,
    paragraphs: &[HtmlParagraph],
    translations: &BTreeMap<String, String>,
    highlights: &[HighlightItem],
    opts: &ViewOptions,
) -> String {
    struct Edit {
        start: usize,
        end: usize,
        text: String,
    }
    let mut edits: Vec<Edit> = Vec::new();

    if opts.mode != DisplayMode::Original {
        for para in paragraphs {
            let zh = match translations.get(&para.index.to_string()) {
                Some(z) if !z.is_empty() => z,
                _ => continue,
            };
            match opts.mode {
                DisplayMode::Original => {}
                DisplayMode::Bilingual => edits.push(Edit {
                    start: para.inner.1,
                    end: para.inner.1,
                    text: format!("<span class=\"tr-zh\">{}</span>", escape_html(zh)),
                }),
                DisplayMode::Translated => edits.push(Edit {
                    start: para.inner.0,
                    end: para.inner.1,
                    text: escape_html(zh),
                }),
            }
        }
    }

    // 阅读器内给每个段落打锚点属性，供书签/页码 JS 上报「当前页首个可见段落」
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

    edits.sort_by_key(|e| std::cmp::Reverse(e.start));
    let mut out = html.to_string();
    for e in edits {
        out.replace_range(e.start..e.end, &e.text);
    }
    inject_assets(&out, highlights, opts)
}

fn inject_assets(html: &str, highlights: &[HighlightItem], opts: &ViewOptions) -> String {
    let mut assets = String::new();

    // 1) 阅读排版：基础 + 分页/滚动
    let mut base = format!(
        "body{{font-size:{}px !important;line-height:1.8 !important;",
        (16.0 * opts.font_scale).trunc() as i32
    );
    base.push_str(
        "font-family:-apple-system,'PingFang SC','Hiragino Sans GB',Georgia,serif !important;}",
    );
    // 原书章节扉页图常用负上边距把图拉到标题行上，重排阅读器里会盖住标题 → 取消负上边距
    base.push_str("#tr-col figure[class*=\"opener\"]{margin-top:0 !important;}");
    if opts.paged {
        base.push_str("html{overflow:hidden;height:100%;}");
        base.push_str("body{margin:0 !important;padding:0 !important;height:100vh !important;}");
        base.push_str("#tr-col{height:100vh;box-sizing:border-box;padding:40px 88px;");
        // 列宽由 JS 同步 --tr-col-w/--tr-col-gap（基于 documentElement.clientWidth），和滚动步长同源
        base.push_str("column-width:var(--tr-col-w);column-gap:var(--tr-col-gap,88px);");
        base.push_str("overflow-wrap:break-word;}");
        base.push_str("#tr-col img,#tr-col svg,#tr-col video,#tr-col table,#tr-col pre{max-width:100% !important;break-inside:avoid;}");
        base.push_str("#tr-col img,#tr-col svg{max-height:calc(100vh - 120px);}");
    } else {
        base.push_str("body{max-width:46em;margin:0 auto;padding:2.5em 1.5em;}");
        base.push_str("img,svg,video{max-width:100% !important;height:auto !important;}");
    }
    base.push_str("pre,code{font-family:'SF Mono',Menlo,monospace !important;}");
    base.push_str("pre{white-space:pre-wrap !important;word-break:break-word;}");
    assets.push_str("<style>");
    assets.push_str(&base);
    assets.push_str("</style>");

    // 2) 双语译文样式
    if opts.mode == DisplayMode::Bilingual {
        assets.push_str(
            "<style>.tr-zh{display:block;color:#1e63c4;background:rgba(30,99,196,.07);\
             border-left:3px solid rgba(30,99,196,.45);\
             padding:3px 12px;margin:8px 0 16px;line-height:1.8;}</style>",
        );
    }

    // 3) 深色主题覆盖（follow 走 prefers-color-scheme）
    let theme = opts.theme.as_str();
    if theme != "light" {
        let dark = "html{background:#1E1E20 !important;}\
body{background:#1E1E20 !important;color:#D6D6D6 !important;}\
h1,h2,h3,h4,h5,h6{color:#EAEAEA !important;}\
a{color:#6CB6FF !important;}\
code,pre{background:#2A2A2E !important;color:#E4E4E4 !important;}\
table,th,td{border-color:#48484A !important;}\
hr{background:#48484A !important;border:none !important;}\
blockquote{color:#C7C7CC !important;}\
#tr-col p,#tr-col li,#tr-col div,#tr-col span:not(.tr-zh),#tr-col em,\
#tr-col strong,#tr-col td,#tr-col th,#tr-col blockquote{color:#D6D6D6 !important;}\
#tr-col table{background:transparent !important;}\
#tr-col tbody tr:nth-child(odd){background:#26262A !important;}\
#tr-col tbody tr:nth-child(even){background:transparent !important;}\
#tr-col aside[class*=\"box\"],#tr-col div[class*=\"note\"],\
#tr-col div[class*=\"important\"],#tr-col div[class*=\"caution\"],\
#tr-col div[class*=\"aihelper\"]\
{background:#2A2A2E !important;border-color:#48484A !important;}\
#tr-col aside[class*=\"box\"] *:not(.tr-zh),#tr-col div[class*=\"note\"] *:not(.tr-zh),\
#tr-col div[class*=\"important\"] *:not(.tr-zh),#tr-col div[class*=\"caution\"] *:not(.tr-zh),\
#tr-col div[class*=\"aihelper\"] *:not(.tr-zh)\
{color:#D6D6D6 !important;}\
.tr-zh{color:#79B8FF !important;background:rgba(121,184,255,.10) !important;\
border-left-color:rgba(121,184,255,.50) !important;}";
        if theme == "dark" {
            assets.push_str("<style>");
            assets.push_str(dark);
            assets.push_str("</style>");
        } else {
            assets.push_str("<style>@media (prefers-color-scheme: dark){");
            assets.push_str(dark);
            assets.push_str("}</style>");
        }
    }

    // 4) 批注样式与脚本（划线与笔记）
    let mut hl =
        String::from("mark.tr-hl{color:inherit;padding:0 1px;border-radius:2px;}");
    for (name, color) in [
        ("yellow", "rgba(255,214,10,.42)"),
        ("green", "rgba(48,209,88,.30)"),
        ("blue", "rgba(10,132,255,.28)"),
        ("pink", "rgba(255,55,95,.28)"),
    ] {
        hl.push_str(&format!("mark.tr-hl.tr-hl-{} {{background:{};}}", name, color));
    }
    assets.push_str("<style>");
    assets.push_str(&hl);
    assets.push_str("</style>");
    assets.push_str(&script_block(annotation_script()));

    // 5) 正文链接拦截
    assets.push_str(&script_block(&link_script(&opts.link_anchor)));

    // 6) 分页 JS（仅翻页模式）
    if opts.paged {
        assets.push_str(&script_block(&paged_script(
            opts.initial_page,
            opts.anchor_index,
            opts.dual_page,
        )));
    }

    // 7) 宿主消息监听（父页面 → 视图）
    assets.push_str(&script_block(HOST_SCRIPT));

    // 8) 高亮回注（有批注时才注入数据）
    if !highlights.is_empty() {
        if let Ok(json) = serde_json::to_string(highlights) {
            let safe = json.replace("</", "<\\/");
            let js = format!(
                "(function(){{window.__trHighlights = {};window.addEventListener('load',function(){{try{{if(window.transreadApply && window.__trHighlights && window.__trHighlights.length){{window.transreadApply(window.__trHighlights);}}}}catch(e){{}}}});}})();",
                safe
            );
            assets.push_str(&script_block(&js));
        }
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

fn head_open_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)<head[^>]*>").unwrap())
}

fn script_block(js: &str) -> String {
    // CDATA 包裹在 XHTML / HTML 下都合法（HTML 解析器把 //<![CDATA[ 当行注释）
    format!("<script>//<![CDATA[\n{}\n//]]></script>", js)
}

/// 把任意字符串编码成可嵌入 JS 的字面量（JSON 编码 + 转义 `</`）。
pub fn js_string_literal(s: &str) -> String {
    match serde_json::to_string(s) {
        Ok(json) => json.replace("</", "<\\/"),
        Err(_) => "\"\"".to_string(),
    }
}

// ---------------------------------------------------------------------------
// JS：宿主消息监听（父页面 → 视图）
// ---------------------------------------------------------------------------

const HOST_SCRIPT: &str = r#"(function(){
  window.addEventListener('message', function(e){
    var d = e.data;
    if (!d || d.source !== 'transread-host') { return; }
    try {
      var p = window.transreadPage;
      if (d.cmd === 'page') {
        if (p && typeof p[d.action] === 'function') { p[d.action].apply(p, d.args || []); }
      } else if (d.cmd === 'clearSelection') {
        if (window.getSelection) { window.getSelection().removeAllRanges(); }
      } else if (d.cmd === 'applyHighlights') {
        if (window.transreadClear) { window.transreadClear(); }
        if (window.transreadApply) { window.transreadApply(d.list || []); }
      } else if (d.cmd === 'clearHighlights') {
        if (window.transreadClear) { window.transreadClear(); }
      } else if (d.cmd === 'scrollIntoView') {
        if (d.id) {
          var el = document.getElementById(d.id);
          if (el && el.scrollIntoView) { el.scrollIntoView(); }
        }
      } else if (d.cmd === 'scrollToMark') {
        if (d.id) {
          var mark = document.querySelector('mark.tr-hl[data-id="' + String(d.id).replace(/["\\]/g, '') + '"]');
          if (mark && mark.scrollIntoView) { mark.scrollIntoView(); }
        }
      }
    } catch (err) {}
  });
})();"#;

// ---------------------------------------------------------------------------
// JS：正文链接拦截（分页 / 滚动模式共用）
// ---------------------------------------------------------------------------

fn link_script(link_anchor: &str) -> String {
    // 占位符替换而不是 format!：脚本里有大量花括号
    LINK_SCRIPT_TEMPLATE.replace("__LINK_ANCHOR__", &js_string_literal(link_anchor))
}

const LINK_SCRIPT_TEMPLATE: &str = r#"(function(){
  var linkAnchor = __LINK_ANCHOR__;
  function page(){ return window.transreadPage; }
  function post(obj){
    try {
      var m = {source:'transread'};
      for (var k in obj) { if (Object.prototype.hasOwnProperty.call(obj, k)) { m[k] = obj[k]; } }
      if (window.parent && window.parent !== window) { window.parent.postMessage(m, '*'); }
    } catch(e) {}
  }
  document.addEventListener('click', function(e){
    var a = e.target && e.target.closest ? e.target.closest('a[href]') : null;
    if (!a) { return; }
    e.preventDefault();
    e.stopPropagation();
    var href = a.getAttribute('href') || '';
    // 外链交系统浏览器
    if (/^(https?:|mailto:)/i.test(href)) { post({type:'external', url: href}); return; }
    // 同文档锚点
    if (href.charAt(0) === '#') {
      var frag = href.slice(1);
      try { frag = decodeURIComponent(frag); } catch (err) {}
      if (!frag) { return; }
      if (page() && page().gotoElement) { page().gotoElement(frag); return; }
      var el = document.getElementById(frag);
      if (el && el.scrollIntoView) { el.scrollIntoView(); }
      return;
    }
    // 跨章内链
    var m = href.match(/^transread:\/\/chapter\/(\d+)(?:#(.*))?$/);
    if (m) {
      var anchor = '';
      try { anchor = m[2] ? decodeURIComponent(m[2]) : ''; } catch (err) { anchor = m[2] || ''; }
      post({type:'link', chapter: parseInt(m[1], 10), anchor: anchor});
      return;
    }
    // transread://missing 或未知地址：阻止默认导航即可
  }, true);
  window.addEventListener('load', function(){
    if (!linkAnchor) { return; }
    var p = page();
    if (p && p.gotoElement) {
      if (!p.gotoElement(linkAnchor)) { p.goto(0); }
      return;
    }
    var el = document.getElementById(linkAnchor);
    if (el && el.scrollIntoView) { el.scrollIntoView(); }
  });
})();"#;

// ---------------------------------------------------------------------------
// JS：分页（分栏包裹、页码上报、边缘点击翻页、方向键、锚点）
// ---------------------------------------------------------------------------

fn paged_script(initial_page: usize, anchor_index: i32, dual_page: bool) -> String {
    PAGED_SCRIPT_TEMPLATE
        .replace("__INITIAL_PAGE__", &initial_page.to_string())
        .replace("__ANCHOR_INDEX__", &anchor_index.to_string())
        .replace("__DUAL_LAYOUT__", if dual_page { "true" } else { "false" })
}

const PAGED_SCRIPT_TEMPLATE: &str = r#"(function(){
  var initialPage = __INITIAL_PAGE__;
  var anchorIndex = __ANCHOR_INDEX__;
  var dualLayout = __DUAL_LAYOUT__;
  // 页序号是布局无关的状态；窗口缩放时必须记住页序号，而不是像素偏移。
  var rememberedPage = 0;
  var resizing = false;
  var resizeTimer = 0;
  var layoutReady = false;
  function step(){ return document.documentElement.clientWidth || window.innerWidth; }
  // 关键约束：双页的「列宽 + gap」必须正好等于半屏；
  // 2*(cw+gap)=W 且两列+gap 落在左右 padding 内（2*cw+gap=W-176）→ gap=176, cw=W/2-176。
  function applyColumns(){
    var el = document.documentElement;
    var w = step();
    if (!dualLayout || w < 760) {
      el.style.setProperty('--tr-col-w', Math.max(100, w - 176) + 'px');
      el.style.setProperty('--tr-col-gap', '176px');
    } else {
      el.style.setProperty('--tr-col-w', Math.max(100, w / 2 - 176) + 'px');
      el.style.setProperty('--tr-col-gap', '176px');
    }
  }
  applyColumns();
  function total(){ var sw = document.documentElement.scrollWidth; return Math.max(1, Math.ceil(sw / step() - 0.02)); }
  function cur(){ return Math.round(document.documentElement.scrollLeft / step()); }
  function post(obj){
    try {
      var m = {source:'transread'};
      for (var k in obj) { if (Object.prototype.hasOwnProperty.call(obj, k)) { m[k] = obj[k]; } }
      if (window.parent && window.parent !== window) { window.parent.postMessage(m, '*'); }
    } catch(e) {}
  }
  function report(){ post({type:'pages', total: total(), current: cur() + 1, anchor: anchor()}); rememberedPage = cur(); }
  function boundary(dir){ post({type:'boundary', dir: dir}); }
  // 边界用真实滚动位置判定（scrollWidth 是布局事实，不依赖页数估算/字体图片加载时序）
  function atEnd(){ var el = document.documentElement; return el.scrollLeft >= el.scrollWidth - step() - 2; }
  function atStart(){ return document.documentElement.scrollLeft <= 2; }
  function goto(p){ p = Math.max(0, Math.min(total() - 1, p)); rememberedPage = p; document.documentElement.scrollLeft = p * step(); report(); }
  function restorePage(){
    var el = document.documentElement;
    var maxLeft = Math.max(0, el.scrollWidth - step());
    el.scrollLeft = Math.max(0, Math.min(maxLeft, rememberedPage * step()));
    report();
  }
  // 段落锚点：返回当前页首个可见的 data-pidx 段落序号（供自动书签上报）
  function anchor(){
    var pad = 88, sl = document.documentElement.scrollLeft, iw = step();
    var nodes = document.querySelectorAll('[data-pidx]');
    var best = -1, bestPos = Infinity;
    for (var i = 0; i < nodes.length; i++) {
      var left = nodes[i].getBoundingClientRect().left + sl;
      var pos = left - pad;
      if (pos >= sl - 4 && pos < sl + iw - 4 && pos < bestPos) { bestPos = pos; best = parseInt(nodes[i].getAttribute('data-pidx'), 10); }
    }
    if (best < 0 && nodes.length) { best = parseInt(nodes[0].getAttribute('data-pidx'), 10); }
    return best;
  }
  // 跳到指定段落所在页首：用元素当前列位置折算 scrollLeft，按 step 吸附
  function gotoAnchor(idx){
    var node = document.querySelector('[data-pidx="' + idx + '"]');
    if (!node) { return false; }
    var pad = 88;
    var colLeft = node.getBoundingClientRect().left + document.documentElement.scrollLeft - pad;
    var p = Math.floor(colLeft / step() + 0.01);
    goto(p);
    return true;
  }
  // 跳到指定 id 元素所在页首（正文 #anchor 链接）。先按 id 查，再按 name 兜底。
  function gotoElement(id){
    if (!id) { return false; }
    var node = document.getElementById(id);
    if (!node) {
      var byName = document.getElementsByName(id);
      if (byName && byName.length) { node = byName[0]; }
    }
    if (!node) { return false; }
    var pad = 88;
    var colLeft = node.getBoundingClientRect().left + document.documentElement.scrollLeft - pad;
    var p = Math.floor(colLeft / step() + 0.01);
    goto(p);
    return true;
  }
  function next(){
    if (atEnd()) { boundary('next'); } else { goto(cur() + 1); }
  }
  function prev(){
    if (atStart()) { boundary('prev'); } else { goto(cur() - 1); }
  }
  document.addEventListener('DOMContentLoaded', function(){
    var col = document.createElement('div');
    col.id = 'tr-col';
    while (document.body.firstChild) { col.appendChild(document.body.firstChild); }
    document.body.appendChild(col);
  });
  window.addEventListener('load', function(){
    // 恢复优先级：段锚点（跨字号/布局稳定） > 页码（仅作兜底）
    // initialPage 是 1-based 页码（savePage 存 currentPage），goto 参数是 0-based 索引
    if (anchorIndex >= 0 && !gotoAnchor(anchorIndex)) {
      if (initialPage > 0) { goto(initialPage - 1); }
    } else if (anchorIndex < 0 && initialPage > 0) {
      goto(initialPage - 1);
    }
    report();
    var timer = 0;
    // 图片/字体晚到会改变布局使 scrollLeft 偏离页边界 → 重新吸附到最近页首
    function lazy(){ clearTimeout(timer); timer = setTimeout(function(){ goto(cur()); report(); }, 300); }
    Array.prototype.forEach.call(document.images, function(img){ if (!img.complete) { img.addEventListener('load', lazy); img.addEventListener('error', lazy); } });
    if (document.fonts && document.fonts.ready) { document.fonts.ready.then(lazy); }
    layoutReady = true;
  });
  function scheduleRestore(){
    if (!layoutReady) { return; }
    applyColumns();
    resizing = true;
    clearTimeout(resizeTimer);
    resizeTimer = setTimeout(function(){ restorePage(); resizing = false; }, 60);
  }
  window.addEventListener('resize', scheduleRestore);
  if (window.ResizeObserver) {
    new ResizeObserver(scheduleRestore).observe(document.documentElement);
  }
  document.addEventListener('scroll', function(){ if (!resizing) { report(); } }, {passive: true});
  document.addEventListener('click', function(e){
    if (String(window.getSelection()).length > 0) { return; }
    // 点链接/交互元素绝不当作翻页；链接本身由导航脚本处理
    var t = e.target;
    if (t && t.closest && t.closest('a, button, input, select, textarea, label, summary, mark')) { return; }
    // 只有点击落在正文容器本身的空白边距上才翻页；点到 h1/p/img 等正文元素一律不翻。
    if (t && t.id !== 'tr-col' && t.tagName !== 'BODY' && t.tagName !== 'HTML') { return; }
    var w = step();
    var edge = 88;
    if (w < edge * 4) { return; }
    if (e.clientX <= edge) { prev(); }
    else if (e.clientX >= w - edge) { next(); }
  });
  document.addEventListener('keydown', function(e){
    if (e.key === 'ArrowLeft' || e.key === 'PageUp') { prev(); e.preventDefault(); }
    else if (e.key === 'ArrowRight' || e.key === 'PageDown' || e.key === ' ') { next(); e.preventDefault(); }
  });
  window.transreadPage = { next: next, prev: prev, goto: goto, report: report, total: total,
    current: function(){ return cur() + 1; }, anchor: anchor, gotoAnchor: gotoAnchor,
    gotoElement: gotoElement };
})();"#;

// ---------------------------------------------------------------------------
// JS：批注（选中上报、划线回注、mark 点击上报、移除划线）
// ---------------------------------------------------------------------------

const ANNOTATION_SCRIPT: &str = r#"(function(){
  function post(obj){
    try {
      var m = {source:'transread'};
      for (var k in obj) { if (Object.prototype.hasOwnProperty.call(obj, k)) { m[k] = obj[k]; } }
      if (window.parent && window.parent !== window) { window.parent.postMessage(m, '*'); }
    } catch(e) {}
  }
  function norm(s){ return String(s || '').replace(/\s+/g, ' '); }
  function isMark(n){ return n && n.nodeType === 1 && n.tagName === 'MARK' && n.className.indexOf('tr-hl') >= 0; }
  function insideMark(n){ while (n) { if (isMark(n)) { return true; } n = n.parentNode; } return false; }
  function textNodes(root){
    var out = [];
    (function walk(n){
      if (n.nodeType === 3) { out.push(n); }
      else if (n.nodeType === 1 && !insideMark(n) && !/^(SCRIPT|STYLE)$/i.test(n.tagName)) {
        for (var i = 0; i < n.childNodes.length; i++) { walk(n.childNodes[i]); }
      }
    })(root);
    return out;
  }
  // 归一化文本模型：折叠空白，并记录每个输出字符所属的文本节点与偏移
  function buildModel(){
    var chars = [], refs = [], pendingSpace = false;
    var nodes = textNodes(document.body);
    for (var i = 0; i < nodes.length; i++){
      var t = nodes[i].nodeValue;
      for (var j = 0; j < t.length; j++){
        var ch = t.charAt(j);
        if (/\s/.test(ch)) { pendingSpace = true; continue; }
        if (pendingSpace && chars.length > 0) {
          chars.push(' '); refs.push({node: nodes[i], offset: -1});
          pendingSpace = false;
        }
        chars.push(ch); refs.push({node: nodes[i], offset: j}); pendingSpace = false;
      }
    }
    return { text: chars.join(''), refs: refs };
  }
  // 在归一化文本中定位锚点并逐文本节点包 mark
  function applyOne(model, ann){
    var hay = model.text;
    var needle = norm(ann.prefix) + norm(ann.text) + norm(ann.suffix);
    var idx = hay.indexOf(needle);
    var start = -1, len = norm(ann.text).length;
    if (idx >= 0) { start = idx + norm(ann.prefix).length; }
    else {
      idx = hay.indexOf(norm(ann.text));
      if (idx < 0) { return false; }
      start = idx;
    }
    var end = start + len - 1;
    if (end >= model.refs.length) { return false; }
    // 按节点分组（连续段）
    var segs = [];
    for (var i = start; i <= end; i++){
      var r = model.refs[i];
      if (r.offset < 0 || insideMark(r.node)) { continue; }
      var last = segs[segs.length - 1];
      if (last && last.node === r.node) { last.max = r.offset; }
      else { segs.push({node: r.node, min: r.offset, max: r.offset}); }
    }
    for (var i = segs.length - 1; i >= 0; i--){
      var seg = segs[i];
      var range = document.createRange();
      range.setStart(seg.node, seg.min);
      range.setEnd(seg.node, seg.max + 1);
      var mark = document.createElement('mark');
      mark.className = 'tr-hl tr-hl-' + ann.color;
      mark.setAttribute('data-id', ann.id);
      try { range.surroundContents(mark); }
      catch (e) {
        var frag = range.extractContents();
        mark.appendChild(frag);
        range.insertNode(mark);
      }
    }
    return segs.length > 0;
  }
  window.transreadApply = function(list){
    var ok = 0;
    for (var i = 0; i < list.length; i++){
      if (applyOne(buildModel(), list[i])) { ok++; }
    }
    if (window.transreadPage && window.transreadPage.report) { window.transreadPage.report(); }
    return ok;
  };
  window.transreadRemove = function(id){
    var marks = document.querySelectorAll('mark.tr-hl[data-id="' + id + '"]');
    for (var i = 0; i < marks.length; i++){
      var m = marks[i], parent = m.parentNode;
      while (m.firstChild) { parent.insertBefore(m.firstChild, m); }
      parent.removeChild(m);
      parent.normalize();
    }
    if (window.transreadPage && window.transreadPage.report) { window.transreadPage.report(); }
    return marks.length;
  };
  window.transreadClear = function(){
    var marks = document.querySelectorAll('mark.tr-hl');
    for (var i = 0; i < marks.length; i++){
      var m = marks[i], parent = m.parentNode;
      while (m.firstChild) { parent.insertBefore(m.firstChild, m); }
      parent.removeChild(m);
      parent.normalize();
    }
    if (window.transreadPage && window.transreadPage.report) { window.transreadPage.report(); }
    return marks.length;
  };
  // 划线点击上报：捕获阶段拦截并阻止冒泡，避免边缘点击同时触发翻页
  document.addEventListener('click', function(e){
    var n = e.target;
    while (n) { if (isMark(n)) {
      post({type: 'mark', id: n.getAttribute('data-id')});
      e.stopPropagation();
      return;
    } n = n.parentNode; }
  }, true);
  // 选中文字上报（正文前后各取 24 字符作消歧锚点）
  document.addEventListener('mouseup', function(){
    setTimeout(function(){
      var sel = window.getSelection();
      if (!sel || sel.isCollapsed || sel.rangeCount === 0) { return; }
      var text = norm(String(sel)).trim();
      if (text.length < 2) { return; }
      var range = sel.getRangeAt(0);
      var sc = range.startContainer, ec = range.endContainer;
      var prefix = (sc.nodeType === 3) ? sc.nodeValue.substring(Math.max(0, range.startOffset - 24), range.startOffset) : '';
      var suffix = (ec.nodeType === 3) ? ec.nodeValue.substring(range.endOffset, Math.min(ec.nodeValue.length, range.endOffset + 24)) : '';
      post({type: 'select', text: text, prefix: norm(prefix).trim(), suffix: norm(suffix).trim()});
    }, 0);
  });
  window.addEventListener('load', function(){
    post({type: 'ready'});
  });
})();"#;

fn annotation_script() -> &'static str {
    ANNOTATION_SCRIPT
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrite_asset_paths_relative_and_remote() {
        let html = r#"<html><head><link rel="stylesheet" href="../css/style.css"/></head><body><img src="../images/x.jpg"/><image xlink:href="../images/y.png"/><img src="https://example.com/a.png"/><img src="data:image/png;base64,AA"/></body></html>"#;
        let out = rewrite_asset_paths(html, "OEBPS/xhtml");
        assert!(out.contains(r#"href="../raw/OEBPS/css/style.css""#), "out={}", out);
        assert!(out.contains(r#"src="../raw/OEBPS/images/x.jpg""#), "out={}", out);
        assert!(out.contains(r#"xlink:href="../raw/OEBPS/images/y.png""#), "out={}", out);
        assert!(out.contains(r#"src="https://example.com/a.png""#), "out={}", out);
        assert!(out.contains(r#"src="data:image/png;base64,AA""#), "out={}", out);
    }

    #[test]
    fn rewrite_asset_paths_single_quotes_and_same_dir() {
        let html = "<img src='pic.png'><link href=\"style.css\">";
        let out = rewrite_asset_paths(html, "OEBPS");
        assert!(out.contains("src='../raw/OEBPS/pic.png'"), "out={}", out);
        assert!(out.contains("href=\"../raw/OEBPS/style.css\""), "out={}", out);
    }

    #[test]
    fn rewrite_internal_links_resolves_and_preserves() {
        let html = r##"<p><a href="../xhtml/chapter2.xhtml#sec">next</a><a href="chapter2.xhtml?x=1">same</a><a href="#note1">note</a><a href="https://example.com/x">ext</a><a href="missing.xhtml">bad</a><a href="%E7%AC%AC2.xhtml">decoded</a></p>"##;
        let chs = vec![
            "xhtml/chapter1.xhtml".to_string(),
            "xhtml/chapter2.xhtml".to_string(),
            "xhtml/第2.xhtml".to_string(),
        ];
        let out = rewrite_internal_links(html, "xhtml/chapter1.xhtml", &chs);
        assert!(out.contains(r#"href="transread://chapter/1#sec""#), "out={}", out);
        assert!(out.contains(r#"href="transread://chapter/1""#), "out={}", out);
        assert!(out.contains(r##"href="#note1""##), "out={}", out);
        assert!(out.contains(r#"href="https://example.com/x""#), "out={}", out);
        assert!(out.contains(r#"href="transread://missing""#), "out={}", out);
        assert!(out.contains(r#"href="transread://chapter/2""#), "out={}", out);
    }

    #[test]
    fn rewrite_internal_links_case_insensitive_fallback() {
        let html = r#"<a href="Chapter2.XHTML">c</a>"#;
        let chs = vec!["xhtml/chapter1.xhtml".to_string(), "xhtml/chapter2.xhtml".to_string()];
        let out = rewrite_internal_links(html, "xhtml/chapter1.xhtml", &chs);
        assert!(out.contains("transread://chapter/1"), "out={}", out);
    }

    #[test]
    fn render_view_injects_translations_anchors_and_scripts() {
        let html = "<html><head><title>T</title></head><body><p class=\"normal\">Hello <em>world</em></p><p>Second line</p></body></html>";
        let chs = vec!["chapter1.xhtml".to_string()];
        let map = BTreeMap::from([("0".to_string(), "你好 世界".to_string())]);
        let opts = ViewOptions {
            mode: DisplayMode::Bilingual,
            font_scale: 1.5,
            paged: true,
            dual_page: true,
            theme: "dark".to_string(),
            initial_page: 2,
            anchor_index: 1,
            link_anchor: "sec".to_string(),
        };
        let out = render_view(html, "OEBPS", "chapter1.xhtml", &chs, &map, &[], &opts);
        // 译文
        assert!(out.contains("Hello <em>world</em><span class=\"tr-zh\">你好 世界</span>"), "out={}", out);
        // 锚点
        assert!(out.contains(r#"<p class="normal" data-pidx="0">"#), "out={}", out);
        assert!(out.contains(r#"<p data-pidx="1">"#), "out={}", out);
        // 字号 16*1.5=24px
        assert!(out.contains("font-size:24px !important"), "out={}", out);
        // 分页几何与双页标记
        assert!(out.contains("--tr-col-w"), "out={}", out);
        assert!(out.contains("var dualLayout = true;"), "out={}", out);
        // 主题
        assert!(out.contains("html{background:#1E1E20 !important;}"), "out={}", out);
        // 脚本
        assert!(out.contains("window.transreadPage = {"), "out={}", out);
        assert!(out.contains("var linkAnchor = \"sec\";"), "out={}", out);
        assert!(out.contains("var initialPage = 2;"), "out={}", out);
        assert!(out.contains("var anchorIndex = 1;"), "out={}", out);
        // 用 postMessage 而不是 Swift 专属通道
        assert!(out.contains("window.parent.postMessage"), "out={}", out);
        assert!(!out.contains("webkit.messageHandlers"), "out={}", out);
    }

    #[test]
    fn render_view_original_mode_skips_translation_but_keeps_anchors() {
        let html = "<html><head></head><body><p>Hello world</p></body></html>";
        let map = BTreeMap::from([("0".to_string(), "译文".to_string())]);
        let opts = ViewOptions {
            mode: DisplayMode::Original,
            paged: false,
            theme: "light".to_string(),
            ..ViewOptions::default()
        };
        let out = render_view(html, "", "c.xhtml", &["c.xhtml".to_string()], &map, &[], &opts);
        assert!(!out.contains("tr-zh"), "out={}", out);
        assert!(out.contains("Hello world"), "out={}", out);
        assert!(out.contains(r#"<p data-pidx="0">"#), "out={}", out);
        assert!(!out.contains("window.transreadPage = {"), "滚动模式不应注入分页脚本");
        assert!(!out.contains("1E1E20"), "light 主题不应注入深色覆盖");
    }

    #[test]
    fn render_view_highlights_are_injected_safely() {
        let html = "<html><head></head><body><p>Hello world</p></body></html>";
        let highlights = vec![HighlightItem {
            id: "a1".to_string(),
            text: "Hello".to_string(),
            prefix: String::new(),
            suffix: " world".to_string(),
            color: "yellow".to_string(),
        }];
        let opts = ViewOptions::default();
        let out = render_view(html, "", "c.xhtml", &["c.xhtml".to_string()], &BTreeMap::new(), &highlights, &opts);
        assert!(out.contains("window.__trHighlights = ["), "out={}", out);
        assert!(out.contains("\"color\":\"yellow\""), "out={}", out);
    }

    #[test]
    fn js_string_literal_escapes_script_close() {
        let s = js_string_literal("</script><x>");
        assert!(!s.contains("</script>"), "s={}", s);
        assert!(s.contains("<\\/script>"), "s={}", s);
    }

    #[test]
    fn follow_theme_uses_media_query() {
        let html = "<html><head></head><body><p>Hello world</p></body></html>";
        let opts = ViewOptions {
            theme: "follow".to_string(),
            paged: false,
            ..ViewOptions::default()
        };
        let out = render_view(html, "", "c.xhtml", &["c.xhtml".to_string()], &BTreeMap::new(), &[], &opts);
        assert!(out.contains("<style>@media (prefers-color-scheme: dark){html{background:#1E1E20"), "follow 主题应走媒体查询");
        assert!(!out.contains("<style>html{background:#1E1E20"), "follow 主题不应无条件注入深色");
    }
}
