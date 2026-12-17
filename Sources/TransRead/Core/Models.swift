import Foundation
import CryptoKit
import UniformTypeIdentifiers

// MARK: - 显示模式

enum DisplayMode: String, CaseIterable, Identifiable {
    case original
    case bilingual
    case translated

    var id: String { rawValue }

    var label: String {
        switch self {
        case .original: return "原文"
        case .bilingual: return "双语对照"
        case .translated: return "中文译文"
        }
    }
}

// MARK: - 阅读主题

enum ReadingTheme: String, CaseIterable, Identifiable {
    case follow
    case light
    case dark

    var id: String { rawValue }

    var label: String {
        switch self {
        case .follow: return "跟随系统"
        case .light: return "浅色"
        case .dark: return "深色"
        }
    }

    var icon: String {
        switch self {
        case .follow: return "circle.lefthalf.filled"
        case .light: return "sun.max"
        case .dark: return "moon"
        }
    }
}

// MARK: - 错误

enum AppError: LocalizedError {
    case invalidEpub(String)
    case missingKey
    case http(Int, String)
    case parse(String)
    case export(String)

    var errorDescription: String? {
        switch self {
        case .invalidEpub(let why): return "无法识别的 EPUB：\(why)"
        case .missingKey: return "尚未配置 API Key，请在「设置」中填写智谱开放平台的 API Key"
        case .http(let code, let msg): return "接口错误 (\(code))：\(msg)"
        case .parse(let msg): return "解析失败：\(msg)"
        case .export(let msg): return "导出失败：\(msg)"
        }
    }
}

// MARK: - 目录

enum AppPaths {
    static var appSupport: URL {
        FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("TransRead", isDirectory: true)
    }
    static var library: URL {
        appSupport.appendingPathComponent("Library", isDirectory: true)
    }

    static func ensure() {
        try? FileManager.default.createDirectory(at: library, withIntermediateDirectories: true)
    }
}

extension UTType {
    static var epubType: UTType {
        UTType(filenameExtension: "epub") ?? .data
    }
}

// MARK: - 书籍模型

struct Book: Identifiable, Codable {
    var id: String
    var title: String
    var author: String
    var coverHref: String?      // 相对书籍根目录
    var opfDir: String          // 例如 "OEBPS"
    var chapters: [String]      // spine 顺序，相对 opfDir，已做百分号解码
    var addedAt: Date
    var currentChapter: Int?
    var contentHash: String?    // 书目指纹（标题+作者+章节序列），防重复导入

    var rootURL: URL {
        AppPaths.library.appendingPathComponent(id, isDirectory: true)
    }

    func chapterURL(_ index: Int) -> URL {
        rootURL
            .appendingPathComponent(opfDir, isDirectory: true)
            .appendingPathComponent(chapters[index])
    }

    var translationsURL: URL {
        rootURL.appendingPathComponent(".transread/translations.json")
    }

    var coverURL: URL? {
        guard let coverHref else { return nil }
        return rootURL.appendingPathComponent(coverHref)
    }

    func chapterDisplayName(_ index: Int) -> String {
        let name = (chapters[index] as NSString).lastPathComponent
        return (name as NSString).deletingPathExtension
    }

    static func persist(_ book: Book) {
        let url = book.rootURL.appendingPathComponent("book.json")
        if let data = try? JSONEncoder().encode(book) {
            try? data.write(to: url, options: .atomic)
        }
    }

    // MARK: 防重复导入

    /// 书目指纹：同一种书（同一文件重复导入）指纹一致；旧书库数据无 contentHash 时也可即时计算
    static func identityHash(title: String, author: String, chapters: [String]) -> String {
        HashTool.hash(title + "\n" + author + "\n" + chapters.joined(separator: "\n"))
    }

    /// 优先用持久化指纹，旧数据回落到即时计算；统一归一化为前 12 位。
    ///
    /// 原因：历史书库里 book.json 的 contentHash 是旧版 24 位（SHA256 前 24 位），
    /// 而当前 `HashTool.hash` 产出 12 位。两者前 12 位必然相同，直接字符串比较会把
    /// 「旧 24 位副本」与「新导入 12 位副本」认成两本不同书 → 去重和防重复导入双双失效。
    /// 归一化后所有比较（去重分组 / 导入查重 / 选中替换）才跨位数一致。
    var effectiveContentHash: String {
        let stored = contentHash ?? ""
        let raw = stored.isEmpty
            ? Self.identityHash(title: title, author: author, chapters: chapters)
            : stored
        return String(raw.prefix(12))
    }
}

// MARK: - 哈希

enum HashTool {
    static func hash(_ text: String) -> String {
        let digest = SHA256.hash(data: Data(text.utf8))
        return digest.map { String(format: "%02x", $0) }.prefix(12).joined()
    }
}
