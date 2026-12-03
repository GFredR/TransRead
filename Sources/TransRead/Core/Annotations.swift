import Foundation

// MARK: - 批注（划线 + 笔记）

/// 划线颜色（webColor 供阅读器 JS 使用，保持与深色主题的可读性）
enum HighlightColor: String, CaseIterable, Codable, Identifiable {
    case yellow
    case green
    case blue
    case pink

    var id: String { rawValue }

    var label: String {
        switch self {
        case .yellow: return "黄"
        case .green: return "绿"
        case .blue: return "蓝"
        case .pink: return "粉"
        }
    }

    /// 阅读器内 mark 的背景色（半透明，深浅主题都可读）
    var webColor: String {
        switch self {
        case .yellow: return "rgba(255,214,10,.42)"
        case .green: return "rgba(48,209,88,.30)"
        case .blue: return "rgba(10,132,255,.28)"
        case .pink: return "rgba(255,55,95,.28)"
        }
    }
}

/// 一条批注。划线通过「原文 + 前后文锚点」定位：章节重渲染后按锚点重新包 mark，
/// 不依赖 DOM 偏移（换字号、换显示模式后仍能找回位置）。
struct Annotation: Codable, Identifiable, Equatable {
    let id: String              // UUID
    let chapterHref: String     // Book.chapters 中的章节 key
    let text: String            // 划线原文（已折叠空白）
    let prefix: String          // 划线前 ≤24 字符（消歧同名文本）
    let suffix: String          // 划线后 ≤24 字符
    var color: HighlightColor
    var note: String            // 笔记（可空；空 = 纯划线）
    let createdAt: Date
}

/// 批注的 JS 回注载荷（不含笔记与时间，减小注入脚本体积）
struct HighlightPayload: Codable {
    let id: String
    let text: String
    let prefix: String
    let suffix: String
    let color: HighlightColor

    init(_ ann: Annotation) {
        id = ann.id
        text = ann.text
        prefix = ann.prefix
        suffix = ann.suffix
        color = ann.color
    }
}

// MARK: - 批注持久化（与译文缓存同目录：.transread/annotations.json）

struct AnnotationFile: Codable {
    var items: [Annotation] = []

    static func load(book: Book) -> AnnotationFile {
        guard let data = try? Data(contentsOf: book.annotationsURL) else { return .init() }
        return (try? JSONDecoder().decode(AnnotationFile.self, from: data)) ?? .init()
    }

    static func save(_ file: AnnotationFile, book: Book) {
        let dir = book.annotationsURL.deletingLastPathComponent()
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        if let data = try? JSONEncoder().encode(file) {
            try? data.write(to: book.annotationsURL, options: .atomic)
        }
    }
}

extension Book {
    var annotationsURL: URL {
        rootURL.appendingPathComponent(".transread/annotations.json")
    }

    /// 章节_href → spine 序号（批注列表跳转用）
    func chapterIndex(of href: String) -> Int? {
        chapters.firstIndex(of: href)
    }
}
