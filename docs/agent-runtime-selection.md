# 技术选型 07 · Agent Runtime 与子进程管理

**建议稿**。在 `lumo-runner` 中使用 Tokio 管理本机 Agent 连接。每条连接有一个负责整个生命周期的任务，标准输入、协议输出和诊断输出各自独立处理。建议用 tokio-util 辅助帧解析和任务收尾，用 nix 封装 Unix 进程组操作。沿用 [01 已确定的五种 Agent 驱动方向](runtime-selection.md)和[架构 §5](architecture.md#5-agent-runtime-与-adapter-架构建议)。本文不改变 [19 个执行契约场景](execution-contract.md)。

## 1. 连接如何组织

| 职责 | 建议实现 | 需要保留的证据 |
| --- | --- | --- |
| 选择会话 | Agent Runtime 按需启动，同一原生会话的获取、恢复和回收串行化。M0 优先每个活动会话独占一条连接，按真实协议能力决定后续共享 | 服务身份、数据代次、实例配置版本、原生存储、会话标识、工作区和当前使用者 |
| 托管进程 | 每条自管连接由唯一任务持有 [Tokio Child](https://docs.rs/tokio/1.54.1/tokio/process/struct.Child.html)，启动后取出标准流。持续等待进程退出，响应关闭指令。SDK 自管的进程仅使用其公开的生命周期接口 | 连接代次、进程归属、启动和退出结果、标准流完成情况 |
| 协议驱动 | 先就绪接收端与请求登记，再发起握手和执行。原生请求 ID 在连接代次内匹配。交互请求、通知和终态独立接收 | Attempt、原生轮次、请求对应关系、实际投递及执行证据 |
| 应用提交 | Agent Runtime 向应用层报告事实。由 Server 核对执行权并提交状态、队列与回执 | 按 INV-E1 在调用前持久化 `MarkSending`，旧代次结果仅补记原尝试 |

浏览历史和浏览器重连不启动 Agent。用户关闭 Tauri、关闭 WebUI 或断开 SSH 端口转发，只影响入口。Server 独立运行。M0 不引入共享进程池，空闲连接只有在确认会话可恢复、未被占用且无未决结果后才可释放。长时间等待审批的连接也占资源。无法确认资源归属时保留占用，显示原因。

## 2. 选型依据与实现边界

| 技术 | 采用建议 | 原因 |
| --- | --- | --- |
| [tokio::process::Command](https://docs.rs/tokio/1.54.1/tokio/process/struct.Command.html) | 自管子进程用 `spawn`，标准流分开处理。可执行路径、参数、工作目录和必要环境逐项指定 | 与拟选 Server 共用运行时。交互连接需要在子进程退出之前处理上行、通知、请求与错误。`wait_with_output` 聚合完整输出，不适合持续运行的会话 |
| [tokio-util](https://docs.rs/tokio-util/0.7.20/tokio_util/task/struct.TaskTracker.html) | 用 CancellationToken 通知相关任务收尾。保留任务结果并等待结束，必要时用 TaskTracker 汇总 | 取消意图、任务返回、进程退出分别观察。先阻止新任务注册再等待，TaskTracker 自身不会替调用方取消进程 |
| [LinesCodec](https://docs.rs/tokio-util/0.7.20/tokio_util/codec/struct.LinesCodec.html) | 仅在逐行协议适用时设定明确上限。严格要求换行结尾的驱动需自定义 EOF 校验 | [实现](https://docs.rs/tokio-util/0.7.20/src/tokio_util/codec/lines_codec.rs.html)会在 EOF 返回无换行的尾部。帧限制按各协议和附件能力测量。SDK 已处理的帧不再解析一遍 |
| [nix::killpg](https://docs.rs/nix/0.30.1/nix/sys/signal/fn.killpg.html) | 在 Unix 上为 Lumo 自管且独占的子进程创建独立进程组。必要时经归属检查再发送组信号 | 控制范围限于当时的组成员。保留 [process-wrap](https://docs.rs/process-wrap/latest/process_wrap/tokio/struct.ProcessGroupChild.html) 为备选，需验证其等待、回收和共享连接行为后再引入 |

### 2.1 标准流与背压

- **stdin** 由单一写入任务串行写帧。控制请求可优先于尚未开始且没有因果依赖的普通帧。写到一半不能插入停止命令。当前帧未写完时保留写入偏移，写端长期阻塞时上报未决，禁止在原流从头补发。已写完也只证明字节交给传输层。详见 [Tokio 取消安全说明](https://docs.rs/tokio/1.54.1/tokio/macro.select.html#cancellation-safety)。
- **stdout** 持续消费协议事件。分片跨读取保留，解析与路由不等待 UI、慢订阅者或用户答复。按连接限制待解析字节、请求数和事件积压。展示增量可以合并，审批、停止、终态和执行证据按顺序保存。遇超限、损坏或关键事件无法保留时隔离连接，阻止继续投递并查证受影响尝试。不能跳过丢失的状态继续执行。共用一条有序流时，后面的控制消息仍可能被前面的大帧阻塞。
- **stderr** 始终独立读取，按字节保留有界、脱敏的诊断摘要。诊断存储滞后时统计截断，继续排空管道。协议明确赋予语义的输出单独处理。禁止合并到 JSON 消息流。
- **关闭** 由持有 stdin 的写任务完成，取走句柄后 `Child::wait` 无法替它关流。显式等待 Child，记录退出结果并继续收尾读任务。`start_kill` 后仍需要回收。`kill_on_drop` 只作为独占自管进程的异常兜底。读流一直没有 EOF 时按期限报告未完成，保留资源核查。进程、流、协议和资源分别记录。

## 3. 停止操作需要哪些证据

主线 Stop 先按契约提交停止意图和队列暂停，阻止新增追加，复核已经发出的输入和原生队列。控制操作绑定原连接、会话、尝试和实际目标。停止中继续接收结果。取消与正常完成竞争时据实记录。只有满足 `StopAndSend` 规定的已停止和收尾条件时才原子移交主线。

| 驱动 | 发起停止 | 确认及限制 |
| --- | --- | --- |
| Codex App Server | `turn/interrupt` 携带 [threadId、turnId](https://github.com/openai/codex/blob/rust-v0.177.3/codex-rs/app-server-protocol/schema/json/v2/TurnInterruptParams.json) | 分开记录命令响应和目标轮次的 [turn/completed](https://github.com/openai/codex/blob/rust-v0.177.3/codex-rs/app-server-protocol/schema/json/v2/TurnCompletedNotification.json)。按实际状态区分中断、完成和失败 |
| Pi RPC | 在独占且归属明确的会话按 [clear_queue、abort](https://github.com/earendil-works/pi/blob/v1.10.0/packages/coding-agent/docs/rpc-commands.md) 顺序处理。核对清出的原生输入，保留 Lumo 已暂停队列 | `abort` 可能继续处理残留消息。按 [RPC 生命周期](https://github.com/earendil-works/pi/blob/v1.10.0/packages/coding-agent/docs/rpc.md)处理 `handled`、`agent_end` 与 `agent_settled`，结合终止原因判断实际结果。无法确认归属时不清其他会话的队列 |
| Claude Code，ACP v2 | `session/cancel` 是通知，精确核对会话和当前前台工作 | 按 [v2 迁移规范](https://agentclientprotocol.com/protocol/v2/migration)接收最终更新和 `idle` 状态的 `stopReason=cancelled`。后台工作另查。`session/close` 还影响后台工作，普通 Stop 不默认升级为关闭会话 |
| DSH、Antigravity | M3 按各自版本复测握手和取消能力 | 当前样本协商 v1。v1 与 v2 的终态不同，按最终启用的协议分别验收。仍有需要才实现共用最小 v1 层 |

### 3.1 超时、进程与资源

1. 协议停止超时先报告仍在停止或待核实。检查该连接所有使用者、未决外部操作及工作区。共享进程仍服务其他会话时不对整个进程升级处理。超时和连接失效都不放行下一条命令。
2. 对已确认独占、仍受 Lumo 控制且允许结束的进程，建议分阶段请求正常关闭、等待、必要时发送终止信号并显式回收。每一步都要复核归属。只凭持久化的 PID 或进程组号不能在重启后发信号。信号成功、直接进程退出、协议终态和工作区无人写入需要分别核实。
3. [POSIX 进程组信号](https://pubs.opengroup.org/onlinepubs/9799919799/functions/kill.html)只覆盖目标组。后代可以进入其他组或[新会话](https://pubs.opengroup.org/onlinepubs/9799919799/functions/setsid.html)。标准流 EOF 后仍可能有后台写入者。未确认退出或隔离写入能力前，继续限制关联的工作树、原生记录与其他冲突资源。
4. Server 异常退出后，新的进程无法依靠原 Child 句柄收尾。先按数据代次和原尝试复核后续实际派发与外部结果。保持队列暂停、旧审批失效。任务和队列分别手动恢复，结果未知的外部操作不重发。

## 4. 隔离实验

macOS 14.8.3 arm64、Rust 1.100.1、Tokio 1.54.1、tokio-util 0.7.20、nix 0.30.1。Rust 测试程序仅启动自己的合成子进程。实验用超时和帧长用于制造边界，不作为生产默认值。

| 探针 | 观测 | 对实现的影响 |
| --- | --- | --- |
| 诊断堵塞和停止 | 5 轮。子进程先写 4 MiB stderr，再输出 ready 并读取 stop。父进程已写入 stop，延迟读取 stderr 时 5 轮在 100 ms 内均没有 ready。独立排空后依次收到 ready、ack、stopped。ack 后首次等待限制为 10 ms，5 轮均超时，继续等待均成功 | 常驻读取两条输出流。区分写入、命令受理、轮次结束和进程退出。该探针没有测量真实 Agent 的停止时延 |
| 进程组 | 5 轮。父测试程序只向其新建并核对的合成子进程组发 SIGTERM。直接子进程退出，另一个组中的后代仍通过继承的管道输出 late。读取该输出并到 EOF 比 wait 返回晚约 276–279 ms | 进程组只能提供部分控制，工作区释放仍需检查后台占用 |
| 取消读写 | Tokio 内存双工流，5 轮。分两次输入 `abc` 和 `def` 加换行，中途取消 `read_line` 并重试只读到 `def`。保留同一字节缓冲的 `read_until` 得到 `abcdef`。写端容量 4 字节，取消 `write_all` 后从头重写，读到 `abcdabcdef` | 保留部分读取和写入进度，检查帧长度。已部分发送的消息不可整帧重发。参考 [AsyncBufReadExt](https://docs.rs/tokio/1.54.1/tokio/io/trait.AsyncBufReadExt.html#method.read_line) 和 [AsyncWriteExt](https://docs.rs/tokio/1.54.1/tokio/io/trait.AsyncWriteExt.html#method.write_all) |
| 行解码 | 单次直接调用 LinesCodec，限制 8 字节，9 字节行报错，继续调用可以读到下一行。另给无换行的 `{}`，普通 decode 等待，decode_eof 返回文本 | 驱动决定尾帧与出错策略。可读到后续文本仍需查证缺失事件 |

## 5. 实施验收

- **M0** 在 macOS、无 GUI Ubuntu 20.04 和较新 Ubuntu 版本 上分别验证可控假 Agent、Codex 目标版本、连接代次、stderr 堵塞、stdin 停读、协议帧缺失、停止与正常完成竞争、父进程退出、重启恢复。用持久化的实际派发证据核实 `StopAndSend` 与旧队列。测控制受理、原生确认、资源释放三段时延及峰值积压，按实测确定限额。
- **M1–M2** 验证存活的后代进程、PTY 或未保存内容对工作树清理的影响。退出桌面、断开 SSH 转发和飞书重连均不触发主线停止或恢复。
- **M3** 在真实实例复验五种驱动的追加、审批、提问、取消、会话恢复、后台工作和多实例隔离。检查 SDK 自管进程及其关闭语义。未在本专题调用真实模型、测量 Linux 信号行为或验证整套持久化实现。
