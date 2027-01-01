import Foundation
import CryptoKit

// MARK: - 命令行自检：./TransRead --selftest /path/to/book.epub
// 验证 解析 → 段落提取 → 译文注入 全链路（不启动 GUI）

enum SelfTest {

    static func runIfNeeded() {
        guard CommandLine.arguments.contains("--selftest") else { return }
        let source = CommandLine.arguments.last ?? ""
        guard FileManager.default.fileExists(atPath: source),
              source.lowercased().hasSuffix(".epub") else {
            print("FAIL: 请提供 epub 路径：TransRead --selftest /path/to/book.epub")
            exit(1)
        }

        let semaphore = DispatchSemaphore(value: 0)
        var failed = false

        Task {
            defer { semaphore.signal() }
            do {
                AppPaths.ensure()

                // 1. 解析
                let book = try await EpubParser.importEpub(sourceURL: URL(fileURLWithPath: source))
                print("PASS 解析: 书名=\(book.title) 作者=\(book.author) opfDir=\(book.opfDir) 章节=\(book.chapters.count)")
                print("  封面: \(book.coverHref ?? "无")")
                print("  前3章: \(book.chapters.prefix(3).joined(separator: " | "))")

                // 1.5 防重复导入指纹：同书（不同 id）指纹一致；内容不同指纹不同
                let sameBookDup = Book(
                    id: "dup-\(book.id)",
                    title: book.title,
                    author: book.author,
                    coverHref: nil,
                    opfDir: book.opfDir,
                    chapters: book.chapters,
                    addedAt: Date(),
                    currentChapter: nil,
                    contentHash: nil   // 模拟旧数据无持久化指纹，回落即时计算
                )
                let anotherBook = Book(
                    id: "other-\(book.id)",
                    title: book.title + " 另一版",
                    author: book.author,
                    coverHref: nil,
                    opfDir: book.opfDir,
                    chapters: book.chapters + ["extra-chapter.xhtml"],
                    addedAt: Date(),
                    currentChapter: nil,
                    contentHash: nil
                )
                let dupOK = sameBookDup.effectiveContentHash == book.effectiveContentHash
                    && anotherBook.effectiveContentHash != book.effectiveContentHash
                print("PASS 指纹: 防重复导入（同书同指纹 / 异书异指纹）")
                guard dupOK else {
                    print("FAIL: 指纹判定错误")
                    failed = true
                    return
                }

                // 1.6 旧书库兼容：持久化 contentHash 是旧版 24 位（SHA256 前 24 位），
                //     归一化后必须与当前 12 位指纹判为同一本，否则旧副本 + 新导入会出现重复书
                let payload = book.title + "\n" + book.author + "\n" + book.chapters.joined(separator: "\n")
                let legacyFull = SHA256.hash(data: Data(payload.utf8)).map { String(format: "%02x", $0) }.joined()
                var legacyBook = book
                legacyBook.id = book.id + "-legacy24"
                legacyBook.contentHash = String(legacyFull.prefix(24))
                let legacyOK = legacyBook.contentHash?.count == 24
                    && legacyBook.effectiveContentHash == book.effectiveContentHash
                    && LibraryDeduplicator.deduplicated([book, legacyBook]).count == 1
                print("PASS 指纹兼容: 旧 24 位 contentHash 与当前 12 位归一化一致（\(legacyBook.effectiveContentHash)）")
                guard legacyOK else {
                    print("FAIL: 24 位旧指纹与 12 位新指纹未归一化 → 去重失效")
                    failed = true
                    return
                }

                // 1.8 书架去重：同指纹书只显示一本（旧版测试残留会表现为重复书）
                //     用当前书造一个「同指纹但不同 id」的副本，验证纯函数只留一本
                var twin = book
                twin.id = book.id + "-twin"
                let deduped = LibraryDeduplicator.deduplicated([book, twin])
                let dedupOK = deduped.count == 1 && deduped[0].effectiveContentHash == book.effectiveContentHash
                print("PASS 书架去重: 2 本同指纹 → 显示 \(deduped.count) 本（缓存不动）")
                guard dedupOK else {
                    print("FAIL: 书架去重异常 → \(deduped.map { $0.id })")
                    failed = true
                    return
                }

                // 2. 段落提取（取一个中间章节）
                let midIndex = min(6, book.chapters.count - 1)
                let html = try String(contentsOf: book.chapterURL(midIndex), encoding: .utf8)
                let paras = HtmlTool.paragraphs(in: html)
                print("PASS 提取: 章节[\(midIndex)] \(book.chapterDisplayName(midIndex)) 可翻译段落 \(paras.count) 个")
                if let first = paras.first {
                    print("  段落样例: \(String(first.plainText.prefix(80)))…")
                }
                guard !paras.isEmpty else {
                    print("FAIL: 没提取到任何段落")
                    failed = true
                    return
                }

                // 2.5 li 列表项提取检查（扫描全部章节找带 li 的验证；注意别误匹配 <link>）
                let hasLiRegex = HtmlTool.makeRegex("<li[\\s>/]", [.caseInsensitive])
                var liChecked = false
                for i in book.chapters.indices {
                    guard let h = try? String(contentsOf: book.chapterURL(i), encoding: .utf8),
                          hasLiRegex.firstMatch(
                            in: h, options: [],
                            range: NSRange(location: 0, length: (h as NSString).length)
                          ) != nil else { continue }
                    let liParas = HtmlTool.paragraphs(in: h).filter { $0.tag == "li" }
                    if liParas.isEmpty {
                        print("FAIL: 章节[\(i)] 存在 li 但未提取到列表项")
                        failed = true
                        return
                    }
                    print("PASS 列表项: 章节[\(i)] 提取 \(liParas.count) 个 li（样例: \(String(liParas[0].plainText.prefix(40)))）")
                    liChecked = true
                    break
                }
                if !liChecked {
                    print("PASS 列表项: 本书无 li 元素，跳过")
                }

                // 3. 译文注入
                let translations = Dictionary(uniqueKeysWithValues: paras.prefix(5).map {
                    ($0.index, "【测试译文】\($0.index) 这里是中文翻译结果")
                })
                let out = HtmlTool.transform(
                    html: html,
                    paragraphs: paras,
                    translations: translations,
                    mode: .bilingual,
                    fontScale: 1.0
                )
                let count = out.components(separatedBy: "class=\"tr-zh\"").count - 1
                print("PASS 注入: 双语模式注入 \(count) 处译文（预期 5）")
                guard count == 5 else {
                    print("FAIL: 注入数量不符")
                    failed = true
                    return
                }

                // 3.4b 多语言：纯中文段落必须能被提取（此前 isASCII 条件把中文/日文整本过滤）
                let cjkHTML = """
                <html><body><p>如是我聞一時佛在舍衛國祇樹給孤獨園。</p><p>12345</p><p>———</p><p>混合 English and 中文 content</p></body></html>
                """
                let cjkParas = HtmlTool.paragraphs(in: cjkHTML)
                let cjkOK = cjkParas.count == 2
                    && cjkParas[0].plainText.contains("如是我聞")
                    && cjkParas[1].plainText.contains("English")
                print("PASS 多语言段落: 纯中文/混排保留，纯数字与纯符号过滤（\(cjkParas.count) 段）")
                guard cjkOK else {
                    print("FAIL: 多语言段落提取异常 → \(cjkParas.map { $0.plainText })")
                    failed = true
                    return
                }

                // 3.4c 译文解析容错：模型常见格式错乱不能导致整段漏译
                //    （真实事故：连续 5 段因编号格式/换行被解析丢弃，译文文件里永久缺失）
                let reply = """
                ```text
                0|第一段译文
                1. 第二段用了点号分隔
                2、第三段用了顿号
                3：第四段全角冒号
                4|第五段译文第一行
                第二行是续行，应并入第五段
                99|模型自造的越界编号，必须忽略
                说明：以下是翻译结果（非译文，不能并入）
                ```
                """
                let parsed = OpenAIClient.parseNumberedReply(reply, expected: [0, 1, 2, 3, 4])
                let parseOK = parsed.count == 5
                    && parsed[0] == "第一段译文"
                    && parsed[1] == "第二段用了点号分隔"
                    && parsed[2] == "第三段用了顿号"
                    && parsed[3] == "第四段全角冒号"
                    && parsed[4] == "第五段译文第一行\n第二行是续行，应并入第五段"
                print("PASS 译文解析: 兼容编号分隔符/跨行续行/代码围栏/越界编号（\(parsed.count)/5）")
                guard parseOK else {
                    print("FAIL: 译文解析异常 → \(parsed)")
                    failed = true
                    return
                }

                // 3.5 翻页模式与深色主题注入
                let pagedOut = HtmlTool.transform(
                    html: html,
                    paragraphs: [],
                    translations: [:],
                    mode: .original,
                    fontScale: 1.0,
                    paged: true,
                    theme: .follow,
                    initialPage: 0
                )
                let pagedOK = pagedOut.contains("tr-col")
                    && pagedOut.contains("transreadPage")
                    && pagedOut.contains("@media (prefers-color-scheme: dark)")
                    && pagedOut.contains("//<![CDATA[")
                print("PASS 分页主题: 翻页 JS 与深色主题注入完整")
                guard pagedOK else {
                    print("FAIL: 翻页/主题注入缺失")
                    failed = true
                    return
                }

                // 3.5b 全书页数账本：已读章精确 + 未读章按均值估算，布局切换各自独立
                var ledger = PageLedger()
                let kSingle = PageLedger.layoutKey(fontScale: 1.0, dualPage: false, mode: .bilingual)
                let kDual = PageLedger.layoutKey(fontScale: 1.0, dualPage: true, mode: .bilingual)
                _ = ledger.record(href: "c1", pages: 10, layoutKey: kSingle)
                _ = ledger.record(href: "c2", pages: 20, layoutKey: kSingle)
                _ = ledger.record(href: "c1", pages: 5, layoutKey: kDual)
                let known = ledger.bookPages(chapters: ["c1", "c2", "c3"], layoutKey: kSingle, currentHref: "c2", currentPages: 20)
                let dual = ledger.bookPages(chapters: ["c1", "c2", "c3"], layoutKey: kDual, currentHref: "c1", currentPages: 5)
                let ledgerOK = known.total == 45 && known.exact == 2 && known.estimated
                    && dual.total == 15 && dual.exact == 1
                print("PASS 全书页数账本: 单页估算 \(known.total)（精确 \(known.exact) 章）/ 双页 \(dual.total)")
                guard ledgerOK else {
                    print("FAIL: 页数账本计算错误 known=\(known) dual=\(dual)")
                    failed = true
                    return
                }

                // 3.5c 页级书签：段落锚点注入 + 跨端 JSON 字段名 + 稳定哈希
                let bmParaIdx = min(3, paras.count - 1)
                let anchorHTML = HtmlTool.transform(
                    html: html, paragraphs: paras, translations: [:],
                    mode: .original, fontScale: 1.0,
                    paged: true, theme: .follow, initialPage: 0, dualPage: false, anchorIndex: bmParaIdx
                )
                let bm = Bookmark(
                    id: "selftest-bm", kind: .manual,
                    anchor: BookmarkAnchor(
                        chapterHref: book.chapters[midIndex], paragraphIndex: bmParaIdx,
                        paragraphHash: HashTool.hash(paras[bmParaIdx].plainText),
                        pageSnapshot: 2, totalPagesSnapshot: 9
                    ),
                    note: "测试书签", createdAt: Date()
                )
                BookmarkFile(bookmarks: [bm]).save(for: book)
                let bmReloaded = BookmarkFile.load(for: book)
                let bmJSON = String(data: (try? JSONEncoder().encode(bm)) ?? Data(), encoding: .utf8) ?? ""
                let bmOK = anchorHTML.contains("data-pidx=\"\(bmParaIdx)\"")
                    && anchorHTML.contains("gotoAnchor")
                    && bmReloaded.bookmarks.count == 1
                    && bmReloaded.bookmarks[0].anchor.paragraphIndex == bmParaIdx
                    && bmJSON.contains("chapter_href")
                    && bmJSON.contains("paragraph_hash")
                    && bmJSON.contains("created_at")
                    && bmReloaded.bookmarks[0].anchor.paragraphHash == HashTool.hash(paras[bmParaIdx].plainText)
                print("PASS 页级书签: 锚点注入 + 跨端 JSON(snake_case) + 稳定哈希")
                guard bmOK else {
                    print("FAIL: 书签自检失败 anchor=\(anchorHTML.contains("data-pidx=\"3\"")) json=\(bmJSON)")
                    failed = true
                    return
                }

                // 3.6 批注：持久化读写 + 注入 JS 完整（锚点字段 roundtrip）
                let ann = Annotation(
                    id: "selftest-ann-1",
                    chapterHref: book.chapters[midIndex],
                    text: "THE FULL PROJECT GUTENBERG",
                    prefix: "",
                    suffix: " LICENSE AND TERMS",
                    color: .yellow,
                    note: "自检测试笔记",
                    createdAt: Date()
                )
                AnnotationFile.save(AnnotationFile(items: [ann]), book: book)
                let annReloaded = AnnotationFile.load(book: book)
                let annOK = annReloaded.items.count == 1
                    && annReloaded.items[0].id == ann.id
                    && annReloaded.items[0].note == "自检测试笔记"
                    && annReloaded.items[0].color == .yellow
                    && annReloaded.items[0].prefix == ""
                    && annReloaded.items[0].suffix == " LICENSE AND TERMS"
                let annJSOK = pagedOut.contains("transreadApply")
                    && pagedOut.contains("transreadRemove")
                    && pagedOut.contains("transreadClear")
                    && pagedOut.contains("tr-hl")
                print("PASS 批注: 持久化读写与划线 JS 注入完整")
                guard annOK, annJSOK else {
                    print("FAIL: 批注持久化(\(annOK)) 或 JS 注入(\(annJSOK)) 异常")
                    failed = true
                    return
                }

                // 3.7 图片路径改写（渲染视图在书根/.transread/ 下，消解后需带 `../` 回书根）
                let imgSample = #"<div><img src="../images/a.jpg" alt="x"/><img src="https://example.com/b.png"/><img src="images/c.jpg"/><link rel="stylesheet" href="../styles/main.css"/></div>"#
                let imgOut = HtmlTool.rewriteAssetPaths(imgSample, baseDir: "OEBPS/xhtml")
                let imgOK = imgOut.contains(#"src="../OEBPS/images/a.jpg""#)
                    && imgOut.contains(#"src="https://example.com/b.png""#)   // 远程地址不动
                    && imgOut.contains(#"src="../OEBPS/xhtml/images/c.jpg""#) // 同级相对路径按章节目录消解
                    && imgOut.contains(#"href="../OEBPS/styles/main.css""#)   // CSS link 同样改写（此前遗漏致三本书样式全丢）
                print("PASS 资源路径: 图片/CSS link 改写（../ 前缀）/ 远程保留")
                guard imgOK else {
                    print("FAIL: 资源路径改写异常 → \(imgOut)")
                    failed = true
                    return
                }

                // 3.8 正文内部链接改写：spine 内链 → transread://chapter/<idx>#anchor；
                //     外链与同文档锚点保持原样；未命中 spine → transread://missing（点击无动作）
                let linkSample = ##"<p><a href="chapter2.xhtml#sec">内链</a><a href="../xhtml/chapter3.xhtml">跨目录</a><a href="https://example.com">外链</a><a href="#note1">同文锚</a><a href="gone.xhtml">缺</a></p>"##
                let linkOut = HtmlTool.rewriteInternalLinks(
                    linkSample,
                    chapterHref: "xhtml/chapter1.xhtml",
                    chapters: ["xhtml/chapter1.xhtml", "xhtml/chapter2.xhtml", "xhtml/chapter3.xhtml"]
                )
                let linkOK = linkOut.contains(#"href="transread://chapter/1#sec""#)
                    && linkOut.contains(#"href="transread://chapter/2""#)
                    && linkOut.contains(#"href="https://example.com""#)
                    && linkOut.contains(##"href="#note1""##)
                    && linkOut.contains(#"href="transread://missing""#)
                print("PASS 正文内链: 内链改自定义协议 / 外链与同文锚保留 / 缺章标记 missing")
                guard linkOK else {
                    print("FAIL: 正文内链改写异常 → \(linkOut)")
                    failed = true
                    return
                }

                // 4. 导出打包验证
                let dest = FileManager.default.temporaryDirectory
                    .appendingPathComponent("transread-selftest-\(UUID().uuidString).epub")
                try EpubExporter.export(book: book, mode: .bilingual, to: dest)
                let fileSize = ((try? FileManager.default.attributesOfItem(atPath: dest.path)[.size] as? Int) ?? nil) ?? 0
                print("PASS 导出: \(dest.lastPathComponent) (\(fileSize / 1024) KB)")

                // 清理测试书与测试产物：自检副本绝不能残留在书架（否则表现为重复书籍）
                // trashItem 在某些卷上会静默失败，直接 removeItem 更可靠；失败必须显式报错
                let fm = FileManager.default
                if fm.fileExists(atPath: book.rootURL.path) {
                    do {
                        try fm.removeItem(at: book.rootURL)
                    } catch {
                        // 兜底：移入废纸篓
                        try? fm.trashItem(at: book.rootURL, resultingItemURL: nil)
                    }
                    if fm.fileExists(atPath: book.rootURL.path) {
                        print("FAIL: 自检书副本清理失败，残留在书架：\(book.rootURL.path)")
                        failed = true
                    }
                }
                try? fm.removeItem(at: dest)
            } catch {
                print("FAIL: \(error.localizedDescription)")
                failed = true
            }
        }

        semaphore.wait()
        exit(failed ? 1 : 0)
    }
}
