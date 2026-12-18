# 上下文压缩：T3 Code 与 Lumo

对照本机 T3 Code [v0.1.15](https://github.com/pingdotgg/t3code/tree/4a68c84103da3859d8b363a009216590b1b795ed) 的源码和文档。以下是该版本的行为，不是现有飞书 bridge 的能力声明。

## 谁决定压缩？

- **一般情况**：没有面向所有 Agent 的统一占用率触发器。T3 显示 [Agent 上报的用量和可选阈值](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/web/src/components/chat/ThreadDetailsUsage.tsx#L183-L237)，各适配器把原生压缩事件转为对话中的活动记录。用量、自动压缩和用户能否手动压缩是三种不同能力。
- **Claude 的例外**：T3 可以[将用户配置的窗口传给 Claude Code](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Adapters/ClaudeAdapterV2.ts#L2772-L2808)。此外还有独立的[空闲压缩设置](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/providers-claude.md#L29-L36)：约 20 万 tokens 以上、提示缓存过期后，默认在回来发送时提供 Compact / Keep 选择；可关闭。Beta 模式会在符合条件时于[缓存到期前约两分钟](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/IdleCompaction.ts#L6-L12)由 [T3 服务端主动发出一次压缩请求](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/IdleCompactionService.ts#L103-L122)。实际压缩仍由 Claude 执行。20 万不是所有模型的自动压缩阈值。
- **上下文交接是另一件事**：切换 Agent 或非原生分叉时，T3 可[选取有限历史交给新的原生会话](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/portable-handoffs.md#L1-L16)。这不是在原会话执行压缩。

## 如何知道失败，怎样手动触发？

T3 的[活动记录](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/client-runtime/src/work-log/presentation.ts#L67-L91)区分压缩中、完成、失败和中止，有数据时展示压缩前后用量。[手动入口](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/web/src/components/chat/compaction.logic.ts#L10-L38)另查当前提供方是否支持 `compact`，并非每次失败都有通用重试按钮。

| 接入方式 | 状态与失败处理 | 手动操作 |
| --- | --- | --- |
| Codex | [识别 `contextCompaction`](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Adapters/CodexAdapterV2.ts#L6102-L6110)。已开始的压缩缺少结束事件时，[以该轮终态补齐](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Adapters/CodexAdapterV2.ts#L7655-L7663)。 | [App Server `thread/compact/start`](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Adapters/CodexAdapterV2.ts#L9031-L9046) |
| Claude Code | [读取 `compact_result` 与 `compact_error`，排除主动中止](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Adapters/ClaudeAdapterV2.ts#L12672-L12715)。 | [SDK 发送 `/compact`](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Adapters/ClaudeAdapterV2.ts#L16460-L16466) |
| Pi | [处理 `compaction_start` / `compaction_end`，区分结果、取消和错误](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/provider-pi/src/server/adapter.ts#L2445-L2501)。 | [原生 `compact` RPC](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/provider-pi/src/server/adapter.ts#L744-L747) |
| Antigravity / 通用 ACP | 依赖实际暴露的[压缩状态与错误](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/provider-acp/src/server/adapter.ts#L6550-L6576)，不能假定所有 ACP Agent 都上报。 | [Antigravity](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Adapters/AntigravityAdapterV2.ts#L360) 与 [ACP Registry](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/provider-acp-registry/src/server/adapter.ts#L278) 都会[检查当前会话是否声明 `compact`](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/provider-acp/src/server/adapter.ts#L11541-L11565)。 |

## T3 Code 如何处理 DSH？

以 T3 Code v0.1.15 的[本地 ACP 命令接入](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/providers-acp.md#L10)和本机 DSH 0.2.2-rc.5 默认配置为准。结论来自源码、上游测试用例和发布包文档，未用长会话实测。

1. **自动压缩在 DSH 内部完成。** [`dsh --profile acp` 继承基础配置](https://unpkg.com/@deepseek-ai/dsh-acp-app@0.2.2-rc.5/README.zh.md)，[默认压缩后端](https://unpkg.com/@deepseek-ai/dsh-compaction-basic@0.2.2-rc.5/README.zh.md)在模型请求前检查上下文压力。默认阈值为 `floor(min(窗口 × 0.8, 窗口 − 输出预留 − 65,536))`，可按模型覆盖。需要时先修剪可裁减的工具输出，仍超限再摘要较早历史，保留近期对话。模型服务确认上下文溢出后，DSH 默认还可压缩并重试一次。阈值和重试都不由 T3 管理。
2. **能看到用量，不等于能看到压缩。** [DSH 的 `usage_update`](https://unpkg.com/@deepseek-ai/dsh-acp@0.2.2-rc.5/src/updates.ts) 在数据可用时携带已用量和窗口大小，[T3 按会话更新用量](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/provider-acp/src/server/adapter.ts#L7648-L7682)。这版 [DSH ACP 接口](https://unpkg.com/@deepseek-ai/dsh-acp@0.2.2-rc.5/README.zh.md)没有专门的压缩进度或结果通知。若错误导致[本轮请求失败](https://unpkg.com/@deepseek-ai/dsh-acp@0.2.2-rc.5/src/session.ts)，外部可能只收到 `turn failed: …`，无法保证识别每次内部压缩失败。
3. **手动命令看当前会话，而非产品名称。** [DSH Web 支持 `/compact`](https://unpkg.com/@deepseek-ai/dsh-command-compact@0.2.2-rc.5/README.zh.md)，但这版 ACP 不声明该命令。T3 在激活目标会话后检查它公布的命令；没有 `compact` 就[在发送 Prompt 前拒绝](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Adapters/AcpAdapterV2.test.ts#L2702-L2729)。[错误信息](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/provider-core/src/server/ProviderAdapter.ts#L338-L348)建议另开对话，并不会自动创建新对话或代为摘要。

## Lumo 的对标范围

按 [PRD 4.4](prd.md) 采用通用压缩反馈和手动操作。支持时，手动输入的 [`/compact` 等当前轮结束](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/composer.md#L52)，不当作追加指令。上文 Claude 的专属阈值配置和空闲策略仅供对照，不纳入 Lumo。

飞书沿用同一套状态和能力判断，在原对话或话题反馈失败；不通过另开会话或自行生成摘要来掩盖失败。
