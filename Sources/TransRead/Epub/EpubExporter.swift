import Foundation

// MARK: - 导出翻译后的 epub（章节结构、图片、目录全部保留）

enum EpubExporter {

    /// - Parameter mode: .bilingual 双语对照 / .translated 仅译文（.original 会按双语处理）
    static func export(book: Book, mode: DisplayMode, to dest: URL) throws {
        let fm = FileManager.default
        let exportMode: DisplayMode = (mode == .original) ? .bilingual : mode

        let tmp = fm.temporaryDirectory
            .appendingPathComponent("transread-export-\(UUID().uuidString)", isDirectory: true)
        defer { try? fm.removeItem(at: tmp) }

        do {
            // 1. 复制解包目录
            try fm.copyItem(at: book.rootURL, to: tmp)
            try? fm.removeItem(at: tmp.appendingPathComponent(".transread"))
            try? fm.removeItem(at: tmp.appendingPathComponent("book.json"))

            // 2. 注入译文，重写有翻译的章节
            let file = TranslationFile.load(book: book)
            for (_, href) in book.chapters.enumerated() {
                let map = file.chapters[href] ?? [:]
                guard !map.isEmpty else { continue } // 未翻译章节保持原样

                let url = tmp
                    .appendingPathComponent(book.opfDir, isDirectory: true)
                    .appendingPathComponent(href)
                guard var html = try? String(contentsOf: url, encoding: .utf8) else { continue }
                let paras = HtmlTool.paragraphs(in: html)
                html = HtmlTool.transform(
                    html: html,
                    paragraphs: paras,
                    translations: map.mapValues { $0.zh },
                    mode: exportMode,
                    fontScale: 1.0,
                    fullCSS: exportMode == .bilingual
                )
                try html.data(using: .utf8)?.write(to: url, options: .atomic)
            }

            // 3. 打包：mimetype 必须首个条目且不压缩（epub 规范）
            let epubTmp = tmp.appendingPathComponent("out.epub")
            try EpubParser.runProcess("/usr/bin/zip", ["-q", "-X", "-0", "out.epub", "mimetype"], cwd: tmp)
            try EpubParser.runProcess(
                "/usr/bin/zip",
                ["-q", "-r", "out.epub", ".", "-x", "mimetype", "-x", "out.epub"],
                cwd: tmp
            )

            // 4. 移动到目标位置（覆盖）
            if fm.fileExists(atPath: dest.path) {
                try fm.removeItem(at: dest)
            }
            try fm.moveItem(at: epubTmp, to: dest)
        } catch let e as AppError {
            throw e
        } catch {
            throw AppError.export(error.localizedDescription)
        }
    }
}
