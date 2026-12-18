[English](../OPERATIONS.md) | 简体中文 | [Русский](../ru/OPERATIONS.md)

# 运维

## 构建与部署

使用 `cargo build --release` 构建二进制文件；Compose 会从源代码 checkout 构建容器（`docker compose build`）。Compose 使用具名数据卷，并以只读方式挂载技能根目录。导入数据库或技能前，确认容器用户拥有正确的所有权和读取权限。将已提交的服务单元文件用作模板；`deploy/cutover.sh` 只会打印提醒，不会安装或启用服务单元。

## 定时服务单元

部署目录包含以下服务和定时器：

| 服务单元 | 功能 |
|---|---|
| `rustspace-index.service` / `.timer` | 定期运行 `rustspace index`。 |
| `rustspace-evolve.service` | 运行 `evolve --auto --watch`；在门槛通过后编写并应用暂存操作。没有定时器：服务循环读取 `/data/openspace/rustspace-settings.json`（或环境回退值），并在等待时重新读取。 |
| `rustspace-metrics.service` / `.timer` | 输出指标及可选的 StatsD 数据。 |
| `rustspace-parity.service` / `.timer` | 针对已配置的基线运行一致性测试框架。 |
| `rustspace-dashboard-local.service` | 在其配置的本地地址上仅运行仪表板监听器。 |

启用前，检查服务单元文件中的实际定时计划。不要在同一地址启动相互冲突的监听器。索引和演进是相互独立的服务单元；演进服务会自行应用暂存操作，因此索引定时器不能作为应用步骤。`deploy/rustspace-evolve.service` 使用 `Type=simple`、`Restart=on-failure` 和 `RestartSec=10`：循环自行控制节奏，不需要定时器激活。

## 指标与一致性测试

`rustspace metrics` 会输出 Prometheus 文本。`--statsd HOST:PORT` 通过 UDP 发送指标；`--out PATH` 会追加带时间戳的数据块，并按大小轮换。`RUSTSPACE_METRICS_LOG_MAX_BYTES` 默认值为 1048576 字节，`RUSTSPACE_METRICS_LOG_KEEP` 默认保留 10 个轮换文件。轮换时会写入编号递增的同级文件，其中 `.1` 是最新文件。可为指标服务单元配置 `--out` 以保留本地历史记录。

一致性脚本会捕获并比较基线。比较结果会区分通过、回归和无法确定；应将报告作为运维证据留存。一致性定时器依赖其服务中配置的有效基线和测试框架路径。

## 备份与回滚

应一致地备份索引、旧版存储和证据数据库，以及技能根目录和演进暂存数据。使用 SQLite 备份 API，或停止写入程序后再复制文件。应用演进操作前，检查其暂存产物和验证结果。FIX 会创建带时间戳的应用前备份。仅恢复技能文件不会回退数据库中的版本谱系；要完整回滚，应恢复一致的数据库/文件快照，然后重新索引。

## 工作流记录

`execute_task` 会将任务数据记录到配置的记录目录。设置 `RUSTSPACE_WORKFLOW_ROOTS`，以指定仪表板应发现的目录。记录内容可能包含任务指令和摘要；不要在这些输入中放置机密。所有设置见[配置](CONFIGURATION.md)。

## 服务单元清单与计划

可在仪表板 Evolution 页面或通过 `GET`/`PUT /api/v1/settings/evolution-interval` 更新间隔（Basic 身份验证与其他 `/api/v1` 路由相同）；生产设置文件位于 `/data/openspace/rustspace-settings.json`，无需重启即可生效。已提交的服务单元只是模板，不会自行安装。复制到服务管理器前，检查每个服务的 `ExecStart`、环境、用户和路径。定时器定义在 `deploy/` 中；演进服务没有定时器，因为 `evolve --auto --watch` 自行控制流程节奏：

| 定时器 | 服务单元中的计划 | 服务操作 |
|---|---|---|
| `rustspace-index.timer` | 启动后 2 分钟运行，此后每次激活后 5 分钟运行 | `rustspace index` |
| `rustspace-metrics.timer` | 启动后 60 秒运行，此后每 60 秒运行；精度 1 秒 | 输出指标 |
| `rustspace-parity.timer` | 每天 00、06、12、18 点运行；启动后也会在 10 分钟运行；随机延迟最多 5 分钟 | 比较一致性基线 |

索引和指标定时器设置 `Persistent=false`；一致性定时器设置 `Persistent=true`。启用前应同时检查服务和定时器：定时器激活并不意味着端点、基线或数据路径已正确配置。`rustspace-dashboard-local.service` 仅用于仪表板。避免在已绑定的地址上启用第二个进程。

`rustspace-evolve.service` 在前台运行 `evolve --auto --watch`，失败时自行重启，因此容器化部署以 `docker exec rustspace /usr/local/bin/rustspace evolve --auto --watch` 运行相同的循环，并停用旧定时器。不要为同一存储同时启用定时器驱动的 drain 和 watch 循环：两个写入者会争用同一批暂存操作。

`deploy/cutover.sh` 只会打印部署提醒，不会安装或启用服务单元。本地部署必须自行定义服务管理器的所有权、文件权限、环境加载方式和回滚点。

## 指标保留

`rustspace metrics` 会输出 Prometheus 文本。`--statsd HOST:PORT` 通过 UDP 发送指标；`--out PATH` 会追加带时间戳的数据块。轮换默认值为每个文件 1,048,576 字节，并保留 10 个轮换文件，由 `RUSTSPACE_METRICS_LOG_MAX_BYTES` 和 `RUSTSPACE_METRICS_LOG_KEEP` 控制。最新的轮换文件使用 `.1` 后缀。检查输出目录的可用空间和权限；未配置 `--out` 的指标定时器不会创建本地历史记录。StatsD 为可选项，目标应是可访问的收集器。

一致性服务使用其服务单元配置中的基线文件、端点、测试框架和报告路径。每份报告都应与基线版本和已部署的 RustSpace 版本一并保存。通过表示该测试样例的比较成功运行；回归和无法确定的结果需要调查。不要将跳过或缺失基线数据视为通过。

## 备份与恢复步骤

备份 `index.db`、旧版存储、`evidence.db`、已配置的技能根目录、必要时的记录文件，以及演进暂存数据。使用 SQLite 备份 API，或在复制文件前停止所有写入程序；仅复制正在使用的数据库文件可能会漏掉 WAL 状态。记录时间戳和版本，以确保每个数据库快照都对应相同的技能文件。

应用前，保留暂存产物、验证记录和当前基准哈希。FIX 会在替换目标前创建带时间戳的备份。仅恢复文件时，应停止索引/演进写入程序，恢复匹配的文件，然后运行 `rustspace index`。恢复版本谱系时，还要恢复匹配的旧版数据库和证据数据库快照，以及文件状态。如果相关操作记录必须保持一致，不要只恢复其中一个数据库。

## 容器与网络暴露

启动前检查 `compose.yml` 中的绑定和挂载模式。原生 MCP 默认绑定回环地址；配置令牌后，`/mcp` 会受到保护，而 `/healthz` 可公开访问。未配置令牌时，MCP 不需要身份验证。单独配置的内部 MCP 监听器没有身份验证。仪表板身份验证是可选的，其健康检查端点可公开访问。将未经身份验证的监听器限制在可信接口上；远程承载令牌的流量应使用 TLS 或受保护的传输方式。主机验证使用 `RUSTSPACE_MCP_ALLOWED_HOSTS`。

Compose 中的技能挂载为只读，因此该容器无法通过演进应用写入技能文件。如果通过原生进程应用，只向指定技能根目录授予写权限，并保留配置的根目录边界。服务暴露的端口应符合主机防火墙和反向代理策略；本文档不假设已发布的容器端口是私有的。

## 更新发行版本

从预期的源代码版本使用 `cargo build --release` 构建新二进制文件；若部署提供前端，也要构建前端。保留之前的二进制文件/镜像以及一致的数据库/文件备份。切换版本前检查架构和配置变更；`init` 会配置架构，但不是通用迁移程序。协调切换时停止定时写入程序，部署一个版本；如有需要则初始化，运行索引，检查健康状态和有代表性的搜索，然后检查日志和一致性证据。只有检查通过后才重新启用定时器。失败时停止新写入程序，恢复之前的可执行文件和匹配的数据快照，并根据恢复的技能重建索引。

不能仅凭 `cargo build` 成功就推断版本正确。每次运维更新都要记录源代码版本、构建结果、活动二进制文件/容器标识符和一致性报告。
