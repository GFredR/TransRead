import SwiftUI
import AppKit

// MARK: - 根视图：侧栏书库 + 书架网格 / 阅读器（对齐苹果图书 App 交互）

struct ContentView: View {
    @EnvironmentObject private var store: AppStore
    @StateObject private var engine = TranslateEngine()

    @AppStorage("displayMode") private var displayMode: DisplayMode = .bilingual
    @AppStorage("fontScale") private var fontScale: Double = 1.0
    @AppStorage("pagedReading") private var pagedReading = true
    @AppStorage("readingTheme") private var readingTheme: ReadingTheme = .follow
    @AppStorage("pageLayout") private var pageLayout: PageLayout = .single

    @StateObject private var pageController = ReaderPageController()
    @State private var showBookmarks = false

    var body: some View {
        NavigationSplitView {
            sidebar
                .navigationSplitViewColumnWidth(min: 200, ideal: 220, max: 280)
        } detail: {
            if store.selectedBook != nil {
                ReaderView(
                    displayMode: $displayMode,
                    fontScale: $fontScale,
                    pageLayout: $pageLayout,
                    pageController: pageController
                )
            } else {
                shelf
            }
        }
        .navigationTitle(store.selectedBook?.title ?? "书架")
        .toolbar { toolbar }
        .fileImporter(
            isPresented: $store.showImporter,
            allowedContentTypes: [.epubType],
            allowsMultipleSelection: false
        ) { result in
            if case .success(let urls) = result, let url = urls.first {
                store.importBook(from: url)
            }
        }
        .sheet(isPresented: $store.showTranslateSheet) {
            TranslateSheetView(engine: engine)
                .environmentObject(store)
        }
        .sheet(isPresented: $store.showAnnotationsPanel) {
            AnnotationsPanelView()
                .environmentObject(store)
        }
        .sheet(isPresented: $showBookmarks) {
            BookmarksPanelView(pageController: pageController)
                .environmentObject(store)
        }
        // 后台翻译常驻胶囊：面板关闭后用户仍能随时看到进度、点击回到翻译面板
        .overlay(alignment: .bottomTrailing) {
            if engine.isRunning && !store.showTranslateSheet {
                translationCapsule
            }
        }
    }

    // MARK: 后台翻译进度胶囊

    private var translationCapsule: some View {
        Button {
            store.showTranslateSheet = true
        } label: {
            HStack(spacing: 8) {
                Image(systemName: "character.book.closed.zh")
                    .foregroundStyle(.blue)
                ProgressView(value: engine.progressValue)
                    .frame(width: 80)
                Text(engine.statusText)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .frame(maxWidth: 280, alignment: .leading)
                if !engine.pendingJobs.isEmpty {
                    Text("+\(engine.pendingJobs.count)")
                        .font(.caption2.bold())
                        .foregroundStyle(.white)
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(Capsule().fill(Color.blue))
                }
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 8)
            .background(.ultraThinMaterial, in: Capsule())
            .overlay(Capsule().strokeBorder(Color.primary.opacity(0.12)))
            .shadow(color: .black.opacity(0.15), radius: 4, y: 1)
        }
        .buttonStyle(.plain)
        .padding(20)
        .accessibilityLabel("翻译进行中，点击打开翻译面板")
    }

    // MARK: 侧栏（书库集合，图书 App 风格）

    private var sidebar: some View {
        VStack(spacing: 0) {
            List {
                Section {
                    // 书库概览：真正在用的统计，不再是点了没反应的假条目
                    HStack(spacing: 10) {
                        Image(systemName: "books.vertical.fill")
                            .font(.title2)
                            .foregroundStyle(Color.accentColor)
                        VStack(alignment: .leading, spacing: 2) {
                            Text("全部书籍")
                                .font(.body.weight(.medium))
                            Text("\(store.books.count) 本")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                    }
                    .padding(.vertical, 2)
                }

                // 最近阅读：真实可点，点开即进入对应书籍
                if !store.books.isEmpty {
                    Section("最近阅读") {
                        ForEach(store.books.prefix(8)) { book in
                            Button {
                                store.openBook(book)
                            } label: {
                                HStack(spacing: 8) {
                                    Image(systemName: "book.closed")
                                        .foregroundStyle(.secondary)
                                    Text(book.title)
                                        .lineLimit(1)
                                    Spacer()
                                }
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
            }
            .listStyle(.sidebar)

            Divider()
            HStack {
                Button {
                    store.showImporter = true
                } label: {
                    Label("导入 EPUB", systemImage: "plus")
                }
                .buttonStyle(.borderedProminent)
                if store.isImporting {
                    ProgressView()
                        .controlSize(.small)
                }
                Spacer()
            }
            .padding(12)

            // 提示（重复导入等中性信息）与错误分行显示
            if let msg = store.notice {
                Label(msg, systemImage: "checkmark.circle")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .padding(.horizontal, 12)
                    .padding(.bottom, 8)
            }
            if let err = store.importError {
                Text(err)
                    .font(.caption)
                    .foregroundStyle(.red)
                    .padding(.horizontal, 12)
                    .padding(.bottom, 8)
            }
        }
    }

    // MARK: 书架网格（图书 App 式封面墙）

    private var shelf: some View {
        Group {
            if store.books.isEmpty {
                emptyState
            } else {
                ScrollView {
                    LazyVGrid(
                        columns: [GridItem(.adaptive(minimum: 128), spacing: 28)],
                        spacing: 28
                    ) {
                        ForEach(store.books) { book in
                            BookCoverCard(book: book) {
                                store.openBook(book)
                            } onRemove: {
                                store.pendingRemove = book
                            }
                        }
                    }
                    .padding(32)
                }
            }
        }
        .confirmationDialog(
            "从书架移除《\(store.pendingRemove?.title ?? "")》？",
            isPresented: Binding(
                get: { store.pendingRemove != nil },
                set: { if !$0 { store.pendingRemove = nil } }
            ),
            presenting: store.pendingRemove
        ) { book in
            Button("从书架移除", role: .destructive) {
                store.removeFromShelf(book)
            }
            Button("取消", role: .cancel) {
                store.pendingRemove = nil
            }
        } message: { book in
            Text("只移除 App 书库中的副本与翻译缓存（副本进入废纸篓），你导入时的原始 EPUB 文件不受影响。")
        }
    }

    // MARK: 书签

    private func addManualBookmark() {
        guard let book = store.selectedBook,
              book.chapters.indices.contains(store.currentChapterIndex),
              let html = try? String(contentsOf: book.chapterURL(store.currentChapterIndex), encoding: .utf8) else { return }
        let anchor = pageController.currentAnchor
        let paras = HtmlTool.paragraphs(in: html)
        guard paras.indices.contains(anchor) else { return }
        let href = book.chapters[store.currentChapterIndex]
        let bm = Bookmark(
            id: UUID().uuidString,
            kind: .manual,
            anchor: BookmarkAnchor(
                chapterHref: href,
                paragraphIndex: anchor,
                paragraphHash: HashTool.hash(paras[anchor].plainText),
                pageSnapshot: pageController.currentPage,
                totalPagesSnapshot: pageController.totalPages
            ),
            note: "第 \(store.currentChapterIndex + 1) 章 · 第 \(pageController.currentPage) 页",
            createdAt: Date()
        )
        var file = BookmarkFile.load(for: book)
        file.upsert(bm)
        file.save(for: book)
        store.notice = "已添加书签：第 \(store.currentChapterIndex + 1) 章第 \(pageController.currentPage) 页"
    }

    // MARK: 工具栏

    @ToolbarContentBuilder
    private var toolbar: some ToolbarContent {
        if store.selectedBook != nil {
            // 返回书架（图书 App 式）
            ToolbarItem(placement: .navigation) {
                Button {
                    store.backToShelf()
                } label: {
                    Label("返回书架", systemImage: "chevron.left")
                }
                .accessibilityLabel("返回书架")
            }

            ToolbarItemGroup(placement: .primaryAction) {
                if let book = store.selectedBook {
                    // 章节目录（点击弹出完整目录，不做左右跳转）
                    Menu {
                        ForEach(book.chapters.indices, id: \.self) { i in
                            Button(book.chapterDisplayName(i)) {
                                store.setCurrentChapter(i)
                            }
                            .disabled(i == store.currentChapterIndex)
                        }
                    } label: {
                        Label("目录", systemImage: "list.bullet")
                    }
                    .accessibilityLabel("章节目录")

                    Divider()

                    Picker("显示", selection: $displayMode) {
                        ForEach(DisplayMode.allCases) { m in
                            Text(m.label).tag(m)
                        }
                    }
                    .pickerStyle(.segmented)
                    .frame(width: 240)
                    .accessibilityLabel("显示模式")

                    Button {
                        fontScale = max(fontScale - 0.1, 0.8)
                    } label: {
                        Image(systemName: "textformat.size.smaller")
                    }
                    .accessibilityLabel("缩小字号")

                    Button {
                        fontScale = min(fontScale + 0.1, 1.6)
                    } label: {
                        Image(systemName: "textformat.size.larger")
                    }
                    .accessibilityLabel("放大字号")

                    // 单页 / 双页摊开切换：显式文字菜单，避免用户不知道图标按钮的作用
                    Menu {
                        Picker("页面布局", selection: $pageLayout) {
                            ForEach(PageLayout.allCases) { layout in
                                Label(layout.label, systemImage: layout.symbol).tag(layout)
                            }
                        }
                        .pickerStyle(.inline)
                    } label: {
                        Label(pageLayout.label, systemImage: pageLayout.symbol)
                    }
                    .labelStyle(.titleAndIcon)
                    .disabled(!pagedReading)
                    .accessibilityLabel("页面布局：\(pageLayout.label)")
                    .help("翻页布局：\(pageLayout.label)，点击切换单页/双页")

                    Button { addManualBookmark() } label: {
                        Image(systemName: "bookmark.fill")
                    }
                    .disabled(store.selectedBook == nil || pageController.currentAnchor < 0)
                    .accessibilityLabel("添加书签")
                    .help("在当前位置添加书签")

                    Button { showBookmarks = true } label: {
                        Image(systemName: "bookmark.square")
                    }
                    .accessibilityLabel("书签列表")
                    .help("查看与跳转书签")

                    // 阅读主题快捷切换（浅色/深色/跟随系统），不必再进菜单
                    Menu {
                        Picker("阅读主题", selection: $readingTheme) {
                            ForEach(ReadingTheme.allCases) { theme in
                                Label(theme.label, systemImage: theme.icon).tag(theme)
                            }
                        }
                        .pickerStyle(.inline)
                    } label: {
                        Image(systemName: readingTheme.icon)
                    }
                    .accessibilityLabel("阅读主题：\(readingTheme.label)")

                    Divider()

                    Button {
                        store.showTranslateSheet = true
                    } label: {
                        Label("翻译", systemImage: "character.book.closed.zh")
                    }

                    Button {
                        store.showAnnotationsPanel = true
                    } label: {
                        Label("批注", systemImage: "highlighter")
                    }
                    .accessibilityLabel("划线与笔记")

                    // 翻页按钮（页码在底部显示；章节不提供左右跳转）
                    if pagedReading {
                        Button {
                            pageController.go(-1)
                        } label: {
                            Image(systemName: "chevron.compact.left")
                        }
                        .accessibilityLabel("上一页")
                        .disabled(pageController.currentPage <= 1)

                        Button {
                            pageController.go(1)
                        } label: {
                            Image(systemName: "chevron.compact.right")
                        }
                        .accessibilityLabel("下一页")
                        .disabled(pageController.currentPage >= pageController.totalPages)
                    }

                    Menu {
                        Button("导出双语对照 EPUB") {
                            store.exportBook(book, mode: .bilingual)
                        }
                        Button("导出中文译文 EPUB") {
                            store.exportBook(book, mode: .translated)
                        }
                    } label: {
                        Label("导出", systemImage: "square.and.arrow.up")
                    }
                    .accessibilityLabel("导出")
                    .disabled(store.isExporting)
                }
            }
        } else {
            ToolbarItemGroup(placement: .primaryAction) {
                Button {
                    store.showImporter = true
                } label: {
                    Label("导入 EPUB", systemImage: "plus")
                }
                .disabled(store.isImporting)

                SettingsLink {
                    Image(systemName: "gearshape")
                }
                .accessibilityLabel("设置")
            }
        }
    }

    // MARK: 空状态

    private var emptyState: some View {
        VStack(spacing: 22) {
            EmptyShelfArtwork()
                .frame(height: 130)
            VStack(spacing: 8) {
                Text("书架是空的")
                    .font(.title2.bold())
                Text("导入 DRM-free 的 EPUB 文件\n内置阅读器保留图片与代码，接入 GLM 免费模型逐段翻译")
                    .multilineTextAlignment(.center)
                    .foregroundStyle(.secondary)
                    .font(.callout)
            }
            Button {
                store.showImporter = true
            } label: {
                Label("导入 EPUB 文件", systemImage: "plus.circle.fill")
            }
            .buttonStyle(.borderedProminent)
            .controlSize(.large)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .padding(.bottom, 40)
    }
}

// MARK: - 书架封面卡片（图书 App 风格）

struct BookCoverCard: View {
    let book: Book
    let onOpen: () -> Void
    let onRemove: () -> Void

    @State private var hovering = false

    var body: some View {
        VStack(spacing: 10) {
            cover
                .frame(width: 128, height: 192)
                .clipShape(RoundedRectangle(cornerRadius: 8))
                .overlay(
                    RoundedRectangle(cornerRadius: 8)
                        .strokeBorder(Color.white.opacity(0.18), lineWidth: 0.5)
                )
                .shadow(color: .black.opacity(hovering ? 0.35 : 0.2), radius: hovering ? 10 : 5, y: 3)
                .scaleEffect(hovering ? 1.03 : 1)
            VStack(spacing: 3) {
                Text(book.title)
                    .font(.system(size: 13, weight: .semibold))
                    .lineLimit(2)
                    .multilineTextAlignment(.center)
                Text(book.author.isEmpty ? "未知作者" : book.author)
                    .font(.system(size: 11.5))
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
            .frame(height: 46)
        }
        .onHover { hovering = $0 }
        .animation(.easeOut(duration: 0.15), value: hovering)
        .onTapGesture(perform: onOpen)
        .contextMenu {
            Button("打开") { onOpen() }
            Divider()
            Button("在访达中显示") {
                NSWorkspace.shared.activateFileViewerSelecting([book.rootURL])
            }
            Divider()
            Button("从书架移除…", role: .destructive) { onRemove() }
        }
        .accessibilityElement(children: .combine)
        .accessibilityLabel("《\(book.title)》，\(book.author)")
        .accessibilityHint("双击打开，右键显示更多操作")
    }

    @ViewBuilder
    private var cover: some View {
        ZStack(alignment: .topLeading) {
            if let url = book.coverURL, let img = CoverImageCache.image(at: url) {
                Image(nsImage: img)
                    .resizable()
                    .aspectRatio(contentMode: .fill)
            } else {
                // 无封面：渐变占位 + 书名首字（图书 App 对无封面书的处理方式）
                ZStack {
                    LinearGradient(
                        colors: [Color.blue.opacity(0.75), Color.indigo.opacity(0.85)],
                        startPoint: .topLeading,
                        endPoint: .bottomTrailing
                    )
                    Text(String(book.title.prefix(1)))
                        .font(.system(size: 56, weight: .bold))
                        .foregroundStyle(.white.opacity(0.9))
                }
            }
            // 书脊高光：模拟实体书左侧装订处的明暗，让封面不再是纯平贴图
            Rectangle()
                .fill(
                    LinearGradient(
                        colors: [.black.opacity(0.22), .black.opacity(0.06), .clear],
                        startPoint: .leading, endPoint: .trailing
                    )
                )
                .frame(width: 12)
            // 读到第几章角标（仅读过的书显示）
            if let chapter = book.currentChapter, chapter > 0 {
                Text("读到 \(chapter + 1)/\(book.chapters.count)")
                    .font(.system(size: 9, weight: .medium))
                    .foregroundStyle(.white)
                    .padding(.horizontal, 6)
                    .padding(.vertical, 3)
                    .background(Capsule().fill(.black.opacity(0.55)))
                    .padding(6)
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottomTrailing)
            }
        }
    }
}

// MARK: - 空书架插画（原生形状绘制，跟随系统强调色）

private struct EmptyShelfArtwork: View {
    var body: some View {
        ZStack(alignment: .bottom) {
            // 三本错落摆放的书
            HStack(alignment: .bottom, spacing: -14) {
                bookBody(width: 34, height: 96, angle: -7,
                         colors: [.teal, .cyan])
                bookBody(width: 34, height: 112, angle: 0,
                         colors: [.indigo, .blue])
                bookBody(width: 34, height: 88, angle: 7,
                         colors: [.orange, .pink])
            }
            // 书架隔板
            RoundedRectangle(cornerRadius: 3)
                .fill(LinearGradient(colors: [.brown.opacity(0.55), .brown.opacity(0.3)],
                                     startPoint: .top, endPoint: .bottom))
                .frame(width: 190, height: 7)
                .offset(y: 6)
        }
    }

    private func bookBody(width: CGFloat, height: CGFloat, angle: Double,
                          colors: [Color]) -> some View {
        ZStack(alignment: .top) {
            RoundedRectangle(cornerRadius: 4)
                .fill(LinearGradient(colors: colors, startPoint: .topLeading,
                                     endPoint: .bottomTrailing))
                .frame(width: width, height: height)
            // 书脊上的烫金装饰线
            VStack(spacing: 5) {
                RoundedRectangle(cornerRadius: 1)
                    .fill(Color.white.opacity(0.55))
                    .frame(width: width * 0.5, height: 1.5)
                RoundedRectangle(cornerRadius: 1)
                    .fill(Color.white.opacity(0.35))
                    .frame(width: width * 0.35, height: 1.5)
            }
            .padding(.top, 14)
        }
        .rotationEffect(.degrees(angle))
        .shadow(color: .black.opacity(0.18), radius: 4, y: 2)
    }
}

// MARK: - 封面图缓存（网格滚动时避免反复解码磁盘图片）

@MainActor
enum CoverImageCache {
    private static let cache = NSCache<NSURL, NSImage>()

    static func image(at url: URL) -> NSImage? {
        if let hit = cache.object(forKey: url as NSURL) {
            return hit
        }
        guard let img = NSImage(contentsOf: url) else { return nil }
        cache.setObject(img, forKey: url as NSURL)
        return img
    }
}
