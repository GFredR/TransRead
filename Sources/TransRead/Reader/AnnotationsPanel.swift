import SwiftUI

// MARK: - 批注列表面板（全书划线 + 笔记一览，点击跳转章节）

struct AnnotationsPanelView: View {
    @EnvironmentObject private var store: AppStore
    @Environment(\.dismiss) private var dismiss

    @State private var editing: Annotation?
    @State private var pendingDelete: Annotation?

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack {
                Image(systemName: "highlighter")
                    .font(.title3)
                Text("划线与笔记")
                    .font(.title3.bold())
                Text("\(store.annotations.count)")
                    .font(.callout.monospacedDigit())
                    .foregroundStyle(.secondary)
                Spacer()
                Button("关闭") { dismiss() }
                    .keyboardShortcut(.cancelAction)
            }

            if let book = store.selectedBook, !store.annotations.isEmpty {
                list(book: book)
            } else {
                emptyState
            }
        }
        .padding(20)
        .frame(width: 560, height: 520)
        .sheet(item: $editing) { ann in
            NoteEditorView(
                annotation: ann,
                onSave: { newNote in
                    store.updateAnnotationNote(id: ann.id, note: newNote)
                },
                onDelete: { delete(ann) }
            )
        }
        .confirmationDialog(
            "删除这条划线？（笔记一并删除）",
            isPresented: Binding(
                get: { pendingDelete != nil },
                set: { if !$0 { pendingDelete = nil } }
            ),
            presenting: pendingDelete
        ) { ann in
            Button("删除划线", role: .destructive) { delete(ann) }
            Button("取消", role: .cancel) { pendingDelete = nil }
        } message: { ann in
            Text(String(ann.text.prefix(60)))
        }
    }

    // MARK: 列表（按章节分组，章内按创建时间）

    private func list(book: Book) -> some View {
        let grouped = Dictionary(grouping: store.annotations, by: { $0.chapterHref })
        let orderedHrefs = book.chapters.filter { grouped[$0] != nil }

        return List {
            ForEach(orderedHrefs, id: \.self) { href in
                Section(book.chapterDisplayName(book.chapterIndex(of: href) ?? 0)) {
                    ForEach(grouped[href] ?? []) { ann in
                        row(ann)
                    }
                }
            }
        }
        .listStyle(.inset)
    }

    private func row(_ ann: Annotation) -> some View {
        Button {
            jump(to: ann)
        } label: {
            HStack(alignment: .top, spacing: 10) {
                Circle()
                    .fill(swatch(ann.color))
                    .frame(width: 12, height: 12)
                    .padding(.top, 4)
                VStack(alignment: .leading, spacing: 3) {
                    Text(ann.text)
                        .font(.callout)
                        .lineLimit(3)
                        .multilineTextAlignment(.leading)
                    if !ann.note.isEmpty {
                        Label(ann.note, systemImage: "square.and.pencil")
                            .font(.caption)
                            .foregroundStyle(.blue)
                            .lineLimit(2)
                    }
                    Text(DateFormatter.localizedString(from: ann.createdAt, dateStyle: .short, timeStyle: .short))
                        .font(.caption2)
                        .foregroundStyle(.tertiary)
                }
                Spacer()
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .contextMenu {
            Button("编辑笔记…") { editing = ann }
            Button("跳转到划线") { jump(to: ann) }
            Divider()
            Button("删除划线…", role: .destructive) { pendingDelete = ann }
        }
        .accessibilityLabel("划线：\(ann.text.prefix(20))\(ann.note.isEmpty ? "" : "，有笔记")")
    }

    private var emptyState: some View {
        VStack(spacing: 10) {
            Image(systemName: "highlighter")
                .font(.system(size: 40))
                .foregroundStyle(.secondary)
            Text("还没有划线和笔记")
                .font(.headline)
            Text("阅读时选中一段文字，即可划线或添加笔记")
                .font(.caption)
                .foregroundStyle(.secondary)
            Spacer()
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private func swatch(_ c: HighlightColor) -> Color {
        switch c {
        case .yellow: return Color.yellow.opacity(0.85)
        case .green: return Color.green.opacity(0.7)
        case .blue: return Color.blue.opacity(0.6)
        case .pink: return Color.pink.opacity(0.6)
        }
    }

    private func jump(to ann: Annotation) {
        guard let book = store.selectedBook,
              let idx = book.chapterIndex(of: ann.chapterHref) else { return }
        store.setCurrentChapter(idx)
        dismiss()
    }

    private func delete(_ ann: Annotation) {
        store.deleteAnnotation(ann.id)
        pendingDelete = nil
        editing = nil
    }
}

// MARK: - 笔记编辑器（阅读器点击划线 / 批注面板共用）

struct NoteEditorView: View {
    let annotation: Annotation
    let onSave: (String) -> Void
    let onDelete: () -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var draft: String

    init(annotation: Annotation, onSave: @escaping (String) -> Void, onDelete: @escaping () -> Void) {
        self.annotation = annotation
        self.onSave = onSave
        self.onDelete = onDelete
        _draft = State(initialValue: annotation.note)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Image(systemName: "square.and.pencil")
                    .foregroundStyle(.blue)
                Text("批注笔记")
                    .font(.title3.bold())
                Spacer()
            }

            // 划线原文
            VStack(alignment: .leading, spacing: 4) {
                Text("划线原文")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                Text(annotation.text)
                    .font(.callout)
                    .lineLimit(5)
            }

            VStack(alignment: .leading, spacing: 4) {
                Text("笔记（可留空 = 纯划线）")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                TextEditor(text: $draft)
                    .font(.system(size: 13))
                    .frame(height: 110)
                    .overlay(
                        RoundedRectangle(cornerRadius: 5)
                            .stroke(Color(nsColor: .separatorColor), lineWidth: 1)
                    )
            }

            HStack {
                Button("删除划线…", role: .destructive) {
                    onDelete()
                    dismiss()
                }
                Spacer()
                Button("取消") { dismiss() }
                    .keyboardShortcut(.cancelAction)
                Button("保存") {
                    onSave(draft.trimmingCharacters(in: .whitespacesAndNewlines))
                    dismiss()
                }
                .buttonStyle(.borderedProminent)
                .keyboardShortcut(.defaultAction)
            }
        }
        .padding(20)
        .frame(width: 440)
    }
}
