import SwiftUI

@main
struct TransReadApp: App {
    @StateObject private var store = AppStore()

    init() {
        SelfTest.runIfNeeded()
        PageTest.runIfNeeded()
    }

    var body: some Scene {
        WindowGroup("译阅 TransRead") {
            ContentView()
                .frame(minWidth: 1080, minHeight: 680)
                .environmentObject(store)
                .onAppear { AppPaths.ensure() }
        }
        .windowStyle(.automatic)
        .commands {
            // 规范五.1：Commands 场景拿不到 WindowGroup 注入的 EnvironmentObject，必须显式传值
            AppCommands(store: store)
        }

        Settings {
            SettingsSheetView()
        }
    }
}

// MARK: - 菜单栏（规范十七 macOS：完整菜单栏交互）

struct AppCommands: Commands {
    let store: AppStore
    @AppStorage("displayMode") private var displayMode: DisplayMode = .bilingual
    @AppStorage("fontScale") private var fontScale: Double = 1.0
    @AppStorage("pagedReading") private var pagedReading = true
    @AppStorage("readingTheme") private var readingTheme: ReadingTheme = .follow

    var body: some Commands {
        // 文件菜单：导入 / 导出
        CommandGroup(replacing: .newItem) {
            Button("导入 EPUB…") {
                store.showImporter = true
            }
            .keyboardShortcut("o")

            Divider()

            Button("导出双语对照 EPUB…") {
                if let book = store.selectedBook {
                    store.exportBook(book, mode: .bilingual)
                }
            }
            .disabled(store.selectedBook == nil || store.isExporting)

            Button("导出中文译文 EPUB…") {
                if let book = store.selectedBook {
                    store.exportBook(book, mode: .translated)
                }
            }
            .disabled(store.selectedBook == nil || store.isExporting)
        }

        // 显示菜单：阅读方式、阅读主题、显示模式与字号
        CommandMenu("显示") {
            Picker("显示模式", selection: $displayMode) {
                ForEach(DisplayMode.allCases) { mode in
                    Text(mode.label).tag(mode)
                }
            }
            .pickerStyle(.inline)

            Picker("阅读方式", selection: $pagedReading) {
                Text("翻页").tag(true)
                Text("滚动").tag(false)
            }
            .pickerStyle(.inline)

            Picker("阅读主题", selection: $readingTheme) {
                ForEach(ReadingTheme.allCases) { theme in
                    Text(theme.label).tag(theme)
                }
            }
            .pickerStyle(.inline)

            Divider()

            Button("放大字号") {
                fontScale = min(fontScale + 0.1, 1.6)
            }
            .keyboardShortcut("+")

            Button("缩小字号") {
                fontScale = max(fontScale - 0.1, 0.8)
            }
            .keyboardShortcut("-")
        }

        // 翻译菜单
        CommandMenu("翻译") {
            Button("翻译…") {
                store.showTranslateSheet = true
            }
            .keyboardShortcut("t", modifiers: [.command, .shift])
            .disabled(store.selectedBook == nil)
        }
    }
}
