import SwiftUI
import WebKit
import AppKit

// MARK: - 阅读器

/// JS 上报的选中候选（归一化原文 + 前后文锚点）
struct SelectionCandidate {
    let text: String
    let prefix: String
    let suffix: String
}

/// 正文链接跳转（跨章）：记录目标章与元素锚点，切章重载时由 prepareRenderURL 消费
private struct PendingLinkJump: Equatable {
    let chapter: Int
    let anchor: String
}

struct ReaderView: View {
    @EnvironmentObject private var store: AppStore
    @Binding var displayMode: DisplayMode
    @Binding var fontScale: Double
    @Binding var pageLayout: PageLayout
    @ObservedObject var pageController: ReaderPageController

    @AppStorage("pagedReading") private var pagedReading = true
    @AppStorage("readingTheme") private var readingTheme: ReadingTheme = .follow

    @State private var loadTarget: URL?
    @State private var loadToken = 0
    @State private var lastRenderKey: String?

    /// 全书页数（已读章精确 + 未读章按均值估算）
    @State private var bookPageTotal = 0
    @State private var bookPagesEstimated = false

    /// 自动书签节流：同一章同一段不重复写盘
    @State private var lastAutoAnchorKey = ""

    /// 正文内链跨章跳转：切章重载时消费（锚点为空表示落在目标章开头）
    @State private var pendingLinkJump: PendingLinkJump?

    // 批注（划线 + 笔记）
    @State private var pendingSelection: SelectionCandidate?
    @State private var noteTarget: Annotation?
    @State private var showAnnotationsList = false

    var body: some View {
        syncTriggers(reloadTriggers(sheetTriggers(readerChrome)))
    }

    // MARK: 面板（笔记编辑器 / 批注列表）

    private func sheetTriggers<V: View>(_ base: V) -> some View {
        base
            .sheet(item: $noteTarget) { ann in
                NoteEditorView(
                    annotation: ann,
                    onSave: { newNote in
                        store.updateAnnotationNote(id: ann.id, note: newNote)
                    },
                    onDelete: {
                        store.deleteAnnotation(ann.id)
                    }
                )
            }
            .sheet(isPresented: $showAnnotationsList) {
                AnnotationsPanelView()
                    .environmentObject(store)
            }
    }

    // MARK: 生命周期与刷新触发（拆层避免 body 类型检查超时）

    private func reloadTriggers<V: View>(_ base: V) -> some View {
        base
            .onAppear { reload() }
            .onChange(of: store.selectedBookID) { _, _ in reload() }
            .onChange(of: store.currentChapterIndex) { _, _ in reload() }
            .onChange(of: displayMode) { _, _ in reload() }
            .onChange(of: fontScale) { _, _ in reload() }
    }

    private func syncTriggers<V: View>(_ base: V) -> some View {
        base
            .onChange(of: pagedReading) { _, _ in reload(preserveAnchor: true) }
            .onChange(of: pageLayout) { _, _ in reload(preserveAnchor: true) }
            .onChange(of: readingTheme) { _, _ in reload() }
            .onChange(of: store.translationVersion) { _, _ in
                // 有新译文落地且当前非纯原文模式时刷新
                if displayMode != .original { reload() }
            }
            .onChange(of: store.annotations) { _, _ in
                // 批注面板增删改后同步阅读视图：清掉旧 mark 重画当前章（apply 幂等，已有 mark 跳过）
                syncMarksToDOM()
            }
    }

    // MARK: 阅读区（WebView + 各浮层，拆开避免 body 类型检查超时）

    private var readerChrome: some View {
        WebView(
            target: loadTarget,
            readAccess: store.selectedBook?.rootURL,
            token: loadToken,
            theme: readingTheme,
            pageController: pageController,
            onBoundary: { handleBoundary($0) },
            onLink: { chapter, anchor in handleInternalLink(chapter: chapter, anchor: anchor) },
            onExternal: { raw in handleExternalLink(raw) },
            onPages: { total, current, anchor in
                recordBookPages(total: total)
                recordAutoBookmark(anchor: anchor, page: current, total: total)
            },
            onSelection: { text, prefix, suffix in
                pendingSelection = SelectionCandidate(text: text, prefix: prefix, suffix: suffix)
            },
            onMarkTap: { id in
                if let ann = store.annotations.first(where: { $0.id == id }) {
                    noteTarget = ann
                }
            },
            onReady: {
                applyCurrentChapterHighlights()
            }
        )
        .ignoresSafeArea(edges: .bottom)
        .overlay(alignment: .bottom) { pageFooter }
        .overlay(alignment: .top) { selectionOverlay }
        .overlay(alignment: .center) { edgeArrows }
    }

    /// 图书 App 风格：底部居中胶囊，含本章进度条 + 当前页/总页数 + 章节位置
    private var pageFooter: some View {
        Group {
            if pagedReading {
                VStack(spacing: 6) {
                    // 细进度条：直观反映本章翻页进度
                    GeometryReader { geo in
                        let ratio = pageController.totalPages > 1
                            ? Double(pageController.currentPage - 1) / Double(pageController.totalPages - 1)
                            : 1.0
                        ZStack(alignment: .leading) {
                            Capsule().fill(pageLabelColor.opacity(0.18))
                            Capsule().fill(pageLabelColor.opacity(0.7))
                                .frame(width: max(6, geo.size.width * ratio))
                        }
                    }
                    .frame(width: 160, height: 3)

                    HStack(spacing: 5) {
                        Text("\(pageController.currentPage) / \(pageController.totalPages)")
                        if bookPageTotal > 0 {
                            Text("·")
                            Text("全书\(bookPagesEstimated ? "约" : "") \(bookPageTotal) 页")
                        }
                        if let book = store.selectedBook, book.chapters.indices.contains(store.currentChapterIndex) {
                            Text("·")
                            Text("第 \(store.currentChapterIndex + 1)/\(book.chapters.count) 章")
                        }
                    }
                    .font(.system(size: 12))
                    .monospacedDigit()
                    .foregroundStyle(pageLabelColor)
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 9)
                .background(Capsule().fill(.ultraThinMaterial))
                .overlay(Capsule().strokeBorder(pageLabelColor.opacity(0.15)))
                .padding(.bottom, 10)
                .accessibilityElement(children: .combine)
                .accessibilityLabel("第 \(pageController.currentPage) 页，共 \(pageController.totalPages) 页")
            }
        }
    }

    /// 选中文字后浮出的操作条：划线（四色）/ 写笔记 / 取消
    @ViewBuilder
    private var selectionOverlay: some View {
        if let sel = pendingSelection {
            selectionBar(sel)
        }
    }

    /// 边缘翻页箭头：让「点击左右边缘翻页」有可见落点，悬停时高亮
    private var edgeArrows: some View {
        Group {
            if pagedReading {
                HStack {
                    EdgeArrow(systemName: "chevron.left", theme: readingTheme) {
                        pageController.go(-1)
                    }
                    Spacer()
                    EdgeArrow(systemName: "chevron.right", theme: readingTheme) {
                        pageController.go(1)
                    }
                }
                .padding(.horizontal, 12)
            }
        }
    }

    // MARK: 翻页边界（章尾/章首跨章）

    private func handleBoundary(_ dir: String) {
        let book = store.selectedBook
        guard let book, book.chapters.indices.contains(store.currentChapterIndex) else { return }
        let delta = dir == "next" ? 1 : -1
        let next = store.currentChapterIndex + delta
        guard book.chapters.indices.contains(next) else { return }
        if dir == "prev" {
            // 先把当前章末页位置记下（resetPage 会清显示值），回到上一章时直接落在末页
            pageController.savePage(key: book.chapters[store.currentChapterIndex])
        } else {
            // 前进进入下一章应从头开始，不恢复旧阅读位置
            pageController.clearSaved(key: book.chapters[next])
        }
        pageController.resetPage()
        store.setCurrentChapter(next)
    }

    // MARK: 正文链接跳转（内链切章/锚点 + 外链系统浏览器）

    /// 内链：同章直接定位元素锚点；跨章记录待跳转锚点后切章（reload 时由 prepareRenderURL 消费）
    private func handleInternalLink(chapter: Int, anchor: String) {
        guard let book = store.selectedBook, book.chapters.indices.contains(chapter) else { return }
        if chapter == store.currentChapterIndex {
            guard !anchor.isEmpty else { return }
            let lit = HtmlTool.jsStringLiteral(anchor)
            pageController.webView?.evaluateJavaScript(
                "window.transreadPage && window.transreadPage.gotoElement(\(lit))",
                completionHandler: nil
            )
            return
        }
        pendingLinkJump = PendingLinkJump(chapter: chapter, anchor: anchor)
        store.setCurrentChapter(chapter)
    }

    /// 外链：交给系统默认浏览器 / 邮件客户端，绝不让 WKWebView 把阅读器导航走
    private func handleExternalLink(_ raw: String) {
        guard let url = URL(string: raw), let scheme = url.scheme?.lowercased(),
              ["http", "https", "mailto"].contains(scheme) else { return }
        NSWorkspace.shared.open(url)
    }

    // MARK: 批注同步（面板增删改 → 清空旧 mark 重画当前章）

    private func syncMarksToDOM() {
        guard let webView = pageController.webView else { return }
        webView.evaluateJavaScript(
            "window.transreadClear && window.transreadClear()",
            completionHandler: nil
        )
        applyCurrentChapterHighlights()
    }

    // MARK: 批注逻辑

    private func selectionBar(_ sel: SelectionCandidate) -> some View {
        HStack(spacing: 10) {
            ForEach(HighlightColor.allCases) { c in
                Button {
                    makeAnnotation(color: c, openEditor: false)
                } label: {
                    Circle()
                        .fill(swatch(c))
                        .frame(width: 18, height: 18)
                        .overlay(Circle().strokeBorder(Color.primary.opacity(0.25)))
                }
                .buttonStyle(.plain)
                .accessibilityLabel("划线（\(c.label)）")
            }

            Divider()
                .frame(height: 16)

            Button {
                makeAnnotation(color: .yellow, openEditor: true)
            } label: {
                Label("笔记", systemImage: "square.and.pencil")
            }
            .buttonStyle(.plain)

            Button("取消") {
                pendingSelection = nil
                clearJSSelection()
            }
            .buttonStyle(.plain)
            .foregroundStyle(.secondary)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .background(.ultraThinMaterial, in: Capsule())
        .overlay(Capsule().strokeBorder(Color.primary.opacity(0.12)))
        .shadow(color: .black.opacity(0.18), radius: 5, y: 2)
        .padding(.top, 12)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("划线与笔记操作")
    }

    private func swatch(_ c: HighlightColor) -> Color {
        switch c {
        case .yellow: return Color.yellow.opacity(0.85)
        case .green: return Color.green.opacity(0.7)
        case .blue: return Color.blue.opacity(0.6)
        case .pink: return Color.pink.opacity(0.6)
        }
    }

    /// 由当前选中创建划线（笔记先落黄色划线再开编辑器）
    private func makeAnnotation(color: HighlightColor, openEditor: Bool) {
        guard let book = store.selectedBook,
              book.chapters.indices.contains(store.currentChapterIndex),
              let sel = pendingSelection else { return }
        let ann = Annotation(
            id: UUID().uuidString,
            chapterHref: book.chapters[store.currentChapterIndex],
            text: sel.text,
            prefix: sel.prefix,
            suffix: sel.suffix,
            color: color,
            note: "",
            createdAt: Date()
        )
        store.addAnnotation(ann)
        pendingSelection = nil
        clearJSSelection()
        if openEditor {
            noteTarget = ann
        }
    }

    private func clearJSSelection() {
        pageController.webView?.evaluateJavaScript(
            "window.getSelection().removeAllRanges()",
            completionHandler: nil
        )
    }

    private func applyCurrentChapterHighlights() {
        guard let book = store.selectedBook,
              book.chapters.indices.contains(store.currentChapterIndex) else { return }
        let key = book.chapters[store.currentChapterIndex]
        let list = store.annotations.filter { $0.chapterHref == key }
        applyHighlights(list)
    }

    private func applyHighlights(_ list: [Annotation]) {
        guard !list.isEmpty,
              let data = try? JSONEncoder().encode(list.map { HighlightPayload($0) }),
              let json = String(data: data, encoding: .utf8) else { return }
        pageController.webView?.evaluateJavaScript(
            "window.transreadApply(\(json))",
            completionHandler: nil
        )
    }

    /// 章节文件目录相对书籍根目录的路径（如 "OEBPS/xhtml"）
    static func relativeChapterDir(chapterURL: URL, rootURL: URL) -> String {
        let root = rootURL.path.hasSuffix("/")
            ? String(rootURL.path.dropLast())
            : rootURL.path
        let dir = chapterURL.deletingLastPathComponent().path
        guard dir.hasPrefix(root + "/") else { return "" }
        return String(dir.dropFirst(root.count + 1))
    }

    /// 页码文字颜色随阅读主题（.secondary 只跟随系统外观，深色阅读主题下会看不清）
    private var pageLabelColor: Color {
        switch readingTheme {
        case .dark: return Color.white.opacity(0.45)
        case .light: return Color.black.opacity(0.45)
        case .follow: return Color.secondary
        }
    }

    /// JS 上报本章页数 → 写入账本 → 重算全书页数
    private func recordBookPages(total: Int) {
        guard let book = store.selectedBook,
              book.chapters.indices.contains(store.currentChapterIndex) else { return }
        let href = book.chapters[store.currentChapterIndex]
        let key = PageLedger.layoutKey(fontScale: fontScale, dualPage: pageLayout == .dual, mode: displayMode)
        var ledger = PageLedger.load(for: book)
        guard ledger.record(href: href, pages: total, layoutKey: key) else { return }
        ledger.save(for: book)
        let result = ledger.bookPages(
            chapters: book.chapters, layoutKey: key,
            currentHref: href, currentPages: total
        )
        bookPageTotal = result.total
        bookPagesEstimated = result.estimated
    }

    /// 自动书签：JS 上报当前页首段 index → 存稳定锚点（章 href + 段序号 + 段文本哈希）
    /// 节流：同章同段不重复写盘；翻页导致的重复 report 不会造成大量 IO
    private func recordAutoBookmark(anchor: Int, page: Int, total: Int) {
        guard anchor >= 0,
              let book = store.selectedBook,
              book.chapters.indices.contains(store.currentChapterIndex),
              let html = try? String(contentsOf: book.chapterURL(store.currentChapterIndex), encoding: .utf8) else { return }
        let href = book.chapters[store.currentChapterIndex]
        let paras = HtmlTool.paragraphs(in: html)
        guard paras.indices.contains(anchor) else { return }
        let key = "\(href)#\(anchor)"
        guard key != lastAutoAnchorKey else { return }
        lastAutoAnchorKey = key

        let hash = HashTool.hash(paras[anchor].plainText)
        let bookmark = Bookmark(
            id: BookmarkFile.autoID,
            kind: .auto,
            anchor: BookmarkAnchor(
                chapterHref: href,
                paragraphIndex: anchor,
                paragraphHash: hash,
                pageSnapshot: page,
                totalPagesSnapshot: total
            ),
            note: "",
            createdAt: Date()
        )
        var file = BookmarkFile.load(for: book)
        file.upsert(bookmark)
        file.save(for: book)
    }

    /// 切书/切章时用账本重算全书页数（不等 JS 上报）
    private func refreshBookPagesFromLedger() {
        guard let book = store.selectedBook else { return }
        let key = PageLedger.layoutKey(fontScale: fontScale, dualPage: pageLayout == .dual, mode: displayMode)
        let ledger = PageLedger.load(for: book)
        let href = book.chapters.indices.contains(store.currentChapterIndex)
            ? book.chapters[store.currentChapterIndex] : ""
        let result = ledger.bookPages(
            chapters: book.chapters, layoutKey: key,
            currentHref: href, currentPages: pageController.totalPages
        )
        bookPageTotal = result.total
        bookPagesEstimated = result.estimated
    }

    /// - Parameter preserveAnchor: 单双页/分页模式切换时，页码含义会变（单页第 N 页 ≠ 双页第 N 屏），
    ///   所以不存旧页码，改用当前页首段锚点在新布局中定位，避免内容前后乱跳。
    private func reload(preserveAnchor: Bool = false) {
        if let old = lastRenderKey, !preserveAnchor {
            pageController.savePage(key: old)
        }
        loadToken += 1
        (loadTarget, lastRenderKey) = prepareRenderURL(
            anchorOverride: preserveAnchor ? pageController.currentAnchor : -1
        )
        refreshBookPagesFromLedger()
    }

    /// 读取章节 XHTML → 按模式注入译文 → 写入书籍目录下的临时视图文件
    private func prepareRenderURL(anchorOverride: Int = -1) -> (URL?, String?) {
        guard let book = store.selectedBook,
              book.chapters.indices.contains(store.currentChapterIndex) else {
            return (nil, nil)
        }
        let chapterKey = book.chapters[store.currentChapterIndex]
        let chapterURL = book.chapterURL(store.currentChapterIndex)
        guard var html = try? String(contentsOf: chapterURL, encoding: .utf8) else {
            return (nil, nil)
        }

        // 图片相对路径改写：章节在 opfDir 子目录中，而渲染视图写在书根的 .transread/ 下，
        // `../images/x.jpg` 这类原始相对路径会指到书库之外导致图片全部失效
        html = HtmlTool.rewriteAssetPaths(
            html,
            baseDir: Self.relativeChapterDir(chapterURL: chapterURL, rootURL: book.rootURL)
        )
        // 正文内链改写为 transread://chapter/<idx>#anchor：由页面 JS 拦截后交 Swift 切章/定位，
        // 否则 WKWebView 会直接裸导航到另一个 XHTML，脱离分页与译文渲染层
        html = HtmlTool.rewriteInternalLinks(html, chapterHref: chapterKey, chapters: book.chapters)

        // 正文内链跨章跳转：一次性消费，忽略页码/书签恢复，落在链接目标锚点（空锚点 = 章首）
        var linkJump = false
        var linkAnchor = ""
        if let link = pendingLinkJump, link.chapter == store.currentChapterIndex {
            linkJump = true
            linkAnchor = link.anchor
            pendingLinkJump = nil
        }
        let initialPage = linkJump ? 0 : pageController.restoreValue(key: chapterKey)

        // 恢复优先级：正文链接 > 用户点击书签 > 布局切换时的当前段 > 自动书签 > 页码兜底
        let anchorIndex: Int
        if linkJump {
            anchorIndex = -1
        } else if let pending = store.pendingAnchor, pending.chapterHref == chapterKey {
            anchorIndex = pending.paragraphIndex
            store.pendingAnchor = nil
        } else if anchorOverride >= 0 {
            anchorIndex = anchorOverride
        } else if let auto = BookmarkFile.load(for: book).autoBookmark,
                  auto.anchor.chapterHref == chapterKey {
            anchorIndex = auto.anchor.paragraphIndex
        } else {
            anchorIndex = -1
        }

        let paragraphs = HtmlTool.paragraphs(in: html)
        let map: [Int: TranslationFile.Stored]
        if displayMode != .original {
            let file = store.translations(for: book)
            map = file.chapters[chapterKey] ?? [:]
        } else {
            map = [:]
        }
        html = HtmlTool.transform(
            html: html,
            paragraphs: paragraphs,
            translations: map.mapValues { $0.zh },
            mode: displayMode,
            fontScale: fontScale,
            paged: pagedReading,
            theme: readingTheme,
            initialPage: initialPage,
            dualPage: pagedReading && pageLayout == .dual,
            anchorIndex: pagedReading ? anchorIndex : -1,
            linkAnchor: linkAnchor
        )

        let dir = book.rootURL.appendingPathComponent(".transread", isDirectory: true)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let out = dir.appendingPathComponent("view.xhtml")
        do {
            try html.data(using: .utf8)?.write(to: out, options: .atomic)
            // 缓存穿透：同一 URL 反复重写时 WKWebView 可能命中旧缓存，加 token 参数强制重读
            let bust = out.appending(queryItems: [URLQueryItem(name: "v", value: "\(loadToken)")])
            return (bust, chapterKey)
        } catch {
            return (chapterURL, chapterKey)
        }
    }
}

// MARK: - 边缘翻页箭头

private struct EdgeArrow: View {
    let systemName: String
    let theme: ReadingTheme
    let action: () -> Void
    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            Image(systemName: systemName)
                .font(.system(size: 24, weight: .semibold))
                .foregroundStyle(color)
                .padding(12)
                .background(Circle().fill(.ultraThinMaterial))
        }
        .buttonStyle(.plain)
        .opacity(hovering ? 0.95 : 0.22)
        .scaleEffect(hovering ? 1.08 : 1)
        .animation(.easeOut(duration: 0.15), value: hovering)
        .onHover { hovering = $0 }
        .accessibilityLabel(systemName.contains("left") ? "上一页" : "下一页")
    }

    private var color: Color {
        switch theme {
        case .dark: return .white
        case .light: return .black
        case .follow: return .primary
        }
    }
}

// MARK: - WKWebView 封装（分页 JS 桥 + 主题底色）

struct WebView: NSViewRepresentable {
    let target: URL?
    let readAccess: URL?
    let token: Int
    let theme: ReadingTheme
    let pageController: ReaderPageController
    let onBoundary: (String) -> Void
    var onLink: (Int, String) -> Void = { _, _ in }
    var onExternal: (String) -> Void = { _ in }
    var onPages: (Int, Int, Int) -> Void = { _, _, _ in }
    var onSelection: (String, String, String) -> Void = { _, _, _ in }
    var onMarkTap: (String) -> Void = { _ in }
    var onReady: () -> Void = {}

    func makeCoordinator() -> Coordinator {
        Coordinator(
            pageController: pageController,
            onBoundary: onBoundary,
            onLink: onLink,
            onExternal: onExternal,
            onPages: onPages,
            onSelection: onSelection,
            onMarkTap: onMarkTap,
            onReady: onReady
        )
    }

    final class Coordinator: NSObject, WKScriptMessageHandler, WKNavigationDelegate {
        let pageController: ReaderPageController
        let onBoundary: (String) -> Void
        let onLink: (Int, String) -> Void
        let onExternal: (String) -> Void
        let onPages: (Int, Int, Int) -> Void
        let onSelection: (String, String, String) -> Void
        let onMarkTap: (String) -> Void
        let onReady: () -> Void
        var loadedToken = -1
        var loadedTheme: ReadingTheme?
        weak var webView: WKWebView?

        init(
            pageController: ReaderPageController,
            onBoundary: @escaping (String) -> Void,
            onLink: @escaping (Int, String) -> Void,
            onExternal: @escaping (String) -> Void,
            onPages: @escaping (Int, Int, Int) -> Void,
            onSelection: @escaping (String, String, String) -> Void,
            onMarkTap: @escaping (String) -> Void,
            onReady: @escaping () -> Void
        ) {
            self.pageController = pageController
            self.onBoundary = onBoundary
            self.onLink = onLink
            self.onExternal = onExternal
            self.onPages = onPages
            self.onSelection = onSelection
            self.onMarkTap = onMarkTap
            self.onReady = onReady
        }

        func userContentController(
            _ userContentController: WKUserContentController,
            didReceive message: WKScriptMessage
        ) {
            guard let dict = message.body as? [String: Any] else { return }
            let type = dict["type"] as? String
            if type == "pages",
               let total = dict["total"] as? Int,
               let current = dict["current"] as? Int {
                let controller = pageController
                let pagesHandler = onPages
                let anchor = (dict["anchor"] as? Int)
                    ?? (dict["anchor"] as? NSNumber).map { $0.intValue } ?? -1
                Task { @MainActor in
                    controller.update(total: total, current: current, anchor: anchor)
                    pagesHandler(total, current, anchor)
                }
            } else if type == "boundary",
                      let dir = dict["dir"] as? String {
                let boundary = onBoundary
                Task { @MainActor in
                    boundary(dir)
                }
            } else if type == "link",
                      let chapter = dict["chapter"] as? Int {
                let anchor = dict["anchor"] as? String ?? ""
                let handler = onLink
                Task { @MainActor in
                    handler(chapter, anchor)
                }
            } else if type == "external",
                      let raw = dict["url"] as? String {
                let handler = onExternal
                Task { @MainActor in
                    handler(raw)
                }
            } else if type == "select",
                      let text = dict["text"] as? String {
                let prefix = dict["prefix"] as? String ?? ""
                let suffix = dict["suffix"] as? String ?? ""
                let handler = onSelection
                Task { @MainActor in
                    handler(text, prefix, suffix)
                }
            } else if type == "mark",
                      let id = dict["id"] as? String {
                let handler = onMarkTap
                Task { @MainActor in
                    handler(id)
                }
            } else if type == "ready" {
                let handler = onReady
                Task { @MainActor in
                    handler()
                }
            }
        }

        // MARK: WKNavigationDelegate —— 拦截一切裸导航（正文链接已由页面 JS 接管）

        /// 只放行初始加载的渲染视图（loadFileURL 触发的 .other 文件导航 / about:blank）。
        /// 其余导航一律取消：内链由页面 JS 上报后走 gotoElement/切章，外链统一交系统浏览器打开。
        /// 这是 JS 拦截之外的第二道保险——即便有漏网的链接，也不会把阅读器导航到另一个 XHTML 或外站。
        func webView(
            _ webView: WKWebView,
            decidePolicyFor navigationAction: WKNavigationAction,
            decisionHandler: @escaping (WKNavigationActionPolicy) -> Void
        ) {
            let url = navigationAction.request.url
            if navigationAction.navigationType == .other {
                if url?.isFileURL == true || url?.absoluteString == "about:blank" {
                    decisionHandler(.allow)
                    return
                }
            }
            if let url, let scheme = url.scheme?.lowercased(),
               ["http", "https", "mailto"].contains(scheme) {
                NSWorkspace.shared.open(url)
            }
            decisionHandler(.cancel)
        }
    }

    static func dismantleNSView(_ view: WKWebView, coordinator: Coordinator) {
        view.configuration.userContentController.removeAllScriptMessageHandlers()
    }

    func makeNSView(context: Context) -> WKWebView {
        let config = WKWebViewConfiguration()
        config.userContentController.add(context.coordinator, name: "transread")
        let webView = WKWebView(frame: .zero, configuration: config)
        // 翻页布局依赖「布局视口宽度 = 一页」；WebView 自身的捏合放大会让可视视口
        // 和布局视口分叉，双页右侧就会多出一小条。字号请用工具栏 A+/A- 控制。
        webView.allowsMagnification = false
        webView.magnification = 1
        webView.underPageBackgroundColor = themeBackground(theme)
        webView.navigationDelegate = context.coordinator
        context.coordinator.webView = webView
        pageController.webView = webView
        return webView
    }

    func updateNSView(_ webView: WKWebView, context: Context) {
        if context.coordinator.loadedTheme != theme {
            context.coordinator.loadedTheme = theme
            webView.underPageBackgroundColor = themeBackground(theme)
        }
        guard context.coordinator.loadedToken != token else { return }
        context.coordinator.loadedToken = token
        if let target = target {
            webView.loadFileURL(
                target,
                allowingReadAccessTo: readAccess ?? target.deletingLastPathComponent()
            )
        }
    }

    private func themeBackground(_ theme: ReadingTheme) -> NSColor {
        switch theme {
        case .dark:
            return NSColor(red: 0.118, green: 0.118, blue: 0.125, alpha: 1)
        case .light:
            return .white
        case .follow:
            return .windowBackgroundColor
        }
    }
}
