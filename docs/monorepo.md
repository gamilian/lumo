# 技术选型 02 · Rust 与 TypeScript 的 Monorepo

**建议，待确认。** 用一个 Git 仓库、同级的 Cargo 与 pnpm 两个工作区、两份锁文件。Rust 和 TypeScript 各自独立构建，跨语言只在公开契约生成、联调和发布时汇合。先不用 Turborepo、Nx 或额外命令运行器。本文不改变[已确认的技术路线](runtime-selection.md)、[产品范围](prd.md)或[里程碑](design-review.md)。

## 1. 先用日常改动检验方案

| 改动 | 应该运行什么 | 不应该要求什么 |
| --- | --- | --- |
| 修正飞书卡片展示 | 飞书包及相关回放测试 | Rust 编译、桌面构建、连接真实机器人 |
| 修改 Web 的对话列表样式 | 用已生成的契约和模拟数据运行 Web；联调可连已安装的 Server | 本机安装 Rust 或启动真实 Agent |
| 修改停止与队列规则 | 用 Cargo 跑用例、存储和故障测试 | Node、Web 构建或桌面系统库 |
| 给继续队列命令增加必填字段 | 同一变更更新 Rust 公开类型、生成物、兼容性样本及所有受影响的调用方 | 手改多份接口定义，或仅凭 TypeScript 编译成功放行 |
| 发布 Linux Server | 独立构建 Rust 核心，随包交付同版本 Vue 3 WebUI，在无 GUI 环境完成配置验收 | 编译 macOS 桌面宿主、强制安装飞书运行环境 |

单仓库让契约和所有使用方能在一次变更中评审。它不要求每个入口同时升级，更不要求 Desktop 托管 Server。老客户端连接新 Server 的行为仍要由[通信契约](architecture.md#31-sdk-向入口提供什么)明确。

## 2. 工作区和命令

### 2.1 选择依据

| 方案 | 与 Lumo 相关的事实 | 建议 |
| --- | --- | --- |
| [Cargo 虚拟工作区](https://doc.rust-lang.org/cargo/reference/workspaces.html) | 共用 Cargo.lock、目标目录和构建配置。虚拟根显式指定 resolver，可设置 default-members | 根不放业务 crate。建议 Rust 2024 与 resolver 3。显式列入成员，统一关键依赖版本，按包选择构建目标 |
| [pnpm 工作区](https://pnpm.io/workspaces) | workspace: 强制解析本地包；[过滤器](https://pnpm.io/filtering)能选依赖或反向使用方；[递归脚本](https://pnpm.io/cli/recursive)默认按依赖顺序运行 | 首选。内部私有包使用 `workspace:*`。pnpm-workspace.yaml 只列实际 JS/TS 成员，不给纯 Rust crate 补 package.json |
| [npm Workspaces](https://docs.npmjs.com/cli/v11/using-npm/workspaces/) | 随常规 Node 安装提供；本地包可按版本范围链接，批量脚本遵循清单顺序 | 能实现目标，额外工具最少。但依赖拓扑与内部包必须来自本仓的约束要另管。实测见 §5 |
| [Bun Workspaces](https://bun.com/docs/pm/workspaces) | 同样支持 workspace: 与过滤；可单作包管理器，不必更换 Node 运行时 | 可行备选。目前没有要求改用 Bun 运行应用，也没有本项目的安装或构建数据证明换用它更合适 |
| [Turborepo](https://turborepo.dev/docs/guides/tools/rust) | 原生 Rust 支持仍标为 Experimental；按影响选取 Rust 测试依赖 nightly 的 unit graph，stable 在该路径回退为整套测试 | 不为这个优化切换 Rust 工具链，也不另造每个 crate 的 JS 任务 |
| [Nx](https://nx.dev/docs/features/run-tasks) | 可以管理任务图、并行执行和[缓存](https://nx.dev/docs/features/cache-task-results)，缓存正确性取决于输入输出声明 | 暂不用。先测干净构建、增量构建和 CI 耗时。若跨端任务显著重复或选择逻辑难维护，再用实际变更对照试验 |

提交 Cargo.lock 和 pnpm-lock.yaml，根 package.json 设为 private，用 [packageManager](https://pnpm.io/package_json) 固定验证过的 pnpm 精确版本。按[安装说明](https://pnpm.io/installation)显式准备工具，不假定目标 Node 26 自带 [Corepack](https://github.com/nodejs/corepack)。pnpm 12 本身为原生程序，前端脚本、生成器及飞书仍按 Node 验证。Rust 和 Node 工具链版本在建仓验证后锁定。现有 Bridge 的 package-lock.json 不属于新工作区，研究阶段不迁移、不删除。

### 2.2 一个入口不等于一个构建系统

下列为命令约定。M0.1–M1.2 及 M1.3 文件预览、Git 变更、行引用、轮次记录、历史提交差异、补丁分页和本地提交已在 `lumo/` 提供构建、契约、静态检查和测试脚本。联调时分别启动 Server 和 Vite，根级 `dev` 仍待实现。只跨语言时才由根脚本调两侧工具，纯 Rust 工作不经过 pnpm。先用少量 Node ESM 脚本，不引入额外全局工具。

| 入口 | 约定 |
| --- | --- |
| `cargo run -p lumo-server --locked` | 单独启动 Server；不在 build.rs 中执行安装、前端打包或改写源码 |
| `pnpm --filter @lumo/web dev` | 运行前端；可使用模拟数据或已启动的本机 Server。开发环境仍遵守本机访问与配对规则 |
| `pnpm run dev` | 显式联调 Server 与 Web。使用隔离开发数据目录，只管理本次启动的子进程，不接管已运行的用户服务 |
| `pnpm run contracts:generate` 与 `pnpm run contracts:check` | 前者显式更新生成物，后者只在临时目录生成并比对完整文件集，不修改工作树 |
| `pnpm run check` 与 `pnpm run test` | 聚合格式、依赖、契约和类型检查，以及两侧测试。纯 Rust、纯 TS 检查仍可单独执行 |
| `pnpm run test:tasks` 与 `pnpm run test:bundle` | 前者使用启用故障注入的测试程序运行进程和 Git 测试。后者需要带当前 Web 资源的 Server，验证配对、任务控制和工作树操作 |
| `pnpm run test:upgrade:commits` | 指定 `LUMO_HISTORY_BINARY`（v8）和 `LUMO_TEST_BINARY`（v9）。在临时项目中验证迁移失败回滚、旧包重新打开、升级后保留两层修改与旧轮次、拒绝旧版本写入 |
| `pnpm run bundle:server` | 按[发布建议](release-selection.md)组合 Rust 核心与对应 Web 资源，验收完整发行包。Desktop 与飞书另有目标，不捆绑为必装依赖 |

CI 分别使用 [Cargo --locked](https://doc.rust-lang.org/cargo/commands/cargo-build.html) 与 [pnpm install --frozen-lockfile](https://pnpm.io/cli/install)。Cargo 只识别 Rust 依赖，pnpm 只识别 JS 包依赖。**从 Rust 公开类型到 TS 生成物的关系由根检查显式声明**，不能只靠两个工具各自的变更过滤。初期每个合并请求都跑契约一致性检查。脚本、锁文件或编译配置变化不能跳过相关验证。 各阶段建议运行的测试见[测试与质量保障 §5](testing-selection.md#5-持续集成与交付建议)。

## 3. 建议目录与依赖

按交付物区分 apps，按实现语言区分复用库。下图是目标布局，不在 M0 创建空包。

```text
lumo/
├── Cargo.toml · Cargo.lock · rust-toolchain.toml
├── package.json · pnpm-workspace.yaml · pnpm-lock.yaml
├── apps/
│   ├── server/               Rust 入口、协议转换与实例组装
│   ├── web/                  工作台界面，Desktop 复用
│   ├── desktop/              M2 macOS 桌面宿主，Tauri 2
│   └── feishu/               M2 独立 TS 适配器
├── crates/
│   ├── lumo-domain/          纯规则与领域值
│   ├── lumo-ports/           内部执行和存储接口及返回的事实
│   ├── lumo-app/             应用用例、并发控制、调度与恢复
│   ├── lumo-store/           持久化实现与迁移
│   ├── lumo-runner/          Local Runner、Agent Runtime、进程管理
│   └── lumo-wire/            公开命令、事件、回执和错误的传输类型
├── packages/
│   ├── contracts/            生成的契约、校验器与稳定导出入口
│   └── client-runtime/       无界面 SDK，不含平台 SDK 或业务调度
├── tools/                    Rust 导出器、TS 生成器、仓库检查与联调脚本
├── fixtures/                 跨语言样本与版本兼容用例
└── docs/
```

### 3.1 为什么先拆这几处

这些是[架构 §2](architecture.md#2-整体逻辑架构与模块依赖建议)的物理约束建议。以下箭头指向被依赖方，只列直接的内部依赖。

```text
lumo-server → lumo-wire, lumo-app, lumo-runner, lumo-store
lumo-app    → lumo-ports, lumo-domain
lumo-runner → lumo-ports, lumo-domain
lumo-store  → lumo-ports, lumo-domain
lumo-ports  → lumo-domain

web / feishu → client-runtime → contracts
desktop      → 复用工作台产物或入口，不链接 lumo-app
```

- **规则与接口分开**。把运行、审批、队列放在同一领域库的不同模块，不给每个业务名词建 crate。存储和执行接口由真实实现与故障测试替身共同使用，单独放置可以防止适配器反向调用用例。用例确定事务范围，存储实现原子提交，不为每张表建通用仓储。
- **公开类型不等于领域类型**。lumo-wire 不导入数据库或 Agent SDK。入口负责把公开命令转为用例输入，把结果转为获准视图。生成器只依赖公开类型，不从主程序反射或导出整个领域模型。
- **按实际压力再拆**。M0 先把 Codex 放在 runner 内。M1 加入 Git、工作树和 PTY；M3 再按 SDK 依赖、独立测试或编译成本决定是否拆出 ACP、Pi、Codex。遵循[既定 ACP 顺序](runtime-selection.md#91-acp-实施顺序已确认)，不提前创建 v1 包。
- **界面只写一次**。Tauri 2 与 Web 共用 Vue 3 工作台，先不拆 UI 包。确实出现两套独立入口时才抽出 workbench。桌面单独指定 macOS 构建目标；Linux Server 不用 `--workspace` 代替明确选包。飞书只依赖公开客户端，不导入界面、Server 或工作树操作实现。
- **自动约束**。由 [cargo metadata --format-version 1](https://doc.rust-lang.org/cargo/commands/cargo-metadata.html) 检查 crate 依赖方向，TS 检查包依赖、exports 和越界相对导入。清单只能检查包级依赖，不能保证包内模块隔离，仍需限制可见性与导入路径。

## 4. 跨语言契约

### 4.1 比较与推荐

| 路径 | 适用条件与代价 |
| --- | --- |
| Rust 类型直接导出 TS，例如 [ts-rs](https://docs.rs/ts-rs/latest/ts_rs/) | 简短直接；[TS 类型在运行时被擦除](https://www.typescriptlang.org/docs/handbook/2/basic-types.html#erased-types)，仍需另一条路径校验外部数据。不能假定所有 Serde 属性都能原样表达 |
| Rust 公开类型 → JSON Schema → 类型和校验器 | **优先原型**。入口转换集中在 Rust，TS 声明与运行时校验由同一中间表示生成。代价是两步生成及对可用 Schema 特性的约束 |
| 独立协议定义 → Rust 与 TS | 适合协议独立发布、多语言平等维护或已选定 IDL 的情况。若下一专题选定具备完整生成链的协议，采用其原生定义，不平行维护两份来源 |

本轮建议公开契约采用单一来源。[选型 03](transport-selection.md)建议以 HTTP 和 WebSocket 承载控制消息，具体协议与生成库尚待确认。下列链路以 JSON 控制消息为例，不包含终端字节流、附件正文、内部 Agent 协议或数据库结构。

1. 仅为公开类型启用可选 schema feature。按[生成方向](https://docs.rs/schemars/1.2.3/src/schemars/generate.rs.html)分别处理 Rust 接收命令与发出事件，不能把有默认值、重命名和省略策略的双向格式假定成一样。实验固定 draft-07，避免 [Schemars](https://docs.rs/schemars/latest/schemars/) 与 [Ajv](https://ajv.js.org/json-schema.html) 默认方言不一致。
2. [json-schema-to-typescript](https://unpkg.com/json-schema-to-typescript@16.0.0/README.md) 生成类型，[Ajv standalone](https://ajv.js.org/standalone.html) 生成校验代码。使用明确的 kind 区分变体；生成器把 oneOf 当作普通联合，互斥语义仍靠运行时检查。对复杂引用、格式与浏览器打包另做测试。
3. 建议将生成物作为受控源码提交，集中在 packages/contracts/generated，禁止手改；构建缓存和普通 dist 不提交。这样仅改界面的开发者无需 Rust。代价是评审多出机器生成的差异；生成器固定版本、换行和排序，CI 比对新增、改动、删除，不只看已跟踪文件。
4. 类型一致性、运行时合法性、版本兼容性分别验证。测试旧客户端读新事件、新服务读旧命令。新增必填字段要有显式兼容或版本协商，不能把全仓重编译成功视为已兼容。缺少必需目标或未知控制命令时拒绝执行，不能推断为当前目标。
5. 可能超出 [JSON 互操作整数范围](https://www.rfc-editor.org/rfc/rfc8259.txt) 的游标和版本建议用规范十进制字符串传输，比较时不能按字典序。标识保持不透明。区分缺失、null、空串与 0；原始 JSON 的重复键另设拒绝测试。形状验证不替代 Server 对服务、代次、权限、目标和操作幂等性的核实。

### 4.2 检查顺序

1. 从 Rust 源码重新生成到临时目录，比较生成物内容和完整文件清单。
2. 同一批合法和非法样本分别通过 Rust 解码和 TS 校验。保留原始文本样本，不能先全部规范化为对象。
3. 检查实际调用方类型，运行当前及前一支持版本的兼容性样本。改动为破坏性时单独评审。
4. 运行[执行契约](execution-contract.md)中的业务场景。JSON 通过不代表可以执行，收到回执不代表任务已完成。

## 5. 隔离实验结果

在 macOS arm64 的临时目录使用 Cargo / Rust 1.92.0、Node 24.16.0、npm 11.17.0、pnpm 12.29.0、TypeScript 5.9.3。仅验证最小合成工程，不是 Lumo 实现，也未测真实桌面包、Linux、Node 26 或构建速度。Bun、Nx 和 Turborepo 为文档对照，未跑性能比较。

| 实验 | 观察 |
| --- | --- |
| Cargo 虚拟根，Server 与导出工具都依赖 wire | PATH 不含 Node，使用新 target 目录离线锁定构建 Server 成功。单独选 Server 时没有 Schemars；全工作区选择时其 feature 被合并。发行应独立选包，参见 [Cargo features](https://doc.rust-lang.org/cargo/reference/features.html) |
| Web → client → contracts，加一个无关生成器包 | PATH 不含 Cargo，已准备依赖缓存时 pnpm 离线冻结安装和 TS 检查通过。按 Web 选依赖、按 contracts 选使用方均执行 contracts → client → Web，跳过生成器。指定 --fail-if-no-match 后缺失包返回 1 |
| npm 同样三个应用与库，清单故意按 Web、client、contracts 排列 | 11.17.0 读取 workspace:* 报 EUNSUPPORTEDPROTOCOL；换成匹配的普通版本后离线安装成功，批量脚本按清单顺序先运行 Web。不能据此说 npm 不支持工作区 |
| Rust 枚举 Stop 与 ContinueQueue，Schemars 1.2.3、json-schema-to-typescript 16.0.0、Ajv 8.20.0 | 14 份样本中 4 份接受、10 份拒绝，Serde、Ajv 与生成的 ESM 校验器一致。覆盖标签、缺失与 null、未知字段及整数误传。JS 把 9007199254740993 转为 Number 时得到 9007199254740992 |
| 给 ContinueQueue 增加必填 epoch，模拟只改 Rust | 旧 TS 检查仍返回 0；重新生成比较发现 Schema、声明与校验器三处变化。更新生成物后旧调用报 TS2345，补足字段后通过。再次生成无差异 |
| 额外两个反例 | 重复 requestId 的原始 JSON 被 Rust 直接解码拒绝，JS 先 JSON.parse 再校验却通过；空标识和非数字版本都能通过只要求 string 的模型。必须另管解析及业务约束 |

复验要点：构造上述三包链，给每包加打印自身包名的 probe 脚本，分别使用 `pnpm --filter '@demo/web...' --fail-if-no-match run probe`、`pnpm --filter '...@demo/contracts' --fail-if-no-match run probe` 与 `npm run probe --workspaces`。在临时导出器中用 `SchemaSettings::draft07().for_deserialize()` 导出带 kind 的命令，核对 Serde 与 JS 两边的原始输入。示例仅用于识别工具风险，不定义正式命令字段。
