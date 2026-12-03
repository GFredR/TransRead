# TransRead（译阅）项目开发规范（AI 协作版）

> 本规范派生自《iOS 完整项目开发全局规范（AI 协作版）》，按本项目实际情况做显式偏离声明。
> 与全局规范冲突时，**以本文为准**；未提及的条目沿用全局规范。

## 【基础定位】
- 适用场景：macOS 原生应用（SwiftUI），非 iOS 项目
- 最低系统：**macOS 14.0+**
- 语言：Swift 5.9+（Swift 5 语言模式，暂不开启 Swift 6 严格并发）
- 架构：SwiftUI = MVVM（View 声明 UI，`@MainActor ObservableObject` 管理状态，Model 为纯值类型）
- 依赖管理：**零第三方依赖**；工程为**标准 Xcode 工程**（`TransRead.xcodeproj`，由 `project.yml` 经 xcodegen 生成，偏离全局规范「默认 CocoaPods」的显式声明）
  - 解包用系统 `/usr/bin/ditto`，打包用系统 `/usr/bin/zip`，网络用 URLSession
  - 引入任何第三方库前必须先在需求讨论中确认
- 暗黑模式：App 界面全部使用系统语义色（`.secondary`、`controlBackgroundColor` 等），自然跟随系统；正文样式由书籍自带 CSS 决定，不额外适配

## 一、模块划分
```
Sources/TransRead/
├── App（入口与全局状态）  TransReadApp / AppStore
├── Core（模型与基础）     Models / Annotations / SelfTest
├── Epub（文档解析域）     EpubParser / EpubExporter / HtmlTool
├── Library（书架与面板）  ContentView / Sheets
├── Reader（阅读域）       ReaderView / PageController / AnnotationsPanel / PageTest
└── Translation（翻译域）  OpenAIClient / TranslationStore / TranslateEngine / SecretStore
```
1. 跨域数据只通过 `Book`（值类型，Models.swift）传递
2. 所有网络与文件 I/O 不得阻塞主线程（解析走 `Task.detached`，Process 同步调用仅允许在后台任务内）
3. 公共常量集中在 `AppPaths` / `DisplayMode` / `AppError`（Models.swift）
4. 增删源文件后必须重跑 `xcodegen generate`

## 二、Swift 强制规则
1. **禁止强制解包 `!` 与 `try!`**（全局规范五.1）
   - 静态正则统一用 `HtmlTool.makeRegex(_:_:)` 构造（失败 `preconditionFailure`，属程序员错误显式暴露）
   - 可选绑定一律 `guard let` / `if let`
2. 闭包捕获列表 `[weak self]`（TranslateEngine.pump 已示范）
3. 常量用 `enum` 命名空间（`AppPaths` / `HashTool` / `SecretStore`）
4. 错误统一走 `AppError`（Models.swift），实现 `LocalizedError`，用户可见文案为中文
5. 所有 `@MainActor` 状态类（AppStore / TranslateEngine）不得暴露同步可变共享内存

## 三、敏感数据（全局规范六.3）
1. API Key 存 **本地 0600 文件**（SecretStore：`~/Library/Application Support/TransRead/glm-api-key`；显式偏离规范六.3 Keychain——ad-hoc 签名致钥匙串 ACL 每次重建失效，反复弹「输入本机密码」授权框，用户明确要求零弹窗）
2. 禁止硬编码 Key、禁止将 Key 写入日志 / 文档 / git
3. 旧版明文 Key 由 `GLMConfig.load()` 一次性自动迁移，迁移后不再回落 UserDefaults

## 四、macOS 交互要求（全局规范十七章）
1. 菜单栏完整：文件（导入 Cmd+O / 导出）、显示（模式/字号）、翻译（Cmd+Shift+T）
2. 设置走 `Settings` 场景（Cmd+,），工具栏用 `SettingsLink`
3. 文件选取用 `fileImporter` / `NSSavePanel`
4. 所有图标按钮必须加 `accessibilityLabel`
5. 窗口最小尺寸 1080×680，支持自由缩放

## 五、测试与交付
1. **命令行自检**：`--selftest /path/book.epub` 覆盖 解析→提取→注入→导出，`--pagetest /path/book.epub` 真实 WKWebView 验证分页；任何核心改动后必须重跑并全 PASS
2. 提交前：`./make_app.sh Release` 构建零错误零警告
3. 打包：`./make_app.sh Release`（xcodegen + xcodebuild，ad-hoc 签名）
4. **新增/删除源文件后必须 `xcodegen generate` 重新生成工程**（project.yml 是工程唯一事实源）
5. 自检/翻页实测的二进制：`"./译阅 TransRead.app/Contents/MacOS/TransRead" --selftest ...`

## 六、显式偏离清单（相对全局规范）
| 全局规范条目 | 偏离 | 理由 |
|---|---|---|
| 依赖管理默认 CocoaPods | 零第三方依赖 + XcodeGen 管理工程 | 系统能力足够，保持零网络依赖哲学；pbxproj 不手写 |
| 所有字符串 NSLocalizedString | 豁免 | 个人工具，界面固定简体中文 |
| XCTest 单元测试 | 以 `--selftest` 替代 | GUI App 核心链路可用命令行端到端验证 |
| 错误枚举 network/server/parsing/validation/unknown | `AppError.invalidEpub/missingKey/http/parse/export` | 领域不同，语义对齐：http≈server、parse≈parsing |
| 全机型屏幕适配 | 仅 macOS 桌面窗口 | 平台即 macOS |
