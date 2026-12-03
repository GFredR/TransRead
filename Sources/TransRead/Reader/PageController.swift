import SwiftUI
import WebKit

// MARK: - 翻页控制器：桥接 WKWebView 内的分页 JS 与 SwiftUI 工具栏

@MainActor
final class ReaderPageController: ObservableObject {

    weak var webView: WKWebView?

    @Published var currentPage = 1
    @Published var totalPages = 1
    /// 当前页首个可见段落 index（书签锚点；-1 表示非翻页模式或无段落）
    @Published var currentAnchor: Int = -1

    /// 章节内页码记忆（内存级，切章回来恢复；键为章节 href）
    private var savedPages: [String: Int] = [:]

    func update(total: Int, current: Int, anchor: Int? = nil) {
        totalPages = max(total, 1)
        currentPage = min(max(current, 1), totalPages)
        if let anchor { currentAnchor = anchor }
    }

    func savePage(key: String) {
        if totalPages > 1 {
            savedPages[key] = currentPage
        }
    }

    /// 跨章翻页时清零，避免新章节误恢复旧页码
    func resetPage() {
        currentPage = 1
        totalPages = 1
    }

    /// 连续翻页前进时清除目标章的恢复页码（进入下一章应从头开始，不恢复旧阅读位置）
    func clearSaved(key: String) {
        savedPages.removeValue(forKey: key)
    }

    func restoreValue(key: String) -> Int {
        savedPages[key] ?? 0
    }

    func go(_ direction: Int) {
        let function = direction > 0 ? "next" : "prev"
        webView?.evaluateJavaScript(
            "window.transreadPage && window.transreadPage.\(function)()",
            completionHandler: nil
        )
    }
}
