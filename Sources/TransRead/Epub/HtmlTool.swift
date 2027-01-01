import Foundation

// MARK: - XHTML 段落提取与译文注入（图片、代码块、原 CSS 一律不动）

struct HtmlParagraph {
    let index: Int
    let plainText: String
    let blockRange: Range<String.Index>     // <p ...>...</p> 整体
    let innerRange: Range<String.Index>     // 标签内部内容
    let tag: String                          // p / h1..h6
}

enum HtmlTool {

    /// 规范五.1：禁止 try!/强制解包；正则为编译期常量，构造失败属于程序员错误，显式断言
    static func makeRegex(_ pattern: String, _ options: NSRegularExpression.Options = []) -> NSRegularExpression {
        guard let regex = try? NSRegularExpression(pattern: pattern, options: options) else {
            preconditionFailure("无效正则: \(pattern)")
        }
        return regex
    }

    private static let blockRegex = makeRegex(
        "<(p|h[1-6])(\\s[^>]*)?>([\\s\\S]*?)</\\1>",
        [.caseInsensitive, .dotMatchesLineSeparators]
    )
    private static let listRegex = makeRegex(
        "<(li)(\\s[^>]*)?>([\\s\\S]*?)</\\1>",
        [.caseInsensitive, .dotMatchesLineSeparators]
    )
    private static let nestedBlockRegex = makeRegex(
        "<(p|h[1-6]|li|ul|ol|pre|table|div)[\\s>/]",
        [.caseInsensitive]
    )
    private static let inlineCodeRegex = makeRegex(
        "<(code|pre)(\\s[^>]*)?>([\\s\\S]*?)</\\1>",
        [.caseInsensitive, .dotMatchesLineSeparators]
    )
    private static let brRegex = makeRegex("<br\\s*/?>", [.caseInsensitive])
    private static let anyTagRegex = makeRegex("<[^>]+>")
    private static let numericEntityRegex = makeRegex("&#(\\d+);")
    private static let hexEntityRegex = makeRegex("&#x([0-9a-fA-F]+);")
    private static let imgSrcDoubleRegex = makeRegex("(<img\\b[^>]*\\bsrc=\")([^\"]+)(\")", [.caseInsensitive])
    private static let imgSrcSingleRegex = makeRegex("(<img\\b[^>]*\\bsrc=')([^']+)(')", [.caseInsensitive])
    private static let svgImageHrefRegex = makeRegex("(<image\\b[^>]*\\b(?:xlink:)?href=\")([^\"]+)(\")", [.caseInsensitive])
    private static let linkHrefDoubleRegex = makeRegex("(<link\\b[^>]*\\bhref\\s*=\\s*\")([^\"]+)(\")", [.caseInsensitive])
    private static let linkHrefSingleRegex = makeRegex("(<link\\b[^>]*\\bhref\\s*=\\s*')([^']+)(')", [.caseInsensitive])

    /// 提取可翻译段落（p、h1-h6、li；含块级子元素的 li 跳过，pre/table 不动）
    static func paragraphs(in html: String) -> [HtmlParagraph] {
        let ns = html as NSString
        let full = NSRange(location: 0, length: ns.length)
        struct Candidate { let block: NSRange; let inner: NSRange; let tag: String }
        var candidates: [Candidate] = []
        for m in blockRegex.matches(in: html, options: [], range: full) {
            guard let tag = Range(m.range(at: 1), in: html) else { continue }
            candidates.append(Candidate(
                block: m.range, inner: m.range(at: 3),
                tag: String(html[tag]).lowercased()
            ))
        }
        for m in listRegex.matches(in: html, options: [], range: full) {
            guard let inner = Range(m.range(at: 3), in: html) else { continue }
            // li 内含块级子元素时跳过：其 p/h 会被 blockRegex 单独提取，避免重复翻译
            let innerHTML = String(html[inner])
            let innerNSLen = (innerHTML as NSString).length
            if nestedBlockRegex.firstMatch(
                in: innerHTML, options: [],
                range: NSRange(location: 0, length: innerNSLen)
            ) != nil { continue }
            guard let tag = Range(m.range(at: 1), in: html) else { continue }
            candidates.append(Candidate(
                block: m.range, inner: m.range(at: 3),
                tag: String(html[tag]).lowercased()
            ))
        }
        // 按文档位置排序，保证段落序号与阅读顺序一致
        candidates.sort { $0.block.location < $1.block.location }

        var result: [HtmlParagraph] = []
        for c in candidates {
            guard let blockRange = Range(c.block, in: html),
                  let innerRange = Range(c.inner, in: html) else { continue }
            let inner = String(html[innerRange])
            let text = plainText(fromInnerHTML: inner)
            let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
            // 跳过空段、页码、纯符号段
            // 注意：不能要求 isASCII——纯中文/日文/俄文段落会被全部过滤（多语言互译时整本书翻不了）
            // isLetter 已覆盖「至少有一个字母文字」，足以排除纯数字页码与纯标点
            guard trimmed.count >= 2,
                  trimmed.contains(where: { $0.isLetter }) else { continue }
            result.append(HtmlParagraph(
                index: result.count,
                plainText: trimmed,
                blockRange: blockRange,
                innerRange: innerRange,
                tag: c.tag
            ))
        }
        return result
    }

    /// 从标签内部 HTML 提取纯文本（行内 code 用反引号包裹，便于让模型原样保留）
    static func plainText(fromInnerHTML inner: String) -> String {
        var s = inner
        let nsLen = (s as NSString).length
        s = inlineCodeRegex.stringByReplacingMatches(
            in: s, options: [], range: NSRange(location: 0, length: nsLen),
            withTemplate: "`$3`"
        )
        s = brRegex.stringByReplacingMatches(
            in: s, options: [], range: NSRange(location: 0, length: (s as NSString).length),
            withTemplate: " "
        )
        s = anyTagRegex.stringByReplacingMatches(
            in: s, options: [], range: NSRange(location: 0, length: (s as NSString).length),
            withTemplate: ""
        )
        s = decodeEntities(s)
        s = s.replacingOccurrences(of: "\\s+", with: " ", options: .regularExpression)
        return s.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private static func decodeEntities(_ input: String) -> String {
        var s = input
        // 数字实体
        let nsLen = (s as NSString).length
        var replacements: [(NSRange, String)] = []
        for m in numericEntityRegex.matches(in: s, range: NSRange(location: 0, length: nsLen)) {
            guard let r = Range(m.range(at: 1), in: s), let n = UInt32(s[r]),
                  let scalar = Unicode.Scalar(n) else { continue }
            replacements.append((m.range, String(Character(scalar))))
        }
        for m in hexEntityRegex.matches(in: s, range: NSRange(location: 0, length: nsLen)) {
            guard let r = Range(m.range(at: 1), in: s), let n = UInt32(s[r], radix: 16),
                  let scalar = Unicode.Scalar(n) else { continue }
            replacements.append((m.range, String(Character(scalar))))
        }
        if !replacements.isEmpty {
            let ms = NSMutableString(string: s)
            for (range, text) in replacements.sorted(by: { $0.0.location > $1.0.location }) {
                ms.replaceCharacters(in: range, with: text)
            }
            s = ms as String
        }
        // 命名实体（&amp; 必须最后处理）
        let named: [(String, String)] = [
            ("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""),
            ("&apos;", "'"), ("&nbsp;", " "), ("&#39;", "'"), ("&#34;", "\"")
        ]
        for (ent, ch) in named {
            s = s.replacingOccurrences(of: ent, with: ch)
        }
        s = s.replacingOccurrences(of: "&amp;", with: "&")
        return s
    }

    static func escapeHTML(_ text: String) -> String {
        text.replacingOccurrences(of: "&", with: "&amp;")
            .replacingOccurrences(of: "<", with: "&lt;")
            .replacingOccurrences(of: ">", with: "&gt;")
    }

    // MARK: - 图片路径改写

    /// 把 img/image 的相对 src、link 的 href 改写为「相对渲染视图所在目录（书根/.transread/）」的路径。
    /// 章节在 `OEBPS/xhtml/` 下，`../images/x.jpg` 这类原始相对路径从 `.transread/view.xhtml`
    /// 解析会指到书库目录之外，WKWebView 直接拒绝加载（图片全挂的根因）。
    /// - Parameter baseDir: 当前章节文件相对书籍根目录的目录（如 "OEBPS/xhtml"）
    /// - Note: 远程地址（http/https/data:/#锚点）不改写；EPUB 导出不受影响（不调用本方法）
    static func rewriteAssetPaths(_ html: String, baseDir: String) -> String {
        let ms = NSMutableString(string: html)
        struct Edit { let range: NSRange; let text: String }
        var edits: [Edit] = []

        func collect(_ regex: NSRegularExpression) {
            let current = ms as String
            let full = NSRange(location: 0, length: (current as NSString).length)
            for m in regex.matches(in: current, options: [], range: full) {
                guard let valueRange = Range(m.range(at: 2), in: current) else { continue }
                let value = String(current[valueRange])
                let fixed = resolveRelativePath(value, baseDir: baseDir)
                if fixed != value {
                    edits.append(Edit(range: m.range(at: 2), text: fixed))
                }
            }
        }
        collect(imgSrcDoubleRegex)
        collect(imgSrcSingleRegex)
        collect(svgImageHrefRegex)
        collect(linkHrefDoubleRegex)
        collect(linkHrefSingleRegex)

        for e in edits.sorted(by: { $0.range.location > $1.range.location }) {
            ms.replaceCharacters(in: e.range, with: e.text)
        }
        return ms as String
    }

    /// 相对路径解析：拼接 baseDir 后消解 `.` 与 `..`，并加 `../` 前缀
    /// （渲染视图在书根/.transread/ 下，相对它要回到书根一层）；远程/锚点地址原样返回
    static func resolveRelativePath(_ value: String, baseDir: String) -> String {
        let trimmed = value.trimmingCharacters(in: .whitespaces)
        if trimmed.contains("://") || trimmed.hasPrefix("data:") || trimmed.hasPrefix("#") || trimmed.hasPrefix("/") {
            return value
        }
        // 去掉片段与查询（图片地址一般没有，防御一下）
        let clean = trimmed.split(whereSeparator: { $0 == "#" || $0 == "?" }).first.map(String.init) ?? trimmed
        var stack: [String] = []
        let combined = baseDir.isEmpty ? clean : (baseDir + "/" + clean)
        for part in combined.split(separator: "/") {
            switch part {
            case ".": continue
            case "..": _ = stack.popLast()
            default: stack.append(String(part))
            }
        }
        return "../" + stack.joined(separator: "/")
    }

    // MARK: - 正文内部链接改写（拦截 WebView 裸导航）

    /// 把章节正文 `<a href>` 的内部链接改写成 `transread://chapter/<index>#<anchor>` 自定义协议。
    /// 渲染视图在书根 `.transread/` 下，原始相对链接本来就会解析到错误目录；改写后由页面 JS
    /// 拦截点击并交给 Swift 切章/定位，避免 WKWebView 直接导航到另一个 XHTML 脱离分页与译文层。
    /// 外链（http/https/mailto 等带 scheme）与同文档锚点（#xxx）保持原样，由 JS 点击拦截另行处理。
    static func rewriteInternalLinks(_ html: String, chapterHref: String, chapters: [String]) -> String {
        let ms = NSMutableString(string: html)
        struct Edit { let range: NSRange; let text: String }
        var edits: [Edit] = []

        let patterns = [
            "(<a\\b[^>]*?\\bhref\\s*=\\s*\")([^\"]+)(\")",
            "(<a\\b[^>]*?\\bhref\\s*=\\s*')([^']+)(')"
        ]
        let full = NSRange(location: 0, length: (html as NSString).length)
        let chapterDir = chapterHref.split(separator: "/").dropLast().joined(separator: "/")
        for pattern in patterns {
            let re = makeRegex(pattern, [.caseInsensitive])
            for m in re.matches(in: html, options: [], range: full) {
                guard let vRange = Range(m.range(at: 2), in: html) else { continue }
                let raw = String(html[vRange])
                guard let target = chapterLinkTarget(raw, chapterDir: chapterDir, chapters: chapters),
                      target != raw else { continue }
                edits.append(Edit(range: m.range(at: 2), text: target))
            }
        }
        for e in edits.sorted(by: { $0.range.location > $1.range.location }) {
            ms.replaceCharacters(in: e.range, with: e.text)
        }
        return ms as String
    }

    /// 解析单条 href 的目标：spine 内链 → transread://chapter/<idx>[#anchor]；
    /// 不在 spine 的本地文件 → transread://missing（点击无动作）；外链/同文档锚点 → nil（不改写）。
    private static func chapterLinkTarget(_ raw: String, chapterDir: String, chapters: [String]) -> String? {
        let trimmed = raw.trimmingCharacters(in: .whitespaces)
        if trimmed.isEmpty || trimmed.hasPrefix("#") { return nil }
        // 带 scheme 的外链 / javascript / data 等一律不改写
        if trimmed.range(of: "^[a-zA-Z][a-zA-Z0-9+.-]*:", options: .regularExpression) != nil {
            return nil
        }
        let parts = trimmed.split(separator: "#", maxSplits: 1, omittingEmptySubsequences: false)
        let pathPart = String(parts[0])
        let anchor = parts.count > 1 ? String(parts[1]) : ""
        if pathPart.isEmpty { return nil }
        let cleanPath = pathPart.split(separator: "?").first.map(String.init) ?? pathPart
        let decoded = cleanPath.removingPercentEncoding ?? cleanPath
        let combined = chapterDir.isEmpty ? decoded : (chapterDir + "/" + decoded)
        var stack: [String] = []
        for part in combined.split(separator: "/") {
            switch part {
            case ".": continue
            case "..": _ = stack.popLast()
            default: stack.append(String(part))
            }
        }
        let resolved = stack.joined(separator: "/")
        var index = chapters.firstIndex(of: resolved)
        if index == nil {
            let lower = resolved.lowercased()
            index = chapters.firstIndex { $0.lowercased() == lower }
        }
        guard let idx = index else { return "transread://missing" }
        return "transread://chapter/\(idx)" + (anchor.isEmpty ? "" : "#" + anchor)
    }

    /// 把任意字符串编码成可嵌入 JS 的字面量（JSON 编码处理引号/反斜杠/控制字符；转义 `</` 防 XML CDATA 断裂）
    static func jsStringLiteral(_ s: String) -> String {
        guard let data = try? JSONEncoder().encode(s),
              let text = String(data: data, encoding: .utf8) else { return "\"\"" }
        return text.replacingOccurrences(of: "</", with: "<\\/")
    }

    /// 按模式注入译文，并注入阅读 CSS / 分页 JS / 主题覆盖
    /// - Parameters:
    ///   - translations: 段落序号 → 中文译文
    ///   - fullCSS: 阅读器内完整排版（导出时只注入译文样式）
    ///   - paged: 翻页模式（CSS 分栏 + JS 桥）；false 为滚动模式
    ///   - theme: 阅读主题（follow/light/dark，仅阅读器内生效）
    ///   - initialPage: 加载后跳转的页码（章内页码记忆）
    ///   - dualPage: 双页摊开模式（列宽减半、gap 不变，两列铺满一屏）
    static func transform(
        html: String,
        paragraphs: [HtmlParagraph],
        translations: [Int: String],
        mode: DisplayMode,
        fontScale: Double,
        fullCSS: Bool = true,
        paged: Bool = false,
        theme: ReadingTheme = .follow,
        initialPage: Int = 0,
        dualPage: Bool = false,
        anchorIndex: Int = -1,
        linkAnchor: String = ""
    ) -> String {
        let ms = NSMutableString(string: html)
        struct Edit { let location: Int; let length: Int; let text: String }
        var edits: [Edit] = []

        if mode != .original {
            for para in paragraphs {
                guard let zh = translations[para.index], !zh.isEmpty else { continue }
                let innerNS = NSRange(para.innerRange, in: html)
                switch mode {
                case .original:
                    break
                case .bilingual:
                    // 注入到标签内部末尾（li/p/h 通用，导出的 XHTML 始终合法）
                    edits.append(Edit(
                        location: innerNS.location + innerNS.length,
                        length: 0,
                        text: "<span class=\"tr-zh\">" + escapeHTML(zh) + "</span>"
                    ))
                case .translated:
                    edits.append(Edit(
                        location: innerNS.location,
                        length: innerNS.length,
                        text: escapeHTML(zh)
                    ))
                }
            }
        }
        // 阅读器内给每个段落打锚点属性，供书签 JS 上报「当前页首个可见段落」
        // 段落 index 与译文缓存共用同一套编号，稳定锚点 = 章 href + index + 文本哈希
        if fullCSS {
            for para in paragraphs {
                let block = String(html[para.blockRange])
                guard let close = block.firstIndex(of: ">") else { continue }
                let open = String(block[...close])
                guard !open.contains("data-pidx") else { continue }
                // 插入点 = 起始标签的 '>'；译文 edit 在 innerRange（其后），两者不重叠
                let openNS = NSRange(para.blockRange, in: html)
                edits.append(Edit(
                    location: openNS.location + (open as NSString).length - 1,
                    length: 1,
                    text: " data-pidx=\"\(para.index)\">"
                ))
            }
        }
        // 从后往前替换，位置不会失效
        for e in edits.sorted(by: { $0.location > $1.location }) {
            ms.replaceCharacters(in: NSRange(location: e.location, length: e.length), with: e.text)
        }
        var out = ms as String
        out = injectAssets(
            out,
            fontScale: fontScale,
            full: fullCSS,
            needsTranslationStyle: mode == .bilingual,
            paged: paged,
            theme: theme,
            initialPage: initialPage,
            dualPage: dualPage,
            anchorIndex: anchorIndex,
            linkAnchor: linkAnchor
        )
        return out
    }

    // MARK: - 资产注入

    private static func injectAssets(
        _ html: String,
        fontScale: Double,
        full: Bool,
        needsTranslationStyle: Bool,
        paged: Bool,
        theme: ReadingTheme,
        initialPage: Int,
        dualPage: Bool,
        anchorIndex: Int,
        linkAnchor: String
    ) -> String {
        var assets = ""

        if full {
            var base = "body{font-size:\(Int(16 * fontScale))px !important;line-height:1.8 !important;"
            base += "font-family:-apple-system,'PingFang SC','Hiragino Sans GB',Georgia,serif !important;}"
            // 原书常见「章节扉页图」印刷排版：figure.opener 用负上边距把图拉到章节标题行上，
            // 印刷品里是设计好的组合；重排阅读器里会把标题文字盖住 → 取消负上边距
            base += "#tr-col figure[class*=\"opener\"]{margin-top:0 !important;}"
            if paged {
                // 图书 App 风格：宽边距、居中栏
                base += "html{overflow:hidden;height:100%;}"
                base += "body{margin:0 !important;padding:0 !important;height:100vh !important;}"
                base += "#tr-col{height:100vh;box-sizing:border-box;padding:40px 88px;"
                // 列宽不由 CSS 用 vw 自行推断：vw 可能和 JS 滚动步长用的布局视口分叉，
                // 双页右侧就会露出下一列一小条。下面 pagedScript 会把 --tr-col-* 同步成
                // documentElement.clientWidth 推导出的精确值，三者永远同一来源。
                base += "column-width:var(--tr-col-w);column-gap:var(--tr-col-gap,88px);"
                base += "overflow-wrap:break-word;}"   // 长单词/长 URL 不撑破栏宽（撑破会导致分页偏移）
                base += "#tr-col img,#tr-col svg,#tr-col video,#tr-col table,#tr-col pre{max-width:100% !important;break-inside:avoid;}"
                // 图片高于视口时无法断栏，会把后续内容顶出对齐范围 → 限制最大高度
                base += "#tr-col img,#tr-col svg{max-height:calc(100vh - 120px);}"
            } else {
                base += "body{max-width:46em;margin:0 auto;padding:2.5em 1.5em;}"
                base += "img,svg,video{max-width:100% !important;height:auto !important;}"
            }
            base += "pre,code{font-family:'SF Mono',Menlo,monospace !important;}"
            base += "pre{white-space:pre-wrap !important;word-break:break-word;}"
            assets += "<style>" + base + "</style>"
        }

        if needsTranslationStyle {
            var tr = ".tr-zh{display:block;color:#1e63c4;background:rgba(30,99,196,.07);"
            tr += "border-left:3px solid rgba(30,99,196,.45);"
            tr += "padding:3px 12px;margin:8px 0 16px;line-height:1.8;}"
            assets += "<style>" + tr + "</style>"
        }

        // 深色主题覆盖（仅阅读器内；导出 full=false 不注入）
        if full, theme != .light {
            let dark = "html{background:#1E1E20 !important;}"
                + "body{background:#1E1E20 !important;color:#D6D6D6 !important;}"
                + "h1,h2,h3,h4,h5,h6{color:#EAEAEA !important;}"
                + "a{color:#6CB6FF !important;}"
                + "code,pre{background:#2A2A2E !important;color:#E4E4E4 !important;}"
                + "table,th,td{border-color:#48484A !important;}"
                + "hr{background:#48484A !important;border:none !important;}"
                + "blockquote{color:#C7C7CC !important;}"
                // 原书 CSS 常给正文设 color:black（如 p.normal），body 的继承色会被子元素自身声明盖掉
                // → 逐元素强制浅色；排除 .tr-zh 保留译文蓝
                + "#tr-col p,#tr-col li,#tr-col div,#tr-col span:not(.tr-zh),#tr-col em,"
                + "#tr-col strong,#tr-col td,#tr-col th,#tr-col blockquote{color:#D6D6D6 !important;}"
                // 表格斑马纹：原书常见 #d1d3d4/#e6e7e8 浅灰行底，深色下会跟浅色文字同色洗白
                + "#tr-col table{background:transparent !important;}"
                + "#tr-col tbody tr:nth-child(odd){background:#26262A !important;}"
                + "#tr-col tbody tr:nth-child(even){background:transparent !important;}"
                // 原书自带浅底的提示框（aside.box / NOTE / Important / Caution / AI Helper）
                // 改成深色底 + 浅字；不能只保留浅底深字，否则 CSS 优先级一变就洗白
                + "#tr-col aside[class*=\"box\"],#tr-col div[class*=\"note\"],"
                + "#tr-col div[class*=\"important\"],#tr-col div[class*=\"caution\"],"
                + "#tr-col div[class*=\"aihelper\"]"
                + "{background:#2A2A2E !important;border-color:#48484A !important;}"
                + "#tr-col aside[class*=\"box\"] *:not(.tr-zh),#tr-col div[class*=\"note\"] *:not(.tr-zh),"
                + "#tr-col div[class*=\"important\"] *:not(.tr-zh),#tr-col div[class*=\"caution\"] *:not(.tr-zh),"
                + "#tr-col div[class*=\"aihelper\"] *:not(.tr-zh)"
                + "{color:#D6D6D6 !important;}"
                + ".tr-zh{color:#79B8FF !important;background:rgba(121,184,255,.10) !important;"
                + "border-left-color:rgba(121,184,255,.50) !important;}"
            if theme == .dark {
                assets += "<style>" + dark + "</style>"
            } else {
                assets += "<style>@media (prefers-color-scheme: dark){" + dark + "}</style>"
            }
        }

        // 批注（划线/笔记）样式与 JS：仅阅读器注入，导出（full=false）不携带
        if full {
            var hl = "mark.tr-hl{color:inherit;padding:0 1px;border-radius:2px;}"
            for c in HighlightColor.allCases {
                hl += "mark.tr-hl.tr-hl-\(c.rawValue){background:\(c.webColor);}"
            }
            assets += "<style>" + hl + "</style>"
            assets += annotationScript()
        }

        // 正文链接拦截（分页 / 滚动模式都注入）：内链交 Swift 切章、同文锚点定位、外链系统浏览器
        if full {
            assets += linkScript(linkAnchor: linkAnchor)
        }

        // 翻页模式 JS（CDATA 保证 XHTML XML 合法）
        if full, paged {
            assets += pagedScript(initialPage: initialPage, anchorIndex: anchorIndex, dualPage: dualPage)
        }

        guard !assets.isEmpty else { return html }
        if let r = html.range(of: "<head[^>]*>", options: [.regularExpression, .caseInsensitive]) {
            return html.replacingCharacters(in: r.upperBound..<r.upperBound, with: assets)
        }
        return assets + html
    }

    /// 正文链接拦截 JS（分页 / 滚动模式共用）：
    /// - 内链（已改写成 transread://chapter/<idx>#<anchor>）→ 上报 Swift 切章/定位
    /// - 同文档锚点 #xxx → 分页模式下 gotoElement 吸附到元素所在页，滚动模式 scrollIntoView
    /// - 外链 → 上报 Swift 用系统浏览器打开
    /// 所有链接点击都 preventDefault，绝不让 WebView 裸导航脱离阅读器渲染层。
    private static func linkScript(linkAnchor: String) -> String {
        let js = """
        (function(){
          var linkAnchor = \(jsStringLiteral(linkAnchor));
          function page(){ return window.transreadPage; }
          function post(obj){ try { window.webkit.messageHandlers.transread.postMessage(obj); } catch(e) {} }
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
            var m = href.match(/^transread:\\/\\/chapter\\/(\\d+)(?:#(.*))?$/);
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
        })();
        """
        return "<script>//<![CDATA[\n" + js + "\n//]]></script>"
    }

    /// 分页 JS：分栏包裹、页码上报、点击边缘翻页、方向键翻页
    private static func pagedScript(initialPage: Int, anchorIndex: Int, dualPage: Bool) -> String {
        let js = """
        (function(){
          var initialPage = \(max(initialPage, 0));
          var anchorIndex = \(anchorIndex);
          var dualLayout = \(dualPage ? "true" : "false");
          // 页序号是布局无关的状态；窗口缩放时必须记住页序号，而不是像素偏移。
          // 否则 resize 后视口已变、scrollLeft 还是旧像素，cur() 会算出非整数页码，
          // 表现为文字偏移、双页模式右侧多露出一列。
          var rememberedPage = 0;
          var resizing = false;
          var resizeTimer = 0;
          // load 完成前忽略尺寸观察，避免和初始锚点恢复互相踩
          var layoutReady = false;
          // CSS 多列用的是 documentElement 的布局宽度；不能用 window.innerWidth：
          // 它在滚动条/WebKit 缩放/分栏宽度变化时可能与布局视口分叉，
          // 步长只要差几十像素，下一列就会在屏幕右侧露出一小条。
          function step(){ return document.documentElement.clientWidth || window.innerWidth; }
          // 列宽和 gap 也由同一个布局宽度推导，避免 CSS vw 与 JS step 分叉。
          // 关键约束：双页的「列宽 + gap」必须正好等于半屏；
          // 这样每两列前进一屏，列首始终落在 [88, W/2+88, W+88...]，
          // 否则从第 2 屏起左边裁掉一段、右边露出下一列。
          // 推导：2*(cw+gap)=W，同时两列+gap 要落在左右 padding 内：
          // 2*cw+gap=W-176 => gap=176, cw=W/2-176。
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
          function report(){ try { window.webkit.messageHandlers.transread.postMessage({type:'pages', total: total(), current: cur() + 1, anchor: anchor()}); } catch(e) {} rememberedPage = cur(); }
          function boundary(dir){ try { window.webkit.messageHandlers.transread.postMessage({type:'boundary', dir: dir}); } catch(e) {} }
          // 边界用真实滚动位置判定（scrollWidth 是布局事实，不依赖页数估算/字体图片加载时序）
          function atEnd(){ var el = document.documentElement; return el.scrollLeft >= el.scrollWidth - step() - 2; }
          function atStart(){ return document.documentElement.scrollLeft <= 2; }
          function goto(p){ p = Math.max(0, Math.min(total() - 1, p)); rememberedPage = p; document.documentElement.scrollLeft = p * step(); report(); }
          // resize 后用新视口宽度把 rememberedPage 重新吸附到页首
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
            // initialPage 从 Swift 传来是 1-based 页码（savePage 存 currentPage），goto 参数是 0-based 索引
            // 直接 goto(initialPage) 会整体偏移一页：放大字号 reload 后表现为文字整体错位，翻一下页又"好了"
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
          // WebView 自身宽度变化（窗口 resize、侧栏分栏拖动）都必须重新吸附；
          // NavigationSplitView 改 WebView frame 时不一定派发 window.resize。
          function scheduleRestore(){
            if (!layoutReady) { return; }
            // 先让列宽跟随新的布局视口重排，再吸附 rememberedPage
            applyColumns();
            resizing = true;
            clearTimeout(resizeTimer);
            // 不用 requestAnimationFrame：离屏 WKWebView / 后台窗口可能不触发 rAF，
            // 用短超时仍能在布局稳定后吸附，且不会漏掉连续 resize。
            resizeTimer = setTimeout(function(){ restorePage(); resizing = false; }, 60);
          }
          window.addEventListener('resize', scheduleRestore);
          if (window.ResizeObserver) {
            new ResizeObserver(scheduleRestore).observe(document.documentElement);
          }
          document.addEventListener('scroll', function(){ if (!resizing) { report(); } }, {passive: true});
          document.addEventListener('click', function(e){
            if (String(window.getSelection()).length > 0) { return; }
            // 点链接/交互元素绝不当作翻页；链接本身由导航代理处理
            var t = e.target;
            if (t && t.closest && t.closest('a, button, input, select, textarea, label, summary, mark')) { return; }
            // 只有点击落在正文容器本身的空白边距上才翻页；点到 h1/p/img 等正文元素一律不翻。
            // 实测：标题 h1 左边界正好是 88px（#tr-col 的 padding），若只用像素阈值且含等号，
            // 点标题最左一像素仍会 prev() → 章首跨章跳转。用 target 判定从根上避开正文。
            if (t && t.id !== 'tr-col' && t.tagName !== 'BODY' && t.tagName !== 'HTML') { return; }
            var w = step();
            var edge = 88;  // 覆盖整个空白边距；正文元素由上面的 target 判定排除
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
        })();
        """
        return "<script>//<![CDATA[\n" + js + "\n//]]></script>"
    }

    /// 批注 JS：选中上报、划线回注（跨节点按前后文锚点定位）、mark 点击上报、移除划线
    private static func annotationScript() -> String {
        let js = """
        (function(){
          function post(msg){ try { window.webkit.messageHandlers.transread.postMessage(msg); } catch(e) {} }
          function norm(s){ return String(s || '').replace(/\\s+/g, ' '); }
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
          // 构建正文归一化文本模型：折叠空白，并记录每个输出字符所属的文本节点与偏移
          function buildModel(){
            var chars = [], refs = [], pendingSpace = false;
            var nodes = textNodes(document.body);
            for (var i = 0; i < nodes.length; i++){
              var t = nodes[i].nodeValue;
              for (var j = 0; j < t.length; j++){
                var ch = t.charAt(j);
                if (/\\s/.test(ch)) { pendingSpace = true; continue; }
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
        })();
        """
        return "<script>//<![CDATA[\n" + js + "\n//]]></script>"
    }
}
