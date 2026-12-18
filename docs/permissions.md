# T3 Code：权限模式、工具审批与授权范围

基线：[T3 Code v0.1.15（4a68c84）](https://github.com/pingdotgg/t3code/tree/4a68c84103da3859d8b363a009216590b1b795ed) 和 DSH 0.2.2-rc.5。第 1–4 节静态核对官方指南、对应源码、上游测试断言与 DSH 发布包；没有运行上游测试、调用在线模型或改动本机权限。第 5 节区分 [Lumo PRD](prd.md) 的一期要求与后续建议，不是已实现功能。

**三个容易误解的地方**：Supervised 不等于只读；Auto 不一定做了风险评估；“本会话允许”既可能只允许一次，也可能放行后续所有同类命令。判断实际效果，必须同时看所选模式、Agent 自己能做什么、以及本次审批的真实范围。

## 1. T3 如何决定权限

[新对话默认 Full access，项目可覆盖，对话可单独切换](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/permission-modes.md#L3-L14)。[设置默认值](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/contracts/src/settings.ts#L1521-L1523)和[协议定义](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/contracts/src/providerPolicy.ts#L25-L47)与文档一致。Plan 是交互模式，不是第五档权限；审批与回答澄清问题也不是同一件事。

| 模式 | 用户预期 | 不能据此承诺 |
| --- | --- | --- |
| Supervised · 监督 | 执行命令、改文件前询问 | 所有读取都要批准，或 Agent 没有写权限 |
| Auto-accept edits · 自动接受编辑 | 自动放行符合条件的文件修改，其他操作仍可能询问 | 每个 Agent 都只改当前目录，或删除一定要问 |
| Auto · 自动审查 | 由支持的 Agent 审查，未决操作交给用户 | 通用协议一定有审查器 |
| Full access · 完全访问 | 通常无需逐项确认命令、编辑 | 绕过系统、组织或 Agent 本身限制，或再也没有提示 |

**默认值不是上限。** [主机受管策略](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/managed-policy.md#L99-L103)可以限制所有对话，超上限时必须降低模式才能执行，不是自动照旧运行。[运行策略](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/RuntimePolicy.ts#L82-L108)与[恢复时的上限测试](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/RuntimePolicy.test.ts#L231-L251)还区分了另一种情况：若实例明确列出支持的档位，所选档位不在列表中则退回监督；未提供列表不能证明实际上支持。每轮还会传入[当前工作目录、工作区与模式](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/RuntimePolicy.ts#L180-L198)。

[委派子任务不得超过父对话上限](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/subagents.md#L9-L19)。委派任务有自己的对话，父对话也会展示审批；原生子 Agent 的请求在父对话标明来源。另有[由 T3 自己把关的例子](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/permission-modes.md#L16-L22)：低于完全访问时，内置 PR 工具推送若将运行本地 Git 钩子，每次询问，不能始终允许；直接通过 Shell 推送则按 Agent 的命令规则。两条路径不能等同。

## 2. 五个 Agent 的实际差异

| Agent | 模式如何落地 | 影响 |
| --- | --- | --- |
| Codex | [监督使用只读沙箱与 untrusted；自动编辑和 Auto 使用可写工作区，后者交给 auto_review；完全访问使用 dangerFullAccess](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Adapters/CodexAdapterV2.ts#L878-L919) | 初始只读沙箱不是永久禁止写。完全访问下[受管网络请求仍可能询问](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Adapters/CodexAdapterV2.ts#L6641-L6659)，[外部应用授权另有范围](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/providers-codex.md#L50-L53)。 |
| Claude Code | [常规映射为 default / acceptEdits / auto / bypassPermissions](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Adapters/ClaudeAdapterV2.ts#L4030-L4039) | [禁用绕过权限时会降档，Auto 仍有审批回调，Plan 写入单独处理](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Adapters/ClaudeAdapterV2.ts#L4062-L4099)。[模型与本机配置也可限制 Auto](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/permission-modes.md#L26-L30)。 |
| Pi | T3 [通过扩展检查工具调用](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/provider-pi/src/server/mcpExtensionSource.ts#L466-L485)，内置读取和符合条件的只读工具可直接执行，自动编辑须核实是内置写入工具且目标在工作区 | [Auto 实际退回监督](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/provider-pi/src/server/mcpInjection.ts#L312-L316)。[切换模式需重启 Pi 会话并续接原对话](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/providers-pi.md#L21-L27)；工具拦截不是操作系统沙箱。 |
| Antigravity | [专用适配器](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Adapters/AntigravityAdapterV2.ts#L334-L348)先看[会话提供的模式](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/provider/acp/AntigravityAcpSupport.ts#L159-L187)。不支持原生 Auto 时退回 default；不能直接假设 yolo、auto_edit 是可选原生模式 | [Auto 再提交的普通执行请求仍询问用户](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/provider/acp/AntigravityAcpSupport.test.ts#L90-L110)；[可识别的 T3 自有 MCP 请求有例外](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/provider/acp/AntigravityAcpSupport.ts#L228-L244)。[完全访问也可能有原生提示](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/permission-modes.md#L34-L36)。 |
| DSH | T3 通过[通用 ACP](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/providers-acp.md#L33-L41)响应 Agent 主动发来的请求，DSH 自身另有沙箱和审批策略 | 不能把 T3 的权限按钮当作 DSH 内部沙箱开关。该版本只给一次性选项，不能由此承诺逐工具拦截或持久授权。 |

### DSH：要分开看两层

1. **DSH 决定是否发问。** [ACP 应用叠加在基础配置上](https://unpkg.com/@deepseek-ai/dsh-acp-app@0.2.2-rc.5/cordis.patch.yml#L1-L18)。[基础配置](https://unpkg.com/@deepseek-ai/dsh-base@0.2.2-rc.5/cordis.patch.yml#L237-L275)在无覆盖时为新会话指定 workspace-write 和 ask；可受环境及会话配置影响。[ask 处理需要询问的操作，never 对到达审批服务的请求直接拒绝](https://unpkg.com/@deepseek-ai/dsh-user-approval@0.2.2-rc.5/README.zh.md#L10-L12)，并不表示每个工具调用都需要审批。
2. **T3 决定如何回答。** 通用 ACP 在没有额外策略覆盖时，[先判断读取类与是否需审批](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/provider-acp/src/server/clientPolicy.ts#L190-L211)，再按[沙箱、变更类型与全部路径](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/provider-acp/src/server/clientPolicy.ts#L260-L307)判定。自动编辑可涵盖 edit、delete、move；路径不可核实时应询问，见[路径测试](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/provider-acp/src/server/clientPolicy.test.ts#L138-L171)。**通用 ACP 的 Auto 与 Full access 可以直接回答允许**，并非每次都交给审查器；见[自动答复路径](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/provider-acp/src/server/adapter.ts#L9232-L9248)和[客户端执行策略测试](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/provider-acp/src/server/clientPolicy.test.ts#L409-L417)。
3. **信息可能不够。** DSH 的[审批消息](https://unpkg.com/@deepseek-ai/dsh-acp@0.2.2-rc.5/src/index.ts#L155-L175)只给所属会话、工具调用 ID 和一次允许／一次拒绝，取消单独返回；[工具事件](https://unpkg.com/@deepseek-ai/dsh-acp@0.2.2-rc.5/src/updates.ts#L47-L61)有工具名、原始输入，但通用类型是 other。两者可以关联展示，不足以单靠类型证明是工作区内的安全编辑。不要据此自动批准，也不要把原始输入未经筛选展示给用户。

## 3. “本会话允许”到底记住什么？

[协议](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/contracts/src/providerPolicy.ts#L49-L65)区分允许、会话允许、始终允许、拒绝和取消。[Web 的默认按钮](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/web/src/components/chat/ComposerPendingApprovalActions.tsx#L29-L62)以批准和拒绝为主，其他项放在更多菜单；有提供方选项时优先用其选项。**选项名不能证明授权边界。**

- **Codex**：原生会话授权只覆盖特定命令或补丁，T3 [额外按原生线程、权限模式和请求类别保存授权](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Adapters/CodexAdapterV2.ts#L2579-L2619)。批准[命令类别](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Adapters/CodexAdapterV2.ts#L6706-L6711)后，[后续命令可直接通过](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Adapters/CodexAdapterV2.ts#L6654-L6659)，[文件修改是另一类别](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Adapters/CodexAdapterV2.ts#L6779-L6784)。不是“以后只允许这条命令”。[切换模式的测试](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Adapters/CodexAdapterV2.test.ts#L3789-L3796)验证[切回后重新询问](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Adapters/CodexAdapterV2.test.ts#L3961-L3972)。
- **Claude Code**：常规工具回调把建议[限定到 session，若没有建议则按工具名放行](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Adapters/ClaudeAdapterV2.ts#L5224-L5243)。对比上游[具体 Bash 规则](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Adapters/ClaudeAdapterV2.test.ts#L865-L892)与[整个工具规则](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Adapters/ClaudeAdapterV2.test.ts#L921-L941)。受管上限下还会[去掉改模式建议](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Adapters/ClaudeAdapterV2.ts#L5190-L5206)。
- **Pi**：适配器[记录确认键](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/provider-pi/src/server/adapter.ts#L3863-L3867)，相同标题和消息的确认会[直接通过](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/provider-pi/src/server/adapter.ts#L1881-L1890)，见[重复确认测试](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/provider-pi/src/server/adapter.test.ts#L4017-L4028)。这是确认文本一致，不代表命令参数、目标路径或执行环境经过独立比对。
- **通用 ACP**：[会话允许优先选 allow_always，否则退为 allow_once；自动批准反过来优先选单次](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/provider-acp/src/server/adapter.ts#L1883-L1904)。[两组上游用例](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Adapters/AcpAdapterV2.test.ts#L6211-L6229)验证[实际返回的选项](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Adapters/AcpAdapterV2.test.ts#L6320-L6339)。allow_always 可能比原生会话更持久；DSH 当前则只会得到一次。另有一个窄例外：[客户端代建终端](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/provider-acp/src/server/clientPolicy.ts#L353-L369)不能把每个命令和终端精确关联，execute 授权可能覆盖本轮或会话；不能泛化为 DSH 的原生终端权限。
- **Antigravity**：根据[本次提供的选项](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/provider/acp/AntigravityProtocol.ts#L114-L139)生成按钮，将 allow_always 标为“此对话允许”，并[保留 Agent 返回的风险提示](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/provider/acp/AntigravityProtocol.test.ts#L155-L176)。这是 T3 的呈现，不是跨进程持久性实测。

在这些路径中，没有核实到五个 Agent 通用的、可即时撤销所有原生规则的接口。**撤销 Lumo 保存的授权、清除 Agent 内部已记住的规则、撤销已经发生的操作是三件事。**

## 4. 待审批请求的生命周期

| 情况 | T3 的处理 |
| --- | --- |
| 多端同时回答 | 服务端[按对话串行接收](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Orchestrator.ts#L18174-L18177)，[同一命令 ID 可返回旧回执](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Orchestrator.ts#L18009-L18022)。新的回答必须[命中原 Thread 和请求，仍待处理且可响应](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Orchestrator.ts#L12524-L12552)。原生请求还要[找到原 Session，并核实发起轮次的权限限制](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Orchestrator.ts#L12567-L12596)。 |
| 用户已点允许，但送给 Agent 失败 | 先[记录决定](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Orchestrator.ts#L12709-L12717)，再[交给原生会话](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Orchestrator.ts#L12917-L12932)。[投递失败保留决定并提示](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Orchestrator.ts#L12936-L12948)。用户已决定、Agent 已收到、操作已成功不能画等号。 |
| 中断任务 | [中断收尾时取消该运行的待处理请求](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Orchestrator.ts#L14475-L14492)，标为不可恢复；[ACP 测试](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Adapters/AcpAdapterV2.test.ts#L7278-L7298)也检查取消事件。不能推断刚点击 Stop 就已撤销执行。 |
| 切换实例或权限 | 直接切换实例或需释放会话时，[有活动运行会报忙](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Orchestrator.ts#L5171-L5188)，[包括 waiting](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/CommandPolicy.ts#L148-L155)。[切权限可能要求释放不支持原地换档的会话](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Orchestrator.ts#L5194-L5214)。不能把另一实例或下一轮的权限套到原请求上。 |
| 服务器重启 | [可恢复的澄清问题可改由消息回答](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/ProviderRuntimeRecoveryService.ts#L297-L321)；失去原回调的审批请求[启动时过期，关停时取消，均不能再回答](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/ProviderRuntimeRecoveryService.ts#L676-L693)。见[遗留请求测试](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/ProviderRuntimeRecoveryService.test.ts#L81-L100)。 |
| 等待审批期间输入普通消息 | T3 Web [可能拒绝当时展示且仍待处理的审批](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/web/src/components/chat/useComposerSend.ts#L1305-L1315)，再[尝试引导任务](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/web/src/components/chat/useComposerSend.ts#L1396-L1411)。Lumo 已确认不沿用，见[运行控制](run-control.md)。 |

## 5. Lumo 一期范围与后续建议

**已确认：所有 Agent 的新对话统一默认 Full access（完全访问）。** Git 项目、非 Git 项目和 Scratch 不分档，不按 Agent 自动选择权限。默认值不覆盖用户的显式选择或实际权限限制，详见 [PRD 第 4.11 节](prd.md)。

[PRD 第 4.11 节](prd.md) 与 L07 是一期验收依据：

1. **实际能力优先。** 仅在能提供实际保护时显示对应模式。Auto 需要真实的审查能力，不用通用 ACP 直接批准冒充审查。Plan 不是权限模式，也不能视作只读沙箱。
2. **目标与范围明确。** 展示主机、项目、工作目录、Agent 实例、操作及影响。优先提供“允许本次 / 拒绝”，协议支持时单列取消。持续授权说明具体规则、工具或操作类别、有效期及撤销方式。DSH 当前版本没有原生持续授权。不能把长期授权包装成单次许可，或假称已撤销 Agent 自有规则。
3. **原请求只决定一次。** 停止、替换原生会话或主机重启后原审批失效。普通聊天、恢复任务、交接历史不替代审批。两端冲突只接受首个有效决定；无法确认投递时提示核实，不重放操作。飞书无法安全处理时，保留请求供 Desktop / Web 处理。

**后续建议，不作为一期验收项**：主机与项目分层配置默认值和上限、单轮临时收紧、委派子任务的权限继承、跨会话规则管理。它们不影响一期遵守已有主机与组织限制的要求。

**验收例子**：在监督模式下批准一次命令，下一条不同命令不能仅凭上次批准而自动通过；同名命令切换目录或实例不继承授权；模拟只有 allow_always 的请求时不能冒充单次；停止后点击旧审批无效；主机重启后历史可见但审批不可用；一个客户端批准、另一端拒绝，只产生一个有效决定。
