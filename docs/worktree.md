# T3 Code 的 Git Worktree 生命周期

基线：[v0.1.15，提交 4a68c84](https://github.com/pingdotgg/t3code/tree/4a68c84103da3859d8b363a009216590b1b795ed)。以下为用户指南、源码及上游测试用例的静态核对，未在真实仓库上执行清理、恢复或合并。前四节描述 T3 Code，末节记录 Lumo 已确认的差异。

## 1. 选择工作区，而非等到首次写入

在普通 Git 项目中，[新对话的内置默认模式是 local](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/contracts/src/t3ProjectFile.ts#L155-L163)，可以被[项目、环境和 t3.json 设置](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/t3-json.md#L5-L12)覆盖。客户端[发送消息时准备工作树](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/web/src/components/chat/useComposerSend.ts#L1604-L1639)，启动请求区分[三种工作区](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/client-runtime/src/operations/commands.ts#L858-L893)：

| 选择 | 文件和分支 |
| --- | --- |
| Local checkout | 直接使用项目原有检出，能读写本地未提交内容；不是只读模式。 |
| New worktree | 从基准提交创建独立工作目录和分支。不是把原目录复制一份。 |
| New thread in this worktree | 另开对话，但共享已有目录、分支和未提交内容。聊天历史独立，文件不独立。 |

[共用检出时有任务运行就阻止切分支](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/thread-sidebar.md#L1-L7)。[原地切分支](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/web/src/components/chat/ChatOverlayHosts.tsx#L176-L183)时，未提交改动可能随之保留，也可能因冲突阻止切换。这与新建工作树不同。

另外，[同一提示并行发给多个模型](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/thread-sidebar.md#L19-L23)会为每个模型建独立对话和工作树；[Side Chat 共享父工作树](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/RunExecutionService.ts#L1097-L1103)。[T3 委派的子 Agent](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/contracts/src/orchestratorMcp.ts#L181-L185)默认共享，选隔离时从父提交新建，不带未提交编辑。不能把这些场景概括成“一对话一工作树”。

已有本地对话也可以通过 [t3_worktree_handoff](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/mcp/toolkits/worktree/tools.ts#L28-L37) 转到新工作树：结束当前原生会话，下一轮在新位置继续；已经有工作树则拒绝。它是显式操作，不是自动侦测第一次写入。

## 2. 从哪里开始

- 普通新工作树的[分支选择器优先默认分支，其次当前分支](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/web/src/components/BranchToolbar.logic.ts#L280-L284)。[从远端开始默认开启](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/contracts/src/settings.ts#L1622-L1626)：优先使用所选分支跟踪的远端分支，否则看 origin 同名分支，远端分支缺失时用本地分支。见[设置文案](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/web/src/components/settings/WorktreesSettings.tsx#L19-L30)和[创建时解析提交](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/ThreadLaunchService.ts#L783-L843)。显式 [MCP 交接](https://github.com/pingdotgg/t3code/blob/v0.1.15/packages/contracts/src/worktreeMcp.ts#L5-L18)默认基准则是当前检出分支。
- 标准路径[把选定引用传给 git worktree add](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/vcs/GitVcsDriverCore.ts#L8825-L8839)，不自动复制原检出的暂存区、未暂存或未跟踪文件。若选远端，连仅在本地的提交也不一定包含。项目初始化脚本另算。
- [分支前缀默认 t3/](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/project-settings.md#L26-L36)，可按语义命名；命名失败或冲突可保留临时名称。可以指定工作树存放目录、子模块和稀疏检出策略。
- [创建动作](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/t3-json.md#L71-L76)可配置为后台运行（默认）或等待完成。工作树本身未准备成功时，[队列保持暂停](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/Orchestrator.ts#L1121-L1135)，避免后续消息在项目原目录启动。不要把“工作树已建好”和“依赖初始化已完成”混为一谈。

## 3. 多仓库与交付

[多仓库项目](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/multi-repo-projects.md#L26-L38)按项目布局创建对话目录，选中的仓库各有工作树。可选仓库不超过 8 个时默认全选，超过时不预选，无提交的仓库排除。运行后还能追加仓库。仓库优先用对话指定的基准分支，否则用各自默认分支。**普通项目目录中，仓库外的文件可能通过链接共享，修改会影响其他对话。**

[审查与交付](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/source-control.md#L30-L48)支持单轮 Diff、相对基准分支的完整比较、逐仓库 Commit、Push、PR 和合并。工作结束与合入代码不是同一动作。不能把对话结项当成自动把文件写回原目录。另有[同时回退文件](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/composer.md#L99)的选项，仅限没有其他对话或活跃会话共享的工作树，也可能回退用户自己的编辑。

## 4. 对话状态和磁盘回收彼此独立

| 操作 | 含义 |
| --- | --- |
| Snooze | 隐藏至指定时间，任务可继续运行，不代表目录闲置。 |
| Settle | 暂时结项，可继续发消息激活。默认闲置 7 天或关联 PR 合并、关闭可触发自动结项，有在途工作等例外。可运行清理构建产物的项目动作。 |
| Archive | 归档后不能发消息，需先取消归档。并不意味着立即删除工作树。 |
| Delete | 删除最后一个使用者时，具备写权限且未启用随删清理的客户端可另问是否删除工作树。显式确认路径会复查共享关系并请求强制移除，不等同于自动清理。 |

来源：[对话状态和结项规则](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/thread-sidebar.md#L54-L68)、[删除确认](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/web/src/hooks/useThreadActions.ts#L579-L637)、[复查和移除](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/web/src/hooks/useThreadActions.ts#L710-L735)。

**[自动清理默认关闭](https://github.com/pingdotgg/t3code/blob/v0.1.15/docs/user/project-settings.md#L38-L46)**。开启后在启动、设置变化和每小时检查。可选触发条件包括闲置天数、结项后天数（0 表示下轮检查）、PR 已合并、结项或归档且没有超出默认分支的提交、最后一个使用者被删。**天数规则与已合并规则是独立触发条件**，并非必须同时满足；见[到期判断](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/storageCleanup.ts#L1606-L1651)。

- 保护活跃会话和仍被其他独立对话使用的目录。默认保留已跟踪文件改动和未跟踪文件，但被忽略的 .env、构建产物等可能被移除。可选更严格模式，保护除 node_modules 外的忽略文件；也可以只保护已跟踪的修改。
- 自动移除前[复查使用者与活动](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/storageCleanup.ts#L1651-L1708)，并[复核路径、分支、HEAD、本地修改和子模块](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/storageCleanup.ts#L2052-L2092)。常规按时间回收保留分支和对话历史，目录不是唯一历史来源。
- [下次运行时尝试重建](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/orchestration-v2/ProviderTurnStartService.ts#L1047-L1076)。普通受管单仓库优先本地同名分支，其次已发布的远端分支，两者都缺失时[还可能从当前项目分支等可用基准重建同名分支](https://github.com/pingdotgg/t3code/blob/v0.1.15/apps/server/src/workspace/restoreMissingWorktree.ts#L177-L244)。这不是还原原有内容的保证。不能恢复时报告失败；已删的未提交文件不能靠分支恢复。

## 5. Lumo 的取舍

[Lumo PRD 第 4.5 节](prd.md)规定：

- **创建**：Git 对话首次运行前就准备工作树，包含只读请求。默认从远端最新基准建独立任务分支，只有用户显式选择才能共享已有的 Lumo 工作树。非 Git 目录和 Scratch 不创建。
- **初始化**。项目配置默认空。新检出或重建后，按明确清单复制文件，再运行一条可选命令。失败在原目录重试。配置、输出和跳过由工作台管理。
- **结项**。默认闲置 7 天自动结项，保留目录。切项目和归档也不删除文件。工作台按检出显示磁盘占用和使用者。
- **清理**。用户在工作台预览并明确确认。复核分支、HEAD、检出版本、活动使用者、未保存内容及忽略项。检测到冲突或不明文件时保留目录。不自动改写用户 Stash，不强制移除。
- **续聊**。保留原目录时核对后复用。手动清理后仅按原任务分支和清理时 HEAD 重建并重新初始化，无法从分支找回未提交文件。共享检出只重建一次。

### 历史实验与限制

下列实验用于评估早期快照方案。一期已确定采用手动清理，未纳入工作区快照或无人值守删除。

**实验一：验证 Git 能表达两层改动。** Git 2.51.0 隔离仓库实验中，同一文件既有暂存又有未暂存修改，另有一个未跟踪文件和一个忽略文件。实验用临时仓库的 `stash -u` 创建样本、保留独立引用，再用原分支重新检出并应用包含暂存区的快照。HEAD、分支、状态、索引树、两份 Diff 和被保存文件的内容一致，忽略文件未恢复。仅证明普通样本可以恢复，不证明并发回收安全或所有文件类型可恢复。

**实验二：不借用 Stash 试还原。** 在另一个 Git 2.51.0 临时仓库中，分别记录 HEAD 到索引、索引到工作目录的两份二进制补丁，另存普通未跟踪文件。基于同一提交在独立的 detached 检出中依次应用两份补丁并补回未跟踪文件。样本包含同一文件两层修改、暂存后再修改的二进制文件、暂存和未暂存的删除、带空格的未跟踪路径及忽略缓存。HEAD、索引条目、两份 Diff、状态和文件内容校验值一致；忽略缓存未恢复，源目录、任务分支和 Stash 列表不变。临时仓库已清理。

**实验三在原路径完成了回收和重建。** 在单写入者的临时仓库中，任务分支含本地独有提交，Stash 已有一条记录。除第二次实验的样本外，还修改了一个已被跟踪、但后来匹配忽略规则的文件。先把快照及 SHA-256 清单保存到检出目录之外，在另一检出中试还原。故意损坏一份补丁后，清单校验在移除前发现了错误，源目录保持完整。

重新保存并核验后，实验脚本仅清理该合成样本中已保存的变更，用 Git 非强制移除工作树。推进默认分支后，按原任务分支在原路径重建，再从磁盘快照还原。任务分支、HEAD、索引条目、两份 Diff、状态、内容校验值与已有 Stash 记录均一致。匹配忽略规则的已跟踪文件恢复了修改，未跟踪的忽略缓存没有恢复。临时仓库已清理。

### 移动工作树后仍有写入的反例

在 Darwin 23.6.0、Git 2.51.0 的临时仓库中，一个独立进程打开已跟踪文件，保留可写句柄。主进程用 `git worktree move` 移动工作树，确认原路径消失，新位置的 Git 状态干净。此时独立进程通过之前打开的句柄追加内容并同步到磁盘。新位置的文件收到这次写入，Git 报告文件已修改。移回原路径后，追加内容仍在。实验未请求移除工作树，临时仓库已清理。

移动目录和一次干净检查都无法证明写入已经结束。手动清理前要提示用户关闭外部写入程序并复核现场，见[架构第 9.5 节](architecture.md#95-手动清理与续聊)。

**补充实验（Git 2.51.0）**　在临时仓库以本地引用模拟较旧的 `origin/main`，从该引用新建工作树。主目录较新的本地提交、被忽略的模拟配置和构建目录均未带入。任务工作树中执行一次 Stash，两边读取的 `refs/stash` 相同。将手写文件放进被忽略的 `build/`，普通 Git 状态仍然干净。仅靠目录名或普通 Git 状态无法认定可以删除。临时仓库已清理。参见 [Git 工作树的引用共享和移除规则](https://git-scm.com/docs/git-worktree)。
