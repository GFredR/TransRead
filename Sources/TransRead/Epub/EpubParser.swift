import Foundation

// MARK: - EPUB 导入解析（零第三方依赖：ditto 解包 + XMLParser）

struct ManifestItem {
    let id: String
    let href: String
    let mediaType: String
    let properties: String
}

enum EpubParser {

    /// 导入 epub：解包到 App Support，解析结构，写 book.json
    static func importEpub(sourceURL: URL) async throws -> Book {
        AppPaths.ensure()
        return try await Task.detached(priority: .userInitiated) {
            try parseSync(sourceURL: sourceURL)
        }.value
    }

    private static func decodeHref(_ href: String) -> String {
        href.removingPercentEncoding ?? href
    }

    private static func parseSync(sourceURL: URL) throws -> Book {
        let fm = FileManager.default
        let id = String(UUID().uuidString.prefix(8)).lowercased()
        let root = AppPaths.library.appendingPathComponent(id, isDirectory: true)

        // 1. 解包
        try fm.createDirectory(at: root, withIntermediateDirectories: true)
        do {
            try runProcess("/usr/bin/ditto", ["-x", "-k", sourceURL.path, root.path])
        } catch {
            try? fm.removeItem(at: root)
            throw AppError.invalidEpub("解包失败（可能是 DRM 加密文件）：\(error.localizedDescription)")
        }

        // 2. container.xml
        let containerURL = root.appendingPathComponent("META-INF/container.xml")
        guard let containerData = try? Data(contentsOf: containerURL) else {
            try? fm.removeItem(at: root)
            throw AppError.invalidEpub("缺少 META-INF/container.xml")
        }
        let containerParser = ContainerParser()
        let cp = XMLParser(data: containerData)
        cp.delegate = containerParser
        guard cp.parse(), let opfRel = containerParser.opfPath else {
            try? fm.removeItem(at: root)
            throw AppError.invalidEpub("container.xml 解析失败")
        }

        // 3. OPF
        let opfURL = root.appendingPathComponent(decodeHref(opfRel))
        guard let opfData = try? Data(contentsOf: opfURL) else {
            try? fm.removeItem(at: root)
            throw AppError.invalidEpub("找不到 OPF 文件：\(opfRel)")
        }
        let opfParser = OpfParser()
        let op = XMLParser(data: opfData)
        op.delegate = opfParser
        guard op.parse() else {
            try? fm.removeItem(at: root)
            throw AppError.invalidEpub("OPF 解析失败：\(op.parserError?.localizedDescription ?? "")")
        }

        let opfDir = opfURL.deletingLastPathComponent().path == root.path
            ? ""
            : String(opfURL.deletingLastPathComponent().path.dropFirst(root.path.count + 1))

        // 4. spine → 章节列表
        var chapters: [String] = []
        for idref in opfParser.spine {
            guard let item = opfParser.items[idref],
                  item.mediaType.contains("xhtml") else { continue }
            chapters.append(decodeHref(item.href))
        }
        guard !chapters.isEmpty else {
            try? fm.removeItem(at: root)
            throw AppError.invalidEpub("spine 中没有可读章节")
        }

        // 5. 封面
        var coverHref: String? = nil
        if let item = opfParser.items.values.first(where: { $0.properties.contains("cover-image") }) {
            coverHref = (opfDir.isEmpty ? "" : opfDir + "/") + decodeHref(item.href)
        } else if let cid = opfParser.coverMetaId, let item = opfParser.items[cid] {
            coverHref = (opfDir.isEmpty ? "" : opfDir + "/") + decodeHref(item.href)
        }

        let title = opfParser.title ?? sourceURL.deletingPathExtension().lastPathComponent
        let author = opfParser.author ?? "未知作者"
        let book = Book(
            id: id,
            title: title,
            author: author,
            coverHref: coverHref,
            opfDir: opfDir,
            chapters: chapters,
            addedAt: Date(),
            currentChapter: 0,
            contentHash: Book.identityHash(title: title, author: author, chapters: chapters)
        )
        Book.persist(book)
        return book
    }

    @discardableResult
    static func runProcess(_ path: String, _ args: [String], cwd: URL? = nil) throws -> String {
        let p = Process()
        p.executableURL = URL(fileURLWithPath: path)
        p.arguments = args
        if let cwd { p.currentDirectoryURL = cwd }
        let pipe = Pipe()
        p.standardOutput = pipe
        p.standardError = pipe
        try p.run()
        p.waitUntilExit()
        let data = pipe.fileHandleForReading.readDataToEndOfFile()
        let out = String(data: data, encoding: .utf8) ?? ""
        guard p.terminationStatus == 0 else {
            throw AppError.parse("命令 \(path) 退出码 \(p.terminationStatus)：\(out)")
        }
        return out
    }
}

// MARK: - container.xml 解析

final class ContainerParser: NSObject, XMLParserDelegate {
    var opfPath: String?

    func parser(_ parser: XMLParser,
                didStartElement elementName: String,
                namespaceURI: String?,
                qualifiedName qName: String?,
                attributes attributeDict: [String: String] = [:]) {
        if elementName == "rootfile", let path = attributeDict["full-path"] {
            opfPath = path
        }
    }
}

// MARK: - OPF 解析

final class OpfParser: NSObject, XMLParserDelegate {
    var items: [String: ManifestItem] = [:]
    var spine: [String] = []
    var title: String?
    var author: String?
    var coverMetaId: String?

    private var textBuffer = ""
    private var titleActive = false
    private var authorActive = false

    func parser(_ parser: XMLParser,
                didStartElement elementName: String,
                namespaceURI: String?,
                qualifiedName qName: String?,
                attributes attributeDict: [String: String] = [:]) {
        switch elementName {
        case "item":
            if let id = attributeDict["id"] {
                items[id] = ManifestItem(
                    id: id,
                    href: attributeDict["href"] ?? "",
                    mediaType: attributeDict["media-type"] ?? "",
                    properties: attributeDict["properties"] ?? ""
                )
            }
        case "itemref":
            if let idref = attributeDict["idref"] {
                spine.append(idref)
            }
        case "meta":
            if attributeDict["name"] == "cover" {
                coverMetaId = attributeDict["content"]
            }
        case "title", "dc:title":
            textBuffer = ""
            titleActive = true
        case "creator", "dc:creator":
            textBuffer = ""
            authorActive = true
        default:
            break
        }
    }

    func parser(_ parser: XMLParser, foundCharacters string: String) {
        textBuffer += string
    }

    func parser(_ parser: XMLParser,
                didEndElement elementName: String,
                namespaceURI: String?,
                qualifiedName qName: String?) {
        switch elementName {
        case "title", "dc:title":
            let t = textBuffer.trimmingCharacters(in: .whitespacesAndNewlines)
            if title == nil, !t.isEmpty { title = t }
            titleActive = false
        case "creator", "dc:creator":
            let a = textBuffer.trimmingCharacters(in: .whitespacesAndNewlines)
            if author == nil, !a.isEmpty { author = a }
            authorActive = false
        default:
            break
        }
    }
}
