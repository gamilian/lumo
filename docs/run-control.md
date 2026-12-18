# T3 Code：运行中追问、停止与队列恢复

基线：[T3 Code v0.1.15（4a68c84）](https://github.com/pingdotgg/t3code/tree/4a68c84103da3859d8b363a009216590b1b795ed) 和 DSH 0.2.2-rc.5。静态核对官方用户指南、源码与上游测试断言；未运行 T3 测试，未用在线模型实测追加和中断。第 1–5 节描述 T3，第 6 节记录 [Lumo PRD](prd.md) 的一期范围与差异，不代表已实现。

**结论：T3 默认 Steer，但不保证不中断。** 它既能把消息交给当前轮，也能中断后重启。停止或服务端重启会保留并暂停普通用户队列；此时再发一条普通消息可能放行旧队列。失败时要看失败类别和队首目标，不能概括成一律继续或一律暂停。

## 1. 运行中按发送，会发生什么？

Follow-up 是运行中的后续输入，不是第三种发送模式。[每个客户端独立设置](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/composer.md#L38-L52)，[出厂值为 Steer](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/contracts/src/settings.ts#L558-L560)。Queue 把消息留在服务端，等它作为新一轮执行；Steer 表示希望改变当前轮方向。Web/Desktop 可以用 Cmd/Ctrl+Enter 临时反选；若平时已用组合键发送，再加 Shift。

- [输入框](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/web/src/components/chat/ChatComposer.tsx#L2644-L2654)按实际状态[决定发送方式](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/client-runtime/src/state/composerDispatch.ts#L9-L21)：空闲用 auto；运行中按默认或临时反选；已知不能追加时，即使反选也排队。客户端把[明确 Steer 和 auto 分开传递](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/client-runtime/src/operations/commands.ts#L952-L978)。
- [客户端判定](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/client-runtime/src/state/threadWorkflows.ts#L109-L146)和[服务端执行策略](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/CommandPolicy.ts#L320-L341)都把两种能力算作可 Steer：原生追加，以及允许中断并重启。后者会为[同一个 Run 发起新尝试](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Orchestrator.ts#L7747-L7764)，并不是原轮无缝收到一条消息。
- **既不能原生追加，也不能中断重启**，但支持排队时，[服务端把 Steer 改成 Queue](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/CommandPolicy.ts#L123-L145)。[上游用例](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/SteeringCompletion.integration.test.ts#L1924-L1995)断言：当前轮继续、没调用追加或中断、消息为 queued，当前轮完成后才启动第二轮。反过来，[auto 优先级](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/CommandPolicy.ts#L209-L244)是原生追加 → 可排队就排队 → 再考虑重启。因此不能用 auto 的实现推断默认发送按钮。
- 能力支持不代表这次已送达。若明确被 Provider 拒收，[通常用同一消息 ID 留待下一轮，Stop 先到则例外](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/SteeringCompletion.integration.test.ts#L1681-L1700)。[追加到达时已正常结束](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Orchestrator.ts#L8168-L8194)可变成新一轮；[Stop 已触达则拒绝显式追加](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/SteeringCompletion.integration.test.ts#L2890-L2897)。不能据此推断网络超时就一定未送达。

普通斜杠命令（如 `/compact`）等当前轮结束，手动压缩本身也不接受追加。[Goal 有独立规则](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/composer.md#L179-L184)：新目标或恢复目标可能打断当前轮，显式排队除外。另一个容易忽略的例外是审批：[有已展示的待批请求时输入框偏向 Steer](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/web/src/components/chat/ChatComposer.tsx#L1371-L1377)，[合格的发送会拒绝当时展示且仍待处理的请求](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/web/src/components/chat/useComposerSend.ts#L1305-L1315)，[再尝试改向](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/web/src/components/chat/useComposerSend.ts#L1396-L1411)。不是所有输入都会拒绝审批，也不是批准。

## 2. 五个 Agent 的“立即追加”并不相同

| Agent | T3 的路径 | 实际含义 |
| --- | --- | --- |
| Codex | [App Server 的 turn/steer](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Adapters/CodexAdapterV2.ts#L9187-L9199) | 带预期原生轮次 ID；[也支持中断重启](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Adapters/CodexAdapterV2.ts#L388-L396)。 |
| Claude Code | [SDK 以 next 优先级发送](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Adapters/ClaudeAdapterV2.ts#L16082-L16097) | [不为追加取消执行中的工具](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Adapters/ClaudeAdapterV2.ts#L727-L735)，压缩期间可等压缩结束再加入同一轮。 |
| Pi | [RPC prompt，streamingBehavior 为 steer](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/provider-pi/src/server/adapter.ts#L3732-L3744) | [有原生追加，不以中断重启代替](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/provider-pi/src/server/adapter.ts#L129-L136)。 |
| DSH | [通用 ACP 注册适配器](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/provider-acp-registry/src/server/adapter.ts#L268-L278)继承[非原生追加、支持排队和中断重启](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/provider-acp/src/server/adapter.ts#L1015-L1024) | DSH [同一 Session 只允许一个在途 Prompt](https://unpkg.com/@deepseek-ai/dsh-acp@0.2.2-rc.5/src/session.ts#L213-L225)。按 T3 策略，明确 Steer 可能中断重启；不能把它说成 DSH 原生追加。 |
| Antigravity | [专用适配器](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Adapters/AntigravityAdapterV2.ts#L315-L321)按[握手版本判断](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/provider/acp/AntigravityAcpSupport.ts#L79-L87)，[动态开启追加](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/provider-acp/src/server/adapter.ts#L1168-L1174) | agy acp 1.5.0 起用后续 Prompt 引导当前轮；1.4 的行为是排队。版本未知时不据此声明原生能力。 |

以上只说明适配路径。比如“先别改文件”即使成功追加，也不能保证赶在已启动的工具前生效；停止也不是撤销。换实例或带附件时还要重新判断：[有些模型设置到下轮才应用，有些变化或附件需要重启](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Orchestrator.ts#L7195-L7212)，[无法重启的跨实例切换可等下一轮](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Orchestrator.ts#L8350-L8373)。

## 3. 排队消息归谁管？

- [用户可立即发送、编辑含附件的消息、移除](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/composer.md#L156-L164)。编辑不丢已有草稿。运行中立即发送普通消息要看[当前轮能否接收](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/client-runtime/src/state/threadWorkflows.ts#L226-L240)；斜杠命令移到队首，不注入当前轮。暂停时可[优先发送指定项，其余项保持顺序但也解除暂停](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/SteeringCompletion.integration.test.ts#L914-L939)。
- 服务端还支持[调整顺序](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Orchestrator.ts#L13344-L13384)，不允许把普通消息插到自动完成通知之前；不据此断言所有客户端都有拖拽。队列按[交付顺序选择未暂停的项](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Orchestrator.ts#L1138-L1142)。
- [带明确选择的消息保留入队时实例与模型](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Orchestrator.ts#L1144-L1173)，标记为跟随对话的消息及部分自动消息才取执行时的当前选择。[编辑可显式改选，访客消息不能代改](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Orchestrator.ts#L13585-L13623)。不是切换模型就重写全部排队项。

## 4. 什么情况下会自动继续？

下表只讨论用户已经排队、尚未发送给 Agent 的消息。**暂停队列、继续中断的工作、恢复原生 Session 是三件事。**

| 场景 | T3 的处理 |
| --- | --- |
| 正常完成 | 没有其他阻塞条件时，按序开始下一条。[上游验证](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/SteeringCompletion.integration.test.ts#L1984-L1993) |
| 用户点 Stop | [中断请求明确带 holdQueue](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/client-runtime/src/operations/commands.ts#L1074-L1081)，保留并暂停队列。Stop 还涉及[监视和委派任务](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/ThreadStop.test.ts#L545-L551)，不能据此推定所有独立旁路都停止。 |
| Stop 后用户又发普通消息 | [Web/Mobile 用户普通发送可解除暂停](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Orchestrator.ts#L8656-L8681)，服务端续跑和定时任务不会这样做。[停止尚未完成时的测试](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/SteeringCompletion.integration.test.ts#L3110-L3138)显示旧消息排在新消息前，且已解除暂停。 |
| 服务端重启 | [普通用户队列保序暂停](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/ProviderRuntimeRecoveryService.ts#L582-L607)，[确定未被接收的用户请求也可回到暂停队列](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/ProviderRuntimeRecoveryService.ts#L432-L459)。[上游覆盖启动和关闭](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/runtimeLayer.test.ts#L9567-L9575)。这不是客户端短暂断网。 |
| Provider 报错 | [队首与失败实例相同、识别出非 validation_error 的根错误](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Orchestrator.ts#L2811-L2864)时，通常暂停整批用户消息。校验错误、未识别的失败或队首改用另一实例，不因这条规则暂停，若无其他阻塞可能继续。 |
| 用量受限 | [单独按实例判断](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Orchestrator.ts#L1208-L1233)，不会把余下消息逐条送去失败。[测试区分普通错误和用量限制](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/runtimeLayer.test.ts#L8069-L8091)；后者[可能要求先继续受限对话](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Orchestrator.ts#L17621-L17639)，不能仅凭 Resume queue 绕过。 |
| Worktree 创建未完成就失败，或队首实例被禁用 | [暂停等待处理](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Orchestrator.ts#L2821-L2864)，不会直接回到原目录执行。工作树问题未解决时，[普通发送也不解除暂停](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Orchestrator.ts#L8656-L8668)。 |

**重启时有两条独立规则。** 普通用户队列暂停，但[默认开启的重启续跑](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/updating.md#L20-L25)可恢复符合条件的**原活动任务**。待审批、待回答、待密钥或已归档、稍后处理、已结项的对话除外；同一未完成轮次连续崩溃恢复三次后等待用户。实现分别[挑选可续跑的任务](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/ProviderRuntimeRecoveryService.ts#L1008-L1016)和[处理队列](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/ProviderRuntimeRecoveryService.ts#L583-L606)，两者不矛盾。

## 5. 继续、重试、回退与多端操作

- **Resume**：[空输入框的继续操作](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/web/src/components/chat/useComposerResume.ts#L109-L147)在没有可续跑任务时仅放行队列；有可续跑任务时引用原 Run 发起继续，成功后还可放行队列。[支持原生续跑时不必发送新 Prompt](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/composer.md#L160-L164)。并非原样重发上一条请求。
- **Retry**：要看重试对象。[工作树准备失败可重试准备](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/ThreadLaunchService.test.ts#L1489-L1498)，[重启续跑在接收 Prompt 前超时也有专门重试](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Orchestrator.ts#L3666-L3686)。不能推断任意工具失败都会自动重放整轮。
- **Rollback**：[从此处编辑](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/composer.md#L94-L102)可只退对话，或同时恢复检查点文件，后者可能覆盖用户亲自做的修改，[共享目录受限](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Orchestrator.ts#L16102-L16122)。外部动作无法撤销。[服务端允许交接式回退](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/CommandPolicy.ts#L378-L397)：[通用 ACP 没有截断能力](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/provider-acp/src/server/adapter.ts#L1075-L1081)，会[换新 Session](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/provider-acp/src/server/adapter.ts#L13172-L13202)，下一轮带入保留的历史，并非删除原生记录。
- **并发**：服务端[按 Thread 串行处理普通命令](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Orchestrator.ts#L18157-L18177)，[同一命令 ID 的冲突可复用回执](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Orchestrator.ts#L18011-L18022)。[立即发送与另一端启动冲突的测试](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/SteeringCompletion.integration.test.ts#L1249-L1282)要求保留排队项。命令去重不能保证外部工具副作用恰好一次。

## 6. Lumo 的一期选择

[PRD 第 4.9–4.10 节](prd.md)定义用户可见行为。[主线执行契约](execution-contract.md)集中定义版本检查、状态转换和故障验证。

| 场景 | Lumo 已确认的行为 |
| --- | --- |
| 运行中追问 | 运行中在飞书直接发送普通消息排队。能从原卡核实当前尝试的追问才优先原生追加，不支持且目标仍有效时排到队尾。若确认未交付时已有后继任务，提供找回入口。独立请求遇到并发启动时排队或拒绝。无法判断是否追问时不追加，目标已过期时提示重选。 |
| 停止后发送消息 | 保留暂停队列及顺序，普通发送不放行旧消息。 |
| 等待审批或问题回答 | 通过指定请求提交决定或答复。普通消息不能代答，协议无法证明追加与答复独立时只入队。 |
| 主机重启 | 恢复可见状态，不自动续跑。用户分别选择“继续任务”和“继续队列”，任一操作都不隐含另一项。后续主线已经执行时，旧中断任务仅可取回输入，不原地续跑。客户端短暂断线不影响主机执行。 |

队列按 Thread 共享，保留每条消息的所属 Server、目标实例、模型、附件和本次 Skills。切换选择不改写旧项，执行前重新校验目标和交接授权。多端重复操作不得重复执行，过期操作不得影响新的运行。受理新消息可以恢复归档，暂停的队列仍需显式放行。

**一期边界**：只发送指定项不放行其余暂停项。目标不可用、工作树未就绪、额度不足、执行结果待核实或整轮失败时，保留并暂停受影响的队列，等待明确放行。单个工具报错或压缩失败不等于整轮失败。旁路停止范围见 [PRD 第 4.3 节](prd.md)。

[对话回退（PRD 第 4.14 节）](prd.md)在同一 Thread 下切换有效历史，保留文件和原生会话记录。回退后首次发送前确认新建原生会话，只交接保留内容。旧会话不能在新历史版本继续使用。一期不截断原生历史或恢复历史轮次文件。
