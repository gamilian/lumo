# 技术选型 10 · 构建、分发与部署

**Linux 安装目标已确认，打包细节为建议。** Lumo Server 面向 Ubuntu 20.04 及以上版本直接安装，随附完整 Vue 3 WebUI。macOS 提供含 Server 的 Tauri 2 应用。飞书组件按需安装并携带验证过的 Node.js。具体发布格式与平台组合以实机验收为准。

## 1. 用户拿到什么

| 使用方式 | 建议发布物 | 首次使用与维护 |
| --- | --- | --- |
| macOS Desktop | 按架构构建的签名、公证 DMG，应用内含独立 Server 与本地启动页 | 拖到 Applications，首次打开先发现已有服务。没有服务时请求启动随附版本。退出 Desktop 后服务继续运行，替换整个应用前协调 Server 停机 |
| macOS 命令行与 Ubuntu 20.04 及以上 | 建议按系统和 CPU 提供 `tar.gz`，含 Server 可执行文件、许可及安装说明 | 解压即可从终端直接启动，无需图形桌面、系统 Node.js 或 systemd。空配置下可通过 WebUI 完成初始化 |
| 可选飞书 | 按平台打包适配器、私有 Node、SDK、共享 TS 客户端依赖、许可和兼容清单 | WebUI 展示组件状态、下载量、版本与连接结果。支持导入已校验的离线包。Server 负责启动和监管，未启用时不建立平台连接 |

优先验证 macOS arm64 与 Ubuntu 20.04 及以上的 x86_64、arm64。Intel Mac 单独评估宿主、Node 和各 Agent 的可用性。[Rust 平台支持表](https://doc.rust-lang.org/rustc/platform-support.html)列的是工具链基线。按 [Node 26 构建要求](https://github.com/nodejs/node/blob/v26.x/BUILDING.md)，Linux x64、arm64 要求内核至少 4.18、glibc 至少 2.28，macOS arm64、x64 至少 13.5。发行时分别公布核心、桌面、飞书和各 Agent 的已测环境，核查实际链接库与系统 WebKit。

### 1.1 Agent 安装与版本

- WebUI 探测 Server 进程实际可见的可执行文件、版本、账号环境和协议能力。允许指定绝对路径。服务进程与交互式 shell 的 PATH 可能不同。空配置时也可查看诊断和配置首个实例。
- 对每种 Agent 列出已有安装、受支持的安装与更新方法、所需运行时、无 GUI 授权方式和当前阻塞。安装或更新需要用户明确操作，切换前核对使用者和旧会话恢复能力。保留原驱动、实例与原生存储归属。
- 沿用[驱动选型](runtime-selection.md)。Claude Code 优先验证提供独立包的 ACP v2 路径，Codex、Pi 和其他 Agent 各自按目标版本检查。第三方 CLI 随包再分发前分别核实平台、许可、登录和更新责任。飞书私有 Node 与项目开发环境独立，使用者选择的 Agent 或项目可以有自己的 Node 依赖。

## 2. 构建和发布

1. **锁定输入**。使用同一源码版本、Cargo.lock 和 pnpm-lock.yaml。独立运行 Rust 核心构建与前端构建，执行[契约一致性检查](monorepo.md)和[分层测试](testing-selection.md)。只构建 Linux Server 时不编译 Tauri。开发环境可以分别启动 Server 和 Vite。
2. **组装 WebUI**。先生成 Vite 生产资源与内容摘要，再为发行目标开启嵌入功能。建议先用 [include_dir](https://docs.rs/include_dir/0.7.4/include_dir/) 验证。只嵌入本次清单列出的资源，清理构建暂存区并记录清单摘要。通过 [Cargo 构建输入跟踪](https://doc.rust-lang.org/cargo/reference/build-scripts.html#rerun-if-changed)和产物验收覆盖仅改前端、增加或删除分块文件的情况。完整工作台需实测编译峰值、首屏及包体，成本过高时可改为同版只读资源目录随包交付。
3. **独立导出飞书**。先生成可运行 JS，再用 [pnpm deploy --prod](https://pnpm.io/cli/deploy) 组装独立生产依赖。逐版本检查[依赖构建脚本](https://pnpm.io/settings/build#allowbuilds)，核对目标架构、运行时来源、模块解析和文件链接。发布包解压至隔离目录后验证 SDK、私有 IPC、启动失败提示和禁用行为。
4. **平台产物**。在目标平台打包并核对架构、运行时依赖、文件权限、许可清单、版本和摘要。Linux 按 Ubuntu 20.04 的系统库基线构建，核对实际所需的 glibc 和 libstdc++ 符号版本，在干净的 20.04 和较新版本上分别验证安装、启动及升级。macOS 按 [Tauri DMG](https://v2.tauri.app/distribute/dmg/) 与[签名说明](https://v2.tauri.app/distribute/sign/macos/)处理宿主、嵌套可执行程序、公证与首次打开。自动更新若采用 [Tauri Updater](https://v2.tauri.app/plugin/updater/)，另生成并核验更新签名。
5. **发布清单**。建议记录产品版本、源码提交、系统与 CPU、构建标识、组件版本、协议兼容范围、可读写数据库版本、迁移校验值、资源清单摘要、下载大小、解包空间、SHA-256 和签名。安装端以受信材料验证清单，再核验目标文件。发布过程先上传完整不可变产物，最后更新可发现版本。下载失败、目标不符、签名异常或空间不足均保留当前版本。

### 2.1 页面跨版本

[Vite 对动态导入失败的说明](https://vite.dev/guide/build#load-error-handling)适用于长期打开的标签页和桌面 WebView。入口 HTML 建议 `Cache-Control: no-cache`，内容哈希资源允许长期缓存。仅已知 SPA 路由返回入口页，缺失的脚本与未知 API 返回明确错误。

旧页面缺失动态资源时先核对 Server 身份、构建标识和兼容范围。允许用户保留或复制未发送内容，再提示刷新。草稿按服务、账号、数据代次和对话隔离，持久化范围与保存期限需另验。敏感设置与配对码不进入普通草稿。刷新后重新查原请求回执，恢复允许访问的视图。不能自动发送草稿、重发未决命令或无限重载。Server 暂时不可达时展示重连选项。

## 3. 运行、目录与无桌面部署

### 3.1 谁持有服务

- **macOS**。按[桌面宿主设计](desktop-selection.md)发现及启动独立服务。应用包固定后才启动其中的 Server。已有 CLI 或系统托管实例时优先复用，版本不兼容时说明管理来源及升级方法。需要登录时启动的用户可选择启用，M2 评估 [SMAppService](https://developer.apple.com/documentation/servicemanagement/smappservice)。
- **Linux**。保留直接前台运行方式。有 systemd 时建议提供用户级服务样例，指定绝对路径、数据根目录、工作目录和必要环境。按 [systemd.service](https://www.freedesktop.org/software/systemd/man/latest/systemd.service.html)评估 `Type=exec`、`Restart=on-failure`、重启间隔和启动限额。程序已执行后仍需等待数据库恢复与接口就绪。用户服务若要求登出后继续运行，核对 [linger](https://www.freedesktop.org/software/systemd/man/latest/loginctl.html) 或由部署者选择系统级托管。单纯 SSH 前台启动不保证断开后存活。
- **有序停机**。先请求 Server 进入维护并等待有效回执。核对 [systemd 对进程组的停止行为](https://www.freedesktop.org/software/systemd/man/latest/systemd.kill.html)及停机超时配置。终止信号和超时可能同时影响多个 Agent。异常退出按[执行契约](execution-contract.md)恢复。托管器只负责服务进程重启，继续任务和继续队列分别由用户决定。

### 3.2 数据位置

| 内容 | Linux 用户级建议 | macOS 用户级建议 | 更新要求 |
| --- | --- | --- | --- |
| 引导配置 | `$XDG_CONFIG_HOME/lumo` | `~/Library/Application Support/Lumo/config` | 保留监听、目录与启动设置。用户偏好和实例归属仍由 Server 保存 |
| 持久数据 | `$XDG_DATA_HOME/lumo` | `~/Library/Application Support/Lumo/data` | 保存服务身份、数据库、附件、升级记录和活动副本信息。正常升级不重置身份 |
| 管理的工作目录 | 数据根下的独立 `worktrees` 与 `scratch`，可另设根目录 | 同左 | 与数据库候选副本分开，升级或卸载不自动删除检出。项目和原生会话另行保护 |
| 日志与运行文件 | `$XDG_STATE_HOME/lumo`、`$XDG_RUNTIME_DIR/lumo` | `~/Library/Logs/Lumo` 与用户私有运行目录 | 日志脱敏并轮转。启动时重新核对锁和存活实例，过期地址只能用于诊断 |

参照 [XDG 目录规范](https://specifications.freedesktop.org/basedir/latest/)和 [Apple 文件系统说明](https://developer.apple.com/library/archive/documentation/FileManagement/Conceptual/FileSystemProgrammingGuide/FileSystemOverview/FileSystemOverview.html)。XDG 未设置时按规范处理默认位置，运行目录不可用时另建用户私有临时目录。使用系统服务时显式指定持久目录和运行账号。普通业务记录保存凭据引用，无 GUI 环境支持由部署者提供受保护的凭据来源。WebUI 可更换配置并验证结果，已保存密钥不回显。具体凭据后端和账号授权方式待集成验证。

### 3.3 Ubuntu 首次使用

1. 解压对应架构的软件包，以普通用户前台运行 Server。默认监听回环地址，页面、API 和 WebSocket 共用一个端口。首次启动不依赖预装 Agent。需常驻时可交给用户已有的进程管理工具。
2. 在自己的电脑上按[端口转发示例](transport-selection.md#42-无-gui-linux-首次配置)建立 SSH 本地转发，打开本地地址。管理终端可在首访前登记实际浏览器来源并按需取得一次性配对码。验证后进入 WebUI 选择服务器可见目录、配置 Agent 与可选飞书。转发断开仅影响入口。
3. 使用 Git 项目前检查系统 Git 的可用功能和项目目录权限。单个数据目录只交给一个 Server 写入。[SQLite WAL](https://sqlite.org/wal.html) 的活动库放在支持本机锁和共享内存的本地存储。升级时保留数据库、附件和实际检出，核对[原仓库与工作树的路径关系](https://git-scm.com/docs/git-worktree)。路径缺失或冲突时暂停关联操作并提示核对。

## 4. 如何升级及回退

| 情形 | 建议行为 |
| --- | --- |
| 纯 Desktop 更新 | 仅在独立运行的 Server、运行依赖和资源不受替换影响且协议兼容时单独更新。Server 从即将替换的 `.app` 运行时按整套升级处理 |
| 飞书组件更新 | 核对适配器协议和在途消息。先停止旧消费者并确认失去处理资格，保留去重与待核实记录，再切换新版。失败不影响其他入口 |
| Server 或共享运行时更新 | 下载和校验可提前完成。安装前暂停新领取、协调渠道收件，核对任务、审批、初始化、终端、清理和未决操作。等待收尾或按用户明确选择停止。不能仅为更新直接终止工作 |
| 程序包切换 | 按安装来源协调应用替换与服务重启。升级期间防止托管器重新拉起旧写入者。安装程序与服务按同一数据根做互斥检查 |

### 4.1 数据迁移与中断

1. 在维护状态下确认旧服务已停止写入且不会再次取得执行权。依[存储方案](storage-selection.md)保留一致备份、附件清单、来源去重与授权撤销记录。预估旧副本、候选库和解包所需空间。
2. 对候选副本迁移并验证版本、外键、业务约束和附件。将程序构建、协议兼容范围、数据副本及迁移状态写入切换记录。候选程序在验证期间不领取任务、不连接飞书。普通无损迁移沿用 `serverId` 和 `epoch`，新进程仍执行重启恢复流程。
3. 同一文件系统内原子替换活动清单，验证写入和父目录持久性。应用版本、服务启动路径与数据目录可能分别变化，进程每次打开业务写入前要核对实际运行版本和清单。程序或数据版本不匹配时进入维护状态。中断后先查证活动副本，确认唯一写入者再开放访问。
4. 未激活的迁移失败可继续使用兼容的原程序和未改变的原数据。只回退程序时先验证其能读写当前数据库。新版本已接受业务写入后，切回较早数据副本必须遵守[架构 §8.4](architecture.md#84-备份还原与旧版迁移)的还原流程，带入最新去重与撤销依据，生成新 `epoch`，冻结旧操作。不能通过替换程序或恢复旧卷自动放行未决任务。
5. 旧 Bridge 迁移先预览与备份，再按稳定来源导入。验证重复导入、缺失目录、旧群历史与授权差异。切换前确认旧消费者已经停止，回退前确认新版已停止。保留原始数据，导入过程不触发执行。

## 5. 隔离实验与证据

macOS 14.8.3 arm64、Rust 1.100.1、Axum 0.8.9、Tokio 1.54.2、rusqlite 0.40.2、SQLite 3.53.2、Vue 3.5.47、Vite 8.4.2。仅使用临时程序、合成数据、回环端口和临时文件。未运行现有 Bridge、实际模型或真实飞书连接。

| 实验 | 结果与限制 |
| --- | --- |
| 两版嵌入式 WebUI | Vite 生产资源经 `include_dir 0.7.4` 嵌入 Rust release 可执行文件。解压到只有该文件的运行目录，移走原始 dist，Server 的 PATH 指向空目录。Chrome 153 打开设置路由和同源 API，按版本打开同一 SQLite 文件。原型二进制 3,140,752 字节，首版压缩包 1,470,960 字节。仅含最小页面与测试路由，体积不能外推到完整 Lumo |
| 旧标签页加载新版 | v1 页面填写未提交草稿，停止服务并在原端口启用 v2。旧页面按需加载设置脚本，三轮均收到一次 404。提示后刷新成功进入新版，三轮内存草稿都清空。增加按模拟身份和对话隔离的 sessionStorage 后，另三轮同标签页刷新均保留测试草稿。只证明原型可行，尚未覆盖真实授权、换端口、关闭窗口和敏感字段 |
| 仅资源变更 | 保持服务版本不变，在嵌入目录增加再修改标记文件。两次 Cargo release 构建均包含新标记，第二次不再含原标记。完整构建仍需比较实际资源清单 |
| 可选飞书组件 | 核对 [Node 26.15.0 官方 SHA-256](https://nodejs.org/dist/v26.15.0/SHASUMS256.txt)。pnpm 12.29.0 从临时工作区导出一个共享包和 `@larksuiteoapi/node-sdk 1.77.0`。首次 deploy 因 protobufjs 7.6.6 的构建脚本未声明策略而失败。读过该版本脚本后在临时工作区显式禁用，复测通过。附私有 Node 后压缩 49,123,011 字节，展开约 181 MiB。异地解压、空 PATH 下从包内解析共享模块与 SDK，Client、WSClient 均可加载。未验证平台登录、消息收发或最终签名 |
| 升级中断 | Python 与 SQLite WAL 模型分别在复制后、迁移事务内、提交后、切换前、替换清单后各强制结束升级进程 4 次。另有忙碌拒绝和完整完成各 4 次。共 28 轮、56 次重开检查。切换前选择原库，切换后选择新库。两侧服务标识、数据代次、暂停标记与未决记录保持。事务内退出的四份候选库均回到原结构。仅验证本机进程中断，未模拟断电、实际应用替换、多个写入者或恢复后的真实任务 |
| Git 路径变化 | Git 2.51.0 合成仓库中只移动原仓库，关联检出无法解析 HEAD。恢复原路径后再次读到原提交和未提交的文件内容。升级或迁移目录后需复核工作树路径 |

## 6. 交付验收

- **M0** 在干净的 macOS、Ubuntu 20.04 和较新 Ubuntu 版本上验证 Server 包、独立启动、同源访问、配对和配置持久化。只构建 Rust 核心时不依赖前端工具链。在无 GUI、无 systemd、无系统 Node 的 Ubuntu 环境验收解压后直接启动和 WebUI 首次配置。分别测试端口转发重连与程序重启。
- **M1–M2** 验证软件升级后原仓库、工作树、PTY、账号与目录权限。验证 DMG 安装、系统托管、CLI 和 Desktop 争用同一数据根、应用退出后任务存活。用授权测试应用验证飞书组件安装、失败隔离和单一消费者。
- **M3–M4** 按 [测试选型](testing-selection.md)复验五种 Agent 与版本组合，逐项覆盖活动任务、终端、未决外部操作、低磁盘、迁移失败、断电、旧客户端、回退、卸载与还原。实测平台、正式签名、公证与凭据后端后公布支持范围。
