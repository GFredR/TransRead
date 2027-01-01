//! `trbook://` 自定义协议（阶段 4A）：阅读视图与书内资源。
//!
//! 路由（全部 `GET`）：
//! - `/book/<id>/view/<chapter>?mode=bilingual&fs=1.0&paged=1&dual=0&theme=follow&page=0&anchor=-1&link=`：
//!   返回由 `tr_app::reader::render_chapter_view` 渲染的完整视图 HTML；视图 URL 的相对目录为
//!   `/book/<id>/view/`，所以视图内资源写成 `../raw/<书根相对路径>`。
//! - `/book/<id>/raw/<书根相对路径>`：返回书目录内的原始文件（图片 / CSS / 字体），
//!   带 MIME 与 `Cache-Control: no-store`。
//!
//! 所有路径先 percent-decode 再校验：`book_id` 只允许字母数字/`-`/`_`；
//! `raw` 路径拒绝 `..`、绝对路径、反斜杠，并在 `canonicalize` 后再确认仍位于书目录内（防符号链接逃逸）。

use std::path::PathBuf;

use tauri::http::{Request, Response, StatusCode};
use tauri::{AppHandle, Manager, Runtime};

use tr_app::reader::render_chapter_view;
use tr_app::AppState;
use tr_core::DisplayMode;
use tr_epub::ViewOptions;

/// 协议名（注册、前端 URL 前缀共用）。
pub const PROTOCOL: &str = "trbook";

/// 协议基地址（不含末尾 `/`）。macOS/Linux 为 `trbook://localhost`，Windows 为 `http://trbook.localhost`。
#[cfg(target_os = "windows")]
pub fn protocol_base() -> &'static str {
    "http://trbook.localhost"
}

/// 协议基地址（不含末尾 `/`）。
#[cfg(not(target_os = "windows"))]
pub fn protocol_base() -> &'static str {
    "trbook://localhost"
}

/// 解析后的路由。
#[derive(Debug, Clone, PartialEq)]
pub enum Route {
    View {
        book_id: String,
        chapter: usize,
        opts: ViewOptions,
    },
    Raw {
        book_id: String,
        rel: String,
    },
    NotFound,
}

/// 校验书籍 id：字母数字、下划线、连字符，长度 1..=64（与 `tr-app` 一致，防路径穿越）。
pub fn valid_book_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id != "."
        && id != ".."
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// 百分号解码（不把 `+` 当空格；UTF-8 非法字节按替换字符处理）。
pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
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

fn parse_query(query: Option<&str>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for pair in query.unwrap_or("").split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        out.push((percent_decode(k), percent_decode(v)));
    }
    out
}

fn query_get<'a>(pairs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    pairs
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

/// 把 query 解析为视图参数（宽松：非法值回落默认，fs 夹在 0.5..=3.0）。
pub fn parse_view_opts(query: Option<&str>) -> ViewOptions {
    let pairs = parse_query(query);
    let mode = match query_get(&pairs, "mode").unwrap_or("bilingual") {
        "original" => DisplayMode::Original,
        "translated" => DisplayMode::Translated,
        _ => DisplayMode::Bilingual,
    };
    let fs = query_get(&pairs, "fs")
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(0.5, 3.0))
        .unwrap_or(1.0);
    let paged = !matches!(query_get(&pairs, "paged"), Some("0") | Some("false"));
    let dual = matches!(query_get(&pairs, "dual"), Some("1") | Some("true"));
    let theme = match query_get(&pairs, "theme").unwrap_or("follow") {
        "light" => "light",
        "dark" => "dark",
        _ => "follow",
    };
    let initial_page = query_get(&pairs, "page")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);
    let anchor_index = query_get(&pairs, "anchor")
        .and_then(|s| s.parse::<i32>().ok())
        .map(|v| if v < 0 { -1 } else { v })
        .unwrap_or(-1);
    let link_anchor = query_get(&pairs, "link").unwrap_or("").to_string();
    ViewOptions {
        mode,
        font_scale: fs,
        paged,
        dual_page: dual,
        theme: theme.to_string(),
        initial_page,
        anchor_index,
        link_anchor,
    }
}

/// 把 `raw` 之后的路径段规约为书根相对路径；任一非法（`..`、`.`、空段、反斜杠、NUL）→ None。
fn safe_raw_rel(parts: &[&str]) -> Option<String> {
    if parts.is_empty() {
        return None;
    }
    let mut out: Vec<String> = Vec::with_capacity(parts.len());
    for raw in parts {
        if raw.is_empty() {
            return None;
        }
        let seg = percent_decode(raw);
        if seg.is_empty()
            || seg == "."
            || seg == ".."
            || seg.contains('/')
            || seg.contains('\\')
            || seg.contains('\0')
        {
            return None;
        }
        out.push(seg);
    }
    Some(out.join("/"))
}

/// 解析 `trbook://` 请求路径与 query。不存在的路由 / 非法路径 → `NotFound`。
pub fn parse_route(path: &str, query: Option<&str>) -> Route {
    let trimmed = path.strip_prefix('/').unwrap_or(path);
    let parts: Vec<&str> = trimmed.split('/').collect();
    if parts.len() < 4 || parts[0] != "book" {
        return Route::NotFound;
    }
    let book_id = percent_decode(parts[1]);
    if !valid_book_id(&book_id) {
        return Route::NotFound;
    }
    match parts[2] {
        "view" if parts.len() == 4 => match parts[3].parse::<usize>() {
            Ok(chapter) => Route::View {
                book_id,
                chapter,
                opts: parse_view_opts(query),
            },
            Err(_) => Route::NotFound,
        },
        "raw" if parts.len() >= 5 => match safe_raw_rel(&parts[3..]) {
            Some(rel) => Route::Raw { book_id, rel },
            None => Route::NotFound,
        },
        _ => Route::NotFound,
    }
}

/// 按扩展名给出 MIME。
pub fn mime_for(path: &str) -> &'static str {
    let ext = path
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "html" | "xhtml" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" => "application/javascript; charset=utf-8",
        "xml" => "application/xml; charset=utf-8",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn respond(status: u16, mime: &str, body: Vec<u8>) -> Response<Vec<u8>> {
    let code = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    match Response::builder()
        .status(code)
        .header("Content-Type", mime)
        .header("Cache-Control", "no-store")
        .body(body)
    {
        Ok(resp) => resp,
        Err(_) => Response::new(Vec::new()),
    }
}

fn not_found() -> Response<Vec<u8>> {
    respond(404, "text/plain; charset=utf-8", b"not found".to_vec())
}

/// 处理一次 `trbook://` 请求（Tauri `register_uri_scheme_protocol` 的 handler）。
pub fn handle<R: Runtime>(app: &AppHandle<R>, request: Request<Vec<u8>>) -> Response<Vec<u8>> {
    let uri = request.uri();
    match parse_route(uri.path(), uri.query()) {
        Route::NotFound => not_found(),
        Route::View {
            book_id,
            chapter,
            opts,
        } => {
            let state = app.state::<AppState>();
            match render_chapter_view(state.inner(), &book_id, chapter, &opts) {
                Ok(view) => respond(200, "text/html; charset=utf-8", view.html.into_bytes()),
                Err(err) => respond(
                    404,
                    "text/plain; charset=utf-8",
                    err.to_message().into_bytes(),
                ),
            }
        }
        Route::Raw { book_id, rel } => {
            let state = app.state::<AppState>();
            let book_dir = state.book_dir(&book_id);
            let full: PathBuf = book_dir.join(&rel);
            // 双保险：canonicalize 后必须仍在书目录内（防符号链接逃逸）
            let root_canon = match book_dir.canonicalize() {
                Ok(p) => p,
                Err(_) => return not_found(),
            };
            let full_canon = match full.canonicalize() {
                Ok(p) => p,
                Err(_) => return not_found(),
            };
            if !full_canon.starts_with(&root_canon) || !full_canon.is_file() {
                return not_found();
            }
            match std::fs::read(&full_canon) {
                Ok(bytes) => respond(200, mime_for(&rel), bytes),
                Err(_) => not_found(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_decode_handles_utf8_and_plus() {
        assert_eq!(percent_decode("a%20b"), "a b");
        assert_eq!(percent_decode("%E4%B8%AD%E6%96%87"), "中文");
        assert_eq!(percent_decode("a+b"), "a+b");
        assert_eq!(percent_decode("%zz"), "%zz");
    }

    #[test]
    fn valid_book_id_rejects_traversal() {
        assert!(valid_book_id("c41bc039"));
        assert!(valid_book_id("b_1-x"));
        assert!(!valid_book_id(".."));
        assert!(!valid_book_id(""));
        assert!(!valid_book_id("a/b"));
        assert!(!valid_book_id("a.b"));
    }

    #[test]
    fn parse_view_route_with_query() {
        let route = parse_route(
            "/book/b1/view/3",
            Some("mode=translated&fs=1.5&paged=1&dual=1&theme=dark&page=2&anchor=7&link=sec%201"),
        );
        let Route::View { book_id, chapter, opts } = route else {
            panic!("应解析为 View: {:?}", route);
        };
        assert_eq!(book_id, "b1");
        assert_eq!(chapter, 3);
        assert_eq!(opts.mode, DisplayMode::Translated);
        assert_eq!(opts.font_scale, 1.5);
        assert!(opts.paged);
        assert!(opts.dual_page);
        assert_eq!(opts.theme, "dark");
        assert_eq!(opts.initial_page, 2);
        assert_eq!(opts.anchor_index, 7);
        assert_eq!(opts.link_anchor, "sec 1");
    }

    #[test]
    fn parse_view_defaults_and_invalid_values() {
        let Route::View { opts, .. } = parse_route("/book/b1/view/0", None) else {
            panic!("应解析为 View");
        };
        assert_eq!(opts.mode, DisplayMode::Bilingual);
        assert_eq!(opts.font_scale, 1.0);
        assert!(opts.paged);
        assert!(!opts.dual_page);
        assert_eq!(opts.theme, "follow");
        assert_eq!(opts.initial_page, 0);
        assert_eq!(opts.anchor_index, -1);
        assert!(opts.link_anchor.is_empty());

        let Route::View { opts, .. } =
            parse_route("/book/b1/view/0", Some("mode=weird&fs=9&paged=0&theme=evil&anchor=-5&page=x"))
        else {
            panic!("应解析为 View");
        };
        assert_eq!(opts.mode, DisplayMode::Bilingual);
        assert_eq!(opts.font_scale, 3.0);
        assert!(!opts.paged);
        assert_eq!(opts.theme, "follow");
        assert_eq!(opts.anchor_index, -1);
        assert_eq!(opts.initial_page, 0);
    }

    #[test]
    fn parse_raw_route_decodes_and_rejects_traversal() {
        assert_eq!(
            parse_route("/book/b1/raw/OEBPS/images/a%20b.png", None),
            Route::Raw {
                book_id: "b1".into(),
                rel: "OEBPS/images/a b.png".into()
            }
        );
        assert_eq!(
            parse_route("/book/b1/raw/OEBPS/%E4%B8%AD%E6%96%87/x.jpg", None),
            Route::Raw {
                book_id: "b1".into(),
                rel: "OEBPS/中文/x.jpg".into()
            }
        );
        assert_eq!(parse_route("/book/b1/raw/../../etc/passwd", None), Route::NotFound);
        assert_eq!(parse_route("/book/b1/raw/OEBPS/%2e%2e/%2e%2e/etc", None), Route::NotFound);
        assert_eq!(parse_route("/book/b1/raw/", None), Route::NotFound);
        assert_eq!(parse_route("/book/b1/raw/a\\b", None), Route::NotFound);
        assert_eq!(parse_route("/book/../view/0", None), Route::NotFound);
        assert_eq!(parse_route("/book/b1/view/x", None), Route::NotFound);
        assert_eq!(parse_route("/book/b1/view/0/extra", None), Route::NotFound);
        assert_eq!(parse_route("/other/b1/view/0", None), Route::NotFound);
    }

    #[test]
    fn mime_for_common_types() {
        assert_eq!(mime_for("a/b/c.PNG"), "image/png");
        assert_eq!(mime_for("style.css"), "text/css; charset=utf-8");
        assert_eq!(mime_for("font.woff2"), "font/woff2");
        assert_eq!(mime_for("noext"), "application/octet-stream");
        assert_eq!(mime_for("x.bin"), "application/octet-stream");
    }
}
