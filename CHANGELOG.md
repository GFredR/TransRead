# Changelog

## next/ 阶段4B：导入/导出命令与 UI（2027-01-02，Swift 版仍 0.7.6）

- `tr-app` 新增 `import_export` 模块：`import_book`（先从 EPUB 解析元数据与书目指纹，指纹与书架已有书一致时**不解包**直接返回已有书——与 Swift「解包后删副本」行为等价但省一次大文件解包；否则解包到书库新目录并原子写 `book.json`，字段与 Swift 一致）、`export_book`（复用 `tr_epub::export_book` 注入译文打包，`.original` 按双语处理）。
- `tr-desktop` 引入 `tauri-plugin-dialog`（capabilities 加 `dialog:default`）；新增 `import_book` / `export_book` 两个命令（`spawn_blocking`），`invoke_handler!` 共 23 命令。
- `next/ui`：书架头部加「导入」按钮（选文件 → 导入 → 刷新书架 → 打开；重复导入提示「已在书架中」），阅读器工具栏加「导出」按钮（保存对话框默认名《书名》-双语|译文.epub，按当前显示模式导出，成功提示文件名）。
- 测试：`tr-app/tests/import_export.rs` 全链路 2 项——手工搭最小解包书 → `tr_epub::export_book` 打成外部 EPUB → 导入（书架 1 本、book.json 含 `currentChapter:0`/`contentHash`）→ 同文件再导命中防重复 → 写译文缓存后导出 → `validate_export` + 解回验证双语注入（译文+原文都在，未翻译段原样）→ `original` 模式按双语导出 → 错误路径。
- 全 workspace `cargo test` 131 项全绿、clippy 零警告、`node --check ui/app.js` 通过。
- 仍待做：iframe 内交互（翻页/选区/批注/书签/翻译面板）真机逐项点测；阶段 5 双端比对。

## next/ 阶段4A：正式阅读器前端（trbook 协议 + 阅读状态命令层 + 书架/阅读器 UI）（2027-01-01，Swift 版仍 0.7.6）

- `tr-epub` 新增 `view` 模块（逐逻辑移植 Swift `HtmlTool` 阅读器部分）：资源路径改写（`img`/svg `<image>`/`link` → `../raw/<书根相对路径>`）、正文内链改写（`<a href>` → `transread://chapter/<idx>[#anchor]`，缺章 `transread://missing`）、译文注入 + `data-pidx` 段落锚点、阅读 CSS（字号/分页多列/双语 `.tr-zh`/深色主题/`mark.tr-hl` 批注）、分页/链接/批注/宿主消息四段 JS 桥；JS 上报由 WKWebView 专属通道改为 `window.parent.postMessage({source:'transread', ...})`，新增 `HOST_SCRIPT` 接收 `{source:'transread-host', cmd}`（page / clearSelection / applyHighlights / clearHighlights / scrollIntoView / scrollToMark）。`tr-epub` 8 项新测试。
- `tr-app` 新增 `reader` 模块：`render_chapter_view`（按视图 URL 直接渲染任意章）、`set_current_chapter`（写 `book.json`，保留其余字段）、`record_book_pages`（写 `page-ledger.json`，layoutKey 与 Swift 一致）、书签读写（`bookmarks.json`：`kind: auto|manual`、auto id 固定 `"auto"`、manual note 默认「第 n 章 · 第 p 页」）、批注增删改（`annotations.json`，camelCase，色值校验）。全部原子写盘，6 项新测试只碰临时目录。
- `tr-desktop` 新增自定义协议 `trbook://`（Windows 为 `http://trbook.localhost`）：`/book/<id>/view/<n>` 走 `render_chapter_view` 并内联渲染；`/book/<id>/raw/<...>` 读书内静态资源（百分号解码 + 拒绝 `..` 与含分隔符段 + canonicalize 前缀校验防穿越 + MIME 表）；`parse_route` / `parse_view_opts` / `valid_book_id` 等 6 项单元测试。
- `tr-desktop` 新增 11 个 `#[tauri::command]`：`app_info`、`set_current_chapter`、`record_book_pages`、`get_bookmarks` / `add_bookmark` / `delete_bookmark`、`get_annotations` / `add_annotation` / `update_annotation_note` / `set_annotation_color` / `delete_annotation`；`invoke_handler!` 共 21 命令；窗口标题改「译阅 TransRead」。
- `next/ui` 重写为正式前端（零 npm 依赖）：书架（封面走 `trbook://`、译文进度、读到 n/total 徽标）+ 阅读器（iframe 加载视图 + 左右边缘翻页 + 页脚页码/全书页数/进度条 + 原文·双语·译文三态 + 字号 ± + 单双页 + 主题三态 + 目录/书签/批注/翻译四个侧栏 + 选中文字划线与笔记 + 键盘翻页），偏好存 `localStorage`，恢复优先级与 Swift 版一致（正文内链 > 书签锚点 > 布局切换锚点 > 自动书签 > 页码兜底）。
- 验证：全 workspace `cargo test` 129 项全绿、`clippy --workspace --all-targets` 零警告、`node --check ui/app.js` 通过；真机 `tr-desktop` 冒烟确认书架 4 本书与真实封面经 `trbook://` 正常加载；对真实书库副本（`c41bc039`，37 章）只读渲染 20 章，双语模式 19 章带译文注入（含 417 段章）、原文模式 0 段译文，资源路径零残留相对引用，JS 桥均注入。
- 尚未做：导入/导出 UI 与对应命令未暴露到 `tr-desktop`；iframe 内交互（翻页/选区/批注）未在真实窗口逐项点测。

## next/ 阶段3C：真实 HTTP 翻译接入 Tauri 桌面壳（2027-01-01，Swift 版仍 0.7.6）

- `tr-translate` 新增 `ReqwestTransport`（`reqwest::blocking` 实现 `Transport`：POST + JSON、可选 Bearer、15s 连接 / 120s 整请求超时、原样带回状态码与响应体），新增 `TranslateError::Network`；用本地 `TcpListener` 验证请求头/响应/429/空 Key/连接拒绝。
- `tr-app` 新增 `settings` 模块：配置写 `<应用支持目录>/translation-config.json`（camelCase、不含 Key），API Key 写 `<应用支持目录>/glm-api-key`（0600，**与 Swift 版 SecretStore 共用同一文件**）；`TRANSREAD_APP_SUPPORT` 可覆盖目录。
- `tr-app` `translate` 模块补齐命令层：`TranslateRegistry`（单任务串行占位 + 取消令牌，结束/Drop 自动释放）、`prepare_translation` 预检（书存在 / endpoint / Key / 无并发）、`execute_translation` 真实 HTTP 执行、`progress_to_dto` 文案对齐 Swift；`CommandError` 新增 `Busy`。
- `tr-desktop` 新增 5 个命令：`get_translation_config` / `save_translation_config` / `test_connection`（`spawn_blocking`）/ `translate_book`（同步预检后后台线程执行，发 `translate://progress` 事件）/ `cancel_translation`；`next/ui` 增加翻译设置、连通性测试、翻译本章/全书、取消与进度条的最小验证面板。
- 端到端测试：本地 HTTP mock 跑完整翻译链路，断言 12 位哈希缓存落盘、旧 24 位缓存不重译、失败不写缓存；全 workspace 测试全绿、clippy 零警告。

## Swift 版修复：正文内链点击不再裸跳导航（2027-01-01）

- 正文里的章节内链/跨章链接原先交给 WKWebView 默认导航，点一下会跳到裸 XHTML 页或整页替换阅读器。
- `HtmlTool.rewriteInternalLinks` 把 `<a href>` 内链改写为 `transread://chapter/<idx>[#anchor]`（外链与同文档 `#xxx` 原样保留、路径解析失败记 `transread://missing`）；注入脚本捕获点击后上报 `link` / `external`，不再裸跳。
- `ReaderView` 新增 `WKNavigationDelegate`（只放行本地 file / about:blank，外链交系统浏览器，其余取消）与 `pendingLinkJump`（跨章后按 `gotoElement` 定位到目标段锚点，同章直接跳转）；恢复优先级：正文链接 > 书签 > 布局切换锚点 > 自动书签 > 页码兜底。
- 实测：`SelfTest` 新增 3.8 链接改写断言、`PageTest` 新增正文内链点击与 `gotoElement` 锚点定位实测，全 PASS；真实书库 11 本书无残留。
- `project.yml` 补 `MARKETING_VERSION` / `CURRENT_PROJECT_VERSION`（此前未声明，生成工程无版本号字段）。

## Swift 版修复：点标题最左缘仍触发跨章跳转（2026-12-20）

- WebKit 实测坐实上次 88px 修复的残留边界 bug：标题 h1 左边界正好 88px，判定 `clientX <= 88`（含等号）导致点标题最左一像素仍 `prev()` → 章首跨章跳转。
- 修复：边缘翻页改为「只有点击落在正文容器 `#tr-col` 空白边距上才翻页」，点到 h1/p/img 等正文元素一律不翻；`edge` 保持 88px 覆盖整段留白。实测 x=88~200 标题区零触发、x=80/1100 边距翻页正常。

## Swift 版修复：标题/正文左侧点击误触发翻页（2026-12-18）

- 边缘点击翻页判定由「左右 15% 视口宽」改为「正文两侧 88px 空白边距内」，并排除链接/交互元素；解决窗口稍宽时点章节标题或正文左侧被误判为点左边缘、进而 `prev()` 触发跨章跳转的问题。

## next/ 阶段3B：Tauri 桌面壳 + IPC 验证页（2026-12-18，Swift 版仍 0.7.6）

- 新增 `next/tr-desktop`：正式引入 tauri 2 / tauri-build 2 依赖，`tauri.conf.json`（窗口 1180×780、`withGlobalTauri`、`frontendDist: ../ui`）、`capabilities/default.json`、复用 Swift 版 App 图标（icon.icns）。
- 5 个命令套上 `#[tauri::command]`（list_books / open_book / get_book_pages / get_translations / get_chapter_html），包装层只做参数接收与错误转 String，业务逻辑仍在 `tr-app`；`ipc_*` 纯函数可脱离 Tauri 运行时测试。
- `AppState::resolve_default()`：`TRANSREAD_LIBRARY` 环境变量优先，其次 macOS/Windows/Linux 平台默认路径；macOS 直接复用 Swift 版书库。
- 新增 `next/ui` 最小 IPC 验证页（零 npm 依赖）：暗色书架 + 点书展示四个命令返回；明确是阶段 3B 冒烟页，不是阶段 4 成品 UI。
- `tr-app` 仍不依赖 tauri，全 workspace `cargo test` 全绿、clippy 零警告。

## next/ 阶段2–3 + 兼容性修复（2026-12-17，Swift 版仍 0.7.6）

- 新增 `next/tr-translate`：翻译引擎（OpenAI 兼容协议 + 可注入 Transport、容错编号解析、分批 8 段/3500 字、4 次退避重试、429 智谱降级、断点续翻、多书串行队列）；缓存判定走 `hash_matches` 兼容 24 位旧缓存。
- 新增 `next/tr-app`：Tauri 命令层纯逻辑内核（列书去重 + 开书 + 翻页页数账本 + 取译文 + 章节 HTML），不引入 tauri 依赖、不做前端。
- **修复指纹位数不一致导致去重/防重复导入失效**：旧书库 `contentHash` 为 SHA256 前 24 位，当前写入为 12 位，直接字符串比较会把同一本书当成两本。Swift `Book.effectiveContentHash` 与 Rust `effective_content_hash` 统一归一化为前 12 位；SelfTest 新增 24 位兼容回归。
- 命令层修复：`find_book` 遇到被去重隐藏的副本 id 时映射到保留副本（不再返回空壳）；`book_id` 增加字符集校验防路径穿越；`book_pages` 空 href 不再污染页数桶；`open_book` 译文只读一次。
- 去除非测试代码中的 `unwrap()`（`reply.rs`、`exporter.rs`）；全 workspace clippy 零警告；`cargo test` 78 项全绿。

## next/ 阶段1：tr-epub 迁移准备（2026-12-14，Swift 版仍 0.7.6）

- 新增 `next/tr-epub` crate：EPUB 解析（zip + quick-xml）、段落提取与译文注入（regex）、导出打包（mimetype 首个条目 STORED）。
- Swift 基线逐字段比对：3 本真实 EPUB 的 title / author / opfDir / chapters / contentHash 与 book.json 完全一致。
- 真实书库端到端：36 章译文注入、77 条目 / 31 图片导出、译文缓存 6502 段 hash 兼容匹配。
- **发现并修正历史哈希坑**：现有书库全部是 SHA256 前 24 位，当前 Swift 源码 `HashTool.hash` 是前 12 位；`TranslateEngine` 用 12 位比对 24 位会判定原文已变。Rust 侧新增 `hash_24` / `hash_matches` / `identity_hash_24` / `identity_hash_matches` 兼容函数。
- `cargo test` 28/28 全绿、零警告。代码入库，方案文档 `docs/MIGRATION-PLAN.md` 更新（不入库）。

## 0.7.6 (2026-12-04)

### 修复：章节扉页图遮挡标题文字

- 原书印刷排版技巧：每章开头的 `figure.opener` 插图用 `margin-top: -3em` 上拉，压到章节标题行上（印刷品里是设计好的图文组合）。
- 重排阅读器里该负边距会把标题文字盖住（如「开始之旅」被螃蟹图遮住开头）。
- 阅读器 CSS 取消 opener 图的负上边距，图排在标题下方；PageTest 新增注入断言。两本书 SelfTest 14/14、PageTest 17/17 全 PASS。

## 0.7.5 (2026-12-02)

### 修复：深色主题下表格斑马纹与提示框文字洗白

- 用户看到的不是图片：分别是原书 `<table class="Basic-Table">` 的浅灰斑马纹行（`#d1d3d4`）和 `<aside class="box">` 提示框（`#e6e7e8`）。
- 深色主题此前只强制了文字浅色，没有覆盖这些原书浅色背景，导致「浅底 + 浅字」几乎不可读。
- 现在深色主题统一改成深底浅字：表格奇数行 `#26262A`、提示框 `#2A2A2E`、边框 `#48484A`、正文 `#D6D6D6`；译文 `.tr-zh` 仍保留蓝色。
- PageTest 新增计算样式回归：奇数行背景、提示框背景/文字颜色。两本书 SelfTest 14/14、PageTest 17/17 全 PASS。

## 0.7.4 (2026-12-02)

### 修复：双页从第 2 屏起左边裁字、右边露下一列

- 真正根因是**双页列步进不等于半屏**：`列宽 + gap` 之前是 `50vw - 44px`，两列只前进 `100vw - 88px`。第 1 屏看起来正常；从第 2 屏起，列首序列逐渐提前，左侧被裁 88px，右侧同时露出下一列。
- 推导出正确约束：`2 × (列宽 + gap) = 视口宽`，且两列 + 中间 gap 要落在左右 padding 内。取 `gap = 176px`、`列宽 = 50vw - 176px`。列首变为 `88 / 50vw+88 / 100vw+88...`，每一屏都正好是完整左右两页。
- `applyColumns()` 改按同一布局宽度写入 `--tr-col-w` / `--tr-col-gap`。
- PageTest 回归升级：不再只检查列宽，而是检查 `列宽 + gap == 半屏`。1200px 视口实测 `424 + 176 = 600`。两本书 SelfTest 14/14、PageTest 17/17 全 PASS。

## 0.7.3 (2026-12-02)

### 修复：双页右侧持续露出一小条下一列

- 根因收敛为「三个宽度来源不一致」：CSS 列宽用 `vw` 推断，JS 步长用 `window.innerWidth`，真实阅读器又可能被 WebView 捏合放大影响。只要差几十像素，滚动就不能精确落在列首，右侧就会多显示一部分。
- 改法：
  - 分页步长改用 `documentElement.clientWidth`（布局视口）。
  - 双页/单页列宽和 gap 改为 JS 按同一个 `clientWidth` 写入 CSS 变量 `--tr-col-w` / `--tr-col-gap`，列宽、gap、翻页步长来自同一来源。
  - 禁用 `WKWebView.allowsMagnification` 并重置 magnification；捏合缩放会和 CSS 横向分页冲突，字号请用工具栏 A+/A-。
- 回归：两本书 SelfTest 14/14、PageTest 17/17 全 PASS；双页几何在 1200px 下列宽 468px、估算列数 2；缩放到 900px 仍停在第 4 页。

## 0.7.2 (2026-12-02)

### 修复：窗口缩放后文字偏移 / 双页多露出一列

- 根因：resize 时 `innerWidth` 已变，旧代码仍拿旧 `scrollLeft` 除以新宽度算页码，得到非整数页；页面没吸附到页首，所以双页模式右侧会多露出半列/第三列，正文看起来整体偏移。侧栏/分栏宽度变化时 WebView 自身尺寸会变，但不一定派发 `window.resize`，同样会触发这个问题。
- 改法：分页 JS 用 `rememberedPage` 记住**页序号**（布局无关），resize 后 60ms 用新视口宽度重新吸附到该页页首；翻页 `next/prev` 统一走 `goto`，避免像素偏移与页序号脱节；另用 `ResizeObserver` 观察 WebView 文档尺寸变化，覆盖侧栏拖动等不派发 window resize 的情况。离屏 WKWebView 不触发 `requestAnimationFrame`，所以吸附改用 `setTimeout`。
- 回归：单页与双页各新增「停在第 N 页 → 窗口从 1200 缩到 900 → 仍停在第 N 页」断言。两本书 SelfTest 14/14、PageTest 17/17 全 PASS。

## 0.7.1 (2026-12-02)

### 修复：双页排版错列 + 无法切回单页

- **双页列宽算错（截图里左大块 + 右侧被截断的半页）**：`#tr-col` 左右各 88px padding、列间距 88px，双页每列宽度应为 `(100vw - 176 - 88) / 2 = 50vw - 132px`。原写法 `50vw - 88px` 让两列所需宽度达到 `100vw - 88px`，超过内容区 `100vw - 176px`，浏览器只排一列，视觉上单/双页几乎没差别。
- **切换链路收敛**：`pageLayout` 原来在 `ContentView` 与 `ReaderView` 各用一份 `@AppStorage`，现在由 `ContentView` 单一持有并以 `Binding` 传给阅读器；工具栏改为带文字的「单页 / 双页」菜单，不再依赖用户猜图标。
- **切换保持阅读位置**：单页第 N 页 ≠ 双页第 N 屏，切换时不再用旧页码恢复，改用当前页首段锚点（`pageController.currentAnchor`）在新布局定位。
- **回归测试**：PageTest 用真实 WKWebView 校验 1200px 视口下双页列宽 468px、一屏恰好 2 列、翻页步长仍 1200px；同时校验单页一屏 1 列。两本书 SelfTest 14/14、PageTest 15/15 全 PASS。

## 0.7.0 (2026-12-01)

### 全书总页数 + 单双页切换 + 页级书签

三个延续性体验问题一并解决，数据格式按跨端 schema 设计（为后续 Rust+Tauri 版复用）：

- **全书总页数**：此前页脚只有「本章 a/b 页」，全书页数从未汇总。新增 `Reader/PageLedger.swift`，按「布局指纹（字号｜单双页｜显示模式）」分桶缓存每章页数，`<书>/.transread/page-ledger.json`（schema v1）。已读章用精确页数、未读章按已读均值估算，页脚显示「全书约 N 页」。窗口尺寸变化不影响指纹（实时上报覆盖）。
- **单页/双页切换**：CSS 分栏在双页模式下把列宽减半（`calc(50vw - 88px)`）、gap 减半，列步进 50vw → 一屏两列；翻页步长 `step()` 恒为 100vw（单页翻一列、双页翻两列），JS 无需分支，页码边界自动对齐。窄窗口（<760px）用媒体查询自动回退单页。工具栏书签形图标一键切换，持久化 `@AppStorage("pageLayout")`。（列宽公式与切换入口已在 0.7.1 修正）
- **页级自动书签**：此前只能恢复到章，无页级自动书签。稳定锚点 = **章节 href + 段序号 + 段落文本哈希**（页码只是展示快照，字号/布局变化时不可靠）。
  - `HtmlTool` 渲染时给每个段落注入 `data-pidx`，分页 JS 新增 `anchor()`（上报当前页首段）与 `gotoAnchor(idx)`（跳到段所在页首），加载时优先按锚点恢复、页码仅兜底。
  - 新增 `Core/Bookmarks.swift`（schema v1），JSON 字段用 snake_case（`chapter_href`/`paragraph_index`/`paragraph_hash`/`created_at`），Swift Codable 与 Rust serde 均可直接解析。自动书签节流写盘（同章同段不重复 IO），手动书签工具栏添加 + 列表面板（跳转/删除）。
  - 恢复优先级：用户点击的书签 > 自动书签 > 页码兜底。

验证：Release 构建 0 错误 0 警告；SelfTest 14 项、PageTest 14 项全 PASS（两本书）。新增回归：页数账本计算、书签锚点注入 + JSON roundtrip + 稳定哈希、双页几何（列宽 512/视口 1200、一次翻两列）、锚点往返（目标段 40 → 恢复后 40）。

## 0.6.0 (2026-12-01)

### UI 打磨与 App 图标
- **App 图标（此前完全没有）**：`tools/make_icon.swift` 用 AppKit 离屏矢量绘制（零第三方依赖），一本打开的书 + `A⇄文` 翻译徽章；生成 indigo/ocean/coral 三款配色候选（`tools/iconset.preview/`），默认 indigo 与 App 主题一致
  - 全尺寸 `.iconset`（16/32/64/128/256/512/1024）经 `iconutil` 打包为 `Resources/AppIcon.icns`（495 KB）
  - **图标接入两次修正（治本）**：先试散装 icns + `PlistBuddy` 写 `CFBundleIconFile`——只对我脚本打包的副本生效，Xcode 直接 Run 的 DerivedData 副本仍无图标（用户 Dock 里跑的正是这个旧副本，所以「重启 Dock 仍不显示」）。最终改标准 `Resources/Assets.xcassets/AppIcon.appiconset` + `ASSETCATALOG_COMPILER_APPICON_NAME: AppIcon`，Xcode 直接 Run 与脚本打包都自动带 `CFBundleIconFile: AppIcon`，去掉 `make_app.sh` 里的 plist hack
- **侧栏改造**：去掉点了没反应的假「全部书籍」条目 → 书库概览（图标 + 本数）+ 真实可点的「最近阅读」（最多 8 本）
- **空状态重做**：原生形状绘制的三本错落书堆插画 + 书架隔板（跟随系统色），替代孤零零一个 SF Symbol
- **封面卡片**：标题字号 12→13/semibold、作者空值显示「未知作者」、加书脊高光与白色描边、读过书显示「读到 X/Y 章」角标
- **阅读器页脚**：纯文字页码改为毛玻璃胶囊 + 本章进度条 + 页码/章节位置，颜色随阅读主题
- **工具栏**：阅读态新增主题快捷切换（跟随/浅色/深色），`ReadingTheme` 新增 `icon` 属性
### 修复：只显示中文译文时放大字号整体偏移一页
- 根因：`savePage` 存的是 1-based 页码（`currentPage`），但分页 JS 的 `goto(initialPage)` 把它当 0-based 索引——放大字号触发 reload 后恢复页码时整体偏移一页，翻一下页又「好了」。此前只在双语模式观察到并做过图片/字体加载吸附，未覆盖此 off-by-one
- 修复：`goto(initialPage - 1)`；PageTest 新增「译文模式页码恢复」回归（`initialPage=3` → `current()==3`，修复前会是 4）
### 修复：书架出现重复书籍（且不动已翻译缓存）
- 现象：书架里「The Rust Programming Language」「金剛般若波羅蜜經」各出现两本
- 根因两条：① 旧版 SelfTest/PageTest 用 `trashItem` 清理测试书副本，`try?` 静默失败时测试书残留书架；② 历史存量重复没有显示层去重
- 修复：
  - SelfTest/PageTest 改用 `removeItem` 为主、`trashItem` 兜底，并验证副本确实消失，失败显式报错——测试书再也不会污染书架
  - 新增 `LibraryDeduplicator`：加载书架时按书目指纹分组，同指纹只显示「数据最全」的一本（译文段数 > 批注数 > 阅读进度）
  - **关键：只做显示层去重，绝不删除/修改任何副本目录**——重复副本及其译文/批注缓存原封不动留在磁盘，已翻译数据零风险。当前选中项若指向被隐藏副本，自动切到保留本
- 验证：去重后 11 个目录仍在、6248 + 254 段译文完好无损；书架显示 4 本（无同指纹重复）；SelfTest 12 项、PageTest 10 项全 PASS
### 修复：部分段落始终没被翻译（连续整段漏译）
- 用户实测：Rust 书第 11 章有连续 5 段（含 h3 标题与 4 段正文）在「中文译文」模式下仍是英文，前后段落正常。全书盘点共 5 章 10 段漏译
- 根因三层：① `parseNumberedReply` 只认严格 `数字|译文`，模型改用 `1.` `2、` `3：` 等分隔符或把译文拆成多行时，整段被解析丢弃；② 重试 4 次发的是**完全相同的批次**，模型重复同一处格式错乱；③ 最终把「部分结果」直接落盘，缺失段永久留在译文文件
- 修复：
  - 解析层兼容半/全角竖线与点号/顿号/冒号等分隔符、跨行续行、` ``` ` 代码围栏、忽略模型自造的越界编号，并过滤「以下是翻译」等说明行，防止污染译文
  - 重试层改为**只补译缺失段**（`pending = batch.filter { best[$0.index] == nil }`），打破对同一内容重复犯错
  - 落盘层拒绝空译文，仍有缺段时明确计入失败并提示「已保存其余译文，稍后重试会自动补齐」
- SelfTest 新增「译文解析容错」回归（5/5）；全书 PageTest 10 项、SelfTest 11 项全 PASS
### 修复：深色主题下部分正文呈黑字、几乎看不清
- 根因：书源 CSS 给正文设了自身颜色（如 `p.normal{color:black}`），而深色覆盖只设在 `body` 上是**继承色**，会被子元素自身声明盖掉；标题/链接等因单独设色所以正常，只有正文段落中招
- 修复：`HtmlTool.injectAssets` 的深色覆盖追加逐元素强制浅色（`#tr-col p/li/div/span:not(.tr-zh)/em/strong/td/th/blockquote`），并对自带浅色背景的提示框（`div[class*=note|important|caution|aihelper]`）设例外保留深字；`.tr-zh` 译文蓝不受影响
- PageTest 新增第 3 组颜色断言：正文 `rgb(214,214,214)` / NOTE 框 `rgb(30,30,32)` / 译文 `rgb(121,184,255)`，两本书（LangChain 含 NOTE 框、Rust 无）均全 PASS
- 保留全部既有交互（翻页按钮、目录、批注、导出等），未改动功能逻辑
- 验证：Release 构建 0 错误 0 警告、SelfTest 10 项全 PASS、PageTest 10 项全 PASS、icns 反向解包 10 个尺寸完整

## 0.5.3 (2026-11-30)

### 第二轮体检：多语言段落过滤与构建链隐患
- **修复纯中文/日文/俄文段落完全无法翻译**：`HtmlTool.paragraphs` 的过滤条件多加了 `isASCII`，导致不含 ASCII 字符的整段被丢弃（金刚经 74 段实测 64 段被过滤，整本书翻不了）——这也是「多语言互译」定位下的实质 bug；`isLetter` 已足以排除纯数字页码与纯标点，`isASCII` 移除
- 自检新增第 11 项「多语言段落」回归检查：纯中文/中英混排保留、纯数字与纯符号过滤
- **发现构建链隐患**：本次会话 shell 的 PATH 不含 `/usr/local/bin`，`xcodegen` 找不到使 `make_app.sh` 在 `set -e` 下静默退出；此前用管道 `grep` 过滤输出时吞掉了退出码，误判构建成功（二进制停留旧版）。构建验证改为捕获完整退出码并核对二进制时间戳
- 验证：Release 构建 0 错误、自检 10 项全 PASS（含新增加的多语言段落回归项）、分页实测 6 项全 PASS；真书全章节 617 个资源引用零失效；自检产物无残留；App 已重启

## 0.5.2 (2026-11-29)

### 全面体检：CSS 失效与队列竞态修复
- **修复 CSS 样式表全部加载失败**（此前自检和测试都没覆盖到）：章节里 `<link href="../styles/stylesheet.css">` 与图片同一根因——从渲染视图 `.transread/` 解析落到书外，书库 3 本书（Rust/AI Swift/金刚经）的 CSS 全丢，导致字体、排版、背景图失效。路径改写扩展覆盖 `<link>` 的 href（单双引号）
- **修复扁平 EPUB 结构图片失效**：章节就在书根时 `baseDir` 为空，此前直接跳过改写导致图片挂；现在空 baseDir 同样补 `../` 前缀
- **修复翻译队列重复入队 bug**：`enqueue` 的重复判断 `if let current = …, A || B` 中短路作用域导致 `currentJob` 为 nil 时队列内重复项不被检查，改为显式取 Optional 再判断
- **修复取消后立刻重翻卡死**：旧 Task 的 defer 会把新任务的 `isRunning` 清掉导致 pump 不启动；引入 generation 代数机制，取消时同步清状态，旧 defer 不再覆盖新任务；待翻译队列去重逻辑不受影响
- 自检的资源路径项扩展覆盖 CSS link（合成样本 + 真实书 `c41bc039/stylesheet.css` 命中验证），10 项全 PASS；分页实测 6 项全 PASS

## 0.5.1 (2026-11-27)

### 批注与图片修复
- **划线批注**：选中文字浮出操作条，四色划线（黄/绿/蓝/粉）；划线可附加笔记，点击划线随时查看/编辑/删除
- **批注列表**：工具栏「批注」按钮打开全书批注一览，显示划线原文与笔记，点击跳转所在章节
- **批注持久化**：每本书 `<书目录>/.transread/annotations.json`，重开书自动回注（按前后文锚点定位，不怕章节内偏移）
- **修复：书内图片与封面页全部不显示**（根因：章节在 `OEBPS/xhtml/` 下，渲染视图写在书根 `.transread/` 子目录，`../images/x.jpg` 原始相对路径解析后落到书库外被 WKWebView 拒载）——渲染前把 img/SVG image 的相对 src 统一改写为相对渲染视图目录的路径（补 `../` 回书根），远程地址不动
- **修复：放大字号后分页整体偏移**——长单词/URL 允许断行不撑破栏宽、图片限高（`100vh - 120px`）防溢出、图片/字体加载完成后 `scrollLeft` 自动吸附最近页边界
- 自检扩展至 10 项（新增批注持久化+JS 注入、图片路径改写两项）

## 0.5.0 (2026-11-27)

### 后台翻译与任务队列
- **后台运行**：翻译面板新增「后台运行，继续阅读」按钮——关闭面板后翻译不中断，窗口右下角显示常驻进度胶囊（进度条 + 当前状态 + 排队数角标），点击胶囊随时回到翻译面板；面板关闭期间用户可自由阅读、切章、换书
- **翻译任务队列**：翻译引擎由单任务改为队列（`TranslateEngine.enqueue`），可以给多本书排队翻译；队列仍逐本串行执行（免费档接口限流，并行只会放大 429），断点续翻、降级、重试逻辑不变
- **排队入口**：正在翻译 A 书时打开 B 书的翻译面板，会出现「本书加入队列」按钮；重复任务（同书同范围）自动忽略
- **范围入队即固定**：「当前章节」的章节号在入队时取当时的阅读位置，之后继续阅读或切书不影响已入队任务的翻译范围
- 状态文案全部带书名前缀（《书名》…），多本书排队时能分辨当前在翻哪本
- 引擎接口变更：`start(book:scope:)` → `enqueue(book:scope:store:)`、`cancel()` → `cancelAll()`（取消当前任务并清空队列）

## 0.4.0 (2026-11-26)

### 翻译引擎抽象层（开源前置改造 · 第一步）
- **`TranslationEngine` 协议**：界面层与引擎解耦，任何 OpenAI 兼容 chat/completions 服务都可接入
- **`OpenAIClient`（原 GLMClient）**：一套实现覆盖所有预设服务商；GLMConfig 更名 TranslationConfig（UserDefaults 沿用旧 key，已有配置无缝迁移）
- **服务商预设一键填表**：智谱 GLM（免费额度）/ DeepSeek / OpenAI / Ollama（本机，无需 Key）/ 自定义
- **语言方向参数化**：源语言（自动检测 + 10 种语言）、目标语言（10 种语言）设置项，提示词按当次请求语言动态生成——多语言互译就绪
- **实测修复**：自动检测源语言时模型可能保留原文语言输出（法语样例实测复现），提示词显式强化「无论原文是什么语言必须翻译成目标语言」后复测通过
- 降级逻辑（4.7-Flash 过载 → GLM-4-Flash）限定只在智谱官方端点生效，其他服务商不受影响

## 0.3.0 (2026-11-26)

### 书架重设计（对齐苹果图书 App）
- **封面网格书架**：书籍以封面卡片网格展示（封面、书名、作者、悬停浮起效果），替换原侧栏文字列表——书籍多时可浏览性强
- 无封面的书显示渐变占位卡 + 书名首字（图书 App 同款处理）
- 封面图加内存缓存，网格滚动不重复解码
- 启动进书架，点封面打开书阅读；阅读页左上角「返回书架」
- 侧栏改为书库集合视图（全部书籍 + 数量角标）

### 防重复导入
- 导入时计算书目指纹（标题+作者+章节序列），书架已有同一种书时**不再重复导入**，提示并选中已有书籍
- 已存在的重复副本已清理：同种书保留译文缓存最多的一份，其余移入 `~/Library/Application Support/TransRead/.removed-duplicates/`（可恢复，未删除）

### 移除语义明确化
- 右键菜单「移到废纸篓」改为「从书架移除…」+ 确认对话框，明确说明：**只移除 App 书库中的副本与翻译缓存，导入时的原始 EPUB 文件不受影响**
- 新增「在访达中显示」右键项

### 代码分层
- 源码从 13 个文件平铺重组为六个功能域子目录：`App`（入口/全局状态）、`Core`（模型/自检）、`Epub`（解析/导出/HTML）、`Library`（书架/面板）、`Reader`（阅读/分页）、`Translation`（翻译域）
- AGENTS.md 模块划分、README 目录树、ARCHITECTURE 模块依赖图同步更新

## 0.2.3 (2026-11-26)

### 翻译质量
- **API 请求显式设置 max_tokens=4095**：智谱默认输出上限 1024 tokens，一批 8 段译文会被截断导致解析丢行（「有内容没翻译」的隐藏根因之一）
- **返回缺行自动重试补齐**：模型少返回段落时不再当作完成，视为批次失败纳入 4 次退避重试，保留行数最多的部分结果

### 跨章翻页的页码记忆
- 修复切换章节时先重置页码再保存导致的顺序错误：从下一章按 ← 返回时，现在能正确恢复上一章末页位置
- 连续翻页**前进**进入下一章时，从头开始显示，不再错误恢复旧阅读位置（对齐图书 App 行为）

### 界面修正
- 设置面板文案修正：钥匙串表述已过时，更正为「本地权限受控文件（0600，零弹窗）」
- 设置面板点「保存」后显示「已保存 ✓」反馈（此前无任何提示）
- 设置面板初始化从重复读取 4 次配置改为一次

## 0.2.2 (2026-11-25)

### 连续翻页（图书 App 行为）
- **章尾翻入下一章、章首翻回上一章**：封面这类单页章节不再卡住，可一路翻完整本书（工具栏按钮 / 点击边缘 / 方向键均生效）
- **边界判定改为真实滚动位置**（scrollWidth 布局事实），不再依赖页数估算——修复章节刚加载、字体图片未就绪时「点下一页被误判为章尾而跳章」的严重问题；章中翻页有专项回归测试保证永不跳章

### 页码显示
- 底部页码补充全书章节位置：「12 / 63 · 第 3/15 章」（总页数为本章页数；窗口宽度变化时本章页数会自动重算）

### 工程形态
- **由 SwiftPM 命令行工程迁移为标准 Xcode 工程**：`TransRead.xcodeproj`（经 `project.yml` + XcodeGen 生成），删除 Package.swift；构建脚本改用 `xcodebuild`；新增 `--pagetest` 真实 WebView 分页回归测试

### 修复
- 修复同一 view.xhtml 反复重写时 WKWebView 可能命中旧缓存的问题（加载 URL 追加版本参数）
- **彻底移除钥匙串，杜绝「输入本机密码」弹窗**：ad-hoc 签名每次重建后钥匙串 ACL 失效导致反复弹授权框；API Key 改存 `~/Library/Application Support/TransRead/glm-api-key`（权限 0600，仅本用户可读写），零弹窗

### 阅读界面
- 阅读区**左右边缘新增翻页箭头**（半透明常驻提示可点击，悬停高亮放大），点击与页面边缘点击效果一致

## 0.2.1 (2026-11-25)

### 阅读界面（对齐 Mac 自带图书 App）
- 工具栏**移除章节左右跳转按钮**，保留目录菜单（点击弹出完整章节列表）；翻页按钮保留
- 页码从工具栏移至**底部居中显示**「当前页 / 总页数」，颜色随阅读主题适配
- 翻页版式改为图书 App 风格：左右边距加宽至 88px，正文栏更居中

### 翻译覆盖
- **`<li>` 列表项纳入翻译**（此前整章列表全部漏翻）；含块级子元素的列表项跳过避免重复
- 双语译文注入改为标签内 `<span>`（列表内同样合法，导出的 EPUB 结构更规范）

## 0.2.0 (2026-11-25)

### 翻页阅读
- 新增 **翻页模式**（默认）：CSS 分栏排版，左右点击/方向键翻页，工具栏「x/y 页」页码导航；可在菜单「显示 → 阅读方式」切回滚动模式

### 暗黑模式
- 新增 **阅读主题**：跟随系统 / 浅色 / 深色（菜单「显示 → 阅读主题」）；深色下正文、代码块、双语译文块全面适配，App 界面本身为语义色自动适配

### 翻译可靠性
- 重试策略升级：**4 次指数退避（3s/8s/15s/25s）**，429 过载自动降级 4.7-Flash → glm-4-flash
- **单批失败不再中断整本书**：跳过失败批次继续，断点续翻时自动补齐未译段落

### 修复
- 修复启动即崩：`AppCommands` 在 Commands 场景使用 `@EnvironmentObject` 拿不到注入值（SwiftUI 场景间环境不传递），改为显式传入 `AppStore`
- 修复隐藏编译错误：翻译循环内对 `let` 常量做属性变更导致上次构建未真正生效，构建脚本退出码不再被管道吞掉

## 0.1.1 (2026-11-24)

### 规范化改造（依据《iOS 完整项目开发全局规范》+ macOS 章）
- API Key 从 UserDefaults 迁移至 **Keychain**（service `com.gfredr.transread`），旧明文数据自动一次性迁移（规范六.3）
- 消除全部强制解包/强制 try：正则统一走 `HtmlTool.makeRegex`，Link URL 安全构造（规范五.1）
- 新增菜单栏：文件（导入 Cmd+O、导出双语/译文）、显示（模式切换、字号 Cmd±）、翻译（Cmd+Shift+T）；设置迁移至 Settings 场景（Cmd+,）（规范十七章 macOS）
- 全部图标按钮补 `accessibilityLabel`（规范十一）
- 移除 WKWebView KVC 私有属性 hack
- 翻译引擎：GLM-4.7-Flash 免费档过载（429/1305）时自动降级 glm-4-flash 重试；重试间隔 2s→3s
- 新增文档：AGENTS.md（项目规范+偏离清单）、ARCHITECTURE.md（分层技术架构图、模块依赖图、导入/渲染/翻译/导出/密钥五张彩色时序图）、CHANGELOG.md

## 0.1.0 (2026-11-24)

### 首个可用版本
- EPUB 导入（ditto 解包 + container/OPF/spine 解析），书架封面缩略图
- 内置阅读器：WKWebView 原版式渲染（图片/代码/CSS 保留）、章节目录、阅读进度记忆、字号缩放
- GLM 逐段翻译：`编号|译文` 批量协议（≤8 段/3500 字符）、失败重试、0.5s/批限速、SHA256 段落指纹断点续翻
- 三种显示模式：原文 / 双语对照 / 中文译文
- 导出双语或译文 EPUB（mimetype 首条目不压缩，结构/图片/目录保留）
- `--selftest` 命令行全链路自检（解析→提取→注入→导出）
- `make_app.sh` 打包脚本（ad-hoc 签名）
