import SwiftUI
import AppKit

// MARK: - 全局状态

@MainActor
final class AppStore: ObservableObject {

    @Published var books: [Book] = []
    @Published var selectedBookID: String?
    @Published var currentChapterIndex: Int = 0
    @Published var translationVersion = 0
    @Published var isImporting = false
    @Published var importError: String?
    @Published var notice: String?
    @Published var isExporting = false
    @Published var exportMessage: String?
    /// 待确认移除的书籍（确认对话框驱动）
    @Published var pendingRemove: Book?
    /// 当前书籍的批注（划线 + 笔记），打开书籍时加载
    @Published var annotations: [Annotation] = []
    /// 书签面板请求跳转的锚点：ReaderView 加载完成后消费
    @Published var pendingAnchor: BookmarkAnchor?

    // 菜单栏命令驱动的界面开关
    @Published var showImporter = false
    @Published var showTranslateSheet = false
    @Published var showAnnotationsPanel = false

    var selectedBook: Book? {
        books.first { $0.id == selectedBookID }
    }

    init() {
        AppPaths.ensure()
        loadLibrary()
    }

    // MARK: 书架

    func loadLibrary() {
        let fm = FileManager.default
        var found: [Book] = []
        if let entries = try? fm.contentsOfDirectory(at: AppPaths.library, includingPropertiesForKeys: nil) {
            for entry in entries where entry.hasDirectoryPath {
                if let data = try? Data(contentsOf: entry.appendingPathComponent("book.json")),
                   let book = try? JSONDecoder().decode(Book.self, from: data) {
                    found.append(book)
                }
            }
        }

        // 同指纹书只在书架显示一本，选「数据最全」的副本。
        // 关键：只是不显示，绝不删除任何副本目录——重复副本里的译文/批注缓存原封不动保留在磁盘。
        // 这样即使历史上因自检残留或旧版逻辑产生了重复，也不会覆盖用户已翻译好的数据。
        let visible = LibraryDeduplicator.deduplicated(found)

        // 当前选中项若指向被隐藏的副本，切到保留的那本，避免打开空目录
        if let selectedID = selectedBookID,
           !visible.contains(where: { $0.id == selectedID }),
           let selected = found.first(where: { $0.id == selectedID }),
           let replacement = visible.first(where: { $0.effectiveContentHash == selected.effectiveContentHash }) {
            selectedBookID = replacement.id
            currentChapterIndex = min(max(replacement.currentChapter ?? 0, 0), max(replacement.chapters.count - 1, 0))
            loadAnnotations()
        }

        books = visible.sorted { $0.addedAt > $1.addedAt }
    }

    // MARK: 导入（同种书防重复）

    func importBook(from url: URL) {
        guard !isImporting else { return }
        isImporting = true
        importError = nil
        notice = nil
        Task {
            defer { isImporting = false }
            do {
                let started = url.startAccessingSecurityScopedResource()
                defer { if started { url.stopAccessingSecurityScopedResource() } }
                let book = try await EpubParser.importEpub(sourceURL: url)
                // 防重复：书目指纹一致则丢弃刚解包的副本，选中已有书籍
                if let existing = books.first(where: { $0.effectiveContentHash == book.effectiveContentHash }) {
                    try? FileManager.default.removeItem(at: book.rootURL)
                    notice = "《\(existing.title)》已在书架中，未重复导入"
                    openBook(existing)
                    return
                }
                loadLibrary()
                openBook(book)
            } catch {
                importError = error.localizedDescription
            }
        }
    }

    // MARK: 打开 / 返回书架

    func openBook(_ book: Book) {
        selectedBookID = book.id
        currentChapterIndex = min(max(book.currentChapter ?? 0, 0), max(book.chapters.count - 1, 0))
        loadAnnotations()
    }

    func backToShelf() {
        selectedBookID = nil
        currentChapterIndex = 0
        annotations = []
    }

    // MARK: 从书架移除（仅删除 App 书库副本，原始 EPUB 文件不受影响）

    /// 副本目录（含翻译缓存）移入废纸篓；用户导入时的原始文件从不被触碰
    func removeFromShelf(_ book: Book) {
        do {
            try FileManager.default.trashItem(at: book.rootURL, resultingItemURL: nil)
            if selectedBookID == book.id {
                backToShelf()
            }
            pendingRemove = nil
            loadLibrary()
            notice = "已从书架移除《\(book.title)》（副本进废纸篓，原文件不受影响）"
        } catch {
            importError = "移除失败：\(error.localizedDescription)"
        }
    }

    /// 在访达中显示书库副本目录
    func revealInFinder(_ book: Book) {
        NSWorkspace.shared.activateFileViewerSelecting([book.rootURL])
    }

    // MARK: 章节

    func setCurrentChapter(_ index: Int) {
        guard let book = selectedBook, book.chapters.indices.contains(index) else { return }
        currentChapterIndex = index
        var updated = book
        updated.currentChapter = index
        if let i = books.firstIndex(where: { $0.id == book.id }) {
            books[i] = updated
        }
        Book.persist(updated)
    }

    func translations(for book: Book) -> TranslationFile {
        TranslationFile.load(book: book)
    }

    // MARK: 批注（划线 + 笔记）

    func loadAnnotations() {
        guard let book = selectedBook else {
            annotations = []
            return
        }
        annotations = AnnotationFile.load(book: book).items
    }

    /// 新增批注（划线 / 划线+笔记），落盘并返回
    func addAnnotation(_ ann: Annotation) {
        annotations.append(ann)
        persistAnnotations()
    }

    /// 更新笔记内容
    func updateAnnotationNote(id: String, note: String) {
        guard let i = annotations.firstIndex(where: { $0.id == id }) else { return }
        annotations[i].note = note
        persistAnnotations()
    }

    /// 删除批注（划线连同笔记）
    func deleteAnnotation(_ id: String) {
        annotations.removeAll { $0.id == id }
        persistAnnotations()
    }

    /// 改变划线颜色
    func updateAnnotationColor(id: String, color: HighlightColor) {
        guard let i = annotations.firstIndex(where: { $0.id == id }) else { return }
        annotations[i].color = color
        persistAnnotations()
    }

    private func persistAnnotations() {
        guard let book = selectedBook else { return }
        AnnotationFile.save(AnnotationFile(items: annotations), book: book)
    }

    // MARK: 导出

    func exportBook(_ book: Book, mode: DisplayMode) {
        guard !isExporting else { return }
        let panel = NSSavePanel()
        panel.nameFieldStringValue = "\(book.title)-\(mode == .translated ? "译文" : "双语").epub"
        panel.allowedContentTypes = [.epubType]
        guard panel.runModal() == .OK, let dest = panel.url else { return }

        isExporting = true
        exportMessage = nil
        Task {
            defer { isExporting = false }
            do {
                try await Task.detached(priority: .userInitiated) {
                    try EpubExporter.export(book: book, mode: mode, to: dest)
                }.value
                exportMessage = "已导出：\(dest.lastPathComponent)"
            } catch {
                exportMessage = error.localizedDescription
            }
        }
    }
}

// MARK: - 书架去重（纯逻辑，非 MainActor，便于自检）

/// 按书目指纹去重：同指纹的多份副本只在书架显示「数据最全」的一本。
/// 只读磁盘上的译文/批注用于评分，绝不删除或修改任何副本目录 —— 已翻译缓存零影响。
enum LibraryDeduplicator {
    static func deduplicated(_ books: [Book]) -> [Book] {
        var bestByHash: [String: Book] = [:]
        for book in books {
            let hash = book.effectiveContentHash
            guard let current = bestByHash[hash] else {
                bestByHash[hash] = book
                continue
            }
            if dataRichness(book) > dataRichness(current) {
                bestByHash[hash] = book
            }
        }
        return Array(bestByHash.values)
    }

    /// 数据完整度：译文段数 > 批注数 > 阅读进度
    private static func dataRichness(_ book: Book) -> (Int, Int, Int) {
        var translated = 0
        if let data = try? Data(contentsOf: book.rootURL
            .appendingPathComponent(".transread/translations.json")),
           let file = try? JSONDecoder().decode(TranslationFile.self, from: data) {
            translated = file.chapters.values.reduce(0) { $0 + $1.count }
        }
        var annotations = 0
        if let data = try? Data(contentsOf: book.rootURL
            .appendingPathComponent(".transread/annotations.json")),
           let file = try? JSONDecoder().decode(AnnotationFile.self, from: data) {
            annotations = file.items.count
        }
        return (translated, annotations, book.currentChapter ?? 0)
    }
}
