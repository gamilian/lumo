# 技术选型 06 · macOS 桌面宿主与 Rust 原生界面

**已确认采用 Tauri 2。** macOS Desktop 和 Web 复用同一套 [Vue 3 工作台](frontend-selection.md)。Linux 由 Server 独立提供 WebUI，无需图形桌面或 Tauri。保留 Swift + WKWebView 作为 macOS 专用备选。若以后决定投入一套独立 Rust 桌面界面，优先用 GPUI 做工作台原型，Iced 作为着重状态更新与流式 Markdown 的对照。桌面宿主不拥有业务数据写入权，进程退出后按[架构 §1.3](architecture.md#13-启动退出与接管建议)保持 Server 独立运行。

## 1. 五种方案的复用范围

| 方案 | 复用已有工作 | 长期维护成本及适用条件 |
| --- | --- | --- |
| [Tauri 2](https://v2.tauri.app/reference/webview-versions/) | macOS 使用系统 WKWebView。复用 Vue、TS Client Runtime、Markdown、Diff 和 xterm.js。窗口及系统集成主要使用 Rust | 已选。延续两种主语言。需跟随系统 WebKit 做兼容验证，管理插件权限、宿主与服务的升级顺序 |
| [Electron](https://www.electronjs.org/docs/latest/tutorial/process-model) | 同一套 Vue 和 TS 客户端，随应用附带 [Chromium 和 Node.js](https://www.electronjs.org/docs/latest/tutorial/tutorial-prerequisites) | 能固定浏览器引擎。需跟进 Chromium 更新、[进程隔离](https://www.electronjs.org/docs/latest/tutorial/security)与分发成本。若目标 WebKit 对终端、输入法或复杂 Diff 存在可复现阻碍，优先复测此路线 |
| Swift + [WKWebView](https://developer.apple.com/documentation/webkit/wkwebview) | 复用同一套 Web 代码。AppKit 可直接处理窗口、菜单、通知、服务管理和原生交互 | macOS 专用备选。新增 Swift 工具链、应用工程和更新集成。若系统交互比跨平台复用更重要，可优先考虑。与 Tauri 共享系统 WebKit 的兼容约束 |
| [Iced 0.14](https://github.com/iced-rs/iced/tree/0.14.0) | Rust 编写桌面视图，可复用公开通信类型、协议样本和 Server。Elm 风格的状态、消息、更新和视图，支持 wgpu 与 tiny-skia | 适合希望显式建模多面板交互的团队。0.14 文档仍标为实验性。原生路线要另做视图、客户端同步、输入与终端集成。Web 版仍需维护 Vue |
| [GPUI 0.3](https://docs.rs/crate/gpui/0.3.0) | Rust 原生桌面界面，macOS 使用 Metal，提供列表、焦点与交互模型。可复用 Rust 公开类型和协议样本 | 原生开发工具方向首选候选。官方声明仍在 1.0 之前，可能有破坏性变更且未承诺最低 Rust 版本。需锁定兼容依赖并预算升级、平台和编辑交互测试 |

框架的跨平台或 WebAssembly 能力不能直接复用 Vue 单文件组件。若另写原生桌面，Server 仍统一负责调度、Git、PTY 和授权。可以从 `lumo-wire` 构建独立 Rust 客户端，或重新规划共享客户端核心。两种方式都要为查询、watch、回执、游标、撤权和跨代次行为运行同一组协议测试。桌面不得直接写业务库或调用 Local Runner。现阶段保留一套 Vue 工作台与无界面 TS 客户端更符合长期维护目标。

## 2. Iced 和 GPUI 的实际能力

| Lumo 场景 | Iced | GPUI |
| --- | --- | --- |
| 长对话与工具时间线 | 有可滚动区域、文本与分栏控件。需专门验证变高消息的可见区、向前补载和视口锚定 | [ListState](https://docs.rs/gpui/0.3.0/gpui/struct.ListState.html) 有底部对齐、按项滚动、插入和焦点跟踪。适合验证长时间线，见 §5 |
| Markdown | [Content::push_str](https://docs.rs/iced_widget/0.14.2/src/iced_widget/markdown.rs.html) 提供增量解析，能直接检验跨片段语法 | 可评估第三方 [GPUI Kit](https://github.com/longbridge/gpui-kit) 提供的富文本、列表与编辑组件。需核对目标 GPUI 版本和增量更新成本 |
| 文件、Diff 与引用 | [text_editor、pane_grid](https://docs.rs/iced/0.14.0/iced/widget/index.html) 可作为基础。需集成 Git 补丁、左右行号和版本引用 | 有原生绘制和文本交互能力。框架本身不包含完整 Zed 工作台。需验证大补丁、行选区、键盘、输入法和可访问性 |
| 终端 | 复用 Server 的 PTY 协议。桌面另需终端解析、绘制、选区、输入法和流控 | 同样需要原生终端视图，或保留嵌入 WebView 的终端。不能直接把 xterm.js 作为 Rust 控件 |

**GPUI 与 Vue 混合可行。** GPUI 的 [NativeView](https://docs.rs/gpui/0.3.0/gpui/struct.NativeView.html) 和[官方 macOS 示例](https://docs.rs/crate/gpui/0.3.0/source/examples/native_view_appkit_field.rs)展示如何嵌入 WKWebView，并处理旁边的 AppKit 文本框和键盘焦点。若只嵌入整个 Vue 工作台，保留了 WebKit 的运行成本，额外承担原生视图生命周期和平台适配。若拆出局部原生面板，还要协调输入焦点、选区、拖放、布局、撤权和主题。建议等特定面板经实测成为瓶颈再考虑。该混合方案仅核对源码。

## 3. 推荐的窗口与服务结构

1. **发现服务**。Desktop 先从本机受保护的启动通道发现实例，核对服务身份、启动代次和协议兼容范围。无现有服务时可请求启动。数据目录排他接管由 Server 负责。桌面[单实例插件](https://v2.tauri.app/plugin/single-instance/)只协调重复打开应用。启动超时显示等待、重试或诊断，禁止盲目再开一套 Agent 和飞书消费者。
2. **加载界面**。优先验证 Desktop 加载已核实本机 Server 提供的同源 Vue 静态资源。可以在本地打包的启动页显示启动、版本冲突和离线状态。主窗口只导航到已确认的服务来源。使用现有本机配对、Host、Origin 和会话机制。桌面宿主与浏览器分别建立身份。URL、启动参数和日志中不放凭据。
3. **系统集成**。系统菜单、通知及打开窗口由宿主管理。按 [Tauri capabilities](https://v2.tauri.app/security/capabilities/) 约束窗口和来源，网络加载的工作台默认不依赖特权 IPC。优先让宿主通过受限通道处理必要的原生操作。外部网页没有工作台权限。审批、命令与历史仍经 Client Runtime。禁止把通用进程或文件系统接口直接授予页面。
4. **退出行为**。建议关窗后允许从 Dock 或[菜单栏](https://v2.tauri.app/learn/system-tray/)重新打开。退出 Desktop 释放窗口、监听、菜单栏和宿主进程，Server 继续运行。只有明确停止 Server 才执行受控收尾。重开时查原回执、恢复获准视图，不自动重发。系统注销或重启后按原有手动恢复规则处理。
5. **通知**。宿主在运行时可接收获准的[系统通知](https://v2.tauri.app/plugin/notification/)。通知点击只定位，不执行审批。Desktop 完全退出后，待办仍由 Server 持久记录，已配置的飞书通道可继续工作。若需此时仍发 macOS 通知，单独验证具备授权的后台通知路径。

### 3.1 打包和进程寿命

[Tauri externalBin](https://v2.tauri.app/develop/sidecar/) 可用于携带 Server 可执行文件。应用退出时哪些进程会被清理取决于启动路径。核对 tauri-plugin-shell 2.3.5 和 2.6.0 的 [spawn 实现](https://docs.rs/crate/tauri-plugin-shell/2.6.0/source/src/commands.rs)与[退出处理](https://docs.rs/crate/tauri-plugin-shell/2.6.0/source/src/lib.rs)，插件命令登记的子进程在 RunEvent::Exit 时会被逐一尝试终止。该结论限定在插件登记的进程，不能推广到所有打包程序或 Rust 直接启动的子进程。

因此建议 Desktop 只负责发现或请求启动独立 Server，不能依赖插件托管的进程持续运行。M2 验证本机独立启动器，明确标准流、进程组、日志和回收责任。若需要登录即用，再评估 [SMAppService](https://developer.apple.com/documentation/servicemanagement/smappservice) 管理用户级 LaunchAgent。Apple 从 macOS 13 提供这套接口，最低系统版本和登录启动偏好另定。服务随登录启动也须暂停旧任务与队列。

## 4. 分发与升级

[选型 10](release-selection.md)列出独立 Server 和随桌面应用交付时的升级范围、数据兼容检查与回退步骤。

- **首发方案**建议 macOS 签名和公证后的应用包，优先验证 DMG 分发。按 [Tauri macOS 签名文档](https://v2.tauri.app/distribute/sign/macos/)和 [Apple 公证说明](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution)检查宿主、随附可执行文件和插件。在干净机器验证首次打开、权限请求、路径变化及本机服务发现。
- **更新来源**。可评估 [Tauri Updater](https://v2.tauri.app/plugin/updater/) 的签名更新。其更新签名与 Apple 签名、公证分别核对。Electron 另有 [autoUpdater](https://www.electronjs.org/docs/latest/api/auto-updater)，Swift 可评估 [Sparkle](https://sparkle-project.org/documentation/)。这些更新器均需接入 Lumo 的升级检查。
- **只更新桌面**。仅在 Server 可执行文件、Web 资源、插件和运行中依赖均不受替换影响，且协议仍兼容时，才按独立宿主更新处理。若 Server 或加载中的文件位于将被整体替换的 .app 中，按整套升级处理。
- **更新整套程序**。先下载并核验，安装前由 Server 暂停新领取并协调收件。核实运行、待审批、终端和未决操作。等待完成或由用户按现有规则停止，不能为更新直接终止任务。确认服务已退出并释放写入权后再替换文件，按[持久化方案](storage-selection.md)完成备份、迁移、启动与兼容核对。升级取消、回退或进程重启都不自动放行暂停队列。

## 5. 本机隔离实验

macOS 14.8.3 arm64、Rust 1.100.1、Vue 3.5.47、Vite 8.4.2、TanStack Vue Virtual 3.13.60。使用隐藏测试窗口或非持久化 WebView、临时回环端口、Node 24.16.0 模拟服务及合成数据。未接入真实 Agent、飞书或业务数据库。

| 实验 | 观察与范围 |
| --- | --- |
| Tauri 2.11.2 和 Swift 6.0.3 分别接入已运行的服务 | 两种宿主各启动和退出两次，每组均加载同一 Vue 生产构建，HTTP 查询、POST 回报与 WebSocket 同源通信成功。10000 条固定高度消息挂载 21 行。各组内服务 PID 不变，计数继续推进。未验证变高滚动、完整配对、输入法和终端 |
| Tauri 首次启动模拟服务再退出 | Rust 通过标准进程接口启动，设置独立进程组并分离标准流。桌面退出后约 450 ms 内计数从 13 到 22。第二次启动复用同一服务，随后读到 35。模拟繁忙时两次升级请求均返回等待，结束模拟工作后返回就绪。明确关闭后测试服务退出。这里只测试串行启动和模拟升级条件，未做真实二进制替换 |
| GPUI 0.3.0 列表状态 | ListState 初始 10000 项，逻辑锚点为索引 5000、项内偏移 9 px。前插 100 项后锚点为索引 5100、偏移仍为 9 px。只验证内存列表状态，未创建 GPU 窗口或测量帧率 |
| Iced Markdown | iced_widget 0.14.2 的 Content::push_str 处理引用链接、两种围栏、表格、普通段落和中文混合列表。6 份输入在所有内部字符边界分别切为两段，共 115 个切分点。增量解析与全文解析的 items 调试表示全部一致。未验证最终显示、主题和原生交互 |

测试遇到的限制也要保留。完整 Iced 0.14.0 的离线依赖解析因本机缓存的 clipboard-win 版本已撤回而失败，改为直接编译控件库测试。Swift 首次编译遇到系统工具链的 SwiftBridging 重复定义，通过仅作用于测试编译的 VFS overlay 解决，未更改系统文件。首次 Swift 测试因应用未正常退出而超时，改用显式应用退出后通过两轮。Electron 依据文档比较。以上结果不能用于给五个框架做内存、启动时间或渲染速度排名。

## 6. 决策与验证顺序

- M2 使用 Tauri 2 验证真实工作台，测冷启动、恢复首屏、空闲内存、持续输出和交互延迟。复测中文输入法、拖放、选区复制、快捷键、通知、长 Markdown、大型 Diff、PTY、睡眠唤醒、重复启动、关窗和退出。验证 Server 离线、协议不兼容和升级被取消的界面。
- WebKit 兼容成为实际阻碍时，用 Electron 运行同一批场景。若瓶颈集中在 macOS 系统集成，优先比较 Swift。若确定要长期维护独立原生交互，先以 GPUI 和 Iced 各实现一条真实纵向流程，再比较可维护性。测试流程包括进入长对话、补载历史、输入中文、提交审批、查看补丁、引用行以及终端输入。
- M4 在签名发行包上验证工作中的服务升级、卸载与回退。覆盖应用被移动、旧客户端连接新 Server、启动竞争和升级中断。任何宿主都不获得业务写入权。
