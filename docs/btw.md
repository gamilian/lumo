# `/btw`：T3 Code 与飞书 bridge 的区别

对照本机 T3 Code [v0.1.15](https://github.com/pingdotgg/t3code/tree/v0.1.15)。T3 统一的是[上层会话操作](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/provider-core/src/server/ProviderAdapter.ts)，不是所有 agent 的通信协议。

## T3 如何把上下文交给旁路

1. [`/btw` 是 `/side` 的别名](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/shared/src/composerTrigger.ts#L182-L186)。客户端发送 [`thread.fork`，起点为 `latest_stable`，标记 `sideChat: true`](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/client-runtime/src/operations/commands.ts#L1206-L1222)。这是 T3 内部命令，不是原样发送给 agent 的斜杠命令。
2. [服务端策略](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/CommandPolicy.ts#L438-L463)检查是否同一 provider 实例、原生会话标识是否可靠、能否从指定轮次分叉、是否支持[主任务运行时分叉](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/CommandPolicy.ts#L161-L169)。满足条件用原生分叉，否则走可移植历史交接（`full_thread_summary`）；[原生分叉失败时也有历史交接回退](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/ProviderTurnStartService.ts#L1961-L2079)。
3. [分叉点之后的可见活动另做摘要](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Orchestrator.ts#L9816-L9854)，不含排队中的消息。若主任务第一轮还未结束、没有稳定起点，[直接用摘要启动](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/ThreadFork.execution.test.ts#L958-L961)。[这个附加块最多 8,000 字符](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/ContextHandoffService.ts#L275-L313)，优先保留最近内容，提醒旁路不要接手主任务，并提示可用 `t3_thread_read` 查询实时状态。上限不针对整段历史。[仅随第一次实际发送的提示交付](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/ProviderTurnStartService.test.ts#L2277-L2284)。
4. [旁路可以继续对话](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/thread-sidebar.md#L103-L111)，默认不把结果写回主聊天。用户可选择 **Add to chat**。旁路继承目录、模型和权限，[共享工作树](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/ProjectionStore.ts#L368-L369)；对话分离不代表文件只读。

## 五个 agent 的接入方式

| Agent | T3 Code 的主对话路径 | 旧版飞书 bridge |
| --- | --- | --- |
| Codex | [Codex app-server](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Adapters/CodexAdapterV2.ts#L1951-L1956)，原生 [`thread/fork`](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Adapters/CodexAdapterV2.ts#L10183-L10192) | `codex exec --json` |
| Claude Code | [Claude Agent SDK](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Adapters/ClaudeAdapterV2.ts#L47-L71)，原生 [`forkSession`](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Adapters/ClaudeAdapterV2.ts#L16940-L16953) | `claude -p --output-format stream-json` |
| Pi | [`pi --mode rpc`](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/provider-pi/src/server/mcpInjection.ts#L279-L286)，按边界调用 [`fork`](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/provider-pi/src/server/adapter.ts#L3002-L3019) | `pi --mode json --print` |
| Antigravity | [专用适配器](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Adapters/AntigravityAdapterV2.ts#L276-L319)，底层 `agy acp` | `agy acp`，ACP v1 |
| DSH | [通用 Local ACP command](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/providers-acp.md#L3-L10)，`dsh --profile acp` | `dsh --profile acp`，ACP v1 |

T3 的 [ACP 适配器依据握手判断 `session/fork`](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/provider-acp/src/server/adapter.ts#L1151-L1168)。本机对 `agy acp`（1.5.29）与 `dsh --profile acp`（0.2.2-rc.5）首轮只发 ACP v1 `initialize`，前者声明 `sessionCapabilities.fork`，后者没有。握手并不证明可以在主任务运行中按指定轮次分叉。后续[显式请求 v2 的握手](runtime-selection.md)中两者仍返回 v1。

旧版飞书 bridge（迁移前的运行版本）给每个 `/btw` 独立的任务键，去掉主会话 ID，不传主对话历史，也不消费待用 Skills。其 ACP 适配器使用 `session/new`，未调用 `session/fork`。

## Lumo 一期

按 [PRD 第 4.3 节](prd.md)，旁路带入获准的可见上下文，允许追问、单独停止和手动带回草稿。能从稳定轮次分叉并在目标目录独立运行、区分各自审批时才使用原生能力，否则用可移植历史；不能用恢复主会话代替分叉。T3 的共享工作树行为不直接沿用，Git 工作区仍遵守 PRD 第 4.5 节，不能因上下文继承自动共享可写目录。执行名额不足时可等待或取消旁路，不抢占主任务。

飞书通过原旁路卡片或明确引用追问。`/stop btw` 有多个候选时先选择一个。`/stop` 固定受理时该绑定下的主任务和全部活跃旁路。主线回退后旧旁路保留来源，不自动刷新到新的历史版本。
