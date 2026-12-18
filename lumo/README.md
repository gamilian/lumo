# Lumo 本地工作台

当前 M2.2 飞书原位置回信试用包在 `artifacts/m2.2-reply/`，数据库为 v24。v23 核对入队版保留在 `artifacts/m2.2-admit/`。v22 长连接收件版保留在 `artifacts/m2.2-connect/`。v21 飞书单聊关联离线试用包保留在 `artifacts/m2.2-link/`。v20 飞书离线回放包保留在 `artifacts/m2.2-replay/`。v19 桌面与设置包保留在 `artifacts/m2.1-desktop/`。v18 工作树管理包保留在 `artifacts/m1.4-cleanup/`。v17 对话结项试用包保留在 `artifacts/m1.4-settle/`。v16 交互式终端试用包保留在 `artifacts/m1.4-terminal/`。v15 附件和图片试用包保留在 `artifacts/m1.3-attachments/`。v14 推送包保留在 `artifacts/m1.3-push/`。v13 暂存包保留在 `artifacts/m1.3-stage/`。v12 修复包保留在 `artifacts/m1.3-fixes/`。从 v11 升级保留旧账号绑定，使用前需重新确认模型服务商。v11 保留在 `artifacts/m1.3-native/`。请求恢复试用包在 `artifacts/m1.3-receipts/`，数据库为 v10。运行与提交恢复试用包在 `artifacts/m1.3-reliability/`，上一本地提交版保留在 `artifacts/m1.3-commit/`，数据库均为 v9。历史提交差异与分页版（v8）在 `artifacts/m1.3-history/`。轮次变更版与 Git 行引用版分别保留在 `artifacts/m1.3-round/` 和 `artifacts/m1.3-git/`。文件预览版（v7）保留在 `artifacts/m1.3-files/`，M1.2（v6）保留在 `artifacts/` 根目录。升级前停机并备份整个数据目录。请勿让旧版接管新版未完成的写入。启动步骤见 [RUN.md](RUN.md)。

工作台支持按仓库配置工作树初始化，取消、重试或跳过失败步骤，并在共享检出的执行结果待核实时暂停派发。已支持 Git 首次检出、多仓库选择、显式共享和拉取失败后的手动恢复。保留队列管理、并发调度、Codex 原生追加、停止并发送和中断恢复。浏览器可以配对、保存项目、选择模型、处理审批与提问、同步状态和跨窗口停止任务。项目登记仅保存路径。在线模型复验、桌面系统通知和飞书接入按[实施计划](../docs/implementation-plan.md)继续开发。

## 评审范围

对照 [PRD v1.17](../docs/prd.md)、[总体架构 v0.35](../docs/architecture.md) 和 [执行契约 v0.9](../docs/execution-contract.md)。评审时先核对工作树根和未跟踪文件。Server 组装在 `apps/server/`，执行入口在 [Tasks::execute](crates/lumo-app/src/lib.rs)，界面在 `apps/web/`。上级目录中的旧版飞书机器人仍有独立的启动方式和数据。飞书绑定、迁移与真实旁路分别在 M2.2、M2.3、M3.3 验收。

## 从源码启动

在本目录执行。需要 Rust 1.92.0、C 编译器、Node 24.16.0 和 pnpm 12.29.0。工具版本见 rust-toolchain.toml、.node-version 和 package.json。SQLite 随 Rust 工程编译。旧 Bridge 继续使用上级目录的 npm 工程。

```sh
pnpm install --frozen-lockfile
pnpm run bundle:server
./target/release/lumo-server --demo-agent --disable-codex --data-dir "$HOME/.lumo-demo" --port 8765
```

在 Server 前台输入 `pair`，再打开 http://127.0.0.1:8765/ 。

## 独立开发与测试

- 纯 Rust 构建用 `cargo build --locked -p lumo-server`，默认不嵌入前端。单包检查如 `cargo test --locked -p lumo-store`。
- 单独构建 Web 用 `pnpm --filter @lumo/web build`，直接消费 packages/contracts/generated。开发时在两个终端分别运行 `cargo run --locked -p lumo-server -- --demo-agent --data-dir "$HOME/.lumo-demo"` 和 `pnpm --filter @lumo/web dev`。Server 终端输入 `pair 5173`，浏览器打开 http://127.0.0.1:5173/ 。
- 公开类型在 crates/lumo-wire。用 `pnpm run contracts:generate` 更新 JSON Schema、类型声明和独立校验器。运行 `pnpm run contracts:check` 对比完整文件集合。packages/client-runtime 封装请求、格式校验与回执查询。
- `pnpm run check` 运行格式、Clippy、生成物和类型检查。`pnpm test` 运行 Rust 与 Vitest 测试。
- `pnpm run package:server` 在当前平台构建带 Web 的二进制，并生成 artifacts/ 下的开发包与 SHA-256 文件。使用系统 tar。开发包未完成发行签名和许可汇总。
- 先构建内置 Web 的 Server，再用 `pnpm exec playwright install chromium` 准备浏览器并运行 `pnpm run test:bundle`。也可用 CHROMIUM_PATH 指向已有 Chromium 可执行文件，LUMO_TEST_BINARY 指向解压的当前平台程序。集成测试使用独立 HOME、随机端口和临时数据目录。
- `pnpm run test:recovery` 用带 WebUI 的开发包、Chromium 和 `ps` 验证慢订阅、积压、停止与重启，并输出本次测量值。可用 `LUMO_TEST_BINARY` 指定解压后的程序。
- `pnpm run test:ssh` 另需 OpenSSH 客户端和安装了 AsyncSSH 的 Python 环境，本轮使用 Python 3.11 和 AsyncSSH 2.24.2。用 `LUMO_TEST_PYTHON` 指向该解释器。测试仅监听回环地址，使用一次性 Ed25519 密钥和独立的主机密钥记录，转发仅允许访问本轮测试端口。
- `pnpm run test:tasks` 使用仅测试构建开启的 test-hooks。独立模拟子进程记录实际收件与开始，测试从应用层的 accepted、claimed、marked、started、finished 暂停点控制执行。测试用模拟飞书收件箱按消息标识保留首次目标与绑定版本。独立适配器的本机验证见下文，真实平台联测待完成。

- `pnpm run test:codex` 使用已安装的 Codex CLI、独立 HOME 和 CODEX_HOME 以及仅监听回环地址的 Responses 服务。测试会在临时 Scratch 下批准固定命令，并在临时 Git 项目中审批补丁，确认写入发生在受管检出。构建带 WebUI 的包后，用 `LUMO_CODEX_BROWSER=1 node --test tools/codex.local.mjs` 从第二个入口审批和回答。加 `LUMO_CHECK_IDLE=1` 复验等待审批跨越连接检查周期。
- 节省磁盘时可在开发构建前设置 `CARGO_INCREMENTAL=0` 和 `CARGO_PROFILE_DEV_DEBUG=0`、`CARGO_PROFILE_TEST_DEBUG=0`。完成打包测试后在本目录运行 `cargo clean --target-dir "$PWD/target"`，保留 artifacts 中的包。

## Codex 运行方式

- 每次执行启动独立 stdio App Server。先检查账户、模型与权限，已有会话通过 thread/resume 恢复并核对当前最后一轮。历史不符时不会另建会话代发。派发前持久化标记，turn/start 响应关联原生线程和轮次。turn/interrupt 回执与 turn/completed 终态分别处理。
- 进度每 75 毫秒合并写入，终态前刷新。JSONL 输入单帧上限 8 MiB，读取队列按帧数和累计字节限制。异常退出、连接超时或派发后缺少可信终态时保留待核实状态。当前每轮最多记录 128 个交互请求。单次审批与回答按尝试和请求标识提交，经领取和发送标记后投递。恢复不重放旧决定。
- 已在 macOS ARM64 用 0.177.4 执行中文流式回复、重启续聊、单次命令与补丁审批、回答、停止和完全访问会话。测试模型返回来自本机可控 Responses 服务。提问测试只在临时配置中开启 default_mode_request_user_input。实际账户在线推理和 Linux 原生 Codex 尚待验证。

## 可控任务实现

- lumo-domain 处理运行阶段和停止条件，lumo-ports 定义 Journal 与 Agent，lumo-app 负责准备和派发，lumo-runner 启动独立进程。lumo-store 在 SQLite 同一事务内更新任务、回执与游标。每条对话至多一条占用主线的记录，结果未知时继续占用。
- 每次取得主线都会记录准备代次、执行顺序和派发证据，继续同一 Run 时保留上次尝试。任务使用 POST /api/v1/tasks，按原请求查询 GET /api/v1/tasks/{id}。同步使用 /api/v1/events，客户端校验主机、代次、启动标识与游标。每个快照分段发送，每段最多 128 KiB 原始 JSON 数据，一次只等待一个确认。中间确认仅放行下一段，完整校验后才更新视图和游标。重连重新读取最近状态。当前仍会在内存构造完整视图，历史分页、增量同步和长时间积压测试待后续实现。
- 一条输入只允许 8192 字节。等待项由对话固定的实例、模型和权限执行。队列变化与主线停止范围分别校验版本。停止并发送满足条件时在收尾事务中移交主线。普通队列在收尾时登记就绪游标，取得执行名额后再用单个事务核对队首并取得主线。对话保留最近 30 条任务的展示窗口，历史记录仍在库中。目录选择与派发前复核规范路径、设备号、inode、Git 仓库及检出身份和任务分支。
- `--max-runs` 默认 4，属于开发期暂定值。单实例的自动队列按首次就绪游标调度，每次领取一项。未取得名额时仍可暂停、编辑和移除。等待审批占用名额，审批与停止命令不申请新名额。调度通知可以合并，另有 5 秒定时复查。恢复时先暂停原队列。
- 继续任务仅适用于能证明未派发的中断输入。目录快照只计算元数据摘要，不跟随符号链接。超过 10000 个条目或无法取得摘要时不开放原地继续。Git 检出就绪后再记录 HEAD、任务分支和暂存区条目摘要。恢复前及派发前复核现场。Codex 0.177.4 的 thread/resume 可接续会话，没有直接续跑被中断轮次的接口。
- turn/steer 携带 expectedTurnId。追加与终态交换到达顺序时保留原结果，待明确接收结论后交接。追加等待超过 15 秒或回执不匹配时暂停队列并取消未发等待项的自动资格。当前每次尝试最多记录 128 条追加。实际旁路执行留在 M3，M0.6 使用停止范围版本变化模拟旁路增减。

## M2.2 飞书原位置回信试用包

回信默认关闭。参阅[独立应用试用步骤](RUN.md#向飞书原消息回信真实发送)。在模拟核对模式上增加 `--feishu-reply` 后，管理员须确认启用真实回信并逐条确认入队。输出为成功模拟任务的一段文本，完成后自动回复原消息，无额外发布步骤。普通群聊按成员分别接续，群内回复仍可能被其他成员看到。

- 回信能力 `feishu.reply` 使用 `startReply` 和 `enqueueReply` 区分旧客户端的操作。首次收件、核对入队分别记录资格和授权。既有收件不补授权。编辑过的等待项、文件、追加输入、独立工作台任务和离线回放不外发。
- [投递记录](crates/lumo-store/src/replies.rs)与运行完成同事务写入。按原始收件、对话、运行和执行尝试绑定，固定回信 UUID。当前配置的最近 64 条记录通过 `GET /api/v1/feishu-replies` 查询，任务结果和平台回执分别展示。
- [长连接组件](apps/feishu/src/reply.ts)通过私有协议 3 请求核对原消息。断线前的查询结果不能授权新连接。服务端复核连接代次和原目标，提交发送标记后才交付正文。发送只调用原消息的回复接口，话题不回退到群聊。平台确认需匹配聊天、话题和父消息，并包含独立消息编号。
- 重新启用同一应用、租户和机器人会继续检查尚未发送的记录。平台拒绝、核验失败、输入变化和结果未知均不会自动重发。若发送中断或无法持久化回执，退役或重启时将未决发送标为待核实。原消息查询与平台写入之间仍有时间差，停用无法撤回在途请求。

### v24 验收

macOS ARM64 最终分组共 501 项通过。Rust 23、Vitest 16、进程与故障 278、包与浏览器 44、桌面 7、飞书专项 68、双向兼容 40、升级 22，另有 Codex CLI 配本地 SSE、慢订阅恢复和本机 OpenSSH 各一项。另验打包样例、正式桌面应用生命周期，以及 Ubuntu Base 20.04、24.04 的 ARM64 和 QEMU x86_64 独立 Server。Linux 未附飞书组件。

研究树 `data/.m2/reply/` 保存 quality-final.log、check-delivery.log、mac-final.log、wk-final.log、linux-final.log、samples.log、app-final.log、release-final.log 及 count.py。飞书专项中 15 项覆盖回信。测试用包内 Node 和连接入口，模拟平台 HTTPS 响应并连接本机 WSS。两位成员在同一群分别发普通消息并参与同一话题，四条回复对应三条对话和四个不同的父消息。查询原消息时断线，重连后查询两次、发送一次。强制重启、回执写库失败和租户切换均未产生重复发送。实际平台消息字段、权限、话题落点和回执语义仍待独立应用联测。

## M2.2 飞书长连接核对入队试用包

按[试用步骤](RUN.md#核对长连接消息并加入模拟队列)使用独立测试应用。长连接默认关闭。仅在显式指定 `--feishu-review --demo-agent --disable-codex` 和组件、凭据路径时开放核对入队。工作台管理员逐条确认后，消息进入模拟队列。真实首投时序、平台授权与回信仍待独立联测。请勿连接正在使用的业务应用。

- [待核对收件](crates/lumo-store/src/tasks/admission.rs)与首次保存文本同事务写入。v22 和只收件模式下的历史消息不补录，重投也不产生受理权。单聊按原成员核对，群内按成员隔离，同群同话题共用对话。每个范围首次确认创建独立 Scratch。离线单聊关联不能访问这些对话。
- [受理事务](crates/lumo-store/src/tasks/feishu.rs)复核主机启动编号、连接版本、当前应用、租户、机器人、目标、停止边界与队列版本。就绪信号仅在本次进程内有效。停用后仍可查询原回执和取消待核对消息。受理后按现有队列与恢复规则运行。原队列暂停时继续等待。
- 能力 `feishu.review` 开启 GET 和 POST /api/v1/feishu-inbox 及 GET /api/v1/feishu-inbox/{id}。工作台使用 live=true 获取来源范围，按入口分别保存待查编号。浏览器刷新、查询与重投不重新派发已受理消息。

### v23 验收

macOS ARM64 共 483 项通过。Rust 23、Vitest 16、进程与故障 278、包与浏览器 44、桌面 7、飞书专项 53、双向兼容 38、升级 21，另有 Codex CLI 配本地 SSE、慢订阅恢复和本机 OpenSSH 各一项。另验正式桌面包、回放样例和 Ubuntu Base 20.04、24.04 的 ARM64 及 QEMU x86_64 独立 Server。Linux 未附飞书组件。长连接测试使用合成数据和本机服务。WKWebView 与 Chromium 分别确认两位成员的同话题消息，只创建一条对话。

验收目录 `data/.m2/admit/` 保留 quality-final.log、mac-final.log、remaining.log、wk-final.log、linux-final.log、last-check.log、samples.log 和 app-final.log。count.py 按最终各组汇总，不重复计入专项复跑。ready-red.log 与 ready-green.log 记录握手完成前的受理保护。v22 双向兼容测试初版漏列版本，修正能力分组后通过。浏览器双待查请求与 Codex 默认设置提示曾偶发超时，保留 mac-first.log、mac-codex.log 和 codex-2.log。原超时下复跑及最终分组通过，原因仍未确定。

## M2.2 飞书长连接收件试用包

[试用步骤](RUN.md#飞书长连接收件验证可选)适用于独立飞书企业自建测试应用。默认关闭。显式启用后，配对管理员在[主机设置](apps/web/src/FeishuSettings.vue)保存应用、租户与机器人标识，核对开放范围和其他消费者，再手动启动。无 Agent 也可管理。关闭窗口后连接继续，重启主机后保持停用。**开启后可能分走真实消息。此版只验证收件，不会入队、回复或执行命令。**

- [连接管理](apps/server/src/feishu/connection.rs)通过能力 `feishu.connection` 提供 GET 和 POST /api/v1/feishu-connection，以及 GET /api/v1/feishu-connection/{id}。配置和启停按版本串行，受理回执和实际连接状态分开。回包丢失时客户端按原编号查询一次，仍无法确认时保留编号提示，需核对当前状态。
- [子进程监管](apps/server/src/feishu/connection/worker.rs)在启动时读取主机私有文件，经标准输入交给独立组件。锁覆盖同机同用户、共享 /tmp 的 Lumo 实例，子进程继承锁。锁无法排除不同用户、容器、其他主机或旧 Bridge。停用事务撤销接收资格。组件退出或主机正常停机按原代次清除登记，崩溃或数据库不可写时下次启动清除。
- [飞书入口](apps/feishu/src/connect.ts)经固定 HTTPS 地址取得租户令牌、核对机器人 Open ID 并发现 WSS 端点。事件合并前检查应用、租户及原始信封。每次连接最多 32 条等待确认。连续 60 秒窗口内第 4 次掉线暂停重试。主机对在线组件的读超时为 12 秒，对连接和重连的就绪时限为 30 秒。
- [独立收件记录](crates/lumo-store/src/connection.rs)按应用、租户、消息编号查重。支持的文本在 SQLite 提交后才成功确认。来源、时间或正文冲突时保留首次记录。配置切换不删除收件，配对管理员可见当前应用和租户的累计数量与最近 20 条。没有过期清理。长连接与离线回放互斥，离线授权和目标不能用于长连接。

### v22 验收

macOS ARM64 共 469 项通过。Rust 23、Vitest 16、进程与故障 278、包与浏览器 44、Desktop 7、飞书专项 42、双向兼容 36、升级 20，另有真实 Codex CLI 配合本地 SSE、慢订阅恢复和本机 OpenSSH 各一项。包内样例与正式桌面应用生命周期另验。Ubuntu Base 20.04 和 24.04 的 ARM64 和 QEMU x86_64 验证了独立 Server、无 Agent 配置、凭据缺失和重启保留配置。Linux 包未含飞书组件。

[连接测试](tools/connect.e2e.mjs)与[回放测试](tools/feishu.e2e.mjs)使用合成数据、本机协议服务、模拟 HTTPS 响应和临时证书 WSS，覆盖正式组件入口、窄屏 Chromium 和真实 WKWebView。用 `pnpm run test:feishu` 运行源码测试。完整专项需配置带 WebUI 的 LUMO_TEST_BINARY、LUMO_FEISHU_PACKAGE 解压目录、LUMO_DESKTOP_PROBE、LUMO_FEISHU_BROWSER=1、CHROMIUM_PATH、v20 LUMO_REPLAY_BINARY 和 v21 LUMO_LINK_BINARY，再运行 `node --test tools/feishu.e2e.mjs tools/connect.e2e.mjs`。

验收目录 `data/.m2/connect/` 保留 quality-final.log、check-delivery.log、mac-final.log、wk-final.log、linux-final.log、samples.log 和 app-final.log。retire-red.log 与 retire-green.log 记录了退出后残留接收代次的复现与修复。真实平台身份、应用权限、首投时延、单聊授权、回信、卡片和双向附件仍待独立测试应用联测。

## M2.2 飞书单聊关联离线试用包

按[演练步骤](RUN.md#演练单聊关联更换与撤销)使用包内 `link.jsonl` 和 `follow.jsonl`。独立组件处理合成事件。工作台管理员模拟单聊操作，主机终端代替飞书显示一次性核对码。限禁用 Codex 的模拟服务，请使用新数据目录。普通启动旧库前请停机备份完整目录。

- [单聊关联](apps/web/src/ReplayLinks.vue)由合成单聊发送 `/link` 发起。核对码 120 秒有效。重投不续期，重启作废未处理的码。更换前列出原关联。确认、取消、解除和切换都检查主机、数据代次、启动编号、关联版本、前一关联和单聊绑定版本。确认同时消费本次申请并保存回执。两个窗口同时确认只有一个通过。回执仅反映原操作，跨窗口操作后请刷新关联。
- [持久化](crates/lumo-store/src/tasks/links.rs)分别记录单聊自己创建的对话、选中的工作台对话和关联版本。仅开放工作台创建的非项目模拟 Scratch，排除其他单聊、群聊和 Codex。更换目标不改变已收消息的目标。解除或替换后，依赖原关联的待处理消息只可取消，重新关联同一人也不会恢复旧授权。已入队任务正常继续。普通重启保留已确认的关联和选择。还原历史备份后的独立撤销依据尚未实现。
- 管理员接口使用能力 `feishu.links`。GET /api/v1/feishu-links 返回关联和可选目标，POST 同路径提交操作，GET /api/v1/feishu-links/{id} 查询原回执。GET /api/v1/feishu?links=true 返回回放批次和失效标志。POST /api/v1/feishu-restart 只接受本次启动和当前已结束的批次，响应表示请求已接收，结果通过刷新收件箱核实。重读受原启动路径限制，不能通过页面指定程序或路径。旧页面仍会禁用已失效消息的入队按钮，但误提示有前序消息，请刷新到新版查看原因。

### v21 验收

macOS ARM64 共 449 项通过。Rust 23、Vitest 16、进程与故障 278、包与浏览器 44、Desktop 7、飞书专项 25、双向兼容 34、升级 19，另有真实 Codex CLI 配合本地 SSE、慢订阅恢复和本机 OpenSSH 各一项。另用解压样例联测 v20 页面和 v21 管理员页面，验证换绑后只可取消的消息、重启后接收范围和原运行数量。Ubuntu Base 20.04 和 24.04 的 ARM64 和 QEMU x86_64 通过独立 Server 验收。飞书组件仅在 macOS ARM64 打包验证。

记录保存在研究树 `data/.m2/link/` 的 quality.log、quality-final.log、mac2.log、wk-delivery.log、app.log、samples.log 和 linux.log。首次冷启动探针缺少同目录 Server，补齐同版程序后原条件单测和整组通过。重启断言已分开验证启动编号变化与业务状态不变。复验时设置 LUMO_REPLAY_BINARY 为 v20 Server，桌面探针须与带 WebUI 的 Server 同目录。仅完成离线演练，真实平台的收发、身份验证、可见范围和卡片仍需联测。

## M2.2 飞书离线回放试用包

[试用步骤](RUN.md#飞书离线回放可选)使用独立 Server、可选 macOS ARM64 回放组件和合成事件。临时目录或新目录优先。前台运行该历史版本的 Server 会升级到 v20，请先停机备份整个数据目录。桌面自动启动拒绝升级已有旧库。

- [适配器](apps/feishu/src/event.ts)通过 SDK 1.77.0 解析单聊与群提及的普通文本。[私有管道](packages/client-runtime/src/feishu.ts)逐条传递，Server 提交收件事务后才确认。适配器只收到本次回放文件中的输入和收件结果。默认关闭，显式启用仅限禁用 Codex 的模拟服务。组件失败时保留工作台和已经持久化的记录。测试使用单独的回环 WS 夹具，试用包只包含离线入口。
- [收件与绑定](crates/lumo-store/src/tasks/feishu.rs)按应用、租户、消息编号查重。原始事件投递编号不参与查重。相同编号的来源、创建时间或归一化正文不一致时计为冲突。单聊绑定核对原成员，群内话题按群与话题共享，其他群消息按群与成员隔离。回放独立存储，不给线上应用复用。
- 配对的管理员在[收件箱](apps/web/src/ReplayInbox.vue)逐条核对。能力 `feishu.replay` 开启 GET /api/v1/feishu、POST /api/v1/feishu、GET /api/v1/feishu/{id}。查询只返回前 64 条待处理消息。确认入队要求原收件编号、主机身份、数据及启动代次、当前目标、版本、停止边界和队列版本。首次绑定、加入队列、唤醒结项及保存回执在同一事务内完成。取消只处理原消息，未创建对话的范围也可取消。回执不明时按原请求查询。任务快照用 `replay=true` 协商来源范围。
- `pnpm run test:feishu` 使用源码适配器与本地 WebSocket 测试。用 `pnpm run package:feishu` 导出 JS、SDK 依赖、私有 Node 与样例。要验证包内版本，请使用带 WebUI 的 Server 设置 LUMO_TEST_BINARY，设置 LUMO_FEISHU_PACKAGE 为解压目录，LUMO_FEISHU_BROWSER=1，LUMO_DESKTOP_PROBE 为带 desktop-probe 的测试程序，再执行 `node --test tools/feishu.e2e.mjs`。升级及兼容性测试另设 LUMO_DESKTOP_BINARY 指向 v19 Server。

### v20 验收

macOS ARM64 共 437 项通过。Rust 23、Vitest 16、进程与故障 278、包与浏览器 44、Desktop 7、飞书回放及 SDK 本机连接 16、双向兼容 32、升级 18，另有真实 Codex CLI 配合本地 SSE、慢订阅恢复和本机 OpenSSH 各一项。验证了阻塞 SQLite 写入时没有提前成功响应、事务回滚、断线重投、主机退出后断连，以及真实 WKWebView 与 Chromium 依次处理同一话题。强制重启后按原请求编号找回回执，重投不会增加执行尝试。未派发的输入保留在暂停队列中，运行中断且结果未知时没有可再次发送的副本。修复了前一轮完成后下一条消息无法取消的问题。Ubuntu Base 20.04 和 24.04 的 ARM64 与 QEMU x86_64 验证独立 Server，Linux 尚未分发回放组件。

日志保存在研究树 `data/.m2/feishu/`，主要记录为 quality.log、final-check.log、tasks.log、mac.log、replay-final.log、app.log 和 linux.log。尚未接入真实飞书应用、线上回信、权限变更、单聊关联、卡片和双向附件。创建时间未经线上校准，不能据此自动放行。桌面与组件仍属本机试用包。

## M2.1 桌面与设置试用包

- [桌面宿主](apps/desktop/src/windows.rs) 使用 Tauri 2 与 WKWebView，在本机连接带 WebUI 的独立 Server。默认使用专用目录和模拟服务。通过 `--connect` 只连接已显式启用 `--desktop` 的本机服务。窗口独立配对，关窗和退出不会停止任务。控制页核对主机和启动编号，停机后检查写入锁。默认不开放本机启动通道。操作步骤见 [RUN.md](RUN.md)。
- [默认设置](apps/web/src/useCodexDefaults.ts) 由 Server 按主机和项目保存。能力 `codex.defaults` 提供 /api/v1/defaults 读写和原请求回执。当前管理单个本机 Codex 实例，CLI 路径、账号及服务商仍由启动环境配置。项目单独保存整组值。设置只改变新建选择和新输入偏好。运行、已有队列及待审批目标不变。迁移 019 增加设置与回执表，旧程序拒绝写入。桌面托管服务只新建库或打开 v19。升级需先停机备份完整目录，再以前台方式运行新版 Server。
- [提醒](packages/client-runtime/src/reminders.ts) 从授权快照生成，每个窗口可独立筛选待审批、待回答、完成和失败。点击只定位原运行。暂不投递系统通知。能力 `codex.usage` 配合 `usage=true` 显示原生会话累计与最近请求用量。模型窗口、上下文占用和账号额度分开，后两者尚无上报接入。
- macOS ARM64 构建用 `LUMO_ARTIFACT_DIR=artifacts/local-build pnpm run package:desktop`，输出含独立 Server、图标和说明的 ZIP。使用本地临时签名，未完成 Developer ID 签名、公证和发行许可汇总。`pnpm run test:desktop` 使用专门的 desktop-probe 构建和真实隐藏窗口，需安装 Chromium。复验旧库和兼容性时在原变量基础上增加 LUMO_CLEANUP_BINARY，指向 v18 包内程序。

### v19 验收

macOS ARM64 共 418 项通过。Rust 23、Vitest 16、进程与故障 278、包与浏览器 44、Desktop 7、双向兼容 30、历史升级 17，另有真实 Codex CLI 0.177.4 配合本地 SSE、慢订阅恢复、本机 OpenSSH 各一项。覆盖两个桌面进程并发冷启动、独立窗口、桌面退出后浏览器接续、离线提示、旧库保护、设置并发与回包丢失。真实 CLI 使用隔离配置，未使用在线账号。Ubuntu Base 20.04 与 24.04 的 ARM64 和 QEMU x86_64 均验证无桌面通道的独立启动和重启。ARM64 另测 PTY、Git 版本限制、工作树清理和原提交重建。

解压 ZIP 后直接启动包内程序验证生命周期。首次停机探测遇到 Node 的 setTypeOfService EINVAL，根因未确认。现场任务已完成且写入锁释放。改用 TCP 探测后观察到停止过程中连接被重置，继续等到端口拒绝连接并核验写入锁和通道，连续三轮通过。未验证 Finder 首次打开、系统授权弹窗及睡眠唤醒。日志和复验脚本保留在研究树 `data/.m2/desktop/`，主要记录为 build19.log、tasks.log、darwin19.log、linux19.log、draft.log 和 app19-final.log。

## M1.4 工作树管理试用包

[工作树管理、清理和重建](RUN.md#工作树管理清理和重建)适用于本机托管的 Git 任务检出。结项保留目录。**确认移除会真实删除工作树，模拟模式也一样。** 请先备份并停止外部写入。Git 引用锁、索引锁和工作台的占用登记均无法阻止外部程序在最后检查后创建文件。

- 协商 `git.cleanup` 后，任务订阅使用 `cleanup=true` 查看已清理仓库的 `removedHead`。POST /api/v1/worktrees 返回按估算占用排序的清单，包含同一检出的所有关联对话、最近活动、分支、HEAD、检出版本、文件状态及阻塞原因。初次检出版本为空，重建后使用上次清理的请求编号。清单按打开或手动刷新时的状态生成。
- POST /api/v1/cleanups 绑定启动实例、请求编号、检出、任务分支、提交和预览摘要。GET /api/v1/cleanups/{id} 查询原回执。[迁移 018](crates/lumo-store/migrations/018.sql)将未完成的清理纳入检出写入互斥。[受理事务](crates/lumo-store/src/tasks/cleanup.rs)核对全部使用者。移除标记前受理的续聊可取消清理，标记后写入受限。重启时未标记的请求结束为拒绝，已标记但没有最终结果的请求保持未知，面板重新观察目录和 Git 登记。主机不会自动重试移除，也不会凭目录消失解除占用。
- [文件核对和移除](crates/lumo-runner/src/git/cleanup.rs)要求 Git 2.36 以上。Git 状态干净时仍核对实际文件、权限、索引及可读取的本地文件对象。忽略项、未知管理文件和不能完整核对的检出一律保留。扫描限十万项、跟踪文件合计 512 MiB，Git 树清单限 8 MiB。使用 Git 非强制移除，保留任务分支和已有 Stash。
- [重建](crates/lumo-app/src/workspace.rs)按共享目录串行核对原路径、分支和清理时 HEAD，使用当前项目设置初始化。仅查看历史不会重建。历史补丁使用原尝试记录的来源仓库和两个固定提交。清理不保存本地文件快照。
- [进程回归](tools/cleanup.e2e.mjs)覆盖旧确认、共享重建、独立检出、原分支被占用或缺失、初始化并发、读取超时、历史补丁、缺失文件对象及中断恢复。[窄屏浏览器](tools/files.browser.mjs)覆盖取消确认、丢失回包、刷新查询与续聊。验证 v17 升级与新旧页面互通时设置 LUMO_SETTLE_BINARY 指向结项包内程序。

### v18 验收

macOS ARM64 共 399 项通过，含 Rust 23、Vitest 14、进程与故障 272、包与浏览器 43、双向兼容 28、升级 16，以及真实 Codex CLI 配合本地 SSE、慢订阅恢复、本机 OpenSSH 各一项。首次并行验收中 Vite 窄屏页面和终端第二个窗口分别在导航等待加载时超时。按原时限各单独复跑三次并用同一包重跑整套验收均通过，首次超时根因未确认。

Ubuntu Base 24.04 ARM64 验证清理、原提交重建与初始化，20.04 ARM64 验证系统 Git 2.25 拒绝清理。两版 QEMU x86_64 覆盖启动、空对话、结项、附件和重启恢复。证据在研究树 `data/.m1/m14/cleanup/`，见 quality.log、darwin.log、vite.log、terminal-recheck.log、darwin2.log、linux.log 和两份客机日志。

## M1.4 对话结项试用包

[对话结项](RUN.md#对话结项)保留原工作树、历史和草稿。每条对话独立计时，可手动结项。主机启动时和运行期间每分钟检查一次连续 168 小时无活动的对话，每批最多 128 条。活动、阻塞条件和结项版本见[迁移 017](crates/lumo-store/migrations/017.sql)与[结项事务](crates/lumo-store/src/tasks/activity.rs)。旧数据从升级时开始计时。读取历史不重置计时。主机校时可能影响到期判断。

- 配对管理员通过 `thread.settle` 能力协商。GET /api/v1/tasks 和 /api/v1/events 使用 settlement=true 读取 ThreadView.settlement，包括活动版本、最近活动时间、结项时间和是否阻塞。时间为 Unix 毫秒十进制字符串。旧页面保持原快照格式。
- 手动结项走 POST /api/v1/tasks 的 TaskCommand → TaskReceipt，操作为 control / settle。按原有来源、身份、CSRF、主机、数据代次和启动标识校验，另核对对话、停止范围、对话版本、队列版本和活动版本。冲突时刷新后重新核对。丢包时用原请求编号查回执。已受理的结项请求重复到达不会撤销后续活动。
- [进程测试](tools/settlement.e2e.mjs)覆盖七天边界、时钟回拨、共享工作树、暂停队列、终端占用、过期结项和续聊。[浏览器测试](tools/terminal.browser.mjs)覆盖两个窗口同步终端占用、结项和恢复，未发送的草稿仍保留。复验 v16 兼容和升级需设置 LUMO_TERMINAL_BINARY 指向终端试用包的程序。
- macOS ARM64 共 379 项通过，包括 Rust 23、Vitest 14、进程和故障 256、包和浏览器 42、双向兼容 26、升级 15，以及真实 Codex CLI 配合本地 SSE、慢订阅恢复、本机 OpenSSH 各一项。另用隔离库调整活动时间，等待实际定时检查，验证主机持续运行时自动结项。Ubuntu Base 20.04、24.04 的 ARM64 和 QEMU x86_64 均验证手动结项和重新入队恢复。记录见研究树 `data/.m1/m14/settle/` 下的 full.log、mac2.log、bundle-final.log、timer2.log、cross.log 和客机日志。

## M1.4 交互式终端试用包

[启用和使用终端](RUN.md#交互式终端)。默认关闭。启用后，所有已配对的工作台都能以主机用户身份执行真实命令。终端和 Agent 可同时修改文件。每个对话及起始目录限一个活动或待核实的终端，主机最多八个活动终端。记录按起始路径占用，终端内切换目录不改变记录。

- [Server](apps/server/src/terminals.rs) 创建和结束真实 Bash PTY。[Runner](crates/lumo-runner/src/terminal.rs) 用目录句柄固定起始目录，检查子进程、管道和同一会话中的遗留作业。异常退出后保留未知占用。重启不恢复旧进程句柄。完全脱离原会话的后台进程仍可能无法识别。
- [输出缓存与控制权](crates/lumo-app/src/terminal.rs)按终端实例保存最多 1 MiB 或 4096 条输出及尺寸事件。[Client Runtime](packages/client-runtime/src/terminal.ts) 在解析回调后确认序号。断线后由用户重连，恢复期间屏蔽键入和自动应答。历史缺失时由用户选择从当前输出开始。终端不保存完整录屏。
- [v16 迁移](crates/lumo-store/migrations/016.sql)保留当时的等待项，入队与编辑时在同一事务追加输入修订，仅当前版本可派发。旧版已覆盖的修订无法补回。停止中断或升级遇到旧版已冻结项时，核实当前尝试的未派发证据，再恢复即时草稿或原位解冻队列项。保留未核实的写入限制，队列保持暂停。
- 带图片的替换输入会先核对已确认接收方和模型能力。派发时再次核对。上传失败与中断项随标签页草稿保存，未解决时禁止发送和替换等待项引用。合并上传结果时重新检查数量、大小和重复项。恢复时隔离损坏的文件引用并保留有效输入。

### 终端与附件操作目录

路径均以 `/api/v1` 为前缀。限配对管理员，校验主机和数据代次。POST 另需来源、CSRF 和启动标识。终端操作要求 `terminal` 能力，附件操作要求 `attachments` 能力。

| 方法和路径 | 输入与结果 | 前提和重试 |
| --- | --- | --- |
| POST /terminals | TerminalCommand → TerminalView | 创建。绑定对话、仓库、起始目录和请求编号。Git 项目要求已检出任务工作树。丢包后查原编号，同次启动同参重复请求只返回原记录。terminalBusy 时核对已有终端或主机容量 |
| GET /terminals | serverId、epoch、threadId、可选 id → LastTerminal | 只读。查原编号或最近记录。未查到时继续查或明确关闭未受理编号 |
| POST /terminals/end | TerminalCommand → TerminalView | 结束原终端，沿用完整创建目标及编号。可重复请求，返回 live 时仍需查询。ended 表示确认退出，failed 表示启动失败，unknown 保留占用 |
| GET /terminals/stream | WebSocket 首帧 AttachTerminal → 控制消息及二进制帧 | 双向。校验来源、会话、CSRF、启动标识、对话与终端。按 sequence 补发，明确 takeover 才接管，reset 跳到当前输出。输入不重投 |
| POST /attachments | 查询参数 UploadAttachment 和原始字节 → ProjectFile | 写入副本。绑定对话、名称、长度和 SHA-256。相同对话、名称和内容可重复上传。transferBusy 表示传输暂忙，可稍后重试 |
| POST /attachments/preview | AttachmentPreview → 原始字节及 MIME | 只读。绑定对话与完整引用，可重查。transferBusy 时稍后重试，attachment 时检查副本或重新选择文件 |

### v16 验收

macOS ARM64 共 371 项通过，包括 Rust 23、Vitest 14、进程和故障 252、包和浏览器 41、双向兼容 24、升级 14，以及真实 Codex CLI 0.177.4 配合本地 SSE、慢订阅恢复、本机 OpenSSH 各一项。设置 LUMO_ATTACHMENTS_BINARY 指向 v15 程序可运行 [冻结队列升级测试](tools/attachments.e2e.mjs)。[终端进程](tools/terminal.e2e.mjs)与[浏览器](tools/terminal.browser.mjs)覆盖断线、半行输入、前台中断、接管、缓存缺口、旧句柄和遗留作业。

Ubuntu Base 20.04、24.04 的 ARM64 客机验证了任务工作树内创建和结束 PTY。两版另用 QEMU x86_64 验证启动、附件和恢复。真实浏览器终端交互在 macOS 验证。记录位于研究树 `data/.m1/m14/terminal/` 中的 full-final.log、mac.log、cross-rerun.log 和客机日志。

## M1.3 附件和图片试用包

- Web 支持上传、预览和移除图片及文本文件，也可仅发送附件。图文、多份附件、工作区文件和差异行可以混合使用。支持范围、大小和备份要求见[发送附件和图片](RUN.md#发送附件和图片)。
- [附件存储](crates/lumo-app/src/attachments.rs)将内容写入数据目录下的私有临时文件，同步后原子发布。引用绑定对话、名称和 SHA-256。上传、预览通过独立 HTTP 请求传输字节，草稿、快照、队列和回执仅引用附件。上传未完成时停机取消读取，已开始的写盘工作参与停机收尾。未引用的副本和意外中断留下的临时文件尚未自动回收。
- [Codex](crates/lumo-runner/src/codex.rs)在受理前和准备派发时核对图片能力。发送前复验副本，按原生图片和文本输入投递。模拟模式只展示名称和大小。旧页面看到提示，不能无意改写带附件的等待项或取走其草稿。v15 升级后旧程序无法打开数据库。
- [进程测试](tools/attachments.e2e.mjs)和[浏览器测试](tools/files.browser.mjs)覆盖跨对话误用、上传中断、停止并发送、内容损坏、图片能力变化、旧页面编辑、只含图片的发送、取回丢包与刷新、窄屏预览和上传期间切换对话。复验 v14 升级和双向兼容时，设置 LUMO_PUSH_BINARY 指向原推送包内的程序。
- macOS ARM64 通过 347 项，其中 Rust 22、Vitest 14、进程与故障 243、包与浏览器 33、双向兼容 22、升级 10，另有本机 OpenSSH、慢订阅恢复及真实 Codex CLI 0.177.4 配合本地 SSE 各一项。本地接收端验证了 PNG 原始字节和文本内容。未验证线上模型识图效果或 Linux 原生 Codex。
- Ubuntu Base 20.04 和 24.04 的 ARM64 与 QEMU x86_64 均校验 PNG 上传和重复上传后的文件内容，ARM64 另验证带文本附件、工作区文件和差异行的队列项经两次重启后手动放行。验收记录保留在研究树 `data/.m1/m13/attachments/` 下的 full.log、mac.log、cross.log 和客机日志。

## M1.3 独立确认推送试用包

- 在仓库面板输入远端名，核对实际地址、源提交和同名任务分支后确认。预览只读取本机配置。提交、暂存、推送相互独立。详见 [操作说明](RUN.md#推送任务分支)。
- [推送执行](crates/lumo-runner/src/git/push.rs)在引用锁下再次核实检出和单一推送地址。源使用完整对象号加 `^{commit}`，避免同名分支改变来源。只接受与目标相符的单条 Git porcelain 结果及对应退出码。推送钩子和外部程序仍可改变环境，主机无法锁住外部配置、网络路由和远端进程。仅在可信环境中使用。
- v14 升级保留 v13 暂存回执。暂存和推送共用受理、领取、发出标记、恢复和检出互斥，分别查询结果。修复暂存删除时短暂重建、空文件意向暂存、候选索引超限、替换引用遮蔽变更和无关仓库互斥问题。
- macOS ARM64 通过 331 项。Rust 22、Vitest 12、进程与故障 236、包与浏览器 29、双向兼容 20、升级 9，另有 Codex CLI 0.177.4 配合本地 SSE、慢订阅恢复及本机 OpenSSH 各一项。提交后钩子用例首次等待超时，保持原断言与时限，单独复跑三次和整套复跑通过。复验增加 LUMO_STAGE_BINARY 指向 v13 包内程序。
- Ubuntu 24.04 ARM64 上的 Git 2.43.0 通过本地裸仓库推送和回执重查。20.04 ARM64 上的 Git 2.25.1 按预期拒绝工作台推送。QEMU x86_64 仅做基础恢复。未实测托管平台、跨机 Git 认证及真实断网。验收记录见研究树 data/.m1/m13/push/ 下的 full.log、again.log、mac.log、cross.log 和客机日志。

## M1.3 工作台暂存试用包

- 在「当前未提交变更」中选择文件，核对并确认整文件暂存或取消暂存。已有部分暂存时会提示原索引内容将被替换。分块选择仍需终端。提交需要单独预览和确认。
- [索引写入](crates/lumo-runner/src/git/stage.rs)使用私有索引计算候选结果，比较所选路径以外的 Git 条目。在 HEAD、分支和索引锁下重新核对检出身份、列表版本、索引原始字节及候选内容后原子替换。工作目录版本依赖文件元数据，外部编辑器仍可在最后核对后修改文件。失败时可能留下未引用的 Git 对象。
- 暂存回执与提交回执分开。只有持久化写入标记的执行者能发布索引。重启后未标记的操作记为拒绝。已标记但缺少结果时保留未知状态和检出占用，不自动重放或删除遗留锁。即使变更列表被锁阻挡，仍可按对话和仓库查询最近一次暂存操作。
- macOS ARM64 共 313 项通过，含 Rust 22、Vitest 12、进程与故障 222、包与浏览器 28、双向兼容 18、升级 8，另有真实 Codex CLI 0.177.4 配合本地 SSE、慢订阅恢复和本机 OpenSSH 各一项。复验升级和兼容时在 v12 的环境变量基础上增加 `LUMO_FIXES_BINARY`，指向 v12 解包程序。
- Ubuntu 20.04 ARM64 的 Git 2.25.1 拒绝工作台暂存及直接提交。Ubuntu 24.04 ARM64 的 Git 2.43.0 通过暂存、取消暂存、部分暂存提交及重复请求验证。QEMU x86_64 仅复验基础预览和恢复。复验脚本和记录在研究树 `data/.m1/m13/stage/`，见 full.log、mac-final.log、cross-recheck.log 和两份客机日志。

## Git 操作目录

`git.stage`、`git.commit` 和 `git.push` 仅供已配对的工作台管理员使用。预览、提交和回执读取均复核主机与数据代次。首次接受要求匹配当前启动实例。对话与来源仓库选择一个已有的受管检出，不能指定任意目标目录。每个仓库单独确认、单独报告结果。

| 方法和路径 | 公开请求与响应 | 行为 |
| --- | --- | --- |
| `POST /api/v1/pushes/preview` | `PreviewPush` → `PushPreview` | 只读。核实启动版本、任务分支、提交和远端配置 |
| `POST /api/v1/pushes` | `ConfirmPush` → `PushReceipt` | 写入。确认固定源提交和单一远端目标，按请求编号去重 |
| `GET /api/v1/pushes/{id}` | `serverId`、`epoch` → `PushReceipt` | 只读查询原请求 |
| `GET /api/v1/pushes` | `serverId`、`epoch`、`threadId`、`repository` → `LastPush` | 只读查询最近一次推送 |
| `POST /api/v1/stages` | `StageChange` → `StageReceipt` | 按列表版本、分支、HEAD、文件键及操作方向确认整文件变更 |
| `GET /api/v1/stages/{id}` | `serverId`、`epoch` → `StageReceipt` | 按原编号查询，不重放 |
| `GET /api/v1/stages` | `serverId`、`epoch`、`threadId`、`repository` → `LastStage` | 查询该对话和仓库最近一次暂存操作 |
| `POST /api/v1/commits/preview` | `PreviewCommit` → `CommitPreview` | 只读。要求当前变更列表版本和提交信息。核对复制的索引条目、实际分支与父提交，在临时对象目录中计算完整暂存树 |
| `POST /api/v1/commits` | `ConfirmCommit` → `CommitReceipt` | 写入。核对完整预览、启动版本及请求编号。先持久化受理记录；已受理同参重投只查原结果，不再生成提交 |
| `GET /api/v1/commits/{id}` | `serverId`、`epoch` → `CommitReceipt` | 按原请求编号只读查询。未查到回执不代表可重试 |
| `GET /api/v1/commits` | `serverId`、`epoch`、`threadId`、`repository` → `LastCommit` | 查询该对话和仓库最近一次提交记录。没有记录时 `record` 为空 |

`pending` 只说明已受理。`applied` 表示暂存或取消暂存已完成。`committed` 表示主机已核对更新后的分支及提交对象。`pushed` 表示 Git 报告推送成功或目标已是此版本。`rejected` 表示操作被拒绝，钩子或其他程序已有的副作用可能仍在。`unknown` 保留检出占用，重启不会重放。`candidate` 只表示有候选对象，不能代替成功回执。写入与同检出上的任务互斥。提交只使用已核实的完整暂存树，推送需要单独确认。

## 验证范围

### M1.3 Codex 接收方、服务商绑定与原生回执修复包

- v12 保留原账号约束，核对主机和项目的模型服务配置，向 Codex 明确指定服务商，并在投递前再次检查。原生会话明确拒收、停止期间到达的审批回执和迟到的追加结果均按原操作归档。确认或补记回执不会恢复已撤销的自动派发资格。
- 运行中断、停止和检出失败按实际结果结算。后台写入者不能确认退出时维持限制。普通目录和 Scratch 继续任务前重新比对现场。忽略规则变化导致起始文件状态不明时，轮次净变化显示受限。
- 跨标签页找回输入时，浏览器只在 localStorage 中保存取回请求的编号和目标元数据。Web 向共享客户端提供连接地址、WebSocket 与离线监听。初始化设置经应用层提交，已关闭请求统一返回 `closed`，无效 JSON 返回结构化错误。
- macOS ARM64 共 293 项通过，包括 Rust 22、Vitest 11、进程与故障 207、包与浏览器 27、双向兼容 16、升级 7，以及 Codex CLI 0.177.4 配合本地 SSE、慢订阅恢复和本机 OpenSSH 各一项。复跑升级及兼容测试时，将 LUMO_NATIVE_BINARY 和 LUMO_RECEIPTS_BINARY 分别指向 v11 和 v10 程序。验收日志保存在研究树 data/.m1/m13/fixes/。
- Ubuntu 20.04 与 24.04 ARM64 复验工作树、历史、Git 提交限制、队列和停机。QEMU x86_64 仅覆盖基础恢复。尚未验证真实在线模型账号切换或 Linux 原生 Codex。

### M1.3 Codex 接收方与原生回执试用包

- 新建和升级前的 Codex 对话首次使用时需确认接收方。确认绑定对话与队列版本，不自动派发。系统在创建或恢复会话、发送新轮次、追加及投递审批或回答前核对接收方。缺少稳定身份时，重启 Server 后要重新确认。同类型凭据发生变化可能无法识别。
- 创建与恢复原生会话的操作记录独立保存。明确协议拒收时保留未发送输入，断流或证据矛盾时仍待核实。审批与回答记录区分决定、发送及原生确认，工具执行结果需另行核实。
- macOS ARM64 通过 268 项测试，含 Rust 22、Vitest 10、进程与故障 187、包与浏览器 26、双向兼容 14、升级 6，另有真实 Codex CLI 0.177.4 配合本地 SSE、慢订阅恢复及 OpenSSH 各一项。复跑兼容和升级测试时，增加环境变量 `LUMO_RECEIPTS_BINARY` 指向 v10 程序，运行 `pnpm run test:upgrade:native` 复验接收方迁移与回滚。
- Ubuntu 20.04、24.04 ARM64 复验 Git 提交限制、暂停队列、历史分页与停机，QEMU x86_64 复验基础恢复。未验证在线账号或 Linux 原生 Codex。日志在 `data/.m1/m13/native/`。

### M1.3 请求恢复试用包

- 已配对的管理员通过 `requests.close` 能力使用 `POST /api/v1/requests/close`。写入参数 `CloseRequest` 包含服务、数据代次、当前启动和原请求标识。结果 `RequestStatus` 返回原编号和 `closed`。服务端在受理使用的写事务中核对任务、Git、设置和项目回执。已有回执返回 false，原操作不变。未受理则持久保存关闭记录并返回 true，原任务或提交的迟到请求及回执查询返回 409 `closed`。重复关闭结果相同。关闭不改变对话游标。仅查到 404 时仍需保留原编号。
- [浏览器回归](tools/files.browser.mjs)覆盖跨对话控制、多个待查编号、关闭回包丢失、刷新、重新配对、取回副本及存储写满时停止。[任务测试](tools/tasks.e2e.mjs)和[提交测试](tools/commit.e2e.mjs)验证受理与关闭互斥，已受理的提交保留原结果。任务正文、引用及待查信息按同一管理员的主机、代次和模式暂存于标签页，详见 [RUN.md](RUN.md)。[轮次回归](tools/round.e2e.mjs)区分真实删除与新增忽略规则隐藏的文件。
- macOS ARM64 共通过 243 项测试，含 Rust 22、Vitest 10、进程与故障 165、开发包和浏览器 26、双向兼容 12、升级 5，另有真实 Codex CLI 0.177.4 配合本地 SSE、慢订阅恢复、本机 OpenSSH 各一项。兼容和升级测试在上一版变量基础上增加 `LUMO_RELIABILITY_BINARY`。v8 和 v9 均验证迁移失败回滚和升级后拒绝旧写入器。
- Ubuntu Base 20.04.5 和 24.04.5 ARM64 复验重启后拒绝关闭编号、工作树和初始化、轮次历史、提交与停机。20.04 的 Git 2.25 按预期拒绝直接提交。QEMU x86_64 复验关闭编号和基础恢复。日志在 `data/.m1/m13/receipts/`。

### M1.3 运行与提交恢复试用包

- [执行器与停机测试](tools/lifecycle.e2e.mjs)覆盖 SIGINT、SIGTERM、在途批准请求、停止后等待槽、心跳与追加回执乱序、Started 保存失败，以及短时辅助进程、同组后台写入者和继承的输出管道。直接进程退出后还需核实完整帧结束和进程组退出；3 秒内无法核实则限制检出，已确认的终态仍单独保存。独立进程组且关闭管道的写入者仍可能未被识别。真实 CLI 初次启动的插件远端检查也可能使占用延长；本地 SSE 测试只允许 CLI 使用本地 Git 传输。
- [检出测试](tools/git.e2e.mjs)覆盖首次创建后、登记前停止及停止并发送。[提交测试](tools/commit.e2e.mjs)覆盖临时互斥不暂停共享队列、另一工作区可执行、受理后写入失败、分支更新后停机和提交后钩子中断。已验证的分支更新在运行提交后钩子前登记；钩子状态不明时仍返回成功 OID，并保留写入限制。失败的最终写入只重试数据库收尾，不重放外部操作。
- macOS ARM64 共 229 项通过：Rust 22、Vitest 8、进程与故障 161、开发包与浏览器 21、双向兼容 10、升级 4、真实 Codex CLI 0.177.4 配合本地 SSE、慢订阅恢复和 OpenSSH 各 1。复跑兼容测试时在上一本地提交版的环境变量基础上增加 `LUMO_COMMIT_BINARY`，指向该版解压的 Server。未验证在线模型和 Linux 原生 Codex。
- Ubuntu Base 20.04.5、24.04.5 ARM64 验证运行时 SIGTERM、重启后原轮已停且队列保序暂停、初始化、手动放行与历史翻页；分别验证 Git 2.25 拒绝直接提交和 Git 2.43 真实部分暂存提交。QEMU x86_64 仅覆盖基础预览和恢复。日志在 `data/.m1/m13/reliability/` 下的 `full2.log`、`mac2.log`、`cross2.log` 和两份客机记录。

### M1.3 本地提交试用包

- [Git 提交测试](tools/commit.e2e.mjs)覆盖部分暂存、复制索引时短暂切换再恢复、并发暂存、预览过期、同提交切分支、detached HEAD、父提交前进、签名失败、提交及引用事务钩子改写、共享检出和七个强制重启点。提交后钩子失败保留实际提交。尚未实测成功的硬件签名和非文件引用存储。
- macOS ARM64 通过 210 项常规测试：Rust 22、Vitest 8、进程与故障 144、开发包和浏览器 21、双向兼容 8、升级 4、真实 Codex CLI 配合本地 SSE、慢订阅恢复和本机 OpenSSH 各 1 项。另用 360 与 1280 像素宽的 Chromium 复核长路径和确认按钮。升级演练包含 v6、v7、v8 → v9；[v8 升级测试](tools/commit.upgrade.mjs)还验证迁移失败回滚、旧程序重新打开、升级后保留原回执与历史补丁及拒绝旧版写入。
- Ubuntu Base 20.04.5 ARM64 的 Git 2.25.1 拒绝直接提交并保留暂存内容；24.04.5 ARM64 的 Git 2.43.0 验证部分暂存、实际父提交与树、未暂存编辑和幂等回执。两版均复验首次检出、初始化、两次重启、队列放行和历史补丁分段。QEMU x86_64 仅覆盖空对话、预览和队列恢复，尚未在原生 x64 运行 Git 和 Agent。日志位于 `data/.m1/m13/commit/` 的 `full.log`、`mac2.log`、`cross2.log` 和两份客机日志。
- 复跑兼容测试时在历史版下列变量基础上增加 `LUMO_HISTORY_BINARY`，指向 v8 历史提交差异版。`pnpm run test:upgrade:commits` 需要它和 `LUMO_TEST_BINARY`。本地打包请另设 `LUMO_ARTIFACT_DIR`，避免覆盖已验收版本。

### M1.3 历史提交差异与分页试用包

- 已结算轮次若有可核实的新增提交，可按仓库和文件查看两个固定提交之间的合并补丁。只使用该对话、轮次和已启动尝试的原检出映射。之后的编辑、提交或切换分支不会改变比较端点。无记录时返回 `missingRound`，v18 起从原仓库读取固定提交，清理和重建均不改变比较端点。无法核实来源仓库或提交对象时提示检查本地仓库。未提交的历史净变化只保存摘要。
- 新页面按 `git.history` 和 `git.pages` 能力开放历史阅读和分页。每次翻页重新读取并核对版本和完整补丁摘要。单个补丁限 4 MiB，每段最多 1024 行、64 KiB，优先保留完整区块。页面省略的超长行及跨过它的区间都不能引用。历史行仅供阅读。未请求分页的旧客户端仍限 1 MiB。
- macOS ARM64 共通过 184 项测试，含 Rust 22、Vitest 7、进程与故障 123、开发包与浏览器 20、双向兼容 6、数据库升级 3，另有真实 Codex CLI 配合本地 SSE、慢订阅恢复、本机 OpenSSH 各一项。复跑兼容测试时设置 `LUMO_TEST_BINARY`、`LUMO_PREVIOUS_BINARY`、`LUMO_FILES_BINARY` 和 `LUMO_ROUND_BINARY` 分别指向当前、M1.2、文件版和轮次版程序。
- Ubuntu Base 20.04.5 与 24.04.5 ARM64 实测跨两次重启放行、读取当前差异和 1700 行历史补丁，翻页时覆盖工作目录文件仍能还原当时提交。QEMU x86_64 只覆盖空对话预览与队列恢复。日志位于 `data/.m1/m13/history/` 的 `full.log`、`mac.log`、`cross.log` 和两份客机日志。

### M1.3 轮次变更试用包

- [轮次测试](tools/round.e2e.mjs)覆盖提交后工作树干净、提交已有改动、工作目录改回原内容、权限变化、仅暂存、分支切换、多仓库连续排队、链接和结束前崩溃。系统按仓库记录派发前与执行结束时的 HEAD、实际分支、索引摘要和工作目录摘要。列表区分期间提交、文件净变化和实时未提交状态。外部程序与共享对话的修改也可能出现在记录中，无法据此认定作者。
- 文件采样最多 4096 个路径和 32 MiB，每次多仓库采样预算 3 秒。无法完成时保留已核实的部分。历史记录只保留摘要和文件变化列表，前端最多显示前 128 项。该轮次试用包尚未包含完整历史行差异、附件、图片、提交与推送。
- macOS ARM64 共通过 173 项测试，含 Rust 19 项、Vitest 7 项、进程与故障 118 项、开发包和浏览器 19 项、双向兼容 4 项、数据库升级 3 项，以及真实 Codex CLI 配合本地 SSE、慢订阅恢复、本机 OpenSSH 各 1 项。Ubuntu Base 20.04.5 和 24.04.5 ARM64 均复验首次检出、带文件与差异引用的等待项、两次重启后放行与两轮采样记录。QEMU x86_64 验证空对话预览和队列恢复，未覆盖原生 x64 Git 与 Agent。日志保存在工作树 `data/.m1/m13/round/` 的 `full.log`、`mac2.log`、`cross.log` 和两份客机日志。

### M1.3 Git 变更与差异行引用试用包

- 当前未提交变更按仓库区分已暂存、未暂存、未跟踪与冲突。选择补丁的新增或删除行后，引用绑定对话、来源仓库、检出、HEAD、比较层、旧新路径、侧别、行区间和补丁摘要。支持同文件多处选择，不能跨连续区间。文件和差异引用合计最多 8 项。该版本按文件读取完整补丁，单次 Git 输出限 1 MiB。
- [Git 进程测试](tools/changes.e2e.mjs)覆盖两层互相抵消、重命名、冲突、分支漂移、共享检出跨对话拒绝、标记后暂存区变化和重启。窄屏 Chromium 验证滚动至第 299 行、选择区间和保留过期草稿。Codex 命令记录包含工作目录、退出状态及输出。命令与任务结果分开显示，不据此推断整套测试通过。
- macOS ARM64 通过 19 项 Rust、7 项 Vitest、111 项进程和故障、18 项开发包和浏览器、4 项新旧 Web 兼容、3 项升级演练，另通过真实 Codex CLI 配合本地 SSE、本机 OpenSSH、慢订阅和恢复各一项。Ubuntu Base 20.04.5 和 24.04.5 ARM64 实测同文件两层修改、文件和差异行引用共同入队、两次重启后手动放行。QEMU x86_64 覆盖空对话预览与队列恢复，未验证原生 x64 Git 和 Agent。记录在 `data/.m1/m13/git/` 的 `full3.log`、`mac2.log` 和 `cross2.log`。
- 分别设置 `LUMO_TEST_BINARY`、`LUMO_FILES_BINARY` 和 `LUMO_PREVIOUS_BINARY` 指向当前、v7 和 v6 的可执行文件，运行 `pnpm run test:compat` 与 `pnpm run test:upgrade:files`。使用独立目录打包，例如 `LUMO_ARTIFACT_DIR=artifacts/m1.3-git pnpm run package:server`。

### M1.3 文件预览与引用试用包

- macOS ARM64 通过 18 项 Rust、7 项 Vitest、102 项进程与故障、17 项开发包与浏览器测试。另通过两项 M1.2 双向兼容测试，真实 Codex CLI、本机 OpenSSH、慢订阅恢复各一项，以及两项 v6 → v7 升级演练。用 `LUMO_ARTIFACT_DIR=artifacts/m1.3-files pnpm run package:server` 单独打包。设置 `LUMO_TEST_BINARY` 指向解压后的程序，`LUMO_PREVIOUS_BINARY` 指向 M1.2 程序，再运行 `pnpm run test:compat`。
- [文件进程测试](tools/files.e2e.mjs)覆盖原目录到检出的切换、链接、在途替换、中文分段、多仓库同名路径、重启和停止竞争。项目引用保存选中位置、版本和完整内容摘要。检出后按工作树复核，Agent 只收到相对路径。外部程序仍可能在复核后改动文件。预览期间按目录持有进程内读锁，清理等待文件读取结束，超过 5 秒则保留目录。
- [浏览器测试](tools/files.browser.mjs)覆盖 360 像素宽度的只读 CodeMirror、切换仓库和对话时丢弃过期响应、引用失效后取回与更新。对比原预览只展示首处差异的片段。原文件已变动时无法恢复旧正文。带引用的追问暂时排队。该文件预览包尚未提供上传附件、图片发送、完整 Diff、提交与推送。
- Ubuntu Base 20.04.5、24.04.5 的 ARM64 实测首次检出前读取原目录，检出后读取远端最新内容，编辑等待项添加引用，两次重启后放行并核对模拟进程的相对路径。QEMU x86_64 验证检出前的预览，沿用客机 ARM64 Git。日志在工作树的 `data/.m1/m13/`。

### M1.2 初始化与占用

- macOS ARM64 的 133 项常规测试通过，含 18 项 Rust、7 项 Vitest、92 项进程与故障测试、13 项开发包与浏览器测试，以及真实 Codex CLI、本机 OpenSSH 转发、慢订阅与重启各一项。静态检查与全特性 Clippy 通过。
- [进程测试](tools/setup.e2e.mjs)验证按仓库固定初始化配置、逐文件记录复制进度、冲突不覆盖、取消与超时、手动重试和跳过。命令原文保存在配置和检出快照中，输出只保留字节数、退出状态和已识别的错误类别。请使用前台命令。进程组与输出管道无法保证发现已脱离进程组且关闭管道的后台程序。
- [窄屏浏览器测试](tools/setup.browser.mjs)验证保存须确认、响应丢失后查询回执、原地重试、取消后跳过和手动放行。初始化失败会保留即时输入或原等待项。命令结果无法核实时保留现场，不能通过跳过、重启或共享恢复派发。
- SQLite v6 按持有人记录项目和检出占用。不同对话可明确共享已就绪的检出。任一写入者结果未知时，同一检出的新任务、队列和追加受限。已领取的任务在标记和实际发送前再次核对。系统无法撤销已经发出的操作。未决占用尚无完整查证和解除流程。
- 另用真实 M1.1 包做两项 v5 → v6 升级测试。原任务分支、未提交文件、回执、主机身份、暂停顺序保留，新设置只对新检出生效。中断写入者对应的共享检出在升级后和再次重启后均受限。
- Ubuntu Base 20.04.5、24.04.5 在下述虚拟机配置中通过复验。ARM64 在复制后执行初始化命令，两次强制重启并放行队列后，执行计数仍为一次。QEMU x86_64 只验证首页、配对、登记、空 Git 对话、回执和重启保序。使用客机 ARM64 Git。日志见工作树内的 `data/.m1/m12/`。

### M1.1 首次检出

- macOS ARM64 通过 110 项常规测试，包括 17 项 Rust、7 项 Vitest、72 项进程与故障测试（含 20 项 Git）、11 项开发包与浏览器测试、1 项真实 Codex CLI、1 项慢订阅恢复和 1 项 OpenSSH 测试。另行用 M0.7 包生成 v4 数据库，升级 v5 后核对主机身份、历史、原回执与暂停顺序，放行两项并再次重启，确认各执行一次。
- [Git 进程测试](tools/git.e2e.mjs)使用临时仓库和本地路径远端。覆盖只读任务隔离、跟踪分支、部分成功、分支漂移、检出目录替换、强制结束 Server、取回与重试互斥和中断继续。仅重试拉取时沿用任务标识并更新准备代次，禁止领取 Agent 尝试。系统 Git 至少 2.25。未在线验证远程认证、断网与超时后外部进程的全部行为。
- [浏览器测试](tools/git.browser.mjs)在 360 像素宽度验证共享确认、只选部分仓库和改用指定的本地提交。当前共享限同一登记项目和相同的仓库集合。只支持整套共享，跨项目或分别复用不同对话的检出仍待实现。工作树准备和后续任务按对话保存范围。现有分支或目录无法核实时保留现场，缺少手动重新认领入口。
- Ubuntu Base 20.04.5（Git 2.25.1）及 24.04.5（Git 2.43.0）使用下述 ARM64 虚拟机配置，验证 Git 项目登记、空对话无检出和两次重启后的暂停队列。ARM64 Server 还验证了从落后两个提交的仓库抓取最新提交、独立检出、原目录干净、模拟任务及手动放行。x86_64 Server 通过 QEMU 运行，调用客机的 ARM64 Git，未验证原生 x86_64 Git 与 Agent。日志在工作树内的 `data/.m1/`。

### M0.7 历史复验

当时 86 项自动化测试通过，含 16 项 Rust、7 项 Vitest、52 项故障与进程测试、8 项开发包集成测试、1 项已安装 Codex 集成测试、1 项慢订阅与重启测试和 1 项 SSH 测试。真实 CLI 配合回环 Responses 服务验证同轮追加、停止后新轮接续原会话和旧队列保序暂停。两个独立 Chromium 会话完成丢响应后查询、跨端停止、切断 TCP 转发、关闭发起页面、重连及撤销授权。故障测试核对强制退出和两次重启前后的独立收件次数。Vite 开发代理保留外部 Host，360 像素宽度下完成配对、保存并检查横向溢出。仅修改 Vue 页面后重建，嵌入的 JavaScript 文件名随之变化，HTTP 返回的资源逐字节匹配新 dist。macOS arm64 的 Chromium 通过本机 TCP 转发完成配对、浏览中文目录和保存。另行验证了 M0.5 到 M0.6 的历史、回执与执行模式隔离，以及 M0.6 到 M0.7 的暂停队列、旧回执、手动放行和再次重启。

Linux 交叉构建使用 Rust 1.92.0、Zig 0.14.1 和 glibc 2.31 目标。在 Apple Virtualization 客机中分别加载 Ubuntu Base 20.04.5 与 24.04.5，使用 Debian 6.1 ARM64 内核、独立内存文件系统，无系统 Node、桌面或 systemd。两版均直接运行 ARM64 程序，并通过 QEMU 用户模式和各自的 AMD64 库运行 x86_64 程序。验证内置首页、未配对拒绝、配对、Codex 缺失、保存项目和强制重启后的身份与设置。四组都验证了同一队列请求重投、连续两次强制重启后的等待项和暂停状态。两版 ARM64 另验证中文模拟任务和重启后放行队列，x86_64 尚未运行模拟子进程。Linux 检查使用 HTTP 客户端。原生 x86_64、Ubuntu 自带内核、跨机 SSH 和掉电恢复尚待复验。

### M0.7 本机复验记录

macOS ARM64 解压包以模拟模式启动。Chromium 经本机 OpenSSH 转发提交任务，运行中关闭转发进程。另一入口在转发中断期间先看到运行中，再看到完成。恢复转发后原页面只有一条结果。另用单名额故障测试交换容量释放和等待登记的顺序，验证等待中暂停、编辑和控制请求。Codex 协议替身覆盖已决定未交付的审批、两条追加回执乱序和仅一条确认时强制重启两次。

| 项目 | 本次观测 |
| --- | --- |
| 5 次新数据根启动，从创建进程到读完启动提示，保留系统文件缓存 | 中位数 14.21 ms，最大 16.69 ms |
| 256 次串行入队，每条约 2 KiB，浏览器暂缓确认首帧 | 回执中位数 6.03 ms，P95 为 11.07 ms |
| 同一对话单独发送模拟任务，运行中停止 | 请求到回执 6.50 ms，轮询观察到已停止 14.30 ms |
| 暂缓确认约 1.73 秒后追上最新状态 | 546101 字节，5 段，14.78 ms。中间版本合并 |
| Server 进程 RSS，空闲、入队后、追上后各采样一次 | 6.69、25.55、25.80 MiB |
| 同一数据根强制退出并重新启动两次 | 9.01、8.13 ms。256 项保序暂停，已受理请求返回原回执，重启前构造但未受理的命令被拒绝 |

这些数值来自一次短时本机测试。RSS 采样不代表峰值。长时间积压、多实例公平性和真实网络延迟仍待验证。本地复验日志位于工作树的 `data/.m0/c7/`，包括 `full.log`、`bundle.log`、`upgrade.log` 和两个 `guest-*.log`。构建标识见各开发包旁的 SHA-256 文件。
