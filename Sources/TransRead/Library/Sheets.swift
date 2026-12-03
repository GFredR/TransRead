import SwiftUI

// MARK: - 翻译面板

struct TranslateSheetView: View {
    @EnvironmentObject private var store: AppStore
    @Environment(\.dismiss) private var dismiss
    @ObservedObject var engine: TranslateEngine

    @State private var scope: TranslateEngine.Scope = .currentChapter

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack {
                Image(systemName: "character.book.closed.zh")
                    .font(.title3)
                Text("翻译")
                    .font(.title3.bold())
                Spacer()
                Button("关闭") { dismiss() }
                    .keyboardShortcut(.cancelAction)
            }

            if let book = store.selectedBook {
                Picker("范围", selection: $scope) {
                    ForEach(TranslateEngine.Scope.allCases) { s in
                        Text(s.label).tag(s)
                    }
                }
                .pickerStyle(.segmented)

                Text(scope == .wholeBook
                     ? "整本书共 \(book.chapters.count) 章，将逐章逐段翻译，全程需要联网，耗时取决于书的长度"
                     : "当前章节：\(book.chapterDisplayName(store.currentChapterIndex))")
                    .font(.caption)
                    .foregroundStyle(.secondary)

            if engine.isRunning {
                VStack(alignment: .leading, spacing: 8) {
                    // 队列里正在翻的可能不是当前选中的书，标题要说清楚
                    if let job = engine.currentJob, job.book.id != store.selectedBook?.id {
                        Text("正在后台翻译《\(job.book.title)》：")
                            .font(.callout)
                    }
                    ProgressView(value: engine.progressValue)
                    Text(engine.statusText)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(2)

                    if !engine.pendingJobs.isEmpty {
                        Text("队列中还有 \(engine.pendingJobs.count) 本：\(engine.pendingJobs.map { "《\($0.book.title)》" }.joined(separator: "、"))")
                            .font(.caption)
                            .foregroundStyle(.tertiary)
                            .lineLimit(2)
                    }

                    HStack {
                        // 后台运行：关闭面板，翻译继续，右下角有常驻进度胶囊
                        Button {
                            dismiss()
                        } label: {
                            Label("后台运行，继续阅读", systemImage: "arrow.down.right.and.arrow.up.left")
                        }
                        .buttonStyle(.borderedProminent)

                        Spacer()

                        // 正在翻别的书时，当前这本书可以直接排队
                        if let book = store.selectedBook,
                           let job = engine.currentJob, job.book.id != book.id,
                           !engine.pendingJobs.contains(where: { $0.book.id == book.id }) {
                            Button("本书加入队列") {
                                engine.enqueue(book: book, scope: scope, store: store)
                            }
                            .buttonStyle(.bordered)
                        }

                        Button("取消") { engine.cancelAll() }
                            .buttonStyle(.bordered)
                    }
                }
            } else {
                if let book = store.selectedBook {
                    Button("开始翻译") {
                        engine.enqueue(book: book, scope: scope, store: store)
                    }
                    .buttonStyle(.borderedProminent)
                }
            }

                if let result = engine.lastResult {
                    Text(result)
                        .font(.callout)
                        .foregroundStyle(.green)
                }
                if let err = engine.errorMessage {
                    Text(err)
                        .font(.caption)
                        .foregroundStyle(.red)
                }
                Text("说明：翻译结果缓存在书籍目录下，中断后再次翻译会自动跳过已译段落（断点续翻）。代码块、命令、URL 不会被翻译。")
                    .font(.caption)
                    .foregroundStyle(.tertiary)
            }

            Spacer(minLength: 0)
        }
        .padding(20)
        .frame(width: 460, height: 300)
    }
}

// MARK: - 设置面板

struct SettingsSheetView: View {
    @Environment(\.dismiss) private var dismiss

    @State private var form = TranslationConfig.load()
    @State private var preset: EnginePreset = EnginePreset.detect(endpoint: TranslationConfig.load().endpoint)

    @State private var testing = false
    @State private var testResult: String?
    @State private var savedFlash = false

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack {
                Image(systemName: "gearshape")
                    .font(.title3)
                Text("翻译设置")
                    .font(.title3.bold())
                Spacer()
            }

            Form {
                Picker("服务商预设", selection: $preset) {
                    ForEach(EnginePreset.allCases) { p in
                        Text(p.label).tag(p)
                    }
                }
                .onChange(of: preset) { _, newValue in
                    // 预设只是「一键填表」，endpoint 与模型仍可自由编辑
                    if !newValue.endpoint.isEmpty {
                        form.endpoint = newValue.endpoint
                        form.model = newValue.model
                    }
                    if !newValue.needsKey && form.apiKey.isEmpty {
                        form.apiKey = "ollama"   // 本机服务占位 Key，协议要求非空
                    }
                }

                TextField("接口地址（OpenAI 兼容）", text: $form.endpoint)

                HStack {
                    SecureField(preset.keyPlaceholder, text: $form.apiKey)
                    if preset == .zhipu, let url = URL(string: "https://open.bigmodel.cn/usercenter/apikeys") {
                        Link("获取免费 Key", destination: url)
                    }
                }

                TextField("模型名称", text: $form.model)

                Picker("源语言", selection: $form.sourceLanguage) {
                    ForEach(LanguageCatalog.source, id: \.code) { lang in
                        Text(lang.name).tag(lang.code)
                    }
                }
                Picker("目标语言", selection: $form.targetLanguage) {
                    ForEach(LanguageCatalog.target, id: \.code) { lang in
                        Text(lang.name).tag(lang.code)
                    }
                }

                VStack(alignment: .leading, spacing: 4) {
                    Text("术语表（每行一条，格式：原词=译法，可选）")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                    TextEditor(text: $form.glossary)
                        .font(.system(size: 12))
                        .frame(height: 70)
                        .overlay(
                            RoundedRectangle(cornerRadius: 5)
                                .stroke(Color(nsColor: .separatorColor), lineWidth: 1)
                        )
                }
            }

            HStack {
                Button("保存") {
                    save()
                }
                .buttonStyle(.borderedProminent)

                if savedFlash {
                    Label("已保存", systemImage: "checkmark.circle.fill")
                        .foregroundStyle(.green)
                        .font(.callout)
                        .transition(.opacity)
                }

                Button(testing ? "测试中…" : "测试连接") {
                    testConnection()
                }
                .disabled(testing || form.apiKey.trimmingCharacters(in: .whitespaces).isEmpty)

                if let result = testResult {
                    Text(result)
                        .font(.caption)
                        .lineLimit(2)
                }
            }

            Text("任意 OpenAI 兼容接口都可接入：智谱 GLM（有免费额度）、DeepSeek、OpenAI，或本机 Ollama（免费、无需 Key、离线）。翻译方向由源语言/目标语言决定，源语言选「自动检测」即可翻译任意语言。API Key 保存在本机权限受控文件中（0600，零弹窗）。")
                .font(.caption)
                .foregroundStyle(.tertiary)

            Spacer(minLength: 0)
        }
        .padding(20)
        .frame(width: 520)
    }

    private func save() {
        let config = TranslationConfig(
            endpoint: form.endpoint.trimmingCharacters(in: .whitespaces),
            apiKey: form.apiKey.trimmingCharacters(in: .whitespaces),
            model: form.model.trimmingCharacters(in: .whitespaces),
            glossary: form.glossary,
            sourceLanguage: form.sourceLanguage,
            targetLanguage: form.targetLanguage
        )
        config.save()
        savedFlash = true
        DispatchQueue.main.asyncAfter(deadline: .now() + 2) {
            savedFlash = false
        }
    }

    private func testConnection() {
        testing = true
        testResult = nil
        let config = TranslationConfig(
            endpoint: form.endpoint.trimmingCharacters(in: .whitespaces),
            apiKey: form.apiKey.trimmingCharacters(in: .whitespaces),
            model: form.model.trimmingCharacters(in: .whitespaces),
            glossary: form.glossary,
            sourceLanguage: form.sourceLanguage,
            targetLanguage: form.targetLanguage
        )
        Task {
            do {
                let reply = try await OpenAIClient(config: config).testConnection()
                testResult = "连接正常，样例：\(reply)"
            } catch {
                testResult = "失败：\(error.localizedDescription)"
            }
            testing = false
        }
    }
}
