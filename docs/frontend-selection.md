# 技术选型 05 · Web 前端与工作台

**Vue 3 已确认。** Web 和 macOS Desktop 复用同一套 Vue 工作台。建议用 TypeScript strict、Vue 单文件组件、Composition API 和 Vite 构建静态资源，由本机 Server 提供。[macOS 桌面宿主](desktop-selection.md)已选 Tauri 2，其他配套库仍为建议。交付范围沿用 [PRD](prd.md) 和[功能矩阵](feature-matrix.md)。

## 1. 框架取舍

关键要求是消费无界面 Client Runtime 的状态，稳定呈现持续增长的消息，集成文件、差异与终端，并让 Web 和桌面宿主共用实现。

| 框架 | 如何对接已有状态 | 工程取舍 |
| --- | --- | --- |
| [React](https://react.dev/reference/react/useSyncExternalStore) | useSyncExternalStore 订阅外部快照。订阅函数保持稳定，同一版本复用不可变快照引用 | 早期实验方案。时间线、Markdown、Diff 和可访问交互都有可直接验证的 React 接口。要控制订阅范围和高频更新开销 |
| [Vue 3](https://vuejs.org/guide/extras/reactivity-in-depth.html#integration-with-external-state-systems) | shallowRef 持有外部快照，按变更替换引用 | 已选。沿用纯 TypeScript Runtime，视图内用组合式函数管理订阅，独立控件通过 Vue 组件接入 |
| [Svelte](https://svelte.dev/docs/svelte/svelte-reactivity) | createSubscriber 可接入外部事件 | 适合局部更新，采用前需核实组件组合及原生控件挂载、销毁成本 |
| [Solid](https://www.solidjs.com/) | 用细粒度信号订阅到具体对象或字段 | 适合频繁变化的局部内容。仍需解决 Markdown 解析、DOM 数量和第三方组件集成 |

长期维护优先。建议使用 [Vue 单文件组件与 TypeScript](https://vuejs.org/guide/typescript/overview.html)，以 `<script setup lang="ts">` 组织视图，用 `vue-tsc --noEmit` 独立检查类型。框架依赖留在工作台内，公开通信契约和客户端核心保持纯 TypeScript。M0 无服务端渲染需求。[Vite](https://vite.dev/guide/build) 产物与 Rust 核心独立构建，按[工程组织建议](monorepo.md)组合发布。开发服务同样遵循本机配对和同源规则。桌面宿主须验证入口路由、动态资源路径、离线加载及更新前后版本匹配。Vite 的默认编译目标不直接作为最低浏览器版本承诺。 [跨版本实验](release-selection.md#21-页面跨版本)复现了旧标签页懒加载失败。刷新前先保护未提交草稿，重连后核对服务身份和原命令回执。

**无 GUI Linux 的 WebUI**。配置页随 Server 提供，独立于 Agent 就绪状态、飞书连接和桌面 API。浏览器通过当前 Server 的接口列出可访问的项目目录，标明服务器上的实际路径。浏览器选择的本地文件只用于上传。原生目录对话框、系统钥匙串弹窗或自动打开主机浏览器均不能成为首次配置的前提。Agent 若支持设备码或在另一台设备授权，提供相应指引。无法远程授权的实例显示原因并允许改选。

## 2. 工作台如何组织状态

| 范围 | 持有者 | 切换对话、断线和恢复 |
| --- | --- | --- |
| 任务、队列、审批、权限、已接收输入和执行证据 | Rust Server | 通过命令改变，按回执和获准视图核对。过期审批不可操作 |
| 服务身份、数据代次、连接状态、订阅、增量、回执查证 | packages/client-runtime | 统一管理重连和进度，应用成功后保存视图与游标。授权失效时清除受限缓存，不自动重发写操作 |
| 当前项目与对话、面板选择、文件位置 | apps/web 的路由与界面 | 路由定位对象，进入时重新核实可见范围。禁止通过打开页面直接提交命令 |
| 输入中的草稿、附件预览、滚动锚点、面板尺寸 | 工作台本地状态 | 按服务、身份、代次、对话和历史版本隔离。已受理后只清除原草稿版本，找回内容不得覆盖新草稿 |
| 键盘、窗口、系统通知等宿主能力 | Web 或 Desktop 入口 | 只负责平台能力。窗口关闭释放订阅，已运行任务和终端由 Server 管理 |

Vue 绑定放在 `apps/web`。组合式函数用 `shallowRef` 保存订阅目标的不可变快照，组件挂载时读取最新版本，更新时替换引用。切换目标时先取消原监听，按目标和连接代次丢弃迟到回调，通过 [onScopeDispose](https://vuejs.org/api/reactivity-advanced.html#onscopedispose) 释放本地监听。列表只读取摘要，正文按消息订阅。虚拟行卸载只释放显示层监听，Client Runtime 继续按[同步契约](transport-selection.md)维护仍被工作台订阅的视图。

- **路由**建议使用 [Vue Router](https://router.vuejs.org/) 定位项目、对话、文件和设置。切换参数时复核目标和授权。M2 验证桌面宿主的 URL 及深链接刷新。
- **状态**使用 Vue 的 ref、computed 和组合式函数管理局部交互。多面板需要共享布局等本地状态时再引入 [Pinia](https://pinia.vuejs.org/introduction.html)。任务、审批、消息和队列直接订阅 Client Runtime，避免维护两份缓存。
- **组件**建议 [Reka UI](https://reka-ui.com/docs/overview/introduction) 管理菜单、弹窗和焦点。用 [CSS Modules](https://vite.dev/guide/features#css-modules) 与 CSS 变量统一间距、排版、状态颜色和面板样式。产品组件先放在 Web 内。完整主题中心与快捷键配置仍后置。基础键盘导航、可见焦点和中文输入法需要从 M0 验证。
- **页面**建议项目与对话列表、主对话、按需打开的文件与 Diff 面板、可折叠终端。停止、审批和队列入口独立于可能被虚拟列表卸载的历史节点。宽度不足时优先保证对话和控制可用。具体布局留给交互设计。

## 3. 核心交互与组件

### 3.1 时间线和输入

[目标准则见 PRD](prd.md)。优先用 [@tanstack/vue-virtual](https://tanstack.com/virtual/latest/docs/framework/vue/vue-virtual) 接入 [TanStack Virtual](https://tanstack.com/virtual/latest/docs/api/virtualizer) 的动态测量、稳定 getItemKey、anchorTo 为 end、followOnAppend。消息按稳定 ID 标识。新片段和工具更新在原条目内呈现。用户停在末尾时跟随，上翻后保留锚点和像素偏移，显示新内容提示。历史分页、虚拟 DOM 和内存回收分别处理。虚拟化对整批数据的内存占用没有自动保证。

M0 输入采用原生多行文本框，附件、引用和待用技能作为结构化项单独保存。输入法组合期间按 Enter 只完成选词。待答请求有独立操作入口。继续任务与继续队列分别展示，不能让发送普通消息隐含批准、停止或恢复。用户切换对话时保存草稿，回执晚到只更新对应的请求和草稿版本。

### 3.2 Markdown

优先验证 [markdown-it](https://github.com/markdown-it/markdown-it) 与 Vue 的集成。流式正文保留原始文本和修订号。短回复合并刷新，长回复复用已稳定的解析结果，遇到不确定语法时扩大重算范围或暂时显示原文。完成后从正式全文统一渲染。复制、导出和引用以获准原文为准。用跨段链接、围栏、表格、嵌套列表及修订覆盖检验一致性。

默认禁用原始 HTML，复核扩展生成的链接和标记，限制外部资源加载。外部链接和本机文件引用分开处理。代码块先显示纯文本，[Shiki](https://shiki.style/guide/best-performance) 只对可见内容按语言按需加载，避免在每个片段重新高亮全文。

### 3.3 文件与差异

- **只读预览**优先 [CodeMirror 6](https://codemirror.net/examples/readonly/)，保留键盘选择并禁用编辑，另加可访问的只读标识。大文件分段读取。二进制、过长单行和截断片段明确提示。完整编辑器后置，暂不引入 [Monaco 语言服务及 Worker](https://github.com/microsoft/monaco-editor)。
- **Git Diff**优先验证 [@pierre/diffs](https://diffs.com/docs) 的原生 JavaScript 接口和虚拟化能力。通过 Vue 组件封装挂载、按版本更新及销毁。原 React PatchDiff 实验仅提供测试场景，M1 需复测原生接入的行号、标注、滚动和打包成本。支持直接消费 Server 给出的补丁、左右并排和行标注。文件预览与 Diff 可按需单独加载。如果整包成本过高，先测语言与主题拆分，再评估 [CodeMirror Merge](https://codemirror.net/docs/ref/#merge) 或仅对超大文件按区块展示。Merge 可复用预览依赖，客户端自行从两份文本计算出的变化还需对照 Git 分块与行号。
- **差异归属**由 Server 确认。区分本轮提交、文件净变化和未提交改动。引用应携带工作区、比较范围、版本、路径、原侧或新侧和行区间。版本变化后提示重新核对，不能沿用相同行号直接套到新文件。大型补丁按文件和区块取回，未加载的内容必须可见地标记。运行时须区分虚拟化丢弃的 DOM 与尚未获取的补丁数据。

### 3.4 终端

采用 [xterm.js](https://github.com/xtermjs/xterm.js) 和 FitAddon。Vue 组件管理挂载、尺寸与生命周期。字节流直接送给终端实例，按[写入回调与流量控制](https://github.com/xtermjs/xtermjs.org/blob/master/_docs/guides/flowcontrol.md)限制未处理字节。解析完成、屏幕显示、命令执行结束分别判断。切换面板不自动结束终端。断线后不重放输入，退出或输出缺口明确提示。终端不能获取主窗口的发送消息快捷键，隐藏时释放或暂停视图资源，按 Server 状态重新附着。 [选型 08](git-pty-selection.md)验证了同一解析器重连补齐。新解析器重建显示期间屏蔽发往 PTY 的历史自动应答，当前台控制权有效且回放完成后才恢复实时输入。

## 4. 浏览器隔离实验

### 4.0 Vue 3 时间线复验

用 Vue 3.5.47、@vitejs/plugin-vue 6.1.1、Vite 8.4.2、@tanstack/vue-virtual 3.13.60 和 markdown-it 15.0.3 构建临时单文件组件工程。在 Chrome for Testing 153.0.8010.12 中使用 700 × 600 像素视口、10000 条变高中文消息和一个模拟的外部状态源。动态测量行高，使用稳定 ID、末尾锚定和 6 条预加载。生产构建成功。未运行完整应用的类型检查。

- 五轮中，每轮在底部追加 8 段，上翻到中部后再追加 5 段并向前补入 100 条历史。停留底部时追加后距末尾均为 0 像素。上翻后，继续输出和前插历史均保持首个可见消息 ID 与像素位置。首次到底部挂载 15 行，中部采样为 21 或 22 行。
- 末条消息通过 shallowRef 读取外部快照。该组件的监听数在可见时为 1，滚出挂载区后为 0，回到底部时恢复为 1 并显示最新内容，最后读到第 65 次更新。整个应用卸载后监听数为 0。这里只统计模拟数据源的本地监听，未验证网络订阅或真实 Agent。
- 以下 §4.1–4.4 为早期 React 方案实验记录。时间、体积和组件行为只对应原样例。Vue 的长 Markdown、文件、Diff、终端及桌面 WebView 仍需单独验证。

#### 早期 React 实验环境

macOS arm64，Node 24.16.0，Vite 8.4.2 生产构建，React 19.3.1，Chrome for Testing 153.0.8010.12 无头模式。页面通过随机回环端口提供。使用合成消息、补丁和终端字节，未连接生产 Server、Agent 或真实 PTY。以下数字仅说明这套样例的行为。

### 4.1 一万条变高消息

700 × 600 像素容器，TanStack React Virtual 3.14.34，overscan 为 6，使用稳定消息 ID 和实际高度测量。历史条目是变长的中文文本，最后一条用 react-markdown 10.1.0 和 remark-gfm 4.0.1 持续更新。关闭浏览器默认滚动锚定以观察库的行为。

- 全量渲染挂载 10000 个 article。虚拟化初次到达末尾时挂载 16 个，五轮中部采样挂载 21 或 22 个。
- 每轮在底部追加 8 段，间隔约 30 ms。滚到中部后继续追加 5 段，再向前补入 100 条历史。五轮底部追加后距末尾均为 0 像素。中部采样中，继续输出和补载前后的首个可见 ID 与像素偏移均保持一致。回到底部后可见最新内容，最终修订为 65。
- 仅验证了上述滚动序列。图片加载、工具折叠、跨页搜索、跨虚拟行选择、不同缩放和断线换快照仍需复验。

### 4.2 超长回复

同一条回复增长到 800 个简单 Markdown 段落后再逐帧添加 10 段。每次记录从触发外部状态更新到校验修订并读取布局的时间。每种模式三轮，取每轮十次更新中位数的中位数。约 2.18 万个可见字符时，全量重解析约 19.6 ms，复用先前段落、只更新尾段约 1.1 ms。这里不含完整绘制时间。

简单分段会破坏语义。把引用链接和定义拆开时，链接数从 1 变成 0。跨段代码围栏从 1 个代码块变成 2 个。拆开表头与分隔行后表格消失。普通段落也出现换行差异。四个样本在末尾重新渲染全文后均与直接全文解析得到的 HTML 相同。故不能将按空行冻结段落直接用作正式算法。

### 4.3 大型 Diff 和只读预览

使用 @pierre/diffs 1.7.3 的左右对照模式。随机端口本地加载后先以 150 行预热，再交替运行虚拟化开启和关闭各三次。单个纯文本补丁每侧 10000 行，每十行替换一行。计时从调用组件前至浏览器自动化首次检测到原侧首行文本，包含样例字符串构造和 DOM 检测。以下取三次中位数，不代表完整页面绘制或实际 Git 计算耗时。

| 方式 | 检测到首行 | Shadow DOM 元素数 |
| --- | ---: | ---: |
| PatchDiff 直接渲染 | 635.7 ms | 82123 |
| 配套 Virtualizer，视口高 480 像素 | 44.3 ms | 1354 |

虚拟化三轮均能滚到最后一行。需继续验证重命名、删除、行号映射、批注、超长单行和大文件按需加载。

CodeMirror View 6.44.3 与 State 6.7.6 读取 5000 行。设置 readOnly、editable=false 及 tabindex=0 后，Tab 能聚焦，但样例中 Shift+方向键没有建立文本选区。保留 readOnly 并设置 aria-readonly，使用默认 DOM 交互后，输入未改变首行且能选中首字符。系统剪贴板及 macOS 桌面快捷键仍待验证。

### 4.4 首屏和发行体积

每个模块使用独立的全新页面，记录打开后 1 秒内请求的静态资源，对请求文件分别执行 gzip level 9 后求和。以下使用十进制 kB，表示估算资源大小。测试入口含 React、虚拟列表和 Markdown，未包含完整工作台、路由、组件库或生产 Client Runtime。

| 页面操作 | 请求的资源数 | gzip 估算 |
| --- | ---: | ---: |
| 首屏 | 1 | 129.5 kB |
| 首次打开 CodeMirror 只读预览，新增 | 2 | 67.5 kB |
| 首次打开 CodeMirror Merge 6.13.0，新增，含预览共用库 | 2 | 86.6 kB |
| 首次打开虚拟化 PatchDiff，新增 | 8 | 177.2 kB |
| 首次打开 xterm.js 6.0.0 和 FitAddon 0.11.0，新增 | 2 | 83.3 kB |

终端测试确认 Uint8Array 写入完成回调触发。另做同一构建的导入对照，保留 PatchDiff 动态导入时 assets 共 409 个文件，约 12.37 MB。移除该入口，仍保留预览、Merge、终端和时间线时为 6 个文件，约 1.03 MB。按需加载可降低首屏请求成本，发行包仍须携带构建出的本地资源。生产方案应单独核对可裁剪的高亮资源、离线可用性与发行体积。

## 5. 实施顺序

- **M0** 验证列表、单对话、输入、审批、停止、断线与查回执。覆盖中文输入法、状态订阅释放、旧回执不覆盖新草稿、长对话锚点与 Markdown 正确性。
- **M1** 验证文件、Diff、行引用、真实 PTY 与流量限制。以实际仓库测 JS 解析、交互延迟、内存、完整发行体积。根据结果决定 Diff 组件和高亮依赖。
- **M2** 在真实 macOS 宿主和目标浏览器复验剪贴板、拖放、文字选择、焦点、系统快捷键、窗口生命周期、静态资源与本机配对。飞书仅依赖无界面 Runtime。
- **M3–M4** 加测多实例并行输出、切换 Thread、历史版本变化、回退和还原后清除旧视图。保持[架构 §7](architecture.md#7-事件系统与多端状态同步建议)规定的授权范围和恢复顺序。
