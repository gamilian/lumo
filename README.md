# Lumo

Lumo 是本地优先的多 Agent 工作台。Rust Server 管理对话、任务、审批和 Git 工作树。Web、macOS 桌面和飞书入口共享主机上的任务状态。

## 开发状态

第一版开发中，当前源码使用数据库 v25。试用说明中的 v24 是上一版的本地交付记录，仓库仅包含源码、契约、测试和文档。开发版请使用独立数据目录。升级前请停机并备份整个原数据目录。

## 本地启动

准备 Rust 1.92、C 编译器、Node.js 24.16 和 pnpm 12.29。在仓库根目录执行以下命令，启动带 Web 界面的模拟工作台。

```sh
cd lumo
pnpm install --frozen-lockfile
pnpm run bundle:server
./target/release/lumo-server --demo-agent --disable-codex --data-dir "$(mktemp -d)" --port 0
```

在主机控制台输入 `pair`，使用配对码连接启动时显示的本机地址。模拟模式下也可能发生真实 Git 写入，建议使用临时项目。

## 工程与文档

- [源码和开发命令](lumo/README.md) · [运行说明](lumo/RUN.md)
- [产品需求](docs/prd.md) · [术语表](CONTEXT.md) · [实施计划](docs/implementation-plan.md)
- [总体架构](docs/architecture.md) · [执行契约](docs/execution-contract.md) · [工程规范](docs/engineering-standards.md)

旧 Bridge 独立运行。迁移测试使用私有副本，避免两个消费者同时连接同一个飞书应用。
