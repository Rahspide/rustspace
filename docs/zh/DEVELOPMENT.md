English | [简体中文](../zh/DEVELOPMENT.md) | [Русский](../ru/DEVELOPMENT.md)

# 开发

## 构建与检查

```sh
cargo build
cargo test
cargo fmt --check
cargo clippy --all-targets
```

使用以下命令运行前端检查/构建：

```sh
cd dashboard
npm ci
npm run build
```

前端构建会执行 TypeScript 检查和 Vite 打包。使用 `npm run dev` 启动 Vite 开发服务器；API 请求还需单独运行 Rust 服务。

## 仓库布局

`src/` 包含 Rust 二进制文件和库模块。搜索和索引行为位于 `search.rs` 和 `index.rs`；服务器路由位于 `mcp.rs` 和 `dashboard.rs`；演进功能分为接收、分诊和编写模块。`schema/` 包含注册表和证据存储的 SQL。`dashboard/` 是 React/TypeScript 客户端。`fixtures/` 提供架构和样例输入；`tests/` 与 `tools/` 包含集成及运维工具。`deploy/` 保存服务/定时器示例，不会自动安装服务单元。

## 仪表板开发

在 `dashboard/` 中运行 `npm ci`，安装仓库中锁定的仪表板依赖。单独运行 RustSpace 并配置好 API 访问后，使用 `npm run dev`。在仪表板源代码中修改前端，不要修改生成的 `dist/` 输出。运行 `npm run build` 进行类型检查并生成静态发行文件；测试服务的静态文件路径时，将 `RUSTSPACE_DASHBOARD_DIST` 指向该输出。应分别验证 API 行为和前端行为，避免 Vite 构建掩盖服务器路由故障。

## CI 与发行检查

检查 `.github/workflows/`，了解仓库实际运行的 CI 作业；本地说明应与这些工作流命令一致。CI 配置可能变化，因此应以工作流文件为准，不要假设每条本地命令都会在 CI 中运行。发行前运行格式检查、测试、Clippy 和仪表板构建；检查 `git diff --check`，审核依赖变更，并确认生成的前端可重复构建。基线和端点可用时运行一致性测试，并将报告与对应版本一并保存。

## 变更检查清单

- 保持 SQLite 架构变更与现有存储兼容；`init` 用于配置，不是迁移框架。
- 保持索引、旧版注册表和证据数据库彼此分离。
- 若更改搜索、索引、授权或演进行为，添加或更新针对性的 Rust 测试。
- 修改文档前，先在源代码中核实所述环境变量和 CLI 标志。
- 审核部署模板中的绑定地址、身份验证、可写挂载和定时器行为。
- 打标签或部署前，从预期提交构建 Rust 二进制文件和仪表板。
- 基线不可用时记录一致性测试的限制；绝不要将未运行的比较报告为通过。
