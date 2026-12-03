import Foundation

// MARK: - 翻译引擎抽象层
// 任何「OpenAI 兼容 chat/completions」服务都可接入（智谱 / DeepSeek / OpenAI / Ollama 本地…），
// 界面层只依赖协议与服务商预设，不感知具体厂商。

protocol TranslationEngine {
    /// 输入：(段落序号, 原文)，返回：段落序号 → 译文
    func translateBatch(
        _ items: [(index: Int, text: String)],
        source: String,
        target: String
    ) async throws -> [Int: String]

    /// 连接测试：返回一条样例译文
    func testConnection() async throws -> String
}

// MARK: - 语言目录（源语言可自动检测，目标语言为具体语言）

enum LanguageCatalog {

    /// 源语言候选（auto = 由模型自动检测）
    static let source: [(code: String, name: String)] = [
        ("auto", "自动检测"), ("en", "英语"), ("zh", "中文"), ("ja", "日语"),
        ("ko", "韩语"), ("fr", "法语"), ("de", "德语"), ("es", "西班牙语"),
        ("ru", "俄语"), ("pt", "葡萄牙语"), ("it", "意大利语")
    ]

    /// 目标语言候选（必须是具体语言）
    static let target: [(code: String, name: String)] = [
        ("zh-CN", "简体中文"), ("zh-TW", "繁体中文"), ("en", "英语"), ("ja", "日语"),
        ("ko", "韩语"), ("fr", "法语"), ("de", "德语"), ("es", "西班牙语"),
        ("ru", "俄语"), ("pt", "葡萄牙语"), ("it", "意大利语")
    ]

    static func displayName(for code: String) -> String {
        if let hit = source.first(where: { $0.code == code }) { return hit.name }
        if let hit = target.first(where: { $0.code == code }) { return hit.name }
        return code
    }
}

// MARK: - 服务商预设
// 预设只是「一键填表」：endpoint 与默认模型，保存的仍是自由编辑的 config 字段。

enum EnginePreset: String, CaseIterable, Identifiable {
    case zhipu
    case deepseek
    case openai
    case ollama
    case custom

    var id: String { rawValue }

    var label: String {
        switch self {
        case .zhipu: return "智谱 GLM（免费额度）"
        case .deepseek: return "DeepSeek"
        case .openai: return "OpenAI"
        case .ollama: return "Ollama（本机，无需 Key）"
        case .custom: return "自定义（OpenAI 兼容）"
        }
    }

    var endpoint: String {
        switch self {
        case .zhipu: return "https://open.bigmodel.cn/api/paas/v4/chat/completions"
        case .deepseek: return "https://api.deepseek.com/chat/completions"
        case .openai: return "https://api.openai.com/v1/chat/completions"
        case .ollama: return "http://localhost:11434/v1/chat/completions"
        case .custom: return ""
        }
    }

    var model: String {
        switch self {
        case .zhipu: return "glm-4.7-flash"
        case .deepseek: return "deepseek-chat"
        case .openai: return "gpt-4o-mini"
        case .ollama: return "qwen2.5:7b"
        case .custom: return ""
        }
    }

    /// Ollama 本机服务不需要 API Key（协议要求非空，约定填占位符）
    var needsKey: Bool {
        self != .ollama
    }

    var keyPlaceholder: String {
        needsKey ? "API Key" : "无需 Key（本机服务）"
    }

    /// 依据当前 endpoint 推断预设（设置界面回显用）
    static func detect(endpoint: String) -> EnginePreset {
        let e = endpoint.lowercased()
        if e.contains("bigmodel.cn") { return .zhipu }
        if e.contains("deepseek") { return .deepseek }
        if e.contains("openai.com") { return .openai }
        if e.contains("localhost") || e.contains("127.0.0.1") { return .ollama }
        return .custom
    }
}
