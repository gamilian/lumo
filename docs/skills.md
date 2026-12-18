# Skills：T3 Code 与飞书 bridge 的区别

对照本机安装的 T3 Code [v0.1.15](https://github.com/pingdotgg/t3code/tree/v0.1.15)。

| 环节 | T3 Code | 旧版飞书 bridge |
| --- | --- | --- |
| 列表范围 | [输入框](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/web/src/components/chat/ChatComposer.tsx#L1146-L1148) 取所选 provider 的技能；[优先使用当前工作目录的快照，没有时用 provider 列表](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/client-runtime/src/providerSkills.ts#L132-L137)。 | 注册表汇总已接入 agent 的技能，允许按 agent 筛选。 |
| 去重 | [菜单](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/client-runtime/src/providerSkills.ts#L22-L53) 先排除未启用或不可由用户调用的项，再对名称去首尾空白、转小写，保留首次出现的项。 | 按 `SKILL.md` 的真实路径合并来源。不同路径的同名技能可能有不同指令或依赖不同资源，不全局按名字覆盖。 |
| 选择与发送 | [选择技能](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/web/src/components/chat/ChatComposer.tsx#L2295-L2310) 向当前草稿插入 `$name`。具体发送由 provider 处理，例如 [Claude](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/provider/Drivers/ClaudeSkillDispatch.ts#L23-L61) 将最后一个匹配的技能转换为原生 `/name` 调用。 | 卡片显示待用的 `$name`；bridge 在下一条普通任务被接受时取出技能并清空选择，仅这一次附加名称和文件路径。`/btw` 不使用也不清空选择。 |

飞书[卡片回传交互](https://open.feishu.cn/document/feishu-cards/configuring-card-interactions)没有写入原生聊天草稿的接口。[卡片输入框](https://open.feishu.cn/document/feishu-cards/card-json-v2-components/interactive-components/input)的 `default_value` 只作用于卡片内的组件，不是会话底部的输入框。

bridge 兼容旧卡片及会话中的 `agent:路径` 标识；同一个文件即使此前被选中过两次，也只计一次，移除一次即可。清除选择只影响未来的请求，不能撤回 agent 已读取的内容。

## Lumo 一期

上表的 bridge 列描述迁移前的机器人，不是本工作树所含代码的版本说明。以 [PRD 第 4.2、4.12 节](prd.md) 为准：按实例和项目发现、搜索技能，按真实路径去重，支持多选、预览、取消和单次附加。只有主机接受对应普通请求时才消费（包括入队），不因旁路、拒收或其他操作者的发送而清空。飞书使用卡片，不强求写入原生草稿。技能市场、固定注入和统一 MCP 管理不在一期范围内。

受理后，技能归原请求。即时请求明确未送达时，允许随原输入找回，不覆盖新预选；已入队则仅保留在原项。送达不明时先核实，不重新附加到下一条消息。飞书通过卡片展示可找回的内容，不改写输入框。见 [PRD 第 4.7 节](prd.md)。
