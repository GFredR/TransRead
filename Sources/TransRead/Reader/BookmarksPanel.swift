import SwiftUI

// MARK: - 书签列表（自动阅读位置 + 手动书签，点击跳转到段落锚点）

struct BookmarksPanelView: View {
    @EnvironmentObject private var store: AppStore
    @Environment(\.dismiss) private var dismiss
    @ObservedObject var pageController: ReaderPageController

    @State private var file = BookmarkFile()
    @State private var pendingDelete: Bookmark?

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack {
                Image(systemName: "bookmark.fill")
                    .font(.title3)
                Text("书签")
                    .font(.title3.bold())
                Spacer()
                Button("关闭") { dismiss() }
                    .keyboardShortcut(.cancelAction)
            }

            if let book = store.selectedBook {
                content(book: book)
            } else {
                Text("请先打开一本书")
                    .foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .padding(20)
        .frame(width: 540, height: 480)
        .onAppear { reload() }
        .confirmationDialog(
            "删除这个书签？",
            isPresented: Binding(
                get: { pendingDelete != nil },
                set: { if !$0 { pendingDelete = nil } }
            ),
            presenting: pendingDelete
        ) { bm in
            Button("删除", role: .destructive) { delete(bm) }
        }
    }

    @ViewBuilder
    private func content(book: Book) -> some View {
        if let auto = file.autoBookmark {
            Section {
                bookmarkRow(auto, book: book, isAuto: true)
            } header: {
                Text("上次读到").font(.caption).foregroundStyle(.secondary)
            }
        }

        Section {
            if file.manualBookmarks.isEmpty {
                Text("还没有手动书签。阅读时点工具栏的书签图标，即可在当前位置添加。")
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .padding(.vertical, 12)
            } else {
                ForEach(file.manualBookmarks) { bm in
                    bookmarkRow(bm, book: book, isAuto: false)
                }
            }
        } header: {
            Text("手动书签").font(.caption).foregroundStyle(.secondary)
        }

        Spacer(minLength: 0)
    }

    @ViewBuilder
    private func bookmarkRow(_ bm: Bookmark, book: Book, isAuto: Bool) -> some View {
        HStack(spacing: 10) {
            Image(systemName: isAuto ? "bookmark" : "bookmark.fill")
                .foregroundStyle(isAuto ? .secondary : Color.accentColor)
            VStack(alignment: .leading, spacing: 3) {
                Text(title(for: bm, book: book))
                    .font(.system(size: 13, weight: .medium))
                Text("第 \(bm.anchor.pageSnapshot)/\(max(bm.anchor.totalPagesSnapshot, 1)) 页 · 段 \(bm.anchor.paragraphIndex)")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            Spacer()
            Button("跳转") { jump(bm, book: book) }
                .buttonStyle(.bordered)
                .controlSize(.small)
            if !isAuto {
                Button {
                    pendingDelete = bm
                } label: {
                    Image(systemName: "trash")
                }
                .buttonStyle(.borderless)
                .accessibilityLabel("删除书签")
            }
        }
        .padding(.vertical, 6)
        .contentShape(Rectangle())
    }

    private func title(for bm: Bookmark, book: Book) -> String {
        if !bm.note.isEmpty { return bm.note }
        return book.chapters.firstIndex(of: bm.anchor.chapterHref)
            .map { "第 \($0 + 1) 章" } ?? "书签"
    }

    private func reload() {
        guard let book = store.selectedBook else { return }
        file = BookmarkFile.load(for: book)
    }

    private func jump(_ bm: Bookmark, book: Book) {
        if let idx = book.chapters.firstIndex(of: bm.anchor.chapterHref), idx != store.currentChapterIndex {
            store.setCurrentChapter(idx)
            store.pendingAnchor = bm.anchor
        } else {
            // 同一章：直接让 JS 跳到段锚点
            pageController.webView?.evaluateJavaScript(
                "window.transreadPage && window.transreadPage.gotoAnchor(\(bm.anchor.paragraphIndex))",
                completionHandler: nil
            )
        }
        dismiss()
    }

    private func delete(_ bm: Bookmark) {
        guard let book = store.selectedBook else { return }
        file.bookmarks.removeAll { $0.id == bm.id }
        file.save(for: book)
        reload()
    }
}
