import Foundation
import SwiftUI

/// 分页布局：单页一次一屏，双页一次两页（书本摊开效果）
enum PageLayout: String, CaseIterable, Identifiable {
    case single
    case dual

    var id: String { rawValue }
    var label: String { self == .single ? "单页" : "双页" }
    var symbol: String { self == .single ? "book.closed" : "book.opened" }
}

// MARK: - 全书页数账本

/// EPUB 没有固定页数：页数是 CSS 分栏按当前字号/布局/显示模式算出来的运行时结果。
/// 本账本按「布局指纹」分桶缓存每章页数，用于页脚显示全书总页数。
/// JSON schema v1 为跨端通用格式（Swift Codable / Rust serde 均可直接解析）。
struct PageLedger: Codable {
    var schema: Int = 1
    /// layoutKey → (章节 href → 该章总页数)
    var layouts: [String: [String: Int]] = [:]

    static func url(for book: Book) -> URL {
        book.rootURL.appendingPathComponent(".transread/page-ledger.json")
    }

    static func load(for book: Book) -> PageLedger {
        guard let data = try? Data(contentsOf: url(for: book)),
              let ledger = try? JSONDecoder().decode(PageLedger.self, from: data) else {
            return PageLedger()
        }
        return ledger
    }

    func save(for book: Book) {
        let dir = book.rootURL.appendingPathComponent(".transread", isDirectory: true)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        guard let data = try? JSONEncoder().encode(self) else { return }
        try? data.write(to: Self.url(for: book), options: .atomic)
    }

    /// 布局指纹：字号 + 单双页 + 显示模式。窗口尺寸变化会实时上报覆盖，不进指纹。
    static func layoutKey(fontScale: Double, dualPage: Bool, mode: DisplayMode) -> String {
        "\(Int(fontScale * 100))-\(dualPage ? "dual" : "single")-\(mode.rawValue)"
    }

    /// 记录某章在当前布局下的页数；返回是否发生变化（避免滚动时反复写盘）
    @discardableResult
    mutating func record(href: String, pages: Int, layoutKey: String) -> Bool {
        guard pages > 0 else { return false }
        var bucket = layouts[layoutKey] ?? [:]
        guard bucket[href] != pages else { return false }
        bucket[href] = pages
        layouts[layoutKey] = bucket
        return true
    }

    /// 全书页数：已缓存章用精确值，未读章按已读章平均页数估算。
    /// - Returns: (total: 全书页数, exact: 已精确统计章数, estimated: 是否含估算)
    func bookPages(
        chapters: [String],
        layoutKey: String,
        currentHref: String,
        currentPages: Int
    ) -> (total: Int, exact: Int, estimated: Bool) {
        var bucket = layouts[layoutKey] ?? [:]
        if currentPages > 0 { bucket[currentHref] = currentPages }
        guard !bucket.isEmpty else { return (chapters.count, 0, true) }
        let knownPages = bucket.values.reduce(0) { $0 + $1 }
        let average = knownPages / bucket.count
        let missing = chapters.filter { bucket[$0] == nil }.count
        return (knownPages + missing * average, bucket.count, missing > 0)
    }
}
