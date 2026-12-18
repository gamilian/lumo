# Lumo 功能对标矩阵 · PRD v1.17

与[产品需求文档](prd.md)配套。按用户任务合并 [上游指南](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/README.md)的 58 个主题，链接指向固定版本或已核对的专题笔记。**这里列的是交付范围，不是开发进度或测试结果。** T3 列仅说明参考能力，“Lumo 自有”不代表对上游缺少该能力的判断。

- **L01–L19** 对应 PRD 第 4 节。一项需求可分成多行，例如 L08 分别约束 Skills、Goal 和 MCP。一期 Server 支持 macOS 和 Linux，Linux 版面向 Ubuntu 20.04 及以上版本直接安装。无 GUI 主机通过 WebUI 配置和使用。Tauri 2 Desktop 首发 macOS。
- **提供**：该入口交付本行所述的一期操作；**按能力**：依据实例、协议与实际授权提供，受限时说明原因；**共享**：主机统一生效，无须单独操作界面；**—**：一期不要求该入口提供专用操作。其他文字表示具体子集。
- **飞书一期只交付飞书列写明的操作**。单聊、群聊和话题共同适用 [PRD 第 4.2.1 节的排除清单](prd.md#421-飞书一期不做的功能)，飞书侧管理开放范围，适配器与 Server 均不设允许名单，群聊按绑定和可见性展示，不设群角色。“不做”既不要求命令或卡片替代，也不限制向 Agent 提问。最后一列是各端的后续方向，不是 Desktop / Web 一期能力。

## 1. 本地工作台、项目与接续

| 功能 | T3 Code v0.1.15 对照 | Lumo 一期 | Desktop | Web | 飞书 | 后续规划 |
| --- | --- | --- | --- | --- | --- | --- |
| 本机启动与实例就绪 | [安装](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/install.md)、[后台运行](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/background-service.md)、[排错](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/faq.md) | L01 · 不依赖飞书，一个就绪实例即可工作 | 提供 | 无 GUI Linux 可独立完成首次配置 | 不做安装、登录与配置 | 后台服务管理与升级诊断 |
| 项目、Scratch 与多仓库 | [无项目对话](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/thread-sidebar.md)、[多仓库](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/multi-repo-projects.md) | L02 · 管理目录，按实际使用仓库隔离 | 提供 | 提供 | 选已有项目或 Scratch，不做目录注册和项目配置 | 项目动作和仓库高级设置 |
| 对话与历史 | [搜索、结项与归档](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/thread-sidebar.md) | L03 · 归档保留绑定，受理新消息时自动恢复 | 提供 | 提供 | 新建、选择、接续及自动恢复归档，不做批量整理与归档管理 | 分组、稍后提醒 |
| 原生历史导入 | [发现历史](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/welcome-page.md)、[迁移](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/thread-migration.md) | L03 · 分开验证列表、读取和恢复 | 按能力 | 按能力 | 仅接续已导入对话，不做扫描导入 | 更多来源 |
| 同主机多入口 | [后台运行](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/background-service.md)；飞书绑定为 Lumo 自有 | L11 · 个人单聊发起关联，工作台核对确认，各入口独立选对话 | 提供 | 提供 | 关联单聊可接续工作台对话，群与话题保留原绑定。WSS 收件，HTTPS 收发附件，无需公网入站 | 独立部署或手机内置 Hub；[同一飞书机器人关联多机](prd.md#63-一个飞书机器人连接多台-server后续) |
| 旧 bridge 迁移 | Lumo 自有 | L12 · 可跳过、预览、选择、备份、去重、回退 | 提供 | 提供 | 不做迁移、备份与回退 | — |
| 工作树与任务分支 | [项目工作树](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/project-settings.md)、[生命周期差异](worktree.md) | L14 · 首次即隔离，可选复制文件及初始化命令，默认 7 天结项，查看占用、手动清理和按原分支重建 | 提供 | 提供 | 查看初始化进度，可重试原拉取，不配置或清理工作树 | [更多项目动作](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/t3-json.md) |

## 2. Agent、对话与执行

| 功能 | T3 Code v0.1.15 对照 | Lumo 一期 | Desktop | Web | 飞书 | 后续规划 |
| --- | --- | --- | --- | --- | --- | --- |
| 五个重点 Agent | [Codex](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/providers-codex.md)、[Claude](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/providers-claude.md)、[Pi](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/providers-pi.md)、[Antigravity](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/providers-antigravity.md)、[ACP](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/providers-acp.md) | L04 · 多实例，DSH 仅 ACP。支持已接入驱动自定义路径及通过能力验证的通用 ACP 实例 | 提供 | 提供 | 选现有实例，不做账号与实例管理 | 更多专用适配器 |
| 模型与选项 | [模型与默认值](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/composer.md)、[实例差异](agent-sessions.md) | L04 · 动态发现，显示实际账号、模型和选项 | 按能力 | 按能力 | 选可用模型 | 更多模型参数 |
| 消息与引用 | [输入与文件](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/composer.md)、[问答附件](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/question-attachments.md) | L05 · 文字、图片、文件、项目引用，失败不丢草稿 | 提供 | 提供 | 消息、命令、收发文件和图片。Agent 可主动返回原始输出、图片和文件，图片直接显示，不做项目文件选择器 | [提示链接](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/prompt-links.md)、高级草稿 |
| 追加与队列 | [运行中发送](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/composer.md)、[策略差异](run-control.md) | L05 · 仅向指定的当前尝试追加，不支持且目标仍有效才排队，明确选择才中断 | 提供 | 提供 | 运行中直接发送排队，回复当前运行卡按能力追加，可查看队列、取消指定等待项。编辑、重排和单发已入队项仅限工作台 | — |
| 进度、停止与恢复 | [工具活动](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/activity-log.md)、[重启续跑](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/updating.md) | L06 · 公开进度；重启不续跑，任务与队列分别手动恢复 | 提供 | 提供 | 进度、停止、分别继续任务和队列。按能力回答指定问题，可逐条确认归属不明的新输入，外部操作结果由工作台核实 | 更细的步骤重试 |
| 权限模式与审批 | [权限模式](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/permission-modes.md)、[五种适配路径](permissions.md) | L07 · 默认完全访问；按实际能力选模式，明确授权范围 | 按能力 | 按能力 | 单聊按能力审批，群卡只提示等待。不做策略与持续授权管理 | 策略管理 |
| Skills | [技能配置](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/tools.md)、[选择差异](skills.md) | L08 · 发现、搜索、多选、预览，仅下一条普通请求 | 提供 | 提供 | 卡片预选与取消 | 技能管理与分发 |
| Goal | [原生目标](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/composer.md) | L08 · 设置、查看、清除，原生暂停与恢复按能力 | 提供 | 提供 | `/goal` | 更丰富的目标状态 |
| MCP | [MCP 配置](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/tools.md) | L08 · 沿用 Agent 配置，沿用工具审批 | 共享 | 共享 | 共享 | 统一管理中心 |
| 旁路与分叉 | [Side chats](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/thread-sidebar.md)、[分叉条件](btw.md) | L09 · 有上下文、可追问、可单停，带回仅生成草稿 | 提供 | 提供 | 旁路、追问、确认带回，不做历史分叉界面 | — |
| 压缩 | [命令](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/composer.md)、[压缩事件](compaction.md) | L13 · 自动由 Agent 决定，用量、事件、手动能力分开 | 按能力 | 按能力 | 按能力 | — |
| 跨实例交接 | [可移植历史](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/portable-handoffs.md) | L15 · 首次确认，范围内自动，切回优先增量，可撤销 | 提供 | 提供 | 状态卡按能力确认和撤销，无法安全呈现时由工作台处理 | — |
| 对话回退 | [回退和文件检查点](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/composer.md) | L18 · 逻辑回退，保留文件，确认后新建原生会话 | 提供 | 提供 | 不做 | 按历史轮次恢复文件（区别于 L14） |

## 3. 开发工具、设置与反馈

| 功能 | T3 Code v0.1.15 对照 | Lumo 一期 | Desktop | Web | 飞书 | 后续规划 |
| --- | --- | --- | --- | --- | --- | --- |
| 文件、Diff 与测试结果 | [文件、差异、行内评论](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/diffs.md) | L10 · 文件树、预览与引用，区分本轮提交、文件净变化和未提交改动 | 提供 | 提供 | 可收取 Agent 返回的测试原文和完整差异，不做文件树、预览器与 Diff 面板 | 完整编辑器、进阶审查 |
| Git | [提交与推送](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/source-control.md) | L16 · 按确认的内容、父提交和分支提交，推送单独确认 | 提供 | 提供 | 不做 Git 面板与专用操作 | 高级分支、PR 和 Issue 管理 |
| 交互式终端 | [终端](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/terminal.md) | L17 · 目标目录内输入、输出、中断、关闭 | 提供 | 提供 | 不做 | 高级终端管理 |
| 基础设置 | [项目设置](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/project-settings.md)、[偏好](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/composer.md) | L19 · 常用偏好和默认值，不追溯改写旧请求 | 提供 | 含主机项目、Agent 和可选飞书配置 | 不做设置页与偏好配置 | [主题](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/appearance.md)、[快捷键](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/keybindings.md)、[焦点导航](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/keyboard-focus.md) |
| 用量 | [Token、费用与额度](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/usage.md) | L19 · 按上报展示消耗、上下文与额度，未知不算零 | 按能力 | 按能力 | 只看状态摘要，不做跨实例用量面板 | 费用和预算管理 |
| 任务通知 | [完成、失败和审批提醒场景](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/mobile-notifications.md) | L19 · 基础提醒，定位原任务，不要求移动推送 | 提供 | 提供 | 原消息更新，仅工作台能处理时提示等待部署者 | 移动推送 |

## 4. 全平台一期不交付的专用功能

下列功能不计入一期。只需在架构评审中说明与既有能力的关系，不要求搭建空界面或运行服务。Agent 自带的 Plan、子 Agent、浏览器或代码托管工具仍可在实际权限内使用。

| 功能 | T3 Code v0.1.15 对照 | Lumo 一期 | Desktop | Web | 飞书 | 后续规划 |
| --- | --- | --- | --- | --- | --- | --- |
| Plan、子任务与编排 | [Plan 与权限](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/permission-modes.md)、[子 Agent](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/subagents.md) | 无专用交互 | — | — | — | 计划确认、委派、Orchestrator / Worker |
| 更多 Agent | [OpenCode](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/providers-opencode.md)、[Grok Build](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/providers-grok.md)、[Kiro](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/providers-kiro.md)、[Muse Code](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/providers-muse.md)、[fx](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/providers-fx.md) | 不承诺逐个专用适配 | — | — | — | 另核对既有 Gemini、Cursor、Amp、Aider 兼容性 |
| 辅助模型 | [文本生成模型](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/text-generation.md) | 无独立管理 | — | — | — | 标题、提交信息、PR 描述 |
| 浏览器与预览 | [内置浏览器](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/browser.md)、[导入](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/browser-import.md)、[默认浏览器](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/default-browser.md)、[设备预览](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/devices.md) | 不交付 | — | — | — | 页面选取、预览与标注 |
| 多媒体与可视化 | [窗口捕获](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/snap-shot.md)、[语音](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/voice-input.md)、[MCP Apps](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/html-renders.md) | 不交付专用功能 | — | — | — | 与普通图片附件分开评估 |
| 自动化与外部控制 | [工作流](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/workflows.md)、[外部 Agent](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/outside-agents.md)、[CLI](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/cli.md) | 不提供调度平台 | — | — | — | 定时任务、Webhook、外部调用 |
| Hub、多主机、移动与分享 | [远程访问](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/remote-access.md)、[连接诊断](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/t3-connect-troubleshooting.md)、[访客](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/guest-links.md)、[移动通知](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/mobile-notifications.md) | 单机内置 Local Runner，无需 Hub、隧道或中继 | — | — | — | [多 Hub 并存](prd.md#61-多个-hub-独立管理多台机器后续)、[手机独立连接](prd.md#62-手机独立连接与网络路径后续)、可选中继与分享 |
| 企业与凭据集成 | [受管策略](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/managed-policy.md)、[密钥](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/secrets.md)、[服务账号](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/secrets-1password-service-account.md)、[Connect](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/secrets-1password-connect.md) | 不做企业管理中心 | — | — | — | 外部密钥服务与组织策略 |
| 运维与诊断界面 | [诊断](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/diagnostics.md)、[问题调查](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/triage.md)、[数据收集](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/telemetry.md)、[许可清单](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/open-source-licenses.md) | 无独立运维台 | — | — | — | 高级诊断、反馈与管理界面 |

**不随后置项推迟的约束**：本地凭据保护、隐私边界、适用的许可义务和基本错误提示仍然有效。单台 Server 的 WebUI 与飞书长连接均无需 Hub。不实现子任务面板不改变主机对操作权限与目标的核实。
