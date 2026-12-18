# T3 Code 架构对照 · v0.1.15

本文静态核对 [T3 Code v0.1.15 对应提交](https://github.com/pingdotgg/t3code/tree/4a68c84103da3859d8b363a009216590b1b795ed) 的内部文档、源码和测试断言。未运行上游代码或测试。Lumo 的产品约束见 [PRD](prd.md)，设计建议见[架构讨论稿](architecture.md)。

## 1. 谁拥有工作状态

[内部架构说明](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/internals/01_architecture.md#L3-L21)将文件、终端、Git、Agent 进程和持久数据放在工作区所在的环境里。Desktop 随包提供 Server，界面和其他客户端通过同一份契约访问。[设置归属](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/internals/01_architecture.md#L23-L28)也遵循这一原则。设备偏好由当前设备管理，项目配置归所属主机。

[连接管理](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/internals/09_connection-runtime.md#L3-L12)由各平台复用，按环境管理连接与重试。[数据新鲜度](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/internals/09_connection-runtime.md#L43-L56)独立于连接状态。一个连接健康的客户端仍可能没有拿到当前对话的最新快照。列表也可能只包含部分对话，不能用列表缺项判断可以删除对话或目录。

**对 Lumo 的意义**　建议 Desktop、本地 Web 和飞书适配器共用 Client Runtime 访问主机。飞书平台长连接、事件转换和卡片展示仍由飞书适配器处理，可见范围由主机决定。这是 Lumo 的设计建议，不是 T3 Code 已提供飞书适配的声明。

## 2. 一条请求如何成为可追踪的工作

| 阶段 | v0.1.15 行为 | 核对位置 |
| --- | --- | --- |
| 确定顺序 | 主分发路径按 Thread 加锁。导入同一原生会话还涉及跨对话的共享标识，另行协调。 | [Orchestrator](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Orchestrator.ts#L18157-L18187) |
| 处理重复 | 已有的命令回执可以返回原结果。上游用重复创建验证相同的序号。 | [回执处理](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Orchestrator.ts#L18009-L18029)、[重复创建用例](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/runtimeLayer.test.ts#L3552-L3583) |
| 提交意图 | 事件、可直接查询的状态、待执行操作和回执一同提交。提交后才通知执行方和订阅方，提交与发布顺序受协调。 | [EventSink 提交](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/EventSink.ts#L863-L906)、[提交与发布顺序](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/EventSink.ts#L336-L362) |
| 执行外部操作 | 执行方领取工作，在真正执行前再次检查取消，执行结果单独处理。 | [领取](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/EffectWorker.ts#L948-L961)、[取消与执行](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/EffectWorker.ts#L979-L999) |
| 后续收尾 | Agent 轮次结束与文件检查点完成有不同时间点。部分后续操作要等检查点可用。 | [完成与检查点](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/internals/01_architecture.md#L49-L62) |

两个测试尤其适合作为回归场景。[跨对象命令冲突](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/EventSink.test.ts#L119-L154)检查命令 ID 已被占用时，项目预写入不会发生。[原生导入重试](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/ThreadImportService.test.ts#L113-L131)要求返回原有 Thread，历史不重复，改投另一个项目会被拒绝。

**对 Lumo 的意义**　同一个飞书事件重投需要原回执。两个不同入口同时审批时，命令 ID 可以不同，因此还需要对审批请求本身检查状态。Git Push 已发出后进程退出，凭本地回执无法推断远端结果。此时应查证结果，避免重复提交外部操作。

## 3. 断线、数据保留与重启

- [存储约定](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/internals/01_architecture.md#L30-L47)指出已应用的持久状态可以直接查询。回放日志有保留窗口，不足以从零重建所有历史。
- [Thread 订阅](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/ws.ts#L1390-L1406)让快照、增量与实时更新共享编码和去重处理。[恢复分支](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/ws.ts#L1552-L1582)检查游标、裁剪位置、事件数量及体积，无法增量恢复时改为快照。[快照测试](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/boundedSnapshotTransport.test.ts#L613-L651)同时覆盖完整快照和裁剪快照后接收实时内容的情况。
- [客户端缓存约定](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/internals/09_connection-runtime.md#L72-L79)要求应用成功后一起保存状态和游标。重连恢复订阅，不盲目重发写操作。
- [进程丢失后的请求处理](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/ProviderRuntimeRecoveryService.ts#L297-L320)区分实时回调与仍有持久内容的问题。[失效与保留测试](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/ProviderRuntimeRecoveryService.test.ts#L81-L104)覆盖孤立请求过期及可继续回答的问题。
- [更新说明](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/updating.md#L20-L25)规定符合条件的运行默认可以自动续跑。Lumo 的 [PRD 第 4.9 节](prd.md)明确要求用户分别恢复具体任务与旧队列。这个区别需要落实到主机启动和待执行记录的处理上。

## 4. Agent 与工作区如何解耦

[Provider 说明](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/internals/03_providers.md#L3-L21)区分 Agent 类型、实例和原生 ID。[实例接口](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/provider-core/src/server/ProviderAdapter.ts#L911-L943)提供能力、选择变更计划与会话开启。[运行时接口](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/provider-core/src/server/ProviderAdapter.ts#L782-L810)单独处理事件订阅、恢复及后台任务，[后续操作](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/provider-core/src/server/ProviderAdapter.ts#L873-L909)包括中断、回答、回退和分叉。

[原生会话切换](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/ProviderSessionTransitionPolicy.ts#L12-L88)检查目标可用性、恢复兼容性、实例、工作区和模式。原生历史交接与 Git 基准选择有独立流程，后者见[工作树启动](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/ThreadLaunchService.ts#L783-L809)。五个 Agent 的差异已归入[会话与交接](agent-sessions.md)、[权限](permissions.md)、[运行控制](run-control.md)、[压缩](compaction.md)和[旁路](btw.md)。

## 5. 一期取舍

| 参考做法 | Lumo 建议与原因 |
| --- | --- |
| 主机负责实际工作，入口按需订阅 | 沿用。关闭桌面窗口不影响飞书发起的任务，群内按原位置投递 Agent 回复，系统进度单独展示。 |
| 受理、执行和投递分开 | 沿用。把写入顺序、审批冲突和重启处理留在主机，避免三端分别推断。 |
| 通过检查点协调轮次与文件恢复 | 一期仅回退有效对话历史，保留实际文件。按需要记录 Diff 证据。用户手动清理后的重建规则见[工作树专题](worktree.md) |
| 重启时自动续跑 | 改为先恢复可见状态，明确放行后才继续。 |
| 当前环境授权决定操作范围 | 保留逐操作校验。[T3 权限说明](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/internals/04_environment-auth.md#L17-L22)指出可运行系统命令的入口已具有很强的实际执行能力。飞书只决定机器人调用范围；共享环境的隔离由部署者负责，Server 不管理群权限。 |
