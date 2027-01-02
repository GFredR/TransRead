# 译阅 TransRead

macOS 原生 EPUB 阅读器 + 翻译器。导入 DRM-free 的 EPUB，保留原版式（图片、代码块、CSS）进行逐段翻译，接入智谱免费模型 GLM-4.7-Flash。

![阅读器双语对照模式](screenshots/reader-bilingual.png)

- 技术：SwiftUI + WKWebView，零第三方依赖（解包用系统 `ditto`，打包用系统 `zip`）
- 系统：macOS 14+

## 功能

- **书架**：导入 EPUB（支持多本），封面网格（书脊高光 + 阅读进度角标）、侧栏「最近阅读」快速进入、右键移到废纸篓
- **阅读器**：章节目录、上/下一章、阅读进度记忆、字号缩放、翻页模式（CSS 分栏 + 页脚进度胶囊 + **本章页码 + 全书总页数** + 章节位置 + 边缘箭头）、**单页/双页摊开文字菜单切换**（窄窗口自动回退单页；切换时按段锚点保持阅读位置）、**页级自动书签 + 手动书签**（稳定锚点：章 + 段序号 + 文本哈希，字号/布局变化后仍能回到原位）、工具栏一键切换浅色/深色/跟随系统主题
- **批注**：选中文字四色划线（黄/绿/蓝/粉），划线可附笔记；批注列表全书一览、点击跳转章节；批注随书持久化，重开自动回注
- **翻译**：当前章节 / 整本书，逐段批量翻译（每批 ≤8 段 ≤3500 字符）
  - **后台翻译**：点「后台运行，继续阅读」后翻译转入后台，右下角常驻进度胶囊随时可点回面板
  - **多本排队**：翻译队列支持多本书排队，逐本串行执行（限流友好）；重复任务自动忽略
  - 代码、命令、API 名、URL、反引号内容不翻译
  - 术语表可自定义（设置里每行一条 `原词=译法`）
  - 译文按段哈希落盘缓存（`<书目录>/.transread/translations.json`），中断后自动断点续翻
- **三种显示**：原文 / 双语对照（译文蓝色左边条）/ 中文译文
- **导出**：双语或译文 EPUB，章节结构、图片、目录（toc.ncx）原样保留

## 使用

1. 注册 [智谱开放平台](https://open.bigmodel.cn/)（需实名），在「API Keys」创建免费 Key
2. App 内点右上角 ⚙️ 设置（或菜单 译阅→设置，Cmd+,），粘贴 Key，「测试连接」确认
3. 导入 EPUB → 点「翻译」（或 Cmd+Shift+T）→ 选范围开始
4. 工具栏切换 原文/双语/译文 模式阅读

默认模型 `glm-4.7-flash`（免费、200K 上下文，免费档高峰期可能过载，App 会自动降级到 `glm-4-flash` 继续翻译）。设置里可换任意 OpenAI 兼容接口（如本地 Ollama）。

**API Key 保存在本地文件** `~/Library/Application Support/TransRead/glm-api-key`（权限 0600，仅本用户可读写）。不使用 macOS 钥匙串——ad-hoc 签名的 App 每次重新打包后钥匙串 ACL 失效，会反复弹出「输入本机密码」授权框；改用受控权限文件后零弹窗。

## App 图标

图标为矢量绘制生成（AppKit 离屏渲染，零第三方依赖）：打开的书 + `A⇄文` 翻译徽章，提供 indigo（默认）/ ocean / coral 三款配色。

- 生成脚本：`tools/make_icon.swift`（`swift make_icon.swift <输出.png> <indigo|ocean|coral>`）
- 候选预览：运行 `tools/make_icon.swift` 可生成 indigo / ocean / coral 三款配色 PNG（预览图不入库）
- 已接入：标准 `Resources/Assets.xcassets/AppIcon.appiconset`（全尺寸 16→1024），Xcode 直接 Run 与脚本打包都会显示图标

## 构建与打包

标准 Xcode 工程：`TransRead.xcodeproj` 由 `project.yml` 经 [XcodeGen](https://github.com/yonaskolb/XcodeGen) 生成，可直接用 Xcode 打开开发。

```zsh
./make_app.sh Release                  # xcodegen generate + xcodebuild → 「译阅 TransRead.app」
```

> 新增/删除源文件后需重新 `xcodegen generate`（或直接跑 make_app.sh，脚本内已包含）。

命令行自检与翻页实测（构建产物二进制）：

```zsh
"./译阅 TransRead.app/Contents/MacOS/TransRead" --selftest /path/to/book.epub   # 解析→提取→注入→导出
"./译阅 TransRead.app/Contents/MacOS/TransRead" --pagetest /path/to/book.epub   # 真实 WebView 分页验证
```

## 已知边界

- **DRM 加密的 EPUB 不支持**（个人购书带 DRM 的无法解析）；本项目书籍均为无 DRM 版本
- `<li>` 列表项已支持翻译（含块级子元素的列表项跳过）；表格内文字暂不翻译（段落提取处理 `<p>`、`<h1-h6>`、`<li>`）；代码块、图片永远不动
- 免费接口有限流，引擎按 0.5s/批 限速，整本书翻译需要时间（翻译在后台进行不影响阅读，可随时取消续翻）
- App 界面未做国际化（个人工具，固定简体中文）

## Rust + Tauri 迁移（进行中）

`next/` 下是用 Rust 重写核心逻辑的准备工程（Swift 版仍是当前稳定版，未改动功能）：

| crate | 职责 | 状态 |
|---|---|---|
| `next/tr-core` | 数据契约（ebook/译文/书签/批注/页账本 schema）、SHA256 哈希兼容（12/24 位）、Apple 日期 | ✅ |
| `next/tr-epub` | EPUB 解析、段落提取与译文注入、导出打包、阅读器视图渲染（资源/内链改写 + CSS/JS 桥） | ✅ |
| `next/tr-translate` | 翻译引擎（OpenAI 兼容协议、真实 HTTP `reqwest` 传输、容错编号解析、分批重试、断点续翻、多书队列） | ✅ |
| `next/tr-app` | 命令层纯逻辑内核（列书/开书/翻页/取译文/章节 HTML/视图渲染；进度·账本·书签·批注；翻译设置/预检/任务注册表/进度 DTO） | ✅ |
| `next/tr-desktop` | Tauri 2 桌面壳：`trbook://` 自定义协议（视图 + 书内资源）+ `#[tauri::command]` 23 个命令（5 只读 + 11 阅读状态 + 2 导入导出 + 5 翻译）+ `translate://progress` 事件 + dialog 插件 + 窗口 + 图标 | 🚧 阶段 4B 阅读器已可运行 |
| `next/ui` | 正式书架 + 阅读器前端（iframe 视图、分页/主题/字号/单双页、目录·书签·批注·翻译侧栏、导入/导出，零 npm 依赖） | 🚧 阶段 4B |

- 兼容铁律：读取旧缓存/旧书库一律走**兼容哈希**（历史数据为 SHA256 前 24 位，新写入 12 位），真实书库 6502 段译文零改动可读
- 译文/书签/批注/账本落盘格式与 Swift 版完全一致，可互读；`trbook://` 协议按 `/book/<id>/raw/...` 供图且做了路径穿越校验
- 翻译设置：`<应用支持目录>/translation-config.json`（不含 Key），API Key 与 Swift 版共用 `<应用支持目录>/glm-api-key`（0600）；可用 `TRANSREAD_APP_SUPPORT` 覆盖目录
- 启动壳：`cd next && cargo run -p tr-desktop`（想指定书库用 `TRANSREAD_LIBRARY=/path/to/Library`，设置目录用 `TRANSREAD_APP_SUPPORT=/path/to/TransRead`）
- 尚未完成：iframe 内交互的真机逐项点测（翻页/划线/批注/书签/翻译面板）、阶段 5 双端比对
- 测试：`cd next && cargo test`（依赖本机真实书库的用例缺书自动跳过）

## 文档

- `AGENTS.md` — 项目开发规范（派生自全局 iOS 规范 + 偏离清单）
- `ARCHITECTURE.md` — 分层技术架构图、模块依赖图、五张核心时序图（导入/渲染/翻译/导出/密钥）、设计决策与并发模型
- `CHANGELOG.md` — 版本记录

## 支持

如果这个项目对你有帮助，欢迎微信打赏一杯咖啡。二维码已加 `GFredR` 水印防替换。

<img src="screenshots/wechat-pay-qr.jpg" alt="微信打赏收款码" width="260">

## 目录

```
Sources/TransRead/
├── App/                入口与全局状态（TransReadApp + AppStore）
├── Core/               模型与基础（Models + Annotations 批注 + Bookmarks 页级书签 + SelfTest 自检）
├── Epub/               文档解析域（EpubParser / EpubExporter / HtmlTool）
├── Library/            书架与面板（封面网格书架 + 翻译/设置面板）
├── Reader/             阅读域（ReaderView + 分页控制器 + PageLedger 全书页数 + 批注/书签面板 + 分页实测）
└── Translation/        翻译域（GLMClient / TranslateEngine / TranslationStore / SecretStore）
```
