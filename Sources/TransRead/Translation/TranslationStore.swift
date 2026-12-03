import Foundation

// MARK: - 翻译缓存（按书籍落盘，支持断点续翻）

struct TranslationFile: Codable {
    struct Stored: Codable {
        let hash: String    // 原文哈希，用于识别原文变化
        let zh: String
    }
    var chapters: [String: [Int: Stored]] = [:]

    static func load(book: Book) -> TranslationFile {
        guard let data = try? Data(contentsOf: book.translationsURL) else { return .init() }
        return (try? JSONDecoder().decode(TranslationFile.self, from: data)) ?? .init()
    }

    static func save(_ file: TranslationFile, book: Book) {
        let dir = book.translationsURL.deletingLastPathComponent()
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        if let data = try? JSONEncoder().encode(file) {
            try? data.write(to: book.translationsURL, options: .atomic)
        }
    }

    /// 章节翻译完成度（0...1）
    func progress(forChapter href: String, totalParagraphs: Int) -> Double {
        guard totalParagraphs > 0 else { return 1 }
        let done = chapters[href]?.count ?? 0
        return min(Double(done) / Double(totalParagraphs), 1)
    }
}
