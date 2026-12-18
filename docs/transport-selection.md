# 技术选型 03 · Rust Server 与客户端通信

**建议稿，待确认。** Tokio + Axum + Tower。命令、查询和回执用 HTTP + JSON，实时订阅复用 WebSocket，文件走有并发限制的 HTTP 流，交互式终端另开二进制 WebSocket。控制、同步和大数据各有容量预算。沿用[总体架构 §3](architecture.md#3-client-runtime-与统一通信架构建议)的客户端接口和[执行契约](execution-contract.md)，不把内部 Agent 协议直接开放给客户端。

本专题解决单台 Server 的工作台通信，覆盖无 GUI Linux 部署。M0 只验证 Server、Web 与 Codex 所需路径，M1 接入文件和终端，M2 验证 Desktop 与飞书。Hub、跨网中继及移动端不在一期交付范围。下文所有路径、字段和阈值均为设计或实验示例，不是已实现接口。

## 1. 运行时和框架

| 选择 | 一手依据及对 Lumo 的影响 |
| --- | --- |
| [Tokio](https://tokio.rs/tokio/tutorial/streams) | 异步运行时，不是 Axum 的竞品。负责监听、异步 I/O、定时和任务调度。进程存活、应用任务状态与网络连接寿命分开 |
| [Axum](https://docs.rs/axum/0.8.9/axum/) + [Tower](https://docs.rs/tower/latest/tower/limit/index.html) | 首选。Axum 基于 Tokio 与 Hyper，使用 Tower 服务及中间件。按 HTTP 入口分别配置会话、请求体、超时、并发和诊断。升级后的长连接另行管控，不能只依赖 HTTP 中间件 |
| [Actix Web](https://actix.rs/docs/server/) | 也能提供 HTTP 与 [WebSocket](https://actix.rs/docs/websockets/)。工厂内初始化的[状态可能是每个 worker 一份](https://actix.rs/docs/application/)，共享运行注册表需在外部构造。合理备选，不因跑分替换已满足需求的 Tokio 与 Tower 组合 |
| 直接使用 Hyper | 可精细控制连接，但需自行组合路由与参数提取。只有框架无法满足实测连接或流量控制时再考虑下沉 |

传输模块只调用应用用例，不持有业务调度权。请求断开只取消网络等待，不能推断命令没提交，已受理的工作不依赖请求任务继续存活。会话、订阅与运行分别取消。阻塞扫描、Diff 计算等要限制并行度；[spawn_blocking](https://docs.rs/tokio/latest/tokio/task/fn.spawn_blocking.html) 中已启动的工作不能靠 abort 停止，长期阻塞循环另行管理。停止和审批不能等待大文件工作池或排在所有流式输出后面。

## 2. 协议的实际取舍

HTTP 和 WebSocket 是传输选择；资源式 REST、命令式操作、JSON-RPC 是接口表达；JSON 和 Protobuf 是编码或契约选择。不能把它们视为同一层的互斥选项。

| 组合 | 最强理由 | 一期取舍 |
| --- | --- | --- |
| HTTP 命令和查询 + WebSocket 订阅 | 订阅暂不可用时仍可查询或控制已知目标；一条连接可动态增减订阅并回传应用进度 | **推荐**。代价是处理跨通道乱序、维护两类连接状态、在客户端安排 HTTP 并发 |
| 单 WebSocket + 请求关联 | 一套长连接与鉴权，适合双向交互，未来反向连接方便 | 可以做，但必须自己安排优先级、回执查询和恢复。已经写入同一有序流的进度不能被后续业务回执超越。读写分开不等于回执能及时到达，见 §6 |
| HTTP + [EventSource / SSE](https://html.spec.whatwg.org/multipage/server-sent-events.html) | 单向文本流、自动重连，对只读事件面板很合适 | 单个 EventSource 的 Last-Event-ID 不是各视图已成功应用的位置。动态订阅和 ACK 还需反向请求。可自行补足，但终端仍要双向流，不再维护并行 SSE 入口 |
| [JSON-RPC 2.0](https://www.jsonrpc.org/specification) over HTTP 或 WS | 统一 method、params、id 与错误结构，适合异构方法调用 | 请求 id 不提供业务幂等与持久回执，notification 不返回响应。只为包装 Lumo 命令再增加一层方法和错误定义收益有限。Agent 侧原有协议不受影响 |
| [gRPC](https://grpc.io/docs/what-is-grpc/core-concepts/) / [gRPC-Web](https://github.com/grpc/grpc-web#streaming-support) | 强类型服务定义、代码生成、原生双向流 | 原生 gRPC 能做双向流；官方 gRPC-Web JS 客户端不提供该能力。需为浏览器终端另配通道，不作为一期统一方案 |
| [Connect + Protobuf](https://connectrpc.com/docs/protocol/) | 最值得保留的备选。类型和服务一起生成，适合未来独立 SDK 与多语言入口 | [Connect Web](https://connectrpc.com/docs/web/streaming/) 的客户端流与双向 RPC 可经 WebSocket，[Rust 侧](https://connectrpc.com/docs/rust/streaming/)需启用相应支持。每个此类 RPC 各有连接；可设计一条 Watch RPC 在内部复用订阅，仍需自管游标、回执和流量。当前 [connect-rust](https://github.com/connectrpc/connect-rust) 标明 pre-1.0。若要向多语言独立发布服务定义，或生成链维护成本明显上升，再与首选做同场景对照 |

**不按每个对话开连接。** Client Runtime 在一个客户端实例内按 Server、访问身份和授权范围复用事件连接。每个订阅有自己的目标、游标和流量窗口。不同浏览器标签页、独立应用进程不假定共享连接。受限视图的订阅不可混用。

## 3. 一套业务接口，分流传输

| Client Runtime 操作 | 一期载体示例 | 必须保持的语义 |
| --- | --- | --- |
| connect | 已配对后读取 GET /api/v1/hello | 校验 serverId、epoch、协议范围和获准能力。地址、连接代次、协议版本与数据代次互不代替 |
| submit | POST /api/v1/commands | 带业务 requestId 与目标前置条件。请求短时返回处理进度，不等模型结束。不要让请求重试中间件重放写操作 |
| receipt | GET /api/v1/receipts/{requestId}，同时核对原服务和原代次 | 只查当前身份获准的原处理记录。无结果、超时或代次不符不能作为重发许可 |
| query | 只读资源 GET；大列表分页 | 不唤醒会话、不启动任务、不改变队列。大型查询另受预算限制，不能与控制请求抢光名额 |
| watch | /api/v1/events 升级 WebSocket，JSON 消息 | 只承载订阅、增量、确认、重新同步和连接控制。审批与停止仍走 submit，不建立第二条写命令路径 |
| Desktop / Web 文件、附件与大 Diff | 有界 HTTP 上传、下载及分页读取 | 小摘要可入视图，正文按需流式读取。上传先取得归属明确的对象引用，提交消息只引用已就绪对象；传输失败不触发派发 |
| 终端 | 创建与关闭走 submit，另开 /api/v1/terminal 的 WebSocket | 每个已附着终端独立双向流，二进制传原始字节，控制消息区分附着、窗口尺寸与退出。断线不回放输入，不按相同路径自动新建进程 |

### 3.1 停止时序：命令状态和任务状态分开

示意请求，不包含身份凭据。准备阶段尚无 Attempt，改用准备代次，不能省略目标条件让 Server 猜测当前运行。

```json
{
  "serverId": "S1",
  "epoch": "E7",
  "requestId": "R1",
  "command": { "kind": "Stop", "runId": "A", "expectedAttemptId": "A1" }
}
```

1. Server 检查当前身份、目标服务与数据代次，按原操作、原目标与内容核对重复请求。新命令才检查尝试仍有效，提交停止状态、暂停队列、回执与待中断操作。重复请求经授权后返回既有进度，不能因 A 已停止而重新执行。
2. [HTTP 202](https://www.rfc-editor.org/rfc/rfc9110.html#section-15.3.3) 仅代表接受处理，不保证任务完成。Lumo 自行约定：写入成功后才可返回已持久收件或业务已受理，正文明确区分两者。执行结果从最新运行视图读取。错误用稳定业务码区分目标失效、同键异参、权限变化及数据代次变化。
3. 若 WebSocket 先显示 A 已停止，HTTP 回执后到只补 R1 的进度，不回退运行。若响应丢失，重连查 R1 和 A 的当前视图，不改投新尝试 A2，不自动重发。若事件连接单独中断，HTTP 仍可用时允许核实已知目标并操作，前置条件仍由 Server 复查。
4. 只有连接恢复不表示继续任务或放行队列。若两条路径都不可用，明确提示状态未同步。避免用可能过时的本地按钮替代核实。

### 3.2 事件恢复与慢客户端

推荐消息集：客户端 subscribe、unsubscribe、ack；Server snapshot、delta、resyncRequired、revoked。只给当前连接代次生效，订阅标识不跨代次复用旧的执行资格。

- **快照和增量**：按[架构 §7.2](architecture.md#72-订阅快照与游标)从同一读取位置取得快照与游标，再补齐之后已提交的变化。大历史分段读取。增量携带订阅标识、起止游标和对象版本；应用全部成功且视图与游标一起保存后才 ACK。ACK 仅确认视图进度，不表示业务已执行或飞书已送达。
- **缺口和重连**：客户端统一管理退避，重新核对身份、服务和代次。从最后成功位置恢复，去掉重复批次；缺口优先修复局部，失效时只刷新受影响视图。重启后仍可恢复读取，写操作不随之恢复。
- **订阅级流控**：按未确认字节和批次数量设置每订阅与每连接上限。小批交错发送，优先处理审批等状态。合并可替换的进度，但不能跨过缺失的正文修订或抹掉业务终态。超限时停止继续积累，要求重新同步。若整条连接已经无法写入，不能保证重同步通知送达，应结束连接并让所有受影响的订阅按各自游标恢复。
- **不要堵住主线**：[Tokio 有界通道](https://docs.rs/tokio/latest/tokio/sync/mpsc/)只负责局部容量。提交任务状态不能等待慢订阅者读完。写入路径保留有限变更记录，通知丢失可查证。浏览器[原生 WebSocket 没有接收背压](https://developer.mozilla.org/en-US/docs/Web/API/WebSocket)，bufferedAmount 只反映本端待发字节；库的写缓冲限制也不表示远端已应用。

### 3.3 大流量隔离

- 浏览器先在发起请求前对文件、Diff、日志、历史页等慢请求做**合计**并发限制，控制操作优先。只在服务端排队太晚：浏览器连接可能已占满。§6 的 4 并发仅作为单页原型起点。还要验证多标签页、后台限速和目标 WebView，不能硬编码浏览器总连接数。
- 独立 Node 客户端可以对控制与大传输采用不同连接池。Server 也需独立管理控制、普通读、批量 I/O、数据库写入与订阅预算。单一全局限流队列可能重新造成阻塞。按路由选择[请求体限制](https://docs.rs/axum/0.8.9/axum/extract/struct.DefaultBodyLimit.html)，流式读取仍须累计字节、处理取消和限额；[WS 帧与消息限制](https://docs.rs/axum/0.8.9/axum/extract/ws/struct.WebSocketUpgrade.html)另设。
- PTY 与普通事件不能共用进度合并策略。终端输出缺字节会改变屏幕解析状态。附着流使用有界缓冲；落后过多时提示画面缺口并重新同步或要求重新附着，不能静默拼接损坏的输出。终端视图断线、结束终端、停止 Agent 是三件事。 [终端专项实验](git-pty-selection.md)表明历史输出也能触发客户端向 PTY 的应答。需按附着代次和当前控制权区分历史重建与实时交互。
- 一期优先验证同源回环 HTTP/1.1 + WS，不把 HTTP/2 作为安装前提。[HTTP/2](https://www.rfc-editor.org/rfc/rfc9113.txt) 可以复用流，但仍有连接级流控和 TCP 队头阻塞。若多窗口压力下控制延迟仍不可接受，再评估跨窗口合并调度、HTTP/2 或专用控制路径，不自动双发命令。

## 4. 各入口统一到哪里

- **Web / Desktop**：复用 Client Runtime 和工作台，Server 提供同源 WebUI。遵循[架构 §7.5](architecture.md#75-入口可见性与访问范围)的默认回环监听、Host、完整 Origin、一次性配对、会话 Cookie 及写请求防伪要求。WebSocket 升级核对入口和会话，订阅与终端附着再检查目标权限，撤权即断开并清除受限缓存。桌面壳若使用自有来源，需单独验证接入方式，不放宽浏览器入口。
- **无 GUI Linux**。首次配置支持[本地端口转发](#42-无-gui-linux-首次配置)，部署者也可显式配置 HTTPS 入口。首次访问在受保护的主机管理终端按需取得一次性配对码，浏览器配对后进入设置。转发时核对浏览器实际使用的主机名和端口。经反向代理时明确配置外部来源与受信代理，验证 HTTPS、WebSocket 升级与会话，避免从请求头任意推断外部地址。网络恢复后可重新打开配置页，保存结果未知时先查证。
- **飞书**：本机主动建立 WSS 收事件，主动调用飞书 HTTPS API 拉取消息附件、发送回复与异步更新卡片。详见下节。适配器到 Server 使用同一套受限操作与事件格式，私有进程间通道授予独立实例身份。建议 M2 验证专用本机套接字承载相同 HTTP 与 WS 语义，或私有启动通道配合专用本机接入。不能让浏览器提交飞书操作者上下文，飞书不取得终端通道。
- **后续 Hub 与 Mobile**：复用 connect、query、watch、submit、receipt 的语义，不要求每段连接都用浏览器同样的载体。Server 可以主动向 Hub 建立 WSS 或 HTTP/2 双向流。中继不能接管业务回执、队列或任务。文件与终端若开放也必须经获准路径，不能依赖手机访问主机回环地址。

### 4.1 飞书接入：无需让平台访问本机文件接口

一期按飞书企业自建应用设计。适配器主动建立 WSS 接收事件，通过出站 HTTPS 调用飞书开放 API，并在本机连接 Server。飞书客户端从平台收发消息和附件，整个流程无需公网回调地址、隧道或 VPS。

| 场景 | 由谁发起、数据如何流动 | 限制和依据 |
| --- | --- | --- |
| 平台消息、菜单、卡片 | 本机适配器发起连接，平台沿已建立的 WSS 下发事件。卡片交互按 SDK 响应 | [事件订阅](https://open.feishu.cn/document/server-docs/event-subscription-guide/event-subscription-configure-/request-url-configuration-case?lang=zh-CN)与[卡片回调](https://open.feishu.cn/document/uAjLw4CM/ukzMukzMukzM/feishu-cards/handle-card-callbacks)分别配置为长连接，不选择发往开发者服务器 |
| 用户在飞书发图片或文件 | 适配器从[消息内容](https://open.feishu.cn/document/server-docs/im-v1/message-content-description/message_content?lang=zh-CN)获取资源标识。目标明确后，本机向飞书发起 HTTPS GET，携带匹配的 message_id、资源 key 和类型；响应是二进制流，按本机受限通道交给 Server | [获取消息中的资源文件](https://open.feishu.cn/document/uAjLw4CM/ukTMukTMukTM/reference/im-v1/message-resource/get?lang=zh-CN)要求机器人与原消息处于同一会话，有对应权限，平台上限 100 MB。受限模式可返回 234038；卡片、合并转发子消息等资源受限。不误用仅供该机器人自行上传文件的[下载文件](https://open.feishu.cn/document/server-docs/im-v1/file/get?lang=zh-CN)接口 |
| 返回结果、进度与变更摘要 | 适配器主动发出 HTTPS 请求，调用[回复消息](https://open.feishu.cn/document/server-docs/im-v1/message/reply?lang=zh-CN)或[更新卡片](https://open.feishu.cn/document/uAjLw4CM/ukTMukTMukTM/reference/im-v1/message/patch) | Agent 可直接回复原始输出和完整差异。Diff 面板、文件树和终端仅供工作台使用 |
| 机器人向飞书发送文件或图片（一期支持） | 本机通过飞书 HTTPS API [上传文件](https://open.feishu.cn/document/server-docs/im-v1/file/create?lang=zh-CN)或[上传图片](https://open.feishu.cn/document/server-docs/im-v1/image/create?lang=zh-CN)，无需用户指定。按回复内容类型使用返回的 file_key 或 image_key [发送消息](https://open.feishu.cn/document/server-docs/im-v1/message/create?lang=zh-CN)。图片直接显示，文件从飞书取件 | 文件上限 30 MB，图片上限 10 MB，均不接受空内容。上传前核对内容及原目标，发送前复核原会话与范围。上传不等于送达，投递不明先查证。超限或失败时明确提示原因 |

事件确认不等待附件下载。先按原消息持久收件和去重、固定原始范围与预选归属，及时确认接收；附件取回、校验和正式业务受理分开。下载时不占用数据库事务。文件缺失、超限、下载被拒或模型不支持时说明原因，不能去掉附件后执行文字部分。无明确目标不预取；完成后复核原绑定，不能改投新目标。保留收件顺序，不因附件慢而阻塞独立停止和审批。

核对本机 @larksuiteoapi/node-sdk 1.77.0 的 es/index.js：102571–102648 先通过 HTTP 客户端向平台获取连接配置再建立 WebSocket；67700–67723 的 messageResource.get 发起 GET 并读取流；67673–67692 的 file.create 使用 multipart POST。原 Bridge 的 src/bot.js:51–69、590–599 分别处理回复、更新与长连接。仅核对官方资料和本地代码，未访问实际租户或传输附件。

**部署选择**　是否使用 Cloudflare Tunnel、反向代理或端口映射，由用户按设备和使用环境自行决定。个人电脑可按需配置，公司设备按组织规定选择是否启用。飞书附件收发独立于这些配置。

### 4.2 无 GUI Linux 首次配置

一期支持将服务器的 WebUI 端口映射到操作者电脑的回环地址。推荐在有权限登录服务器的本地终端使用 [OpenSSH 本地转发](https://man.openbsd.org/ssh.1#L)。建立转发在打开网页之前完成。已有端口转发工具也可复用。

1. 部署者在 Linux 上独立启动 Server，确认实际监听地址。建议由管理终端提供可复制的转发示例、浏览器地址与按需生成一次性配对码的入口。转发命令和地址均不包含配对码。SSH 的目标端口使用 Server 实际监听的端口。
2. 假设服务器端口是 `8765`，本地端口是 `18765`。以下端口仅为示例。将 `user@server` 换成自己的 SSH 登录目标，在有浏览器的电脑上运行并保持连接。

```sh
ssh -N -o ExitOnForwardFailure=yes -L 127.0.0.1:18765:127.0.0.1:8765 user@server
```

3. 在本地打开 `http://127.0.0.1:18765/`，按提示配对，配置服务器上的 Agent 和项目。Server 首次启动、设置页与配对均无需桌面应用。已登录 SSH 的用户仍需取得工作台授权。SSH 报端口占用时可换本地端口并同步调整受信来源。建立本地监听后还要验证远端 WebUI 是否可达。
4. 关闭浏览器、断开转发，独立 Server 继续执行。重建转发后核对服务身份和会话有效性，再查询原任务与配置保存结果。若服务也已重启则遵守手动恢复规则。

**浏览器地址**。建议签发配对码时同时确认浏览器使用的完整来源，允许在打开网页前从终端指定本地端口。Server 校验实际 Host 和 Origin。页面使用相对 API 路径，WebSocket 从当前页面地址构造。转发无需改写页面链接，也无需第二个事件端口。浏览器与 Server 可使用不同端口。Cookie 的作用域[不按端口隔离](https://www.rfc-editor.org/rfc/rfc6265#section-8.5)，须避免同主机多个实例的会话冲突。针对高权限工作台建议使用隔离的浏览器环境或独立受信主机名，另验会话绑定与撤销。

**本机隔离验证**。在 macOS 上用系统 OpenSSH 客户端、临时 SSH 服务、Chrome 153.0.8010.12 和模拟 WebUI 实测本地 53377 到服务端 53378。首次加载、一次模拟配对、一次配置保存和 WebSocket 成功。断开并恢复 SSH 后重新打开，读回原配置，第二次 WebSocket 读到的计数从 22 增至 34。两次均校验浏览器看到的 Host 及写请求和 WebSocket 的 Origin。另一次先占用本地端口，SSH 明确报错并以 255 退出。释放端口后重试，配置读写与 WebSocket 重连再次通过。两端均在同一台机器，配置保存在内存中。本实验未验证 Linux、真实授权和持久化。

## 5. 契约与演进

推荐沿用[选型 02 §4](monorepo.md#4-跨语言契约)：公开 Rust 类型 → Schemars → JSON Schema → TS 类型与 Ajv 校验器。类型单一来源不意味着自动定义路由、错误与版本行为。另用受控操作目录登记方法、路径、所需能力、请求与响应类型、是否改变状态，生成或检查客户端调用映射。生成器不读取私有存储、执行接口和 Agent 的原生消息。

先核对支持的主版本与功能范围，再接入订阅。写命令拒绝未知操作和无法理解的目标条件。读侧可忽略明确允许扩展的展示字段；不能理解影响状态的增量时，不前移游标，要求兼容快照或升级。不把协议主版本、服务数据代次、业务版本、订阅游标混为一谈。校验原始消息重复键及数字精度。若日后迁移到 Connect，应改为单一 IDL 来源，不能依赖 [ProtoJSON](https://protobuf.dev/programming-guides/json/) 自动解决字段演进。

## 6. 隔离实验与反例

macOS arm64，Rust 1.92.0、Tokio 1.54.1（2 个工作线程）、Axum 0.8.9，调试构建，全部使用临时进程和回环随机端口。实验只测通道行为，没有接入 Lumo、真实 Agent、数据库、飞书或 TLS。数字是复现场景的观察值，不是性能预算，也不能用来给框架排序。

### 6.1 同一条 WebSocket 能接到停止，回执能写出去吗

Rust 测试客户端与 Server 同进程。服务端把 WebSocket 拆成读写任务，在同一个写路径上依次发送进度和回执。用 32 KiB 二进制消息模拟输出，分别测试空闲、只发 4 条、发送到一次写入等待超过 15 ms。后两组客户端自发送模拟停止起约 200 ms 暂停读取 WS，但仍能独立发起 HTTP。服务端收到 WS 停止后通知写任务发送回执。再用新 HTTP 连接分别 POST 设置内存标记、GET 查回该标记，之后观察 WS 写入能否在额外 40 ms 内完成。各 20 次，未做持久化。

| 场景 | WS 停止到服务端读到，中位数 | 观察期内 WS 回执写入完成 | 独立 HTTP POST 中位数 | 独立 GET 中位数 |
| --- | --- | --- | --- | --- |
| 空闲 | 0.137 ms | 20/20 | 0.566 ms | 0.453 ms |
| 最多 4 条 | 0.123 ms | 20/20 | 0.445 ms | 0.428 ms |
| 写入遇阻 | 0.374 ms | 1/20 | 1.093 ms | 0.466 ms |

结论：上行仍可读，不能推断下行回执能及时写出。限制在途输出有用，但写入成功也不等于客户端应用成功。两组慢读都在约 200 ms 后才读取业务回执，这是测试设定，不是协议固有延迟。这里不是同一个业务命令双发，两个探针只测各自路径。

### 6.2 HTTP 控制也会被同源慢请求挤占

在 [Node HTTP Agent](https://nodejs.org/api/http.html#class-httpagent) 上限 2 的合成池里，同时提交两个延迟 200 ms 的 GET，再发控制 POST。共池 POST 中位数 206.4 ms，独立控制池 1.6 ms，只允许一个慢请求时 1.7 ms，各 10 次。浏览器不能直接照搬 Node 的连接池配置。

再用 Chrome for Testing 153.0.8010.12 无头模式，在同源回环 HTTP/1.1 页面发起慢 GET，约 20 ms 后发控制 POST。第一组同时发 2、6、8 个慢请求时，POST 中位数分别为 2.65、187.8、185.6 ms。第二组固定每轮总共 8 个慢请求，每个异步等待 200 ms 返回短正文；只改变页面侧同时在途的数量，交替执行，每档 10 轮。

| 8 个请求的并发上限 | 控制 POST 中位数 | 全部慢请求完成中位数 |
| --- | --- | --- |
| 8 | 186.6 ms | 410.9 ms |
| 4 | 1.9 ms | 411.7 ms |
| 2 | 1.1 ms | 818.1 ms |

在这一组实验里，4 个并发既避免了控制请求的明显排队，又没有明显拉长整批耗时。**慢请求用来占用连接，不是文件吞吐测试**。多标签页、真实文件、网络栈和不同设备可能改变结果，参见 [HTTP/1.x 连接管理](https://developer.mozilla.org/en-US/docs/Web/HTTP/Guides/Connection_management_in_HTTP_1.x)。

### 6.3 SSE 原生重连和应用游标不同

用同版 Chrome 的 EventSource 接收 id 为 1、2 的两条消息。客户端只把 1 记为已应用，故意不提交 2，服务端正常结束响应，浏览器自动重连并由服务端回显 Last-Event-ID。5/5 次 JS 已收到 2、应用只提交 1、重连头为 2。若只按这个头返回 2 之后的数据，就会跳过未应用的 2。这不是 SSE 缺陷；改用 SSE 也得单独管理每个视图的应用进度。

## 7. 接口冻结前的验收

- **M0**：HTTP 断在提交前、提交后与响应途中，确认回执只查原目标，不重放任务。WS 中断时可查证已知目标，反过来收到事件也不能推断某个请求的处理结果。模拟断线、撤权、跨代次和两个订阅中仅一个变慢，覆盖[同步反例](architecture.md#74-设计验证场景)。
- **M0–M1**：并发输出、状态写入、文件流、慢客户端同时施压。分别测点击至请求发出、服务端收件、事务提交、回执可见与实际停止；观察 P95、内存、积压和重同步次数。加入多标签页、Ubuntu 20.04 及以上环境与实际磁盘。
- **M1–M2**：终端断线、重连和输出溢出不重放输入；终端流与上传不挤占停止和审批。验证桌面 WebView、飞书独立身份和限流下回执追踪。退出客户端不能使 Server 任务停止。
- **重新选型条件**：预期多个独立实现方需同时获得语言原生 SDK 时，先试 Connect + Protobuf。若只是一个接口的字段变化，先验证现有生成链和兼容规则，不引入第二套长期维护的通信协议。
