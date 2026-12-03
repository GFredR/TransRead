# TransRead 架构说明

macOS 原生 EPUB 阅读器 + 翻译器。SwiftUI + WKWebView，零第三方依赖。
文档图示仅使用 Mermaid flowchart 与 sequence 两类（个人环境已验证可渲染），颜色通过 classDef 与 init 主题变量实现。

## 一、技术栈总览

| 层次 | 技术 | 说明 |
|---|---|---|
| UI | SwiftUI + NSViewRepresentable | NavigationSplitView 书架、WKWebView 正文渲染 |
| 状态 | @MainActor ObservableObject | AppStore 全局状态、TranslateEngine 翻译引擎 |
| 文档解析 | XMLParser + 系统 ditto | epub 即 zip，解包/打包全用系统命令，零第三方 |
| 翻译 | URLSession + OpenAI 兼容协议 | 默认智谱 glm-4.7-flash（免费），过载自动降级 glm-4-flash |
| 持久化 | JSON 文件 + 本地 0600 Key 文件 | 元数据与译文缓存落盘于书籍目录，密钥存 glm-api-key 文件（零弹窗） |
| 打包 | make_app.sh + ad-hoc codesign | swift build --disable-sandbox 生成 .app |

## 二、分层技术架构图

四层架构，箭头自上而下单向依赖，禁止反向引用界面层。图层配色：界面层紫、状态层琥珀、业务域绿、系统服务灰蓝。

```mermaid
flowchart TB
    subgraph L1[界面层 SwiftUI]
        CV[ContentView<br/>书架与工具栏]
        RV[ReaderView<br/>WKWebView 阅读器]
        SH[Sheets<br/>翻译面板]
        ST[Settings 场景<br/>Cmd+逗号]
        CM[AppCommands<br/>菜单栏命令]
    end
    subgraph L2[状态层 MainActor ObservableObject]
        AS[AppStore<br/>书架 章节 导入导出]
        TE[TranslateEngine<br/>任务队列 分批 重试 降级 断点续翻]
    end
    subgraph L3[业务域]
        EP[EpubParser<br/>EPUB 解析]
        HT[HtmlTool<br/>段落提取与注入]
        EX[EpubExporter<br/>导出打包]
        GL[GLMClient<br/>OpenAI 兼容客户端]
        TS[TranslationStore<br/>译文缓存]
        SS[SecretStore<br/>0600 Key 文件]
    end
    subgraph L4[系统服务层]
        DT[ditto 解包]
        ZP[zip 打包]
        XP[XMLParser]
        WK[WKWebView]
        NC[URLSession]
        SC[Security.framework]
    end
    CV --> AS
    RV --> AS
    SH --> TE
    CM --> AS
    AS --> EP
    AS --> EX
    AS --> TS
    TE --> HT
    TE --> GL
    TE --> TS
    RV --> HT
    RV --> TS
    GL --> KS
    EP --> DT
    EP --> XP
    EX --> ZP
    RV --> WK
    GL --> NC
    KS --> SC

    classDef ui fill:#E5DBFF,stroke:#7048E8,stroke-width:2px,color:#1B1B1B
    classDef state fill:#FFE8CC,stroke:#E8590C,stroke-width:2px,color:#1B1B1B
    classDef domain fill:#D3F9D8,stroke:#2B8A3E,stroke-width:2px,color:#1B1B1B
    classDef system fill:#D0EBFF,stroke:#1971C2,stroke-width:2px,color:#1B1B1B
    class CV,RV,SH,ST,CM ui
    class AS,TE state
    class EP,HT,EX,GL,TS,KS domain
    class DT,ZP,XP,WK,NC,SC system
```

## 三、模块依赖图

依赖规则：跨域只通过 Models.swift 的 Book 传值；界面层不得直接调用 Epub/Translation 域内部函数（一律经 AppStore / TranslateEngine）。源码按域分六个子目录。

```mermaid
flowchart LR
    subgraph CoreDir[Core 目录]
        MD[Models.swift<br/>Book 值类型与路径]:::core
        SF[SelfTest 自检]:::core
    end
    subgraph EpubDir[Epub 目录]
        EP[EpubParser]:::epub
        HT[HtmlTool]:::epub
        EX[EpubExporter]:::epub
    end
    subgraph TransDir[Translation 目录]
        GL[GLMClient]:::tr
        TS[TranslationStore]:::tr
        SS[SecretStore]:::tr
    end
    TE[TranslateEngine<br/>Translation 目录]:::st
    AS[AppStore<br/>App 目录]:::st
    subgraph LibDir[Library 目录]
        CV[ContentView 书架网格]:::vw
        SH[Sheets 面板]:::vw
    end
    RV[ReaderView<br/>Reader 目录]:::vw
    PC[PageController<br/>Reader 目录]:::vw
    AP[TransReadApp<br/>App 目录]:::vw

    CV --> AS
    RV --> AS
    SH --> TE
    AP --> AS
    SF --> EP
    AS --> EP
    AS --> EX
    AS --> TS
    TE --> GL
    TE --> HT
    TE --> TS
    RV --> HT
    RV --> TS
    GL --> KS
    EP --> MD
    EX --> HT
    EX --> TS

    classDef vw fill:#E5DBFF,stroke:#7048E8,stroke-width:2px,color:#1B1B1B
    classDef st fill:#FFE8CC,stroke:#E8590C,stroke-width:2px,color:#1B1B1B
    classDef epub fill:#D3F9D8,stroke:#2B8A3E,stroke-width:2px,color:#1B1B1B
    classDef tr fill:#BDE0FE,stroke:#1971C2,stroke-width:2px,color:#1B1B1B
    classDef core fill:#DEE2E6,stroke:#495057,stroke-width:2px,color:#1B1B1B
```

## 四、核心数据结构与存储布局

| 结构体 | 位置 | 职责 | 关键字段 |
|---|---|---|---|
| Book | Models.swift | 书籍元数据（Codable），书目录的唯一描述 | id、title、opfDir、chapters（spine 顺序）、currentChapter |
| HtmlParagraph | HtmlTool.swift | 一个可翻译段落的定位信息 | index、plainText、blockRange、innerRange、tag |
| TranslationFile.Stored | TranslationStore.swift | 单段译文 + 原文指纹 | hash（SHA256 前 12 位）、zh |
| TranslationFile.chapters | TranslationStore.swift | 二级字典：章节路径 → 段落序号 → 译文 | 断点续翻与原文变更检测的基础 |
| GLMConfig | GLMClient.swift | 接口配置；apiKey 仅内存持有，编码时跳过 | endpoint、model、glossary |

存储布局（Application Support/TransRead/Library/书id/）：

```mermaid
flowchart TD
    R[书籍目录]:::root
    A[原始 epub 解包内容<br/>OPF 章节 图片 CSS 原样]:::raw
    B[book.json<br/>书架元数据]:::meta
    C[.transread 目录]:::work
    C1[translations.json<br/>译文缓存]:::work
    C2[view.xhtml<br/>渲染临时视图]:::work
    R --> A
    R --> B
    R --> C
    C --> C1
    C --> C2

    classDef root fill:#FFD8A8,stroke:#E8590C,stroke-width:2px,color:#1B1B1B
    classDef raw fill:#D3F9D8,stroke:#2B8A3E,stroke-width:2px,color:#1B1B1B
    classDef meta fill:#D0EBFF,stroke:#1971C2,stroke-width:2px,color:#1B1B1B
    classDef work fill:#EEBEFA,stroke:#862E9C,stroke-width:2px,color:#1B1B1B
```

删除书籍 = 整个书目录移入废纸篓，无残留。

## 五、时序图

### 5.1 导入 EPUB

```mermaid
%%{init: {'theme':'base','themeVariables': {'actorBkg':'#7048E8','actorTextColor':'#FFFFFF','actorBorder':'#3B2E58','noteBkgColor':'#FFF3BF','noteBorderColor':'#F59F00','activationBkgColor':'#FFE8CC'}}}%%
sequenceDiagram
    autonumber
    actor U as 用户
    participant CV as ContentView
    participant AS as AppStore 主线程
    participant EP as EpubParser 后台任务
    participant SH as 系统命令与解析器
    participant DK as 书籍目录

    rect rgb(232,241,255)
    note over U,DK: 阶段一 解包
    U->>CV: 点导入按钮 或 Cmd+O
    CV->>AS: importBook
    AS->>EP: Task.detached 后台执行
    EP->>SH: ditto -x -k 解包 epub
    SH->>DK: 写入完整 epub 内容
    end

    rect rgb(255,243,205)
    note over U,DK: 阶段二 解析
    EP->>SH: XMLParser 解析 container.xml
    SH-->>EP: OPF 路径
    EP->>SH: XMLParser 解析 content.opf
    SH-->>EP: manifest 加 spine 加书名作者封面
    EP->>DK: 写 book.json
    end

    rect rgb(211,249,216)
    note over U,DK: 阶段三 上架
    EP-->>AS: 返回 Book
    AS-->>CV: 刷新书架 选中新书
    U->>CV: 看到封面缩略图与章节列表
    end
```

失败路径：解包失败（DRM 加密）或 spine 为空时抛 AppError.invalidEpub，书目录被清理，错误显示在侧栏底部。

### 5.2 阅读渲染（原文、双语、译文共用一条链路）

```mermaid
%%{init: {'theme':'base','themeVariables': {'actorBkg':'#1971C2','actorTextColor':'#FFFFFF','actorBorder':'#0B5394','noteBkgColor':'#FFF3BF','noteBorderColor':'#F59F00','activationBkgColor':'#D0EBFF'}}}%%
sequenceDiagram
    autonumber
    actor U as 用户
    participant RV as ReaderView
    participant HT as HtmlTool
    participant TS as TranslationStore
    participant WV as WKWebView

    U->>RV: 切换章节 或 切换显示模式 或 调字号
    RV->>RV: 读章节 XHTML 原文
    RV->>HT: paragraphs 提取 p 与标题段落
    RV->>TS: load 译文缓存
    TS-->>RV: 段落序号到译文的映射
    RV->>HT: transform 按模式注入

    alt 双语对照模式
        HT-->>RV: 每个 p 后插入 tr-zh 译文块
    else 中文译文模式
        HT-->>RV: 已译段落内部替换为译文
    else 原文模式
        HT-->>RV: 仅注入阅读 CSS 不动内容
    end

    RV->>WV: 写 .transread/view.xhtml 后 loadFileURL
    WV-->>U: 原版式渲染 图片与代码块原样
```

关键约束：**原始章节文件永不修改**，渲染视图写到书目录内的临时文件，图片与 CSS 相对路径保持有效；译文缺失的段落自动回落显示原文。

### 5.3 翻译主流程（含过载降级）

```mermaid
%%{init: {'theme':'base','themeVariables': {'actorBkg':'#2B8A3E','actorTextColor':'#FFFFFF','actorBorder':'#1B5E20','noteBkgColor':'#FFF3BF','noteBorderColor':'#F59F00','activationBkgColor':'#D3F9D8'}}}%%
sequenceDiagram
    autonumber
    actor U as 用户
    participant TE as TranslateEngine 主线程 任务队列
    participant HT as HtmlTool
    participant TS as TranslationStore
    participant GC as OpenAIClient
    participant API as 智谱开放平台

    U->>TE: enqueue 入队（范围入队即固定 可多本书排队）
    Note over U,TE: 后台运行：面板可关闭 右下角进度胶囊常驻 点击回到面板

    loop 队列逐本串行（限流友好 重复任务自动忽略）
    TE->>HT: paragraphs 提取段落
    TE->>TS: 读缓存 按 SHA256 指纹过滤已译段落

    loop 每批 小于等于8段且小于等于3500字符 批间休眠0.5秒
        TE->>GC: translateBatch 编号加竖线分隔的原文列表
        GC->>API: POST chat/completions
        alt 429 且当前模型为 glm-4.7-flash
            GC-->>TE: 过载信号
            TE->>GC: 降级 glm-4-flash 后重试
            TE-->>U: 状态栏显示已自动降级
        else 其他错误
            TE->>GC: 休眠3秒重试一次
        end
        API-->>GC: 编号加竖线分隔的译文
        GC-->>TE: 段落序号到译文的字典
        TE->>TS: 按段落指纹落盘 随时断点续翻
        TE-->>U: 进度条与批次进度更新
    end

    TE-->>U: 完成 新翻译 N 段
    TE->>TS: translationVersion 自增 触发阅读视图刷新
    end

    TE-->>U: 队列空 下一本继续或全部完成
```

错误汇总：单批两连败不中断整本书（该批跳过，下次续翻补齐）；可随时取消（取消当前任务并清空队列），已落盘部分保留。

### 5.4 导出 EPUB

```mermaid
%%{init: {'theme':'base','themeVariables': {'actorBkg':'#E8590C','actorTextColor':'#FFFFFF','actorBorder':'#A64A05','noteBkgColor':'#FFF3BF','noteBorderColor':'#F59F00','activationBkgColor':'#FFE8CC'}}}%%
sequenceDiagram
    autonumber
    actor U as 用户
    participant AS as AppStore 主线程
    participant SP as NSSavePanel
    participant EX as EpubExporter 后台任务
    participant ZP as 系统命令 zip

    U->>AS: 菜单或工具栏选导出双语或译文
    AS->>SP: runModal 选目标路径
    SP-->>AS: 目标 URL
    AS->>EX: Task.detached 后台执行

    rect rgb(232,241,255)
    note over AS,ZP: 组装阶段
    EX->>EX: 复制书目录到临时区 排除 .transread 与 book.json
    EX->>EX: 有译文的章节经 HtmlTool 注入 未译章节保持原样
    end

    rect rgb(211,249,216)
    note over AS,ZP: 打包阶段
    EX->>ZP: zip -X -0 mimetype 首条目不压缩
    EX->>ZP: zip -r 其余全部条目
    EX-->>AS: 移动成品到目标路径覆盖
    AS-->>U: 导出完成提示
    end
```

产物符合 EPUB OCF 规范（mimetype 必须首个条目且 stored），可在 Apple Books / Calibre / Kobo 等任意阅读器打开。

### 5.5 密钥读取与保存

```mermaid
%%{init: {'theme':'base','themeVariables': {'actorBkg':'#862E9C','actorTextColor':'#FFFFFF','actorBorder':'#4B1E5E','noteBkgColor':'#FFF3BF','noteBorderColor':'#F59F00','activationBkgColor':'#EEBEFA'}}}%%
sequenceDiagram
    autonumber
    participant CFG as GLMConfig.load
    participant SS as SecretStore

    CFG->>SS: get 读 glm-api-key 文件
    alt Key 文件存在
        SS-->>CFG: 返回 Key 流程结束
    else Key 文件不存在
        CFG-->>CFG: apiKey 为空 翻译时提示到设置填写
    end
    Note over SS: 文件权限 0600 仅本用户可读写<br/>零系统弹窗
```

> 显式偏离规范六.3（Keychain）：ad-hoc 签名的 App 每次重新构建签名都变化，钥匙串 ACL 随之失效，导致每次启动弹「输入本机密码」授权框。改用 0600 权限本地文件，零弹窗（2026-11-25 用户明确要求）。

## 六、关键设计决策

| 决策 | 备选方案 | 选择理由 |
|---|---|---|
| ditto 解包 + XMLParser | 引入 ZipArchive / minizip | 零第三方依赖；epub 即 zip，系统工具足够 |
| WKWebView 渲染 | NSAttributedString 自绘 | 保留书内 CSS、图片、代码排版，还原度最高 |
| 渲染视图写书目录内 | loadHTMLString + baseURL | loadHTMLString 无法授予文件读权限，图片会丢 |
| 段落只取 p 与 h1-h6 | 连 li/table 一起译 | 列表嵌套与表格结构难以安全重排，保守保证不破坏版式 |
| 段落 SHA256 指纹缓存 | 按章节整体缓存 | 支持断点续翻与原文变更检测，重导书籍不重译 |
| Keychain 存 Key | UserDefaults | 项目规范三；旧数据自动迁移 |
| 4.7-Flash 过载自动降级 | 直接报错让用户重试 | 免费档高峰 429/1305 实测频发，降级保证整本书任务不中断 |

## 七、并发模型

- 主线程（MainActor）：AppStore、TranslateEngine 的状态发布与 UI 协调
- 后台：EPUB 解析与导出用 Task.detached；GLM 网络调用为 async/await；ditto/zip 的 Process 同步等待只出现在后台任务内
- 落盘：译文缓存每批写一次（原子写入），取消或崩溃最多丢一批
