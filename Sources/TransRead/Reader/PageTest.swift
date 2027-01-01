import AppKit
import WebKit

// MARK: - 翻页实测：--pagetest /path/to/book.epub
// 真实 WKWebView 加载分页视图（含缓存穿透 query），验证：
// 总页数计算 / 章中翻页不跳章 / 章尾翻页发边界消息 / 章首反向边界 / 缩放自适应

@MainActor
enum PageTest {

    static func runIfNeeded() {
        guard CommandLine.arguments.contains("--pagetest") else { return }
        let source = CommandLine.arguments.last ?? ""
        guard FileManager.default.fileExists(atPath: source),
              source.lowercased().hasSuffix(".epub") else {
            print("FAIL: 请提供 epub 路径：TransRead --pagetest /path/to/book.epub")
            exit(1)
        }

        let app = NSApplication.shared
        app.setActivationPolicy(.prohibited)

        Task {
            await run(source: source)
        }
    }

    private static func run(source: String) async {
        var failed = false
        do {
            AppPaths.ensure()
            let book = try await EpubParser.importEpub(sourceURL: URL(fileURLWithPath: source))

            // 选段落最多的内容章节做测试
            var bestIdx = 0
            var bestCount = 0
            for i in book.chapters.indices {
                guard let h = try? String(contentsOf: book.chapterURL(i), encoding: .utf8) else { continue }
                let c = HtmlTool.paragraphs(in: h).count
                if c > bestCount { bestCount = c; bestIdx = i }
            }
            let html = try String(contentsOf: book.chapterURL(bestIdx), encoding: .utf8)
            // 完整模拟真实阅读：双语模式 + 全部段落译文 + 跟随主题
            let paras = HtmlTool.paragraphs(in: html)
            let translations = Dictionary(uniqueKeysWithValues: paras.map {
                ($0.index, "【测试译文】段落 \($0.index)，用于翻页实测的双语文本。")
            })
            let out = HtmlTool.transform(
                html: html, paragraphs: paras, translations: translations,
                mode: .bilingual, fontScale: 1.0,
                paged: true, theme: .follow, initialPage: 0
            )
            let dir = book.rootURL.appendingPathComponent(".transread", isDirectory: true)
            try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            let fileURL = dir.appendingPathComponent("pagetest.xhtml")
            try out.data(using: .utf8)?.write(to: fileURL, options: .atomic)
            print("测试章节: [\(bestIdx)] \(book.chapterDisplayName(bestIdx)) 段落 \(bestCount) 个")

            // 捕获 JS 桥消息（pages / boundary）
            let messages = MessageCollector()
            let config = WKWebViewConfiguration()
            config.userContentController.add(messages, name: "transread")
            let wv = WKWebView(frame: NSRect(x: 0, y: 0, width: 1200, height: 800), configuration: config)

            // 用带 query 的 URL 加载（模拟 App 的缓存穿透）
            let bustURL = fileURL.appending(queryItems: [URLQueryItem(name: "v", value: "999")])
            _ = try await loadAndWait(wv, url: bustURL, access: book.rootURL)

            let base = try await wv.evaluateJavaScript(
                "JSON.stringify({sw: document.documentElement.scrollWidth,"
                + " iw: document.documentElement.clientWidth,"
                + " hasAPI: !!window.transreadPage, col: !!document.getElementById('tr-col'),"
                + " bodyLen: document.body ? document.body.innerText.length : -1})"
            )
            print("度量: \(base ?? "nil")")
            guard let data = (base as? String)?.data(using: .utf8),
                  let m = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                  let sw = (m["sw"] as? Double) ?? (m["sw"] as? Int).map(Double.init),
                  let iw = (m["iw"] as? Double) ?? (m["iw"] as? Int).map(Double.init) else {
                print("FAIL: 无法读取页面度量（可能 query URL 加载失败）")
                exit(1)
            }

            // query URL 加载与内容完整性
            if (m["col"] as? Bool) == true, (m["hasAPI"] as? Bool) == true,
               ((m["bodyLen"] as? Int) ?? 0) > 500 {
                print("PASS 加载: 带 query 的缓存穿透 URL 正常加载，分栏与 JS 桥就绪")
            } else {
                print("FAIL 加载: query URL 下分栏容器/JS 桥/正文缺失 \(m)")
                failed = true
            }

            let totalPages = Int(ceil(sw / iw - 0.02))
            let bridgeTotal = try await wv.evaluateJavaScript("window.transreadPage.total()")
            let bt = Double((bridgeTotal as? Double) ?? (bridgeTotal as? Int).map(Double.init) ?? -1)
            print("实测总页数 \(totalPages)，JS 桥 total() = \(Int(bt))")
            if Int(bt) == totalPages {
                print("PASS 页数: JS 桥与布局度量一致")
            } else {
                print("FAIL 页数: JS 桥与布局度量不符")
                failed = true
            }

            func left() async -> Double {
                let v = try? await wv.evaluateJavaScript("document.documentElement.scrollLeft")
                return Double((v as? Double) ?? (v as? Int).map(Double.init) ?? 0)
            }
            func clearMsgs() { messages.received.removeAll() }

            if totalPages >= 3 {
                // 1) 章中翻页：绝不能发边界消息（否则表现为「点下一页变跳章」）
                clearMsgs()
                _ = try await wv.evaluateJavaScript("window.transreadPage.next()")
                try await Task.sleep(nanoseconds: 250_000_000)
                let midLeft = await left()
                let midBoundary = messages.received.filter { $0.type == "boundary" }
                if midLeft >= iw * 0.9, midBoundary.isEmpty {
                    print("PASS 章中翻页: 下一页正常滚动（scrollLeft=\(Int(midLeft))），无跳章")
                } else {
                    print("FAIL 章中翻页: scrollLeft=\(Int(midLeft)) 边界消息=\(midBoundary.count) 处")
                    failed = true
                }

                // 2) 跳到真实末页后再翻：必须发边界消息
                _ = try await wv.evaluateJavaScript(
                    "document.documentElement.scrollLeft = document.documentElement.scrollWidth - window.innerWidth"
                )
                try await Task.sleep(nanoseconds: 250_000_000)
                clearMsgs()
                _ = try await wv.evaluateJavaScript("window.transreadPage.next()")
                try await Task.sleep(nanoseconds: 250_000_000)
                let endBoundary = messages.received.filter { $0.type == "boundary" && $0.dir == "next" }
                if endBoundary.count == 1 {
                    print("PASS 章尾: 末页再翻发出 boundary next（跨章信号）")
                } else {
                    print("FAIL 章尾: 末页再翻 boundary 消息 \(messages.received)")
                    failed = true
                }

                // 3) 回到首页后 prev：必须发边界消息
                _ = try await wv.evaluateJavaScript("document.documentElement.scrollLeft = 0")
                try await Task.sleep(nanoseconds: 250_000_000)
                clearMsgs()
                _ = try await wv.evaluateJavaScript("window.transreadPage.prev()")
                try await Task.sleep(nanoseconds: 250_000_000)
                let startBoundary = messages.received.filter { $0.type == "boundary" && $0.dir == "prev" }
                if startBoundary.count == 1 {
                    print("PASS 章首: 首页反向翻发出 boundary prev")
                } else {
                    print("FAIL 章首: 首页反向翻 boundary 消息 \(messages.received)")
                    failed = true
                }

                // 4) 缩放自适应：先停在第 N 页，窗口变窄后必须仍停在第 N 页（按页序号吸附，不按旧像素）
                let targetPage = min(3, totalPages - 1)
                _ = try await wv.evaluateJavaScript("window.transreadPage.goto(\(targetPage))")
                try await Task.sleep(nanoseconds: 250_000_000)
                let beforeResizeLeft = await left()
                wv.setFrameSize(NSSize(width: 900, height: 700))
                try await Task.sleep(nanoseconds: 500_000_000)
                let resized = try await wv.evaluateJavaScript(
                    "JSON.stringify({total: window.transreadPage.total(),"
                    + " left: document.documentElement.scrollLeft,"
                    + " current: window.transreadPage.current()})"
                )
                print("缩放前 scrollLeft=\(Int(beforeResizeLeft))，缩放后(900x700): \(resized ?? "nil")")
                var resizedLeft = -1.0
                var resizedCurrent = -1
                if let rs = (resized as? String)?.data(using: .utf8),
                   let rm = try? JSONSerialization.jsonObject(with: rs) as? [String: Any] {
                    resizedLeft = Double((rm["left"] as? Double) ?? (rm["left"] as? Int).map(Double.init) ?? -1)
                    resizedCurrent = (rm["current"] as? Int) ?? -1
                }
                let expectedLeft = Double(900 * targetPage)
                if abs(resizedLeft - expectedLeft) <= 3 && resizedCurrent == targetPage + 1 {
                    print("PASS 缩放保持页码: 第 \(targetPage + 1) 页 → scrollLeft=\(Int(resizedLeft))（900×\(targetPage)）")
                } else {
                    print("FAIL 缩放保持页码: 期望 scrollLeft≈\(Int(expectedLeft)) / 当前页 \(targetPage + 1)，实际 \(Int(resizedLeft)) / \(resizedCurrent)")
                    failed = true
                }

                clearMsgs()
                _ = try await wv.evaluateJavaScript("window.transreadPage.goto(0)")
                try await Task.sleep(nanoseconds: 250_000_000)
                _ = try await wv.evaluateJavaScript("window.transreadPage.next()")
                try await Task.sleep(nanoseconds: 250_000_000)
                let moved2 = await left()
                if moved2 >= 900 * 0.9 {
                    print("PASS 缩放后翻页: scrollLeft=\(Int(moved2))（一页宽=900）")
                } else {
                    print("FAIL 缩放后翻页: scrollLeft=\(Int(moved2))，应约 900")
                    failed = true
                }
            } else {
                print("PASS 翻页: 本章不足三页，跳过交互实测")
            }

            // 5) 中文译文模式 + 恢复页码：Swift 传来 1-based 页码，恢复后必须停在该页
            //    （曾因 goto(initialPage) 把 1-based 当 0-based，导致放大字号 reload 后整体偏移一页）
            let restoredPage = 3
            let translatedHTML = HtmlTool.transform(
                html: html, paragraphs: paras, translations: translations,
                mode: .translated, fontScale: 1.0,
                paged: true, theme: .follow, initialPage: restoredPage
            )
            let file2 = dir.appendingPathComponent("pagetest2.xhtml")
            try translatedHTML.data(using: .utf8)?.write(to: file2, options: .atomic)
            let wv2 = WKWebView(frame: NSRect(x: 0, y: 0, width: 1200, height: 800), configuration: config)
            _ = try await loadAndWait(wv2, url: file2, access: book.rootURL)
            let curVal = try await wv2.evaluateJavaScript("window.transreadPage.current()")
            let cv = Double((curVal as? Double) ?? (curVal as? Int).map(Double.init) ?? -1)
            let totVal = try await wv2.evaluateJavaScript("window.transreadPage.total()")
            let tv = Double((totVal as? Double) ?? (totVal as? Int).map(Double.init) ?? -1)
            if tv >= Double(restoredPage) {
                if Int(cv) == restoredPage {
                    print("PASS 译文模式页码恢复: initialPage=\(restoredPage)（1-based）→ current()=\(Int(cv))，无偏移")
                } else {
                    print("FAIL 译文模式页码恢复: 期望 \(restoredPage)，实际 \(Int(cv))（偏移 \(Int(cv) - restoredPage) 页）")
                    failed = true
                }
            } else {
                print("PASS 译文模式页码恢复: 本章仅 \(Int(tv)) 页，跳过")
            }

            // 6) 深色主题：正文浅色；表格斑马纹和提示框必须改成深底浅字；
            //    不能让原书浅灰背景跟浅色文字同色洗白；译文 .tr-zh 保持蓝色
            let darkHTML = HtmlTool.transform(
                html: html, paragraphs: paras, translations: translations,
                mode: .bilingual, fontScale: 1.0,
                paged: true, theme: .dark, initialPage: 0
            )
            let file3 = dir.appendingPathComponent("pagetest3.xhtml")
            try darkHTML.data(using: .utf8)?.write(to: file3, options: .atomic)
            // 6.5) 扉页图负边距：原书印刷排版用 margin-top:-3em 把章节扉页图压到标题行上，
            //      重排阅读器里会盖住标题 → 阅读器 CSS 必须取消该负边距
            if darkHTML.contains("figure[class*=\"opener\"]"),
               darkHTML.contains("margin-top:0 !important") {
                print("PASS 扉页图负边距: opener 图不再上拉遮盖章节标题")
            } else {
                print("FAIL 扉页图负边距: 未注入 opener 修正规则")
                failed = true
            }
            let wv3 = WKWebView(frame: NSRect(x: 0, y: 0, width: 1200, height: 800), configuration: config)
            _ = try await loadAndWait(wv3, url: file3, access: book.rootURL)
            let colors = try await wv3.evaluateJavaScript(
                "JSON.stringify((function(){"
                + "function box(e){return !!(e&&e.closest('div[class*=note],div[class*=important],div[class*=caution],div[class*=aihelper],aside[class*=box]'));}"
                + "var zhs=Array.prototype.slice.call(document.querySelectorAll('.tr-zh'));"
                + "var zh=zhs.filter(function(e){return !box(e)&&e.parentElement&&/^(p|li|div)$/i.test(e.parentElement.tagName);})[0];"
                + "var p=zh?zh.parentElement:document.querySelector('#tr-col p,#tr-col li');"
                + "var note=document.querySelector('#tr-col div[class*=note] p,#tr-col aside[class*=box] p');"
                + "var noteBox=note?note.closest('div[class*=note],aside[class*=box]'):null;"
                + "var odd=document.querySelector('#tr-col tbody tr:nth-child(odd)');"
                + "return {p:p?getComputedStyle(p).color:null,pc:p?p.tagName+'.'+p.className:null,"
                + "note:note?getComputedStyle(note).color:null,"
                + "noteBg:noteBox?getComputedStyle(noteBox).backgroundColor:null,"
                + "oddBg:odd?getComputedStyle(odd).backgroundColor:null,"
                + "zh:zh?getComputedStyle(zh).color:null};})())"
            )
            if let cdata = (colors as? String)?.data(using: .utf8),
               let cm = try? JSONSerialization.jsonObject(with: cdata) as? [String: Any] {
                let pColor = cm["p"] as? String ?? ""
                let zhColor = cm["zh"] as? String ?? ""
                if pColor == "rgb(214, 214, 214)" {
                    print("PASS 深色主题正文: \(cm["pc"] ?? "p") = \(pColor)")
                } else {
                    print("FAIL 深色主题正文: \(pColor)（期望 rgb(214, 214, 214)）元素=\(cm["pc"] ?? "nil")")
                    failed = true
                }
                if zhColor == "rgb(121, 184, 255)" {
                    print("PASS 深色主题译文: .tr-zh 蓝色保留")
                } else {
                    print("FAIL 深色主题译文: \(zhColor)")
                    failed = true
                }
                if let oddBg = cm["oddBg"] as? String {
                    if oddBg == "rgb(38, 38, 42)" {
                        print("PASS 深色主题表格斑马纹: 奇数行改为深底 \(oddBg)")
                    } else {
                        print("FAIL 深色主题表格斑马纹: \(oddBg)（期望 rgb(38, 38, 42)）")
                        failed = true
                    }
                } else {
                    print("PASS 深色主题表格斑马纹: 本章无表格行，跳过")
                }
                if let noteColor = cm["note"] as? String,
                   let noteBg = cm["noteBg"] as? String {
                    if noteColor == "rgb(214, 214, 214)" && noteBg == "rgb(42, 42, 46)" {
                        print("PASS 深色主题提示框: 深底浅字（bg=\(noteBg)）")
                    } else {
                        print("FAIL 深色主题提示框: color=\(noteColor), bg=\(noteBg)")
                        failed = true
                    }
                } else {
                    print("PASS 深色主题提示框: 本章无提示框，跳过")
                }
            } else {
                print("FAIL 深色主题: 无法读取计算样式 \(colors ?? "nil")")
                failed = true
            }

            // 6) 双页摊开：列宽应为单页的一半，一屏铺两列，翻页步长仍为一屏
            let dualHTML = HtmlTool.transform(
                html: html, paragraphs: paras, translations: translations,
                mode: .bilingual, fontScale: 1.0,
                paged: true, theme: .follow, initialPage: 0, dualPage: true
            )
            let dualFile = dir.appendingPathComponent("pagetest-dual.xhtml")
            try dualHTML.data(using: .utf8)?.write(to: dualFile, options: .atomic)
            if dualHTML.contains("column-width:var(--tr-col-w)"),
               dualHTML.contains("dualLayout = true") {
                print("PASS 双页布局: 列宽由 JS 布局视口同步注入")
            } else {
                print("FAIL 双页布局: 未找到双页 CSS")
                failed = true
            }
            let dualWV = WKWebView(
                frame: NSRect(x: 0, y: 0, width: 1200, height: 800), configuration: config
            )
            let dualBust = dualFile.appending(queryItems: [URLQueryItem(name: "v", value: "998")])
            _ = try await loadAndWait(dualWV, url: dualBust, access: book.rootURL)
            let dualMetric = try await dualWV.evaluateJavaScript(
                "JSON.stringify((function(){var el=document.getElementById('tr-col');"
                + "var cs=getComputedStyle(el);var cw=parseFloat(cs.columnWidth);"
                + "var gap=parseFloat(cs.columnGap);"
                + "return {cw:cw,gap:gap,stride:cw+gap,"
                + "client:document.documentElement.clientWidth,"
                + "total:window.transreadPage.total()};})())"
            )
            if let ds = (dualMetric as? String)?.data(using: .utf8),
               let dm = try? JSONSerialization.jsonObject(with: ds) as? [String: Any],
               let cw = (dm["cw"] as? Double) ?? (dm["cw"] as? Int).map(Double.init),
               let gap = (dm["gap"] as? Double) ?? (dm["gap"] as? Int).map(Double.init),
               let dclient = (dm["client"] as? Double) ?? (dm["client"] as? Int).map(Double.init) {
                // 1200px 视口：cw = 1200/2 - 176 = 424，gap=176，两列步进=600=半屏。
                // 这样列首序列是 88, 688, 1288...，每一屏都恰好是完整的左右两页。
                let expected = dclient / 2 - 176
                let stride = cw + gap
                print("双页几何: 列宽=\(Int(cw)) gap=\(Int(gap)) 步进=\(Int(stride)) 半屏=\(Int(dclient / 2))")
                if abs(cw - expected) <= 3 && abs(gap - 176) <= 1 && abs(stride - dclient / 2) <= 2 {
                    print("PASS 双页几何: 两列步进等于半屏，页首对齐且不露第三列")
                } else {
                    print("FAIL 双页几何: 列宽/gap/步进 \(Int(cw))/\(Int(gap))/\(Int(stride))，期望 \(Int(expected))/176/\(Int(dclient / 2))")
                    failed = true
                }
                // 翻页步长必须等于布局视口：点 next 后 scrollLeft 增加一个 clientWidth
                _ = try await dualWV.evaluateJavaScript("window.transreadPage.next()")
                try await Task.sleep(nanoseconds: 250_000_000)
                let dLeftVal = try? await dualWV.evaluateJavaScript("document.documentElement.scrollLeft")
                let dLeft = Double((dLeftVal as? Double) ?? (dLeftVal as? Int).map(Double.init) ?? 0)
                if dLeft >= dclient * 0.9 {
                    print("PASS 双页翻页: 一次翻两列（scrollLeft=\(Int(dLeft))）")
                } else {
                    print("FAIL 双页翻页: scrollLeft=\(Int(dLeft))，应约 \(Int(dclient))")
                    failed = true
                }

                // 双页缩放同样必须按页序号吸附：否则右侧会多露出半列/第三列
                let dualTotal = (dm["total"] as? Int) ?? 1
                let dualTarget = min(3, dualTotal - 1)
                _ = try await dualWV.evaluateJavaScript("window.transreadPage.goto(\(dualTarget))")
                try await Task.sleep(nanoseconds: 250_000_000)
                dualWV.setFrameSize(NSSize(width: 900, height: 700))
                try await Task.sleep(nanoseconds: 500_000_000)
                let dualResized = try await dualWV.evaluateJavaScript(
                    "JSON.stringify({left: document.documentElement.scrollLeft,"
                    + " current: window.transreadPage.current()})"
                )
                var drLeft = -1.0
                var drCurrent = -1
                if let drs = (dualResized as? String)?.data(using: .utf8),
                   let drm = try? JSONSerialization.jsonObject(with: drs) as? [String: Any] {
                    drLeft = Double((drm["left"] as? Double) ?? (drm["left"] as? Int).map(Double.init) ?? -1)
                    drCurrent = (drm["current"] as? Int) ?? -1
                }
                let drExpected = Double(900 * dualTarget)
                if abs(drLeft - drExpected) <= 3 && drCurrent == dualTarget + 1 {
                    print("PASS 双页缩放保持页码: 第 \(dualTarget + 1) 屏 → scrollLeft=\(Int(drLeft))（900×\(dualTarget)）")
                } else {
                    print("FAIL 双页缩放保持页码: 期望 \(Int(drExpected)) / \(dualTarget + 1)，实际 \(Int(drLeft)) / \(drCurrent)")
                    failed = true
                }
            } else {
                print("FAIL 双页几何: 无法读取列宽 \(dualMetric ?? "nil")")
                failed = true
            }

            // 切回单页必须恢复一屏一列（之前双页公式错误时，单/双页视觉上几乎一样）
            let singleMetric = try await wv.evaluateJavaScript(
                "JSON.stringify((function(){var el=document.getElementById('tr-col');"
                + "var cs=getComputedStyle(el);var cw=parseFloat(cs.columnWidth);"
                + "var gap=parseFloat(cs.columnGap);"
                + "return {cnt:Math.floor((el.clientWidth+gap)/(cw+gap)),"
                + "cw:cw,avail:el.clientWidth};})())"
            )
            if let sdata = (singleMetric as? String)?.data(using: .utf8),
               let sm = try? JSONSerialization.jsonObject(with: sdata) as? [String: Any],
               let scnt = sm["cnt"] as? Int, scnt == 1 {
                print("PASS 单页布局: 一屏一列（列宽=\(sm["cw"] ?? "?")）")
            } else {
                print("FAIL 单页布局: 期望一列，实际度量 \(singleMetric ?? "nil")")
                failed = true
            }

            // 7) 页级书签锚点往返：注入 data-pidx → 带 anchorIndex 加载 → 定位到该段 → anchor() 上报回同一段
            let anchorTarget = min(40, paras.count - 1)
            let anchorHTML = HtmlTool.transform(
                html: html, paragraphs: paras, translations: translations,
                mode: .bilingual, fontScale: 1.0,
                paged: true, theme: .follow, initialPage: 0, anchorIndex: anchorTarget
            )
            let anchorFile = dir.appendingPathComponent("pagetest-anchor.xhtml")
            try anchorHTML.data(using: .utf8)?.write(to: anchorFile, options: .atomic)
            let anchorWV = WKWebView(
                frame: NSRect(x: 0, y: 0, width: 1200, height: 800), configuration: config
            )
            let anchorBust = anchorFile.appending(queryItems: [URLQueryItem(name: "v", value: "997")])
            _ = try await loadAndWait(anchorWV, url: anchorBust, access: book.rootURL)
            let anchorNow = try? await anchorWV.evaluateJavaScript("window.transreadPage.anchor()")
            let an = Double((anchorNow as? Double) ?? (anchorNow as? Int).map(Double.init) ?? -2)
            let hasAttr = anchorHTML.contains("data-pidx=\"\(anchorTarget)\"")
            print("锚点往返: 目标段=\(anchorTarget) 恢复后 anchor()=\(Int(an))")
            if hasAttr && Int(an) == anchorTarget {
                print("PASS 页级书签: data-pidx 注入 + anchorIndex 恢复 + anchor() 上报一致")
            } else {
                print("FAIL 页级书签: 锚点往返不一致（目标 \(anchorTarget)，实际 \(Int(an))，属性 \(hasAttr)）")
                failed = true
            }

            // 8) 正文链接：内链改写为 transread://chapter/<idx>#anchor，点击由 JS 拦截上报，
            //    绝不让 WKWebView 裸导航（此前无任何导航拦截，点链接会脱离分页/译文层）
            var linkIdx = -1
            var linkRaw = ""
            for i in book.chapters.indices {
                guard let h = try? String(contentsOf: book.chapterURL(i), encoding: .utf8) else { continue }
                if h.range(of: ##"<a\b[^>]*href="[^"#]"##, options: .regularExpression) != nil {
                    linkIdx = i
                    linkRaw = h
                    break
                }
            }
            if linkIdx >= 0 {
                var lhtml = HtmlTool.rewriteAssetPaths(
                    linkRaw,
                    baseDir: ReaderView.relativeChapterDir(chapterURL: book.chapterURL(linkIdx), rootURL: book.rootURL)
                )
                lhtml = HtmlTool.rewriteInternalLinks(lhtml, chapterHref: book.chapters[linkIdx], chapters: book.chapters)
                let lparas = HtmlTool.paragraphs(in: lhtml)
                let lout = HtmlTool.transform(
                    html: lhtml, paragraphs: lparas, translations: [:],
                    mode: .original, fontScale: 1.0, paged: true, theme: .follow, initialPage: 0
                )
                let linkFile = dir.appendingPathComponent("pagetest-link.xhtml")
                try lout.data(using: .utf8)?.write(to: linkFile, options: .atomic)
                let linkWV = WKWebView(frame: NSRect(x: 0, y: 0, width: 1200, height: 800), configuration: config)
                let linkBust = linkFile.appending(queryItems: [URLQueryItem(name: "v", value: "996")])
                _ = try await loadAndWait(linkWV, url: linkBust, access: book.rootURL)
                clearMsgs()
                // 读取第一条改写后的内链并模拟点击：location 不应变化，且应收到 link 消息
                let clickOut = try await linkWV.evaluateJavaScript(
                    "JSON.stringify((function(){var a=document.querySelector('a[href^=\\\"transread://chapter/\\\"]');"
                    + "if(!a){return {found:false};}var before=location.pathname;"
                    + "a.dispatchEvent(new MouseEvent('click',{bubbles:true,cancelable:true}));"
                    + "return {found:true,before:before,after:location.pathname,href:a.getAttribute('href')};})())"
                )
                try await Task.sleep(nanoseconds: 250_000_000)
                let linkMsgs = messages.received.filter { $0.type == "link" }
                var linkFound = false
                var linkSameLoc = false
                if let ld = (clickOut as? String)?.data(using: .utf8),
                   let lm = try? JSONSerialization.jsonObject(with: ld) as? [String: Any] {
                    linkFound = (lm["found"] as? Bool) ?? false
                    linkSameLoc = (lm["before"] as? String) == (lm["after"] as? String)
                }
                if linkFound, linkSameLoc, linkMsgs.count == 1, let first = linkMsgs.first,
                   first.chapter != nil {
                    print("PASS 正文内链: 点击上报 link 消息 chapter=\(first.chapter ?? -1) anchor=\(first.anchor ?? "")，页面未裸跳")
                } else if !linkFound && !lout.contains("transread://chapter/") {
                    print("PASS 正文内链: 本章无可用内链样本，跳过")
                } else {
                    print("FAIL 正文内链: found=\(linkFound) sameLoc=\(linkSameLoc) msgs=\(linkMsgs.count) out=\(clickOut ?? "nil")")
                    failed = true
                }
                try? FileManager.default.removeItem(at: linkFile)
            } else {
                print("PASS 正文内链: 本书章节无内链样本，跳过")
            }

            // 9) 元素锚点 gotoElement：给末段临时加 id → 跳转应吸附到该元素所在页
            if totalPages >= 3 {
                _ = try await wv.evaluateJavaScript("window.transreadPage.goto(0)")
                try await Task.sleep(nanoseconds: 250_000_000)
                let geOut = try? await wv.evaluateJavaScript(
                    "JSON.stringify((function(){var nodes=document.querySelectorAll('[data-pidx]');"
                    + "if(!nodes.length){return {ok:false,cur:window.transreadPage.current(),total:window.transreadPage.total()};}"
                    + "nodes[nodes.length-1].id='tr-test-target';"
                    + "var ok=window.transreadPage.gotoElement('tr-test-target');"
                    + "return {ok:ok,cur:window.transreadPage.current(),total:window.transreadPage.total()};})())"
                )
                var geOK = false
                var geCur = -1
                if let gd = (geOut as? String)?.data(using: .utf8),
                   let gm = try? JSONSerialization.jsonObject(with: gd) as? [String: Any] {
                    geOK = (gm["ok"] as? Bool) ?? false
                    geCur = (gm["cur"] as? Int) ?? -1
                }
                if geOK && geCur > 1 {
                    print("PASS 元素锚点: gotoElement 定位到末段所在页 \(geCur)")
                } else {
                    print("FAIL 元素锚点: ok=\(geOK) cur=\(geCur)")
                    failed = true
                }
            }

            try? FileManager.default.removeItem(at: fileURL)
            try? FileManager.default.removeItem(at: dualFile)
            try? FileManager.default.removeItem(at: anchorFile)
            try? FileManager.default.removeItem(at: file2)
            try? FileManager.default.removeItem(at: file3)
            // 测试书副本绝不能残留书架（trashItem 在部分卷会静默失败）
            let fm = FileManager.default
            if fm.fileExists(atPath: book.rootURL.path) {
                try? fm.removeItem(at: book.rootURL)
                if fm.fileExists(atPath: book.rootURL.path) {
                    try? fm.trashItem(at: book.rootURL, resultingItemURL: nil)
                    print("WARN: 测试书副本移入废纸篓（removeItem 失败）：\(book.rootURL.path)")
                }
            }
        } catch {
            print("FAIL: \(error.localizedDescription)")
            failed = true
        }
        exit(failed ? 1 : 0)
    }

    private static func loadAndWait(_ wv: WKWebView, url: URL, access: URL) async throws -> Bool {
        try await withCheckedThrowingContinuation { cont in
            let delegate = LoadDelegate { result in
                cont.resume(with: result)
            }
            objc_setAssociatedObject(wv, "delegate", delegate, .OBJC_ASSOCIATION_RETAIN)
            wv.navigationDelegate = delegate
            wv.loadFileURL(url, allowingReadAccessTo: access)
        }
    }

    private final class LoadDelegate: NSObject, WKNavigationDelegate {
        let finish: @Sendable (Result<Bool, Error>) -> Void
        private var done = false

        init(_ finish: @escaping @Sendable (Result<Bool, Error>) -> Void) {
            self.finish = finish
        }

        func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
            guard !done else { return }
            done = true
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.8) {
                self.finish(.success(true))
            }
        }

        func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
            guard !done else { return }
            done = true
            self.finish(.failure(error))
        }
    }
}

/// 收集 JS 桥消息（WebKit 回调在主线程，直接追加）
final class MessageCollector: NSObject, WKScriptMessageHandler {
    struct Msg {
        let type: String
        let dir: String?
        var chapter: Int?
        var anchor: String?
        var url: String?
    }
    var received: [Msg] = []

    func userContentController(
        _ userContentController: WKUserContentController,
        didReceive message: WKScriptMessage
    ) {
        guard let dict = message.body as? [String: Any],
              let type = dict["type"] as? String else { return }
        let chapter = (dict["chapter"] as? Int) ?? (dict["chapter"] as? NSNumber)?.intValue
        received.append(Msg(
            type: type,
            dir: dict["dir"] as? String,
            chapter: chapter,
            anchor: dict["anchor"] as? String,
            url: dict["url"] as? String
        ))
    }
}
