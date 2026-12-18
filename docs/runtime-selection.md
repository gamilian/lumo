# 技术选型 01 · 核心语言与运行时

**已确认：Rust 核心，TypeScript 客户端。** Server、Local Runner 和 Agent Runtime 使用 Rust。Client Runtime、Web 与桌面界面、独立飞书适配器使用 TypeScript。Go 已排除，第 4 节仅保留此前的对照实验。

一期在 Lumo 内部统一 Agent Adapter 契约。Codex 直连 App Server，Pi 直连 RPC，Claude Code 采用 ACP v2，DSH 和 Antigravity 通过 ACP 接入。Codex 与 Pi 的 ACP 实现成熟并通过第 8.2 节验收后，再统一接入。[Web 与桌面工作台](frontend-selection.md)采用 Vue 3。[macOS 桌面宿主](desktop-selection.md)采用 Tauri 2。Linux Server 随附 WebUI，支持无桌面配置。其余技术选型见各专题。依据为 [PRD §4](prd.md)、[架构 §1、§5–6、§9](architecture.md)、[执行契约](execution-contract.md)和[已确认的一期范围](design-review.md)。

## 1. 取舍依据

一期的主要工作是协调本机程序：核对目标、受理输入、持久记录命令、处理并发、对接流式事件，以及向多个入口提供一致的操作结果。模型推理大多不在 Server 内完成。取消无人值守工作树删除后，一期也不再需要围绕文件系统快照选择主语言。首先比较完成同等功能需要维护多少协议和进程，其次看资源与交付成本。

| 比较方案 | 对 Lumo 有价值的能力 | 主要代价与适用条件 |
| --- | --- | --- |
| TypeScript + Node.js | 可直接使用 Claude Agent SDK、ACP 与飞书 Node SDK。Web 和服务端可以共用命令结构、版本检查与测试样本 | 必须隔离阻塞操作，验证原生依赖和运行时分发。未采用 Node.js 作为 Server 运行时 |
| Rust + TypeScript 客户端 | 可单独分发本机核心，ACP 有 Rust 库，Tokio 支持异步进程管理，有可选 PTY 库 | 必须明确 Claude 和飞书的接入路径。需要跨语言契约、原生构建链、异步取消与进程回收测试。独立运行核心不代表所有适配器都无需 Node |
| TS 主机 + 局部原生模块 | 仅替换已证明达不到要求的终端、进程或计算模块，保留原业务模型 | 原生扩展需要分平台交付；独立进程还要处理握手、版本、断线、重启和未决结果。没有证据前不引入第二套核心运行时 |

**选择 Rust 的原因**：核心服务可独立交付，不依赖桌面窗口或通用 Node 网关。Rust 能直接接入 Codex、Pi 和 ACP。Claude 使用现成 ACP 适配器，飞书留在独立 TS 客户端，降低了跨语言接入成本。是否能省去一个转接进程取决于选用的 SDK 和所需能力，不应把语言和协议绑定。原 bridge 的 JS 发现逻辑、卡片渲染及测试样本可以逐项迁移，不能把原有飞书状态存储直接当作 Lumo 的领域模型。

## 2. 五种 Agent 和飞书的实际约束

| 接入 | 一手依据 | 对选型的影响 |
| --- | --- | --- |
| Codex | [App Server 文档](https://developers.openai.com/codex/app-server/)列出默认 stdio JSONL 和双向协议 | Rust 与 TS 均可直连。关注轮次关联、并发请求、审批和取消，无须为此引入 TS 中转进程 |
| Claude Code | [Agent SDK 概览](https://code.claude.com/docs/en/agent-sdk/overview)列出 Python、TypeScript 及其他语言调用 CLI 的路径；[TS 接口](https://code.claude.com/docs/en/agent-sdk/typescript)提供权限回调及中断控制 | Lumo 已选 Claude Agent ACP 的 v2 路径，官方 SDK 由适配器调用。见 §7 |
| Pi | [RPC 文档](https://github.com/earendil-works/pi/blob/v1.10.0/packages/coding-agent/docs/rpc.md)说明 JSONL 子进程协议和 TypeScript RpcClient | Rust 直连 Pi RPC，按版本核对命令与事件语义 |
| DSH | 本机版本仅走 ACP，限制见[会话调研](agent-sessions.md)；[ACP 传输规范](https://agentclientprotocol.com/protocol/v1/transports) | 传输不限定主语言。仍要验证原目录恢复、并发请求与用量上报 |
| Antigravity | [架构 §5.3](architecture.md)明确使用专用 ACP 适配器。ACP 同时提供 [TypeScript](https://agentclientprotocol.com/libraries/typescript) 和 [Rust](https://agentclientprotocol.com/libraries/rust) 库 | 与 DSH 共用连接及编解码，按版本分别探测能力。协议存在不等于已验证运行中分叉 |
| 飞书 | [服务端 SDK 概述](https://open.feishu.cn/document/server-docs/server-side-sdk?lang=zh-CN)列出官方支持语言，未列 Rust；已有 [Node SDK](https://github.com/larksuite/node-sdk) | 飞书使用独立的 TS 适配器，复用现有卡片经验。它持有独立身份，不承担任务调度 |

## 3. TypeScript 客户端与可选 Node.js 运行时

- **目标版本**。按 [Node 发布计划](https://github.com/nodejs/Release/blob/main/schedule.json)和[版本状态](https://nodejs.org/en/about/previous-releases)，26.x 支持期计划至 2029-04-30，24.x 至 2028-04-30。仅为飞书适配器及前端工具链优先验证 26.x，具体版本待测。当前工作机安装的 24.16.0 仅作已有行为对照。如果必需依赖在 26.x 有可复现的阻塞问题，再评估短期使用 24.x，不默认长期维护双版本。
- **目标平台**。按 [Node 26 构建支持表](https://github.com/nodejs/node/blob/v26.x/BUILDING.md)，macOS arm64 和 glibc Linux x64、arm64 是 Tier 1，macOS x64 为 Tier 2。建议先验证 Apple Silicon 和 Ubuntu 20.04 及以上版本的直接安装环境。Intel Mac 需额外验证，Node 的最低系统要求不代表 Lumo 全套依赖的最低要求。按启用的适配器提供所需运行环境，不把 Node.js 作为 Rust Server 的启动条件。
- **类型与协议**。使用 [TypeScript strict](https://www.typescriptlang.org/tsconfig/strict.html)，独立执行类型检查，产出可运行的 JS。Node 的[类型擦除](https://nodejs.org/docs/latest-v26.x/api/typescript.html)不执行类型检查。跨进程与网络输入仍需按协议版本运行时校验。共享模块不能依赖 Node 文件、进程、数据库或 SDK；浏览器不能因共享代码获得执行能力。
- **执行与响应**。Rust Server 持有写入权、队列和状态转换，Local Runner 是内部执行模块。对扫描、Diff 和流式事件采用有界缓冲，停止和审批不能排在大量输出之后。飞书适配器单独管理平台连接，不承担任务调度。
- **终端**。[选型 08](git-pty-selection.md)建议先验证 pty-process 异步接口，保留 portable-pty 备选。M1 验证终端会话的单一持有者、窗口关闭、重连、尺寸变化、退出与工作树占用。

## 4. 本机实验：进程退出后还有输出吗？

后续 [07 · Agent Runtime 与子进程管理](agent-runtime-selection.md)补充 Tokio 异步读写、诊断输出阻塞、跨进程组后代和停止时的证据。

macOS 14.8.3 arm64，Node.js 24.16.0、Go 1.25.5、Rust 1.92.0。三个宿主启动相同的 Node 合成程序：它启动一个继承标准输出的后代，随即正常退出；后代等待 200 ms 后写入 `last` 并退出。每个配置运行 5 次，以宿主开始启动直接子进程为计时起点。

| 宿主与读取方法 | 5 次观测结果 |
| --- | --- |
| Node，监听 exit、stdout、close | 每次顺序都是 exit → last → close。exit 为 26–45 ms，close 为 255–271 ms |
| Rust，独立取出 stdout，先 wait 再读取至 EOF | wait 为 26–42 ms，EOF 为 252–276 ms，5 次均收到 last |
| Go，Cmd.Run 复制 stdout 到 bytes.Buffer，WaitDelay 为零 | 252–268 ms 后返回，5 次均收到 last |
| Go，同上但 WaitDelay 设为 80 ms | 109–121 ms 后均返回 ErrWaitDelay，均没有收到 last |

这项实验比较不同 API 的完成条件，不比较语言速度。Rust 样例仅写一行，实际适配器必须并行排空输出，避免管道写满。Go 的 80 ms 仅用于构造实验，不是推荐配置。没有在 Linux、Node 26、真实 Agent 或 PTY 上复测。

[Node child_process](https://nodejs.org/docs/latest-v26.x/api/child_process.html) 区分信号、退出和流关闭；[Go os/exec](https://pkg.go.dev/os/exec) 说明默认取消操作与 WaitDelay 的范围；[Rust Child](https://doc.rust-lang.org/std/process/struct.Child.html) 不会因句柄释放自动等待，[Tokio Command](https://docs.rs/tokio/latest/tokio/process/struct.Command.html) 的 kill_on_drop 是可选行为。

**对 Lumo 的要求**：将协议轮次终态、直接进程退出、输出是否完整、后台写入者是否退出分别记录。长期复用的 Agent 可以完成一轮而不退出。反过来，进程退出也不足以证明输出齐全或工作树无人使用。收尾超时应标记缺失或待核实，不自动重放，不仅凭超时解除目录占用。

## 5. 实施前的验证

| 阶段 | 必须验证 | 结果如何影响决定 |
| --- | --- | --- |
| M0 前 | 在 macOS 和 Linux 验证 Rust Server 独立启动、进程退出与输出收尾；在未安装可选适配器时完成最小链路 | 核对核心分发依赖和进程持有方式 |
| M0 | 并发流式输出、持久化与文件事件叠加，记录停止受理、审批响应 P95、内存和积压，验证主线契约 | 调整缓冲、调度与阻塞操作的执行位置 |
| M1–M3 | 验证终端、子进程收尾、飞书适配器运行时及五种 Agent 的双向控制与恢复 | 对照 §8.2 建立驱动能力和兼容性基线 |

语言和驱动方向已确定，接口冻结仍取决于验证结果。桌面宿主已选 Tauri 2，Server 框架和数据库见各自的选型建议。

## 6. Rust 主机的实际代价

**已确认的职责划分**：Server、Local Runner、主线状态和持久化只在 Rust 实现。Web、Desktop 界面、Client Runtime 和飞书适配器使用 TypeScript。桌面壳退出不停止 Server。Lumo 不需要为此让所有 Agent 经过同一个 Node 网关。

| 场景 | Rust 主机多出的工作 | 如何限制成本 |
| --- | --- | --- |
| Claude Code | [CLI](https://code.claude.com/docs/en/cli-reference) 支持 stream-json，但交互控制要逐项验证 | 采用 ACP v2，验证 [Claude Agent ACP](https://github.com/agentclientprotocol/claude-agent-acp)，复用 Rust ACP 客户端。只有实测缺少必要能力才考虑直连 CLI 或自建 TS SDK 桥，详见 §7 |
| 飞书长连接 | 若坚持全部 Rust，需要验证其他库的收件、回调、重连及版本兼容 | 保留现有独立适配器。进程分离本就是架构要求，语言变化主要增加契约联调及运行时分发 |
| Server 到 Web、Desktop、飞书 | 共享 TS 类型不能直接用于 Rust，双方需要核对可选值、错误、整数精度、联合类型和版本 | 从一份契约生成类型，例如 [ts-rs](https://docs.rs/ts-rs/latest/ts_rs/)。用同一批 JSON 样本验证实际编解码。业务决策只由 Server 作出 |
| 进程和状态 | 长期持有子进程、输出流、审批等待与停止之间存在并发。取消异步任务不能代替核实进程已停 | 每个会话有明确持有者，经消息提交控制意图。事务内仅完成短状态变更，事务外执行 I/O。与 TS 实现遵守同一执行契约 |
| 分发与调试 | 两套工具链、按平台构建产物、跨进程日志与升级配套。若使用 TS 桥，新增桥断线后的未决结果处理 | 仅安装已启用的可选适配器。按 requestId、attemptId、effectId 关联日志。Tauri 可参考[外部程序打包要求](https://v2.tauri.app/develop/sidecar/) |

**最小验证**：以 Rust 直连 Codex 做对照，重点验证 Claude。让 Claude 在待审批时停止、运行中补充输入、重连后找回原会话，并模拟适配器在发送标记后退出。逐项检查请求归属、是否误发第二轮、未决结果与是否重复执行。比较不启用飞书和 Claude 时的核心安装体积、常驻内存，以及两者都启用后的完整进程树、升级和恢复成本。上述验证尚未执行。

## 7. Claude Code 采用 ACP v2（已确认）

Lumo Server → Rust ACP 客户端 → 独立的 claude-agent-acp → Claude Agent SDK → Claude Code。客户端共用 DSH、Antigravity 的 ACP 传输基础，每个 Agent 独立协商能力、管理进程和会话。Lumo 不直接维护 Claude 专用 TS 桥。此路径不依赖 Anthropic 将来是否推出 Rust Agent SDK。

- [v0.117.1 发布资产](https://github.com/agentclientprotocol/claude-agent-acp/releases/tag/v0.117.1)已有 macOS 与 Linux 的 x64、arm64 版本。[该版说明](https://github.com/agentclientprotocol/claude-agent-acp/blob/v0.117.1/README.md)明确独立包包含适配器和 Claude CLI，无需另装 Node.js。此结论不适用于 npm 安装方式，也不意味着飞书适配器不需要 Node。正式分发前另核对 CLI 分发与[账号接入要求](https://code.claude.com/docs/en/agent-sdk/overview)。
- [v0.117.1 协议说明](https://github.com/agentclientprotocol/claude-agent-acp/blob/v0.117.1/docs/air-extensions.md)与[该版 v2 实现](https://github.com/agentclientprotocol/claude-agent-acp/blob/v0.117.1/src/v2/session.ts)显示，忙时普通 prompt 可以在工具边界追加；存在待决审批或提问时可能延后。与 v1 专用追加扩展分开处理。该版本将 v2 标为预览。固定适配器和客户端兼容组合，握手核实 v2，不静默降级。只在能核对原尝试及追加语义时发送追问，其余普通输入保留在 Lumo 队列。
- 优先实测工具审批、提问、停止、流式终态、工作树原路径恢复、会话目录兼容与断线核实。模型、压缩、用量、分叉和目标按实测能力提供。即使未来出现官方 Rust Agent SDK，也先验证功能收益和历史兼容性；新旧驱动并存期间按原会话记录选驱动，不静默替换。

## 8. Codex 与 Pi 先直连原生协议，待 ACP 成熟后统一（已确认）

**内部统一 Agent Adapter 契约，外部按能力选择协议。** Claude Code 采用 ACP v2。Codex 直连 App Server，Pi 直连 RPC。DSH 与 Antigravity 的版本按各自握手结果核实。每个 Agent 一期只维护一个默认驱动，不自动切换协议重试。以下核对基于[注册表](https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json)、固定版本源码与文档，本机 CLI 为 Codex 0.177.3、Pi 1.10.0，未执行在线 Agent 集成测试。

| 比较 | ACP 的收益 | 对 Lumo 的代价或风险 |
| --- | --- | --- |
| Codex | [codex-acp 2.14.1](https://github.com/agentclientprotocol/codex-acp/blob/v2.14.1/README.md)支持 v2，封装审批、模型选项、分叉、用量和后台任务。可共用已有 ACP 接入 | 适配器仍启动 App Server。多一层版本映射和中断边界，部分能力依赖私有扩展。普通 v2 prompt 可能在原轮结束后启动新轮 |
| Pi | [pi-acp 0.0.36](https://github.com/svkozak/pi-acp/blob/v0.0.36/README.md)提供流式输出、工具呈现、会话映射和追加扩展 | [initialize 源码](https://github.com/svkozak/pi-acp/blob/v0.0.36/src/acp/agent.ts)明确只支持 ACP v1。底层仍启动 Pi RPC。不能把 JSON-RPC 2.0 当成 ACP v2。另有 [pi-atlas 的 v2 实现](https://github.com/Menghuan1918/pi-atlas/tree/main/extensions/pi-acp-v2)，按其说明需从源码运行，未作等价验证 |

### 8.1 追加与停止的关键差异

- **Codex**。[App Server](https://developers.openai.com/codex/app-server/) 的 turn/steer 强制携带 [expectedTurnId](https://github.com/openai/codex/blob/rust-v0.177.3/codex-rs/app-server-protocol/schema/json/v2/TurnSteerParams.json)。旧轮次的追问不会自行变成新一轮。turn/interrupt 的响应与 turn/completed 的终态分开处理。直连需自行维护协议版本、请求映射和事件转换。
- **反例**。A 在运行，B 已排队。发给 A 的追问 S 抵达时 A 刚好结束。[codex-acp 的普通 v2 prompt](https://github.com/agentclientprotocol/codex-acp/blob/v2.14.1/docs/steering.md)可自行启动新轮，S 就可能排到 B 前面。文档另列的专有追加扩展允许请求空闲时交回客户端处理，但不能据此假定标准 v2 prompt 提供同等约束，或能锁定指定轮次。
- **Pi**。[原生 RPC 命令](https://github.com/earendil-works/pi/blob/v1.10.0/packages/coding-agent/docs/rpc-commands.md)区分 steer、follow_up、clear_queue、abort、fork、clone、compact 和状态查询。业务队列只归 Lumo 管理。steer 返回 queued 不是已经执行的证据，不能假设 Pi 支持 Codex 式的预期轮次检查。停止时先阻止新追加，核实在途请求、原生队列和取消结果，避免已送达的追加残留到下一轮。[生命周期](https://github.com/earendil-works/pi/blob/v1.10.0/packages/coding-agent/docs/rpc.md)区分 agent_end 和 agent_settled；未启动的 handled 输入不能一直等待终态。
- **通用约束**。[ACP v2 生命周期](https://agentclientprotocol.com/protocol/v2/prompt-lifecycle)允许适配器立即插入或暂存 prompt。前台 idle 与后台工作可同时存在。协议统一不代替 Lumo 对版本、轮次、送达、停止和资源占用的判断。

### 8.2 统一 ACP 的切换条件

Codex 和 Pi 分别用同一组场景对照原生驱动与候选 ACP 驱动。两者均通过后再统一 ACP。仅发布新版、声明支持 v2 或能完成基础对话不算通过。

1. **协议与能力**：实际协商到 ACP v2，模型、工具审批、提问、用量、压缩与分叉等已交付能力不退化。对必要扩展记录版本要求。
2. **控制权**：在原轮结束、审批等待、停止和断线时注入追问，不能误开新轮、越过 Lumo 队列或在下一轮执行残留输入。送达不明先查证。
3. **历史与恢复**：验证旧会话定位、工作树目录兼容、恢复与历史版本隔离。保留原驱动信息；不能直接恢复时明确让用户选择，不静默换驱动重发。
4. **交付与维护**：在 macOS 和 Linux 核对安装、兼容版本、升级回退和故障定位成本。统一后仍由 Lumo 管理任务、队列和恢复。新增其他 Agent 优先评估 ACP。

### 8.3 现在抽象什么

M3 从 Claude Code 接入开始实现一份共享的 AcpV2Driver，见[架构 §5.3](architecture.md#53-五个重点-agent-的接入)。先用 Claude 和模拟 ACP 对端验证多实例隔离、同一连接上不同会话的事件归属、提示已接收但尚未完成、等待审批时追加、取消和迟到事件。无需为 Codex、Pi 提前维护第二套驱动。

[ACP Rust SDK](https://docs.rs/agent-client-protocol/latest/agent_client_protocol/) 当前将 v2 放在 `unstable_protocol_v2` 功能下。v1 从活动会话读取更新，v2 的更新和交互请求由连接级处理器接收。把版本差异隔离在协议驱动内，锁定通过测试的依赖版本；不能把 prompt 已接收当成运行已完成。未来对新 Agent 的适配先复用共用驱动，只有标准能力不足时才补专有映射。

## 9. DSH 与 Antigravity 的 v2 握手核对

**当前不能只保留 v2**。在 macOS arm64 上为每次握手启动独立进程，使用临时 HOME、临时工作目录和最小环境，不提供模型凭据。分别发送标准 v2 初始化（protocolVersion 为 2，携带 info、capabilities）、同时附带旧字段的 v2 请求，以及标准 v1 对照。仅调用 initialize，不创建会话、不执行任务。下表数字均为返回的 protocolVersion。

| 本机版本与启动方式 | 标准 v2 | v2 兼容字段 | v1 对照 | 本次声明的会话能力 |
| --- | --- | --- | --- | --- |
| DSH 0.2.2-rc.5，`dsh --profile acp` | 1 | 1 | 1 | list、resume、close |
| Antigravity CLI 1.5.29，`agy acp` | 1 | 1 | 1 | list、load、resume、close、fork、additionalDirectories |
| 同版 `agy acp --process-per-session` | 1 | 1 | 1 | 同上 |

- [ACP 迁移规范](https://agentclientprotocol.com/protocol/v2/migration#version-negotiation)允许旧 Agent 收到 v2 请求后选择 v1。v2-only 客户端此时必须断开，不能用 v2 继续发送。兼容 v1 时若依赖旧字段声明的能力，重新建立连接并用完整 v1 参数初始化。
- [DSH 发行标签](https://registry.npmjs.org/-/package/@deepseek-ai%2fdsh/dist-tags)核对时 latest 为本机版本。另静态检查 next 0.3.0-rc.1 的 [ACP 入口](https://unpkg.com/@deepseek-ai/dsh-acp@0.3.0-rc.1/src/index.ts)和[依赖声明](https://registry.npmjs.org/@deepseek-ai/dsh-acp/0.3.0-rc.1)：初始化直接返回其 [SDK 1.4.0 的常量 1](https://unpkg.com/@agentclientprotocol/sdk@1.4.0/dist/schema/index.js)。未安装或执行 next。
- [ACP 注册表](https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json)中 Antigravity 版本与本机一致，推荐启动参数包含 --process-per-session。[Google 文档](https://antigravity.google/docs/cli/acp/)说明了 ACP 入口。结论仅针对上述版本与启动方式。能力声明不能证明实际控制、恢复或分叉行为。

### 9.1 ACP 实施顺序（已确认）

- **M0–M2**：M0 定义统一 Agent Adapter 契约，用 Codex App Server 验证主线。仅保留协议版本与能力协商的设计，不提前实现 v1 兼容层。
- **M3**：先用 Claude Code 实现并验证共享 AcpV2Driver。重新核对 DSH、Antigravity 的目标发布版本，分别测试 v2 握手、审批与回答、停止、并发输入、恢复及旧会话兼容性。Claude Code 必须使用 v2，不静默降级。
- **按结果决定**：两者均通过且旧会话有迁移安排时，直接省去 v1。若只有一个仍需要 v1，就只覆盖该 Agent 所需操作。若两者都需要，共用一份最小兼容层，不另建调度和业务状态机。版本声明不能代替行为验证。
- **退出条件**：若已经交付 v1，待所有依赖 v1 的实例都有经验证的 v2 路径，且旧会话迁移或最低版本策略明确后再移除。此决定独立于 Codex 与 Pi 是否改用 ACP。
