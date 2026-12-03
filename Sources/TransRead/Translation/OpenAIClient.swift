import Foundation

// MARK: - 翻译配置（存 UserDefaults；API Key 走 SecretStore 本地 0600 文件）

struct TranslationConfig: Codable {
    var endpoint: String = EnginePreset.zhipu.endpoint
    var model: String = EnginePreset.zhipu.model
    var glossary: String = ""
    var sourceLanguage: String = "auto"
    var targetLanguage: String = "zh-CN"
    /// 仅内存临时持有；持久化时跳过，写入 SecretStore 本地 0600 文件
    var apiKey: String = ""

    enum CodingKeys: String, CodingKey { case endpoint, model, glossary, sourceLanguage, targetLanguage }

    init() {}

    init(endpoint: String, apiKey: String, model: String, glossary: String,
         sourceLanguage: String = "auto", targetLanguage: String = "zh-CN") {
        self.endpoint = endpoint
        self.apiKey = apiKey
        self.model = model
        self.glossary = glossary
        self.sourceLanguage = sourceLanguage
        self.targetLanguage = targetLanguage
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        endpoint = try container.decodeIfPresent(String.self, forKey: .endpoint) ?? EnginePreset.zhipu.endpoint
        model = try container.decodeIfPresent(String.self, forKey: .model) ?? EnginePreset.zhipu.model
        glossary = try container.decodeIfPresent(String.self, forKey: .glossary) ?? ""
        sourceLanguage = try container.decodeIfPresent(String.self, forKey: .sourceLanguage) ?? "auto"
        targetLanguage = try container.decodeIfPresent(String.self, forKey: .targetLanguage) ?? "zh-CN"
    }

    func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(endpoint, forKey: .endpoint)
        try container.encode(model, forKey: .model)
        try container.encode(glossary, forKey: .glossary)
        try container.encode(sourceLanguage, forKey: .sourceLanguage)
        try container.encode(targetLanguage, forKey: .targetLanguage)
    }

    static let defaultsKey = "transread.glm.config"   // 沿用旧 key，已有用户配置无缝迁移

    static func load() -> TranslationConfig {
        var config = TranslationConfig()
        if let data = UserDefaults.standard.data(forKey: defaultsKey) {
            config = (try? JSONDecoder().decode(TranslationConfig.self, from: data)) ?? config
        }
        // 本地 0600 Key 文件（零弹窗，不使用钥匙串）
        if let key = SecretStore.get() {
            config.apiKey = key
        }
        return config
    }

    func save() {
        if let data = try? JSONEncoder().encode(self) {
            UserDefaults.standard.set(data, forKey: Self.defaultsKey)
        }
        if !apiKey.isEmpty {
            SecretStore.set(apiKey)
        }
    }

    /// 智谱官方接口（用于免费档过载时 4.7-Flash → GLM-4-Flash 的降级判定）
    var isZhipuEndpoint: Bool {
        endpoint.lowercased().contains("bigmodel.cn")
    }
}

// MARK: - OpenAI 兼容客户端（chat/completions 协议，一套实现覆盖全部预设服务商）

struct OpenAIClient: TranslationEngine {

    var config: TranslationConfig

    // MARK: 请求 / 响应结构

    private struct ChatRequest: Encodable {
        struct Msg: Encodable {
            let role: String
            let content: String
        }
        let model: String
        let messages: [Msg]
        let temperature: Double
        /// 显式抬高输出上限：多数服务默认 1024，一批 8 段译文会被截断导致解析丢行
        let max_tokens: Int
    }

    private struct ChatResponse: Decodable {
        struct Msg: Decodable { let content: String? }
        struct Choice: Decodable { let message: Msg? }
        struct APIError: Decodable {
            let message: String?
            let code: String?
        }
        let choices: [Choice]?
        let error: APIError?
    }

    // MARK: 提示词（语言方向参数化）

    // MARK: 批量翻译

    func translateBatch(
        _ items: [(index: Int, text: String)],
        source: String,
        target: String
    ) async throws -> [Int: String] {
        guard !config.apiKey.trimmingCharacters(in: .whitespaces).isEmpty else {
            throw AppError.missingKey
        }
        guard !items.isEmpty else { return [:] }

        let userContent = items.map { "\($0.index)|\($0.text)" }.joined(separator: "\n")
        let request = ChatRequest(
            model: config.model,
            messages: [
                .init(role: "system", content: systemPrompt(source: source, target: target)),
                .init(role: "user", content: userContent)
            ],
            temperature: 0.15,
            max_tokens: 4095
        )

        guard let url = URL(string: config.endpoint) else {
            throw AppError.parse("接口地址无效：\(config.endpoint)")
        }
        var req = URLRequest(url: url)
        req.httpMethod = "POST"
        req.timeoutInterval = 180
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.setValue("Bearer \(config.apiKey)", forHTTPHeaderField: "Authorization")
        req.httpBody = try JSONEncoder().encode(request)

        let (data, response): (Data, URLResponse)
        do {
            (data, response) = try await URLSession.shared.data(for: req)
        } catch {
            throw AppError.parse("网络请求失败：\(error.localizedDescription)")
        }
        guard let http = response as? HTTPURLResponse else {
            throw AppError.parse("无效的响应")
        }

        let decoded = try? JSONDecoder().decode(ChatResponse.self, from: data)
        guard http.statusCode == 200 else {
            let msg = decoded?.error?.message
                ?? String(data: data, encoding: .utf8)?.prefix(300).description
                ?? "未知错误"
            throw AppError.http(http.statusCode, msg)
        }
        guard let content = decoded?.choices?.first?.message?.content else {
            throw AppError.parse("响应中没有译文内容")
        }
        return Self.parseNumberedReply(content, expected: items.map { $0.index })
    }

    /// 提示词以「当次请求」的语言方向为准（配置可在运行中被引擎降级等逻辑临时调整）
    private func systemPrompt(source: String, target: String) -> String {
        let sourceName = source == "auto"
            ? "原文（语言自动检测）"
            : LanguageCatalog.displayName(for: source)
        let targetName = LanguageCatalog.displayName(for: target)

        var prompt = """
        你是一位专业译者，负责把\(sourceName)翻译成\(targetName)。
        用户会给出若干行，每行格式为 `编号|原文段落`。
        翻译规则：
        1. 逐段翻译，输出的每一行必须严格保持 `编号|译文` 格式，编号与输入一一对应，不得增删行、不得合并或拆分段落。
        2. **无论原文是什么语言（即使与目标语言不同系），每一段都必须翻译成\(targetName)**，禁止保留原文语言输出。
        3. 代码、命令行、API 名称、类名、函数名、文件路径、URL、配置项、专有产品名保持原样，不翻译。
        4. 反引号 `...` 内的内容原样保留，不翻译。
        5. 译文准确流畅、符合\(targetName)的表达习惯；标点使用\(targetName)惯用规范（代码与引号内内容除外）。
        6. 只输出翻译结果，不要输出任何解释、评论或额外内容。
        """
        let glossary = config.glossary.trimmingCharacters(in: .whitespacesAndNewlines)
        if !glossary.isEmpty {
            prompt += "\n\n术语表（必须遵守）：\n" + glossary
        }
        return prompt
    }

    /// 解析 `编号|译文` 格式的回复。
    /// 容错：全角｜、编号后 `.` `、` `:` `)` 分隔、译文内部换行（续行并入上一段）、
    /// 模型包裹的 ``` 代码块围栏与「以下是翻译：」等前后缀行。
    /// 严格只收 expected 内的编号，避免模型自造行号污染译文。
    static func parseNumberedReply(_ content: String, expected: [Int]) -> [Int: String] {
        // 分隔符兼容 半/全角竖线、点号、顿号、半/全角冒号、右括号
        let head = HtmlTool.makeRegex("^\\s*(\\d+)\\s*[|｜.、:：)]\\s*(.*)$")
        let expectedSet = Set(expected)
        let noisePrefixes = ["以下", "翻译", "注：", "注意", "说明", "以下是", "译文如下"]
        var result: [Int: String] = [:]
        var lastIdx: Int? = nil

        for line in content.split(separator: "\n", omittingEmptySubsequences: false) {
            let raw = String(line)
            let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            // 代码围栏行跳过（围栏内的编号行照常解析）
            if trimmed.hasPrefix("```") || trimmed.hasPrefix("~~~") { continue }
            if trimmed.isEmpty { continue }

            let lineRange = NSRange(location: 0, length: (raw as NSString).length)
            if let m = head.firstMatch(in: raw, range: lineRange),
               let idxRange = Range(m.range(at: 1), in: raw),
               let textRange = Range(m.range(at: 2), in: raw),
               let idx = Int(raw[idxRange]) {
                // 带编号的行：只收 expected 内的编号；越界编号整行丢弃且不接收后续续行
                guard expectedSet.contains(idx) else { lastIdx = nil; continue }
                let text = String(raw[textRange]).trimmingCharacters(in: .whitespaces)
                result[idx] = text
                lastIdx = idx
                continue
            }
            // 无编号的续行：并入上一段译文（模型把长译文拆成多行时避免丢半段）
            // 说明性前缀行不并入，防止污染译文
            if let idx = lastIdx, !noisePrefixes.contains(where: { trimmed.hasPrefix($0) }) {
                result[idx, default: ""] += "\n" + trimmed
            }
        }
        // 清掉纯空译文（编号行存在但无任何内容且无续行）
        return result.filter { !$0.value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
    }

    // MARK: 连接测试

    func testConnection() async throws -> String {
        let reply = try await translateBatch(
            [(index: 1, text: "Hello, world.")],
            source: "en",
            target: config.targetLanguage
        )
        guard let zh = reply[1], !zh.isEmpty else {
            throw AppError.parse("接口返回内容为空")
        }
        return zh
    }
}
