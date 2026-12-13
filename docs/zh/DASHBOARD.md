[English](../DASHBOARD.md) | 简体中文 | [Русский](../ru/DASHBOARD.md)

# 仪表板

Rust 服务提供仪表板 API，并可在完成配置后提供已构建的单页应用。监听器默认使用 `127.0.0.1:7788`；`RUSTSPACE_DASHBOARD_ADDR` 可设置其绑定地址。无需构建前端即可通过 `/search` 访问独立搜索页面。

## 页面和路由

前端使用 `/` 下的浏览器路由。访问 `/` 会重定向到 `/dashboard`。

| 路由 | 页面 | 内容 |
|---|---|---|
| `/dashboard` | 仪表板 | 总览指标和摘要数据。 |
| `/evolution` | 演进 | 演进活动和审核信息。 |
| `/skills` | 技能 | 可搜索、可列出的技能及其状态。 |
| `/skills/:skillId` | 技能详情 | 单个技能的详情、版本谱系和演进历史。 |
| `/workflows` | 工作流 | 工作流列表和状态。 |
| `/workflows/:workflowId` | 工作流详情 | 工作流信息和产物链接。 |
| `/workflows/:workflowId/trace` | 智能体追踪 | 工作流的智能体活动追踪。 |
| `/search` | 独立搜索 | 由 Rust 服务直接提供的搜索页面。 |

API 路由位于 `/api/v1` 下，包括健康检查、搜索、总览、技能和版本谱系、演进作业/数据包/决策/候选项/审核/操作、质量信号、证据引用以及工作流/产物。仪表板重新设计不会改变 SPA 的路由和数据契约。API 从已配置的旧版存储中读取仪表板记录。`/api/v1/search` 端点则搜索 RustSpace 自身的索引。如果没有可用的有效前端发行目录，服务会提供配置提示或静态目录备用页面，而不是 SPA。

## 主题和语言

目标仪表板默认使用深色主题，并提供浅色主题。主题和语言控件位于顶部导航中，与页面链接及“About”链接并列。语言选项为 English、简体中文和 Русский。导航标签和页面内容会使用所选语言。路由和 API 数据不会因这些显示设置而改变。

## 身份验证

将 `RUSTSPACE_DASHBOARD_AUTH` 设置为 `user:password` 可启用 HTTP Basic 身份验证。值未设置或为空时，仪表板保持开放。格式错误的非空值会默认拒绝访问：请求将被拒绝。健康检查探测仍可免身份验证访问 `/api/v1/health`；其他路由需要有效的 Basic 凭据。中间件也会保护独立搜索页面和静态前端路由。

## 提供生产构建

在 `dashboard` 目录中构建前端：

```sh
cd dashboard
npm ci
npm run build
```

`build` 脚本会先进行 TypeScript 检查，然后运行 Vite；Vite 会写入 `dist` 输出。启动 Rust 服务前，将 `RUSTSPACE_DASHBOARD_DIST` 设置为已构建的 `dist` 目录。服务会用该目录提供前端资源；存在 `index.html` 时，SPA 路由会回退到该文件。未配置可用的 `dist` 时，API 路由仍可运行，但应用界面不可用。

## 开发服务器

从 `dashboard` 目录运行 Vite：

```sh
cd dashboard
npm ci
npm run dev
```

开发期间由 Vite 服务器提供前端；Rust 服务必须单独运行以提供 `/api/v1`。前端 API 基础路径默认为 `/api/v1`；其开发代理目标默认为 `http://127.0.0.1:7788`。`VITE_API_BASE_URL` 和 `VITE_API_PROXY_TARGET` 可配置这些值。`VITE_HOST` 和 `VITE_PORT` 用于配置显示的开发主机和端口；默认值分别为 `127.0.0.1` 和 `3888`。

端点详情见 [HTTP API](HTTP_API.md)。监听器配置指南见[运维](OPERATIONS.md)。
