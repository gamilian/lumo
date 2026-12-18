# T3 Code：Agent、模型、原生会话与交接

基线：[T3 Code v0.1.15（4a68c84）](https://github.com/pingdotgg/t3code/tree/4a68c84103da3859d8b363a009216590b1b795ed) 和 DSH 0.2.2-rc.5。以下是用户指南、实现与上游测试用例的静态核对，不代表已运行这些测试或验证了所有账号组合。末节概述 Lumo 已确认的产品选择，详见 [PRD 第 4.6–4.8 节](prd.md)。

## 1. 一个 Agent 可以有多个实例

T3 在[所选环境的执行主机](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/install.md#L79-L86)安装和登录 Agent。欢迎页先列 Claude Code、Codex 和 Antigravity，再列机器上发现的其他 Agent；[可查看安装命令、逐步登录、取消或稍后设置](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/welcome-page.md#L9-L27)。一个实例就绪即可开始，不要求安装所有支持的 Agent。

“使用 Codex”还不足以确定运行环境。实例可以有不同的二进制、配置目录、登录或环境变量。能否延续原生会话取决于兼容性，而非显示名称：

- [Codex](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/providers-codex.md#L30-L36)：兼容的账号实例可共享同一 CODEX_HOME，使用不同的 shadow home。
- [Claude Code](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/providers-claude.md#L20-L27)：已有对话直接切换 Claude 实例要求共享配置目录。
- [ACP](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/providers-acp.md#L8-L30)：支持从 Registry 添加或指定本机命令，如 dsh --profile acp。能否选择模型、导入原生会话分别看实际能力。DSH 仍只走 ACP。

## 2. 模型选择与切换不是同一个问题

[新对话记住上次实例、模型与选项，项目指定的模型优先](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/composer.md#L58-L62)。未设置的推理等级和服务档位使用提供方默认值。这里的“上次”不能直接推导出多用户飞书群应共享最近选择。

| Agent | 模型来源及差异 |
| --- | --- |
| Codex | [App Server 分页查询 model/list](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/provider/CodexProvider.ts#L521-L535)。 |
| Claude Code | [结合模型目录、探测结果与项目配置](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/provider/ClaudeCodeModelRoutes.ts#L90-L114)。同名别名在不同目录下可能指向不同模型。 |
| Pi | [发现模型、思考等级与服务档位](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/providers-pi.md#L14-L18)。 |
| Antigravity | [从账号获取模型与思考等级](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/providers-antigravity.md#L32-L36)，不支持像其他实例那样随意添加自定义模型。 |
| DSH | 通过 ACP 报告模型和选项。T3 [把 DSH 探测会话的历史写入临时目录并禁用投影缓存](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/provider-acp-registry/src/server/probe.ts#L491-L520)，避免在用户历史中留下空会话。并非完全不创建探测会话。 |

[切换决策](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/ProviderSessionTransitionPolicy.ts#L12-L88)区分复用、下轮原会话换模型、重启后恢复、另建会话交接和拒绝。目标不可用时拒绝。同实例换模型也要由适配器判断；[通用 ACP 会话未声明可切换模型时会拒绝](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/provider-core/src/server/selectionTransition.ts#L19-L32)。[切换选择不会移动对话的工作区](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/ProviderSwitchService.ts#L104-L156)。

## 3. 原生历史导入不等于恢复原生会话

**本地扫描。** [欢迎页](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/welcome-page.md#L33-L46)扫描 Claude Code、Codex 和已启用的 Pi。近 30 天有至少三条对话的 Git 项目可被预选，不是说其他项目不能选。每批每项目最多 100 条会话和 4 GiB；每条保留首个用户请求及近期可见消息，共最多 200 条，不复制工具活动和附件。重复导入跳过已导入内容。[恢复信息单独保存](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/project/AgentSessionImporter.ts#L253-L272)：Pi 用原生文件路径而不是 UUID 恢复，原工作目录可能是关联工作树或项目根目录。

**通用 ACP。** 用户从实例卡选择项目、列出会话并导入。服务端[检查 load 或 resume、查找已有绑定、必要时重试历史导入](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/provider/AcpRegistrySessions.ts#L147-L200)。新导入按[项目根目录策略创建对话并绑定原生 ID](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/provider/AcpRegistrySessions.ts#L202-L235)，再[打开会话读取历史快照](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/project/AgentSessionImporter.ts#L545-L586)。[关联成功而历史复制失败](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/web/src/components/settings/AcpSessionManagementSection.tsx#L268-L288)是独立状态。上述路径不能推广成所有专用 ACP 适配器都有同等导入能力。

**DSH 的限制。** 本机版本[支持 list、resume，不声明 load，恢复时检查原目录](https://unpkg.com/@deepseek-ai/dsh-acp@0.2.2-rc.5/src/index.ts)；[恢复不会回放历史](https://unpkg.com/@deepseek-ai/dsh-acp-app@0.2.2-rc.5/README.zh.md)。所以会话能列出、能在原目录续聊，不代表能预览旧消息或迁移到别的目录。同一仓库、同一提交的两个工作树仍是不同目录。

## 4. 在同一个 Thread 中来回切换

示例：Codex A 实现功能 → Pi B 补测试 → Codex A 修复失败用例。代码文件由当前工作树提供，对话上下文另行处理。

1. B 没有可复用的原生上下文时，按容量从已允许的历史中选取内容（full_thread_summary），不把 A 的原生会话 ID 交给 B。
2. 切回 A，若 A 的原生会话可恢复且无需完整交接，按上次交付位置仅补充 A 错过的轮次（delta_since_target_last_seen）。若原生引用缺失或有待合回的上下文，可能需要重新选取完整范围。见[范围判断](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Orchestrator.ts#L9856-L9883)、[策略选择](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Orchestrator.ts#L9929-L9941)与[上游用例](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/testkit/ProviderSwitch.integration.test.ts#L3202-L3224)。
3. [可移植历史](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/portable-handoffs.md#L3-L20)并不承诺全量复制。初始历史预算默认 16,000 tokens；长对话优先原始请求、近期轮次、被中断的可见进展和关键操作结果，不截短本次输入。排除推理轨迹、原始工具状态和旧附件。支持时 Codex 接收结构化历史，其他情况以标注来源的上下文交付。可通过对话读取工具按需查询省略的历史。
4. T3 在部分恢复失败情形会用已有可见历史交给替代会话，见[导入会话恢复失败用例](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/testkit/ProviderSwitch.integration.test.ts#L1951-L1965)。这是新原生会话，不是原会话恢复成功。Lumo 已要求不能静默替换。

## 5. Lumo 已确认的产品选择

- **Agent 与实例**：支持发现、安装、登录、启用、禁用、更新及自定义 Agent。同一 Agent 可配置多个账号和运行环境。按实例动态发现模型和选项，DSH 的 ACP 探测不污染用户历史。
- **原生历史**：按能力扫描或列出、预览、去重导入和恢复。历史可读性与会话可恢复性分别标注。导入按主机、实例和原生标识识别来源。写入另按实际存储和记录互斥，两个实例共用同一记录时不能并发恢复；不同存储下的同名标识不合并。

- **新对话默认值**：用户本次明确选择 → 项目默认 → 当前操作者在同一主机及入口范围内最近使用的可用选择 → 主机默认。已有 Thread 保留自己的实例、模型与选项。群聊不用桌面或私聊的最近选择；共享话题沿用话题选择。明确指定但不可用时提示改选，不静默换账号。
- **接续**：目标工作树与原生会话兼容时优先恢复。同一对话首次向目标实例交接前说明接收方、将携带的内容及遗漏项并请求确认；此后在授权范围内自动交接，切回时优先增量交接。授权可撤销，不随账号或服务商更换而转移。只允许访问已授权的历史。恢复失败不自动发起新请求。
- **原目录冲突**：允许浏览元数据及可读取的历史，不自动在原目录运行 Agent。需要执行时先按 PRD 准备 Lumo 工作树。若不支持跨目录恢复，提供“带入可见历史，在工作树中新开原生会话”并要求确认；无可读历史时只允许用户自行补充背景后明确新开，或取消。标明原目录的未提交文件并未迁移。
- **清理后重建**。按原任务分支与清理时的 HEAD 重建，尽量复用原路径。分别验证检出和原生会话的兼容性。
- **逻辑回退**。同一 Thread 下，旧历史版本的会话只保留记录。再次发送前确认新建原生会话，仅交接保留范围，切回其他实例同样检查版本。
