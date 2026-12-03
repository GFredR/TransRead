import AppKit
import Foundation

// 译阅 TransRead App 图标生成器（零第三方依赖，AppKit 离屏矢量绘制）
// 用法: swift make_icon.swift <输出.png> <配色: indigo|ocean|coral>

let args = CommandLine.arguments
guard args.count >= 3 else {
    FileHandle.standardError.write("usage: make_icon.swift <output.png> <indigo|ocean|coral>\n".data(using: .utf8)!)
    exit(2)
}
let outputPath = args[1]
let scheme = args[2]

struct Palette {
    let bgTop: NSColor
    let bgBottom: NSColor
    let pageTop: NSColor
    let pageBottom: NSColor
    let accentTop: NSColor
    let accentBottom: NSColor
    let line: NSColor
}

func rgb(_ r: CGFloat, _ g: CGFloat, _ b: CGFloat) -> NSColor {
    NSColor(calibratedRed: r / 255, green: g / 255, blue: b / 255, alpha: 1)
}

let palettes: [String: Palette] = [
    "indigo": Palette(
        bgTop: rgb(58, 74, 196), bgBottom: rgb(88, 46, 150),
        pageTop: rgb(255, 255, 255), pageBottom: rgb(232, 236, 250),
        accentTop: rgb(255, 214, 102), accentBottom: rgb(240, 166, 42),
        line: rgb(120, 132, 190)
    ),
    "ocean": Palette(
        bgTop: rgb(22, 150, 165), bgBottom: rgb(18, 82, 150),
        pageTop: rgb(255, 255, 255), pageBottom: rgb(226, 246, 248),
        accentTop: rgb(150, 236, 166), accentBottom: rgb(38, 190, 132),
        line: rgb(90, 160, 176)
    ),
    "coral": Palette(
        bgTop: rgb(238, 118, 92), bgBottom: rgb(176, 52, 118),
        pageTop: rgb(255, 255, 255), pageBottom: rgb(252, 234, 238),
        accentTop: rgb(255, 224, 140), accentBottom: rgb(244, 170, 60),
        line: rgb(198, 130, 140)
    ),
]

guard let p = palettes[scheme] else {
    FileHandle.standardError.write("unknown scheme: \(scheme)\n".data(using: .utf8)!)
    exit(2)
}

let S: CGFloat = 1024
let image = NSImage(size: NSSize(width: S, height: S))
image.lockFocus()

// 圆角矩形背景（macOS squircle 近似）
let inset: CGFloat = 10
let radius: CGFloat = 222
let bgRect = NSRect(x: inset, y: inset, width: S - inset * 2, height: S - inset * 2)
let bgPath = NSBezierPath(roundedRect: bgRect, xRadius: radius, yRadius: radius)
NSGradient(colors: [p.bgTop, p.bgBottom])?.draw(in: bgPath, angle: 270)

// 顶部柔光，增加质感
let gloss = NSBezierPath(roundedRect: NSRect(x: inset, y: S * 0.55, width: S - inset * 2, height: S * 0.45 - inset),
                         xRadius: radius, yRadius: radius)
NSGradient(colors: [NSColor.white.withAlphaComponent(0.12), NSColor.white.withAlphaComponent(0)])?
    .draw(in: gloss, angle: 270)

// —— 打开的书 ——
// 书脊中心 x = 512；书底部 y = 286；书顶部 y = 726
let cx: CGFloat = 512
let spineBottomY: CGFloat = 300
let spineTopY: CGFloat = 700
let outerBottomY: CGFloat = 322
let outerTopY: CGFloat = 660
let leftX: CGFloat = 236
let rightX: CGFloat = 788

// 书的投影
let shadow = NSShadow()
shadow.shadowColor = NSColor.black.withAlphaComponent(0.32)
shadow.shadowBlurRadius = 26
shadow.shadowOffset = NSSize(width: 0, height: -14)
NSGraphicsContext.saveGraphicsState()
shadow.set()

// 左页（略带上扬）
let leftPage = NSBezierPath()
leftPage.move(to: NSPoint(x: cx - 6, y: spineBottomY))
leftPage.line(to: NSPoint(x: leftX, y: outerBottomY))
leftPage.line(to: NSPoint(x: leftX, y: outerTopY))
leftPage.line(to: NSPoint(x: cx - 6, y: spineTopY))
leftPage.close()
NSGradient(colors: [p.pageTop, p.pageBottom])?.draw(in: leftPage, angle: 270)

// 右页
let rightPage = NSBezierPath()
rightPage.move(to: NSPoint(x: cx + 6, y: spineBottomY))
rightPage.line(to: NSPoint(x: rightX, y: outerBottomY))
rightPage.line(to: NSPoint(x: rightX, y: outerTopY))
rightPage.line(to: NSPoint(x: cx + 6, y: spineTopY))
rightPage.close()
NSGradient(colors: [p.pageTop, p.pageBottom])?.draw(in: rightPage, angle: 270)

NSGraphicsContext.restoreGraphicsState()

// 书脊阴影线
let spine = NSBezierPath()
spine.move(to: NSPoint(x: cx, y: spineBottomY + 4))
spine.line(to: NSPoint(x: cx, y: spineTopY - 4))
spine.lineWidth = 5
p.line.withAlphaComponent(0.35).setStroke()
spine.stroke()

// 页面文字线（避开中央徽章）
func drawLines(from x1: CGFloat, to x2: CGFloat) {
    for (i, y) in [610, 566, 522, 478, 434].enumerated() {
        let width = x2 - x1
        let line = NSBezierPath()
        let shorter = (i == 4) ? width * 0.55 : width
        line.move(to: NSPoint(x: x1, y: CGFloat(y)))
        line.line(to: NSPoint(x: x1 + shorter, y: CGFloat(y)))
        line.lineWidth = 9
        line.lineCapStyle = .round
        p.line.withAlphaComponent(i == 4 ? 0.32 : 0.5).setStroke()
        line.stroke()
    }
}
drawLines(from: 292, to: 470)
drawLines(from: 554, to: 732)

// —— 翻译徽章（悬浮在书上方中央）——
let badgeR: CGFloat = 96
let badgeY: CGFloat = 740
let badgeRect = NSRect(x: cx - badgeR, y: badgeY - badgeR, width: badgeR * 2, height: badgeR * 2)
let badge = NSBezierPath(ovalIn: badgeRect)
NSGradient(colors: [p.accentTop, p.accentBottom])?.draw(in: badge, angle: 270)
p.pageTop.withAlphaComponent(0.9).setStroke()
badge.lineWidth = 8
badge.stroke()

// 徽章内文字：A ⇄ 文（翻译符号）
let badgeShadow = NSShadow()
badgeShadow.shadowColor = NSColor.black.withAlphaComponent(0.25)
badgeShadow.shadowBlurRadius = 4
badgeShadow.shadowOffset = NSSize(width: 0, height: -2)
NSGraphicsContext.saveGraphicsState()
badgeShadow.set()
let title = "A⇄文" as NSString
let font = NSFont.boldSystemFont(ofSize: 64)
let attrs: [NSAttributedString.Key: Any] = [
    .font: font,
    .foregroundColor: NSColor.white,
]
let tsize = title.size(withAttributes: attrs)
title.draw(at: NSPoint(x: cx - tsize.width / 2, y: badgeY - tsize.height / 2), withAttributes: attrs)
NSGraphicsContext.restoreGraphicsState()

image.unlockFocus()

guard let tiff = image.tiffRepresentation,
      let rep = NSBitmapImageRep(data: tiff),
      let png = rep.representation(using: .png, properties: [:]) else {
    FileHandle.standardError.write("render failed\n".data(using: .utf8)!)
    exit(3)
}
try png.write(to: URL(fileURLWithPath: outputPath))
print("OK: \(outputPath) [\(scheme)]")
