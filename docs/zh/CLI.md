[English](../CLI.md) | 简体中文 | [Русский](../ru/CLI.md)

# CLI 参考

将可执行文件作为 `rustspace` 运行；Cargo 可通过 `cargo run -- <command>` 调用它。未指定命令时运行 `serve`。进程会在分派命令前从环境中读取 RustSpace 配置。对于每个 `RUSTSPACE_<NAME>`，优先使用新名称而非旧名称 `SKILLROUTER_<NAME>`；读取旧名称时会记录弃用警告。数据根目录使用 `XDG_DATA_HOME`；未设置时使用 `$HOME/.local/share`。默认路径包括该根目录下的 `rustspace/index.db`、`rustspace/skillrouter.db`、`rustspace/evidence.db` 和 `rustspace/evolution`。`RUSTSPACE_DIRS` 是以逗号分隔的技能目录列表；未设置时，使用 `HOME` 下的 `.agents/skills`、`.claude/skills` 和 `.local/optional-skills`。变量优先级和默认值见[配置查找顺序](#配置查找顺序)。

## 帮助与版本

```sh
rustspace --help       # 或 -h
rustspace index --help # 单个命令的标志
rustspace --version    # 或 -V
```

`--help` 作为第一个参数时打印命令列表（每条命令一行简要说明）以及配置读取规则，然后以退出码 0 结束。放在已知命令之后时，`--help` 打印该命令的说明和标志，而不执行命令。`--version` 打印 `Cargo.toml` 中的 `rustspace <版本>` 并以退出码 0 结束。配置只在执行真实命令时读取，因此帮助和版本输出不依赖环境。未知命令仍会以非零退出码失败，并在错误中列出可用的命令名。

## 命令

### `init`

```sh
rustspace init [--store PATH] [--evidence PATH]
```

创建或初始化存储和证据架构。路径默认取自 `RUSTSPACE_LEGACY_STORE` 和 `RUSTSPACE_EVOLUTION_EVIDENCE_DB_PATH`（或其配置默认值）。所选 `store:` 和 `evidence:` 路径会输出到 stdout。缺少选项值、未知标志、缺少存储配置或架构失败时，会在 stderr 返回错误。

### `index`

```sh
rustspace index [--quiet]
```

扫描已配置的技能目录并重建索引数据库。未使用标志时，将易读的 JSON 索引统计信息输出到 stdout。`--quiet` 在没有变化时禁止输出；否则输出一行摘要，包含已扫描、新增、更新、删除、向量嵌入数量和耗时。错误输出到 stderr。

### `search`

```sh
rustspace search <query> [--limit N] [--json]
```

搜索本地索引。默认结果数量限制为 10。`--limit N` 设置经解析的无符号数量限制；查询词会以空格连接，因此多个词组成的查询应按常规方式加引号。`--json` 输出一个紧凑的 `SearchResponse` JSON 值；否则每个结果会输出评分和名称。查询为空、数量限制无效、数据库失败或序列化失败时，会在 stderr 返回错误。

```sh
rustspace search "debug a flaky test" --limit 5 --json
```

### `serve`、`serve-mcp`、`serve-dashboard`

```sh
rustspace serve
rustspace serve-mcp
rustspace serve-dashboard
```

`serve` 会尽力初始化已配置的旧版存储和证据架构，然后并行启动 MCP 和仪表板服务器。`serve-mcp` 仅启动 MCP；`serve-dashboard` 仅启动 HTTP 仪表板。MCP 默认使用 `127.0.0.1:8081`，仪表板默认使用 `127.0.0.1:7788`；通过 `RUSTSPACE_MCP_ADDR` 和 `RUSTSPACE_DASHBOARD_ADDR` 配置地址。在服务器模式下，架构初始化失败只会产生警告。启动或运行时错误输出到 stderr；服务器成功启动后会一直在前台运行，且不会向 stdout 输出命令结果。

### `metrics`

```sh
rustspace metrics [--statsd HOST:PORT] [--out PATH]
```

向 stdout 输出 Prometheus 文本块。`--statsd HOST:PORT` 还会通过 UDP 向指定端点发送仪表值。`--out PATH` 会追加带时间戳标头的文本块，并按大小轮转日志。`RUSTSPACE_METRICS_LOG_MAX_BYTES` 和 `RUSTSPACE_METRICS_LOG_KEEP` 设置轮转限制；默认值为 1 MiB 和 10 个轮转文件。未知标志、缺少值、文件错误或 UDP 错误会在 stderr 返回错误。无法读取的索引数据会记录在追踪日志中，并使指标值为 down/零。

```sh
rustspace metrics --out ./metrics.prom --statsd 127.0.0.1:8125
```

### `evolution`

```sh
rustspace evolution [--limit N] [--dry-run]
```

将分析器建议清空并转入任务、数据包和候选项。默认数量限制为 100。`--dry-run` 会统计待处理任务，将数量输出到 stdout，不写入任何内容。正常模式会输出任务、作业、数据包、候选项，以及合并、拒绝、跳过的数量。错误输出到 stderr。

### `evolve`

```sh
rustspace evolve --drain [--limit N]
rustspace evolve --admit CANDIDATE_ID|all [--source-validated]
rustspace evolve --apply ACTION_ID|all
rustspace evolve --auto [--limit N]
rustspace evolve --auto --watch
rustspace evolve --trust [--limit N] [--simulate]
```

`--limit N` 设置工作数量限制（默认值为 100）。`--drain` 会重试过期分析，清空接收队列并将候选项写入暂存区；不会应用暂存操作。`--admit ID|all` 准入所选候选项。`--source-validated` 仅可与 `--admit` 同用，并记录操作员对来源已验证的声明。`--apply ID|all` 应用一个或所有暂存操作；每次成功都会报告操作、技能、代次、哈希前缀、备份和活动路径。没有可应用项时会提示当前没有暂存内容。单项应用失败会输出到 stderr；如果任何操作被拒绝，命令会在处理完所选项后以错误退出。命令必须且只能指定一种操作模式；组合无效或缺少值时会在 stderr 返回错误。

`--auto` 按固定顺序执行一次流程：drain（重试/接收/编写）、`admit all`、再次 drain 以便编写刚准入的候选项，然后对 `staged` 状态的操作执行 `apply all`。`--limit N` 限制两个 drain 步骤。任一步骤或操作失败会输出到 stderr，其余步骤继续执行；若任一步骤失败，流程随后以非零状态退出。`--apply all` 只取 `staged` 状态的操作，因此 `failed` 操作会留给手动 `evolve --apply <id>`；存在此类操作时，流程会打印 `evolve auto: failed actions=N (retry manually: evolve --apply <id>)`。

`--auto --watch` 立即运行首轮，然后以最多 60 秒为睡眠分段重新读取间隔。缩短间隔可能提前启动下一轮，延长则推迟；无需重启，变更会记录为 `evolve auto: interval -> N min`。`--auto` 在 apply 后运行 trust 检查，并输出 `evolve trust: checked=N promoted=M rejected=R skipped=K deferred=D failed=F`；deferred 不算错误。每轮 auto 默认最多 12 次模型调用（`RUSTSPACE_TRUST_LLM_CALL_BUDGET`），审核和模拟共用预算。`--trust` 单独运行一次检查；`--limit N` 限制候选数，`--simulate` 启用模拟，手动模式没有模型调用预算。`failed>0` 时返回非零。`--auto` 不能与 `--drain`、`--apply`、`--admit`、`--source-validated` 或 `--trust` 组合；`--simulate` 需要 `--trust`；`--watch` 需要 `--auto`。

```sh
rustspace evolve --drain --limit 20
rustspace evolve --admit CANDIDATE_ID --source-validated
rustspace evolve --apply ACTION_ID
rustspace evolve --auto --limit 50
rustspace evolve --auto --watch
```

## 配置查找顺序

`Config::from_env` 会在分派命令前运行。对于受支持的 RustSpace 名称，查找顺序为 `RUSTSPACE_NAME`、旧名称 `SKILLROUTER_NAME`，最后是默认值。只要新名称存在，即使其值为空，也会优先使用。路径和非空辅助函数会将纯空白值视为未设置；普通字符串设置则可能保留空值。读取旧名称时会输出弃用警告。CLI 配置会读取以下变量：

| 变量 | 用途和默认值 |
|---|---|
| `RUSTSPACE_DIRS` | 以逗号分隔的技能目录；默认目录为 `HOME`（缺失时为 `.`）下的 `.agents/skills`、`.claude/skills` 和 `.local/optional-skills`。 |
| `XDG_DATA_HOME` | 数据目录根路径；默认 `$HOME/.local/share`（若 `HOME` 缺失则为 `./.local/share`）。 |
| `RUSTSPACE_DB` | 搜索索引路径；默认 `$XDG_DATA_HOME/rustspace/index.db`。 |
| `RUSTSPACE_LEGACY_STORE` | 旧版存储路径；默认 `$XDG_DATA_HOME/rustspace/skillrouter.db`。 |
| `RUSTSPACE_EVOLUTION_EVIDENCE_DB_PATH` | 证据数据库路径；默认是旧版存储旁的 `evidence.db`。 |
| `RUSTSPACE_EVOLUTION_STORAGE_ROOT` | 演进产物根目录；会在配置值后追加 `.openspace/evolution`。 |
| `RUSTSPACE_TRUST_SEMANTIC` | 配置 LLM URL 时默认开启 trust LLM 审核；设置文件优先。 |
| `RUSTSPACE_TRUST_SIMULATE` | 默认 `false`；启用 trust 模拟审核。 |
| `RUSTSPACE_TRUST_ERROR_COOLDOWN_MINUTES` | 默认 60 分钟；trust LLM 错误后的重试冷却。 |
| `RUSTSPACE_TRUST_LLM_CALL_BUDGET` | 默认 12 次模型调用/每轮 auto；手动 trust 无预算。 |
| `RUSTSPACE_EVOLVE_INTERVAL_MINUTES` | `--auto --watch` 的回退间隔；设置文件优先，默认 30 分钟。 |
| `EMBEDDING_BASE_URL` | 向量嵌入 API 基础 URL；默认为空。 |
| `EMBEDDING_MODEL` | 向量嵌入模型；默认为空。 |
| `EMBEDDING_API_KEY` | 向量嵌入 API 密钥；默认为空。 |
| `RUSTSPACE_MCP_ADDR` | MCP 监听器；默认 `127.0.0.1:8081`。 |
| `RUSTSPACE_DASHBOARD_ADDR` | 仪表板监听器；默认 `127.0.0.1:7788`。 |
| `RUSTSPACE_DASHBOARD_DIST` | 可选的前端 `dist` 目录；未设置时不提供已构建前端。 |
| `RUSTSPACE_LLM_URL`、`RUSTSPACE_LLM_MODEL`、`RUSTSPACE_LLM_KEY` | 聊天端点、模型和 Bearer 密钥；各自默认为空。 |

## 输出和退出状态

命令将正常结果发送到 stdout。`anyhow` 诊断信息和逐项拒绝消息输出到 stderr；追踪输出遵循已配置的追踪订阅器和 `RUST_LOG` 过滤器（默认 `info`）。CLI 不定义自定义数字退出码：成功完成返回状态码 0，传播错误则返回非零状态码。`evolve --auto` 在任一步骤或应用失败时返回非零状态码；`--auto --watch` 则继续运行。长时间运行的服务器命令会持续运行，直到服务器任务退出或失败。

未知命令会在错误中打印可接受的命令名称。准入和应用行为见[演进](EVOLUTION.md)，仪表板端点见 [HTTP API](HTTP_API.md)。
