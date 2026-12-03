import Foundation

// MARK: - 翻译引擎：任务队列（多本书排队、逐本串行），逐章批量翻译，结果实时落盘
//
// 串行而非并行的原因：免费档接口（GLM-4.7-Flash）有速率限制，多本并行只会放大 429；
// 队列保证「用户随时可以给另一本书排队」，网络侧仍然一本一本跑，断点续翻逻辑不变。

@MainActor
final class TranslateEngine: ObservableObject {

    enum Scope: String, CaseIterable, Identifiable {
        case currentChapter
        case wholeBook
        var id: String { rawValue }
        var label: String {
            switch self {
            case .currentChapter: return "当前章节"
            case .wholeBook: return "整本书"
            }
        }
    }

    /// 一个翻译任务。范围在入队时固定（章节号取当时的阅读位置），
    /// 不受用户之后继续阅读/切换书籍的影响。
    struct Job: Identifiable {
        let id = UUID()
        let book: Book
        let scope: Scope
        let chapterIndex: Int

        /// 同一本书 + 同一范围视为重复任务（wholeBook 不看章节号）
        func isDuplicate(of other: Job) -> Bool {
            book.id == other.book.id
                && scope == other.scope
                && (scope == .wholeBook || chapterIndex == other.chapterIndex)
        }
    }

    @Published var isRunning = false
    @Published var currentJob: Job?
    @Published var pendingJobs: [Job] = []
    @Published var progressValue: Double = 0
    @Published var statusText = ""
    @Published var errorMessage: String?
    @Published var lastResult: String?

    private var task: Task<Void, Never>?
    /// 代数：取消后立刻重入时，旧 Task 的 defer 不能清掉新任务的状态
    private var generation = 0

    // MARK: 队列入口

    /// 入队一个翻译任务；重复任务自动忽略（返回 false）
    @discardableResult
    func enqueue(book: Book, scope: Scope, store: AppStore) -> Bool {
        let chapter = scope == .currentChapter ? store.currentChapterIndex : 0
        let job = Job(book: book, scope: scope, chapterIndex: chapter)
        let duplicateOfCurrent = currentJob.map { job.isDuplicate(of: $0) } ?? false
        if duplicateOfCurrent || pendingJobs.contains(where: { job.isDuplicate(of: $0) }) {
            statusText = "《\(book.title)》已在翻译队列中，无需重复添加"
            return false
        }
        pendingJobs.append(job)
        pump(store: store)
        return true
    }

    /// 取消当前任务并清空队列（已完成部分已落盘，可随时续翻）
    func cancelAll() {
        generation += 1
        pendingJobs.removeAll()
        task?.cancel()
        // 同步清状态：让紧随其后的 enqueue 能立即 pump，不等旧 Task 的 defer
        isRunning = false
        currentJob = nil
    }

    private func pump(store: AppStore) {
        guard !isRunning, !pendingJobs.isEmpty else { return }
        generation += 1
        let myGeneration = generation
        task = Task { [weak self] in
            await self?.drain(store: store, generation: myGeneration)
        }
    }

    /// 逐本消费队列；取消时跳出循环，剩余任务保持已清空状态
    private func drain(store: AppStore, generation myGeneration: Int) async {
        isRunning = true
        defer {
            // 旧 Task 被取消后若用户已重入新任务，旧 defer 不得覆盖新状态
            if myGeneration == self.generation {
                isRunning = false
                currentJob = nil
            }
        }
        while !pendingJobs.isEmpty && !Task.isCancelled && myGeneration == generation {
            let job = pendingJobs.removeFirst()
            currentJob = job
            await run(job: job, store: store)
        }
    }

    // MARK: 分批

    private func makeBatches(_ paras: [HtmlParagraph], maxCount: Int = 8, maxChars: Int = 3500) -> [[HtmlParagraph]] {
        var batches: [[HtmlParagraph]] = []
        var current: [HtmlParagraph] = []
        var chars = 0
        for p in paras {
            if !current.isEmpty && (current.count >= maxCount || chars + p.plainText.count > maxChars) {
                batches.append(current)
                current = []
                chars = 0
            }
            current.append(p)
            chars += p.plainText.count
        }
        if !current.isEmpty { batches.append(current) }
        return batches
    }

    // MARK: 主流程（单本）

    private func run(job: Job, store: AppStore) async {
        let book = job.book
        errorMessage = nil
        lastResult = nil
        progressValue = 0

        do {
            let config = TranslationConfig.load()
            guard !config.apiKey.trimmingCharacters(in: .whitespaces).isEmpty else {
                throw AppError.missingKey
            }
            var client = OpenAIClient(config: config)
            let source = config.sourceLanguage
            let target = config.targetLanguage

            let chapterIndices: [Int]
            switch job.scope {
            case .currentChapter:
                chapterIndices = [min(max(job.chapterIndex, 0), max(book.chapters.count - 1, 0))]
            case .wholeBook:
                chapterIndices = Array(book.chapters.indices)
            }

            var file = TranslationFile.load(book: book)
            let totalChapters = chapterIndices.count
            var doneChapters = 0
            var newlyTranslated = 0
            var failedBatches = 0

            for chapterIdx in chapterIndices {
                try Task.checkCancellation()
                let href = book.chapters[chapterIdx]
                let url = book.chapterURL(chapterIdx)

                statusText = "《\(book.title)》读取章节 \(chapterIdx + 1)：\(book.chapterDisplayName(chapterIdx))"
                let html = try String(contentsOf: url, encoding: .utf8)
                let paras = HtmlTool.paragraphs(in: html)

                let existing = file.chapters[href] ?? [:]
                let missing = paras.filter { para in
                    guard let stored = existing[para.index] else { return true }
                    return stored.hash != HashTool.hash(para.plainText)
                }

                if missing.isEmpty {
                    doneChapters += 1
                    progressValue = Double(doneChapters) / Double(totalChapters)
                    statusText = "《\(book.title)》(\(doneChapters)/\(totalChapters)) \(book.chapterDisplayName(chapterIdx)) 已有译文，跳过"
                    continue
                }

                let batches = makeBatches(missing)
                var chapterMap = existing
                var doneBatches = 0

                for batch in batches {
                    try Task.checkCancellation()
                    statusText = "《\(book.title)》(\(doneChapters + 1)/\(totalChapters) 章) 第 \(doneBatches + 1)/\(batches.count) 批，翻译 \(batch.count) 段…"

                    // 最多 4 次尝试，退避 3s/8s/15s；4.7-Flash 过载(429)时先降级 glm-4-flash；
                    // 401/403 为 Key 问题直接终止；返回缺行(截断/漏译)也视为失败重试，保留最好的部分结果；
                    // 单批最终失败则跳过不中断整本书。
                    // 关键：重试只发「仍未译出」的段，避免对同一批内容重复触发模型的同一处格式错乱。
                    var best: [Int: String] = [:]
                    var pending = batch
                    let maxAttempts = 4
                    let backoffDelays: [UInt64] = [3, 8, 15]
                    for attempt in 1...maxAttempts {
                        do {
                            let result = try await client.translateBatch(
                                pending.map { ($0.index, $0.plainText) },
                                source: source,
                                target: target
                            )
                            // 合并本轮结果（保留之前已译出的段）
                            for (idx, zh) in result { best[idx] = zh }
                            pending = batch.filter { best[$0.index] == nil }
                            if pending.isEmpty { break }
                            if attempt < maxAttempts {
                                let delay = backoffDelays[min(attempt - 1, backoffDelays.count - 1)]
                                statusText = "《\(book.title)》本批还缺 \(pending.count) 段，\(delay) 秒后只补译缺失段…"
                                try? await Task.sleep(nanoseconds: delay * 1_000_000_000)
                                try Task.checkCancellation()
                            }
                        } catch is CancellationError {
                            throw CancellationError()
                        } catch {
                            if case AppError.http(401, _) = error { throw error }
                            if case AppError.http(403, _) = error { throw error }
                            var suffix = ""
                            // 仅智谱官方接口有免费档过载降级（4.7-Flash → GLM-4-Flash）；其他服务商不动
                            if case let AppError.http(code, _) = error, code == 429,
                               client.config.isZhipuEndpoint,
                               client.config.model != "glm-4-flash" {
                                client.config.model = "glm-4-flash"
                                suffix = "，已自动降级为 GLM-4-Flash"
                            }
                            if attempt < maxAttempts {
                                let delay = backoffDelays[min(attempt - 1, backoffDelays.count - 1)]
                                statusText = "《\(book.title)》第 \(attempt)/\(maxAttempts) 次尝试失败\(suffix)，\(delay) 秒后自动重试…"
                                try? await Task.sleep(nanoseconds: delay * 1_000_000_000)
                                try Task.checkCancellation()
                            }
                        }
                    }

                    if !best.isEmpty {
                        for (idx, zh) in best {
                            guard let para = batch.first(where: { $0.index == idx }) else { continue }
                            // 只接受非空译文，空串落盘会伪装成「已翻译」导致后续跳过
                            guard !zh.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { continue }
                            chapterMap[idx] = .init(hash: HashTool.hash(para.plainText), zh: zh)
                            newlyTranslated += 1
                        }
                        file.chapters[href] = chapterMap
                        TranslationFile.save(file, book: book)
                        doneBatches += 1
                        progressValue = Double(doneChapters) / Double(totalChapters)
                            + Double(doneBatches) / Double(max(batches.count, 1)) / Double(totalChapters)
                    }
                    // 仍有缺段：明确计入失败并提示，不能把部分结果当整批成功
                    if !pending.isEmpty {
                        failedBatches += 1
                        statusText = "《\(book.title)》本批仍有 \(pending.count) 段未译出（已保存其余译文，稍后重试会自动补齐这些段）"
                    }

                    // 免费接口限流保护
                    try? await Task.sleep(nanoseconds: 500_000_000)
                }

                doneChapters += 1
                progressValue = Double(doneChapters) / Double(totalChapters)
                store.translationVersion += 1
            }

            let failedNote = failedBatches > 0 ? "，\(failedBatches) 批失败可稍后续翻" : ""
            lastResult = "《\(book.title)》完成：新翻译 \(newlyTranslated) 段\(failedNote)"
            statusText = "《\(book.title)》完成 ✓（新翻译 \(newlyTranslated) 段\(failedNote)）"
        } catch is CancellationError {
            statusText = "已取消《\(book.title)》（已完成部分已保存，可随时续翻）"
        } catch {
            errorMessage = "《\(book.title)》\(error.localizedDescription)"
            statusText = "《\(book.title)》出错，已完成部分已保存"
        }
    }
}
