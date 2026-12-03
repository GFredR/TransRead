import Foundation

// MARK: - 页级书签（跨端 schema v1）

/// 稳定锚点：章节 href + 段序号 + 段落文本哈希。
/// 页码只是展示快照，不作为恢复依据——字号/双页/窗口变化时页码会变，段锚点不变。
/// Swift Codable / Rust serde 均可直接解析此 JSON（字段名用下划线风格）。
struct BookmarkAnchor: Codable, Equatable {
    var chapterHref: String
    var paragraphIndex: Int
    var paragraphHash: String
    var pageSnapshot: Int
    var totalPagesSnapshot: Int

    enum CodingKeys: String, CodingKey {
        case chapterHref = "chapter_href"
        case paragraphIndex = "paragraph_index"
        case paragraphHash = "paragraph_hash"
        case pageSnapshot = "page_snapshot"
        case totalPagesSnapshot = "total_pages_snapshot"
    }
}

/// 单条书签：自动（持续更新）与手动（用户固定）共用同一结构
struct Bookmark: Codable, Identifiable, Equatable {
    var id: String
    var kind: Kind
    var anchor: BookmarkAnchor
    var note: String
    var createdAt: Date

    enum Kind: String, Codable {
        case auto
        case manual
    }

    enum CodingKeys: String, CodingKey {
        case id, kind, anchor, note
        case createdAt = "created_at"
    }
}

/// 整本书的书签文件：`<书>/.transread/bookmarks.json`
struct BookmarkFile: Codable {
    var schema: Int = 1
    var bookmarks: [Bookmark] = []

    static func url(for book: Book) -> URL {
        book.rootURL.appendingPathComponent(".transread/bookmarks.json")
    }

    static func load(for book: Book) -> BookmarkFile {
        guard let data = try? Data(contentsOf: url(for: book)),
              let file = try? JSONDecoder().decode(BookmarkFile.self, from: data) else {
            return BookmarkFile()
        }
        return file
    }

    func save(for book: Book) {
        let dir = book.rootURL.appendingPathComponent(".transread", isDirectory: true)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        guard let data = try? JSONEncoder().encode(self) else { return }
        try? data.write(to: Self.url(for: book), options: .atomic)
    }

    var autoBookmark: Bookmark? { bookmarks.first { $0.kind == .auto } }
    var manualBookmarks: [Bookmark] {
        bookmarks.filter { $0.kind == .manual }.sorted { $0.createdAt > $1.createdAt }
    }

    mutating func upsert(_ bookmark: Bookmark) {
        if let i = bookmarks.firstIndex(where: { $0.id == bookmark.id }) {
            bookmarks[i] = bookmark
        } else {
            bookmarks.append(bookmark)
        }
    }

    /// 自动书签全局唯一：每个 kind=.auto 且 id 为 "auto" 的条目只保留一条
    static let autoID = "auto"
}
