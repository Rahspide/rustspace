[English](../EVOLUTION.md) | 简体中文 | [Русский](../ru/EVOLUTION.md)

# 技能演进

演进流程以任务结果为输入，并采用可审核的流水线。候选项既可通过操作员显式命令，也可通过自动流程进入文件系统；两者经过相同的准入和编写门槛。接收在 `report_task_result` 内执行（`src/mcp.rs`）：报告会更新分析行，并立即写入触发任务、数据包和候选项。`evolve --drain` 重试过期分析并编写已准入候选项；`evolve --apply ID|all` 显式应用暂存操作，而 `evolve --auto` 会自行串联各步骤。

## 流水线

1. **输入与分析。** `execute_task` 记录任务上下文。`report_task_result` 保存调用方最终结果，同步运行分析器；若该行现在包含建议，则针对该任务调用 `drain_task`。分析失败时会保留原始报告，以便重试。`evolve --drain` 根据 `RUSTSPACE_ANALYZE_RETRY_MINUTES` 重试过期分析；它不会为报告方未分析的任务创建数据包。
2. **接收与证据。** 接收是 `report_task_result` 的最后阶段，不是 `evolve --drain` 的步骤。建议会形成幂等触发任务、证据包、决策和候选项。接收流程使用会话/任务检查点和合并键来避免重复处理。证据记录会关联源任务和已捕获证据。
3. **候选策略与准入。** FIX 针对现有技能；DERIVED 提议父技能的变体；CAPTURED 提议新技能。分诊可以拒绝、延期或准入。DERIVED 需要父项/差异证据：分析器会将与父项的差异记录在建议的结构化 `divergence` 字段中，门槛检查读取该字段，而非自由文本 `summary`。分析器会将该字段与建议一同持久化，因此 DERIVED 候选项在存储和重新准入时不会丢失差异信息。FIX 准入需要五个证据引用（`src/evolution_triage.rs`）：`missing_target_skill`、`missing_skill_file_ref`、`missing_skill_lifecycle_ref`、`missing_failure_evidence`，以及针对具体目标的 `unknown_target_skill:<id>`。DERIVED 需要 `missing_parent_skill`、`missing_parent_skill_file_ref` 或 `unknown_parent_skill:<id>`。CAPTURED 需要 `missing_capture_contract` 及契约字段自身的令牌。遇到这些问题时，候选项会以 `admission_rejected` 状态暂停，令牌保存在 `needed_evidence_json` 中。`evolve --admit ID|all` 会重新检查并报告 `selected`、`admitted`、`refused`。显式操作员命令 `evolve --admit <id>` 是针对单个候选项的覆盖操作：无论候选项因何被阻止，都会准入 pending 候选项；各门槛的判定仍作为警告保留在准入记录中，并将候选项设为 `awaiting_authoring`，之后由下一次 `--drain` 执行编写。`evolve --admit all` 仍执行全部门槛，只能选择因 provisional-evolution 原因而暂停的候选项；仍不通过父项/差异门槛的 DERIVED 候选项会保持在 `admission_candidate` 或 `awaiting_divergence_evidence` 状态。`--source-validated` 是操作员的明确声明，不是证据。
4. **编写与验证。** `evolve --drain` 为已准入的候选项编写内容。验证会检查元数据、正文、净化处理和操作专属约束；目标必须位于已配置技能根目录之下。FIX 保留 frontmatter 语义并限制大小。CAPTURED 在应用前必须获得语义批准。FIX 的语义审核可选，且仅产生警告。行为评估默认禁用；内置工作器无法批准内容。
5. **暂存。** 产物和元数据写入演进存储根目录下的 `staging/stage_<id>/`；证据存储保留编写、验证和操作记录。应用前应审核暂存文件、验证记录和证据。
6. **应用。** `evolve --apply ID|all` 以及 `evolve --auto` 的 `apply all` 步骤都会检查暂存内容和当前基准哈希。FIX 会先备份，再替换 `SKILL.md`；创建操作会拒绝已存在的目标，并通过临时同级目录安装。DERIVED 和 CAPTURED 创建的新技能写入 `RUSTSPACE_EVOLVED_DIR`（旧版存储旁的 `evolved-skills`，Compose 中为 `/data/evolved-skills`），不会写到父技能旁边：已整理的技能根目录保持只读。目标 FIX 位于只读根目录时，会在写入前拒绝并说明路径和原因。应用被拒绝或失败时，错误原因保存在 `evolution_actions.failure_reason`，`commit_status` 设为 `failed`；`evolve --apply ID` 会重试失败操作，而 `--apply all` 只选择 `staged` 操作。应用不会刷新搜索索引；新技能目录已包含在自动扫描根目录中，因此之后运行 `rustspace index` 或等待计划重建索引。
7. **回滚。** 停止写入程序后恢复记录的文件备份，再协调注册表和证据版本谱系。只恢复文件不会回滚数据库记录。要完整回滚，应恢复一致的数据库和文件快照，再重建索引。
8. **重试分析。** 过期或失败的分析行可由 `evolve --drain` 再次处理；原始任务报告仍会保留。模型失败会明确报告，不会静默晋级。

## 流程间隔

间隔保存在 `<evolution_root>/../rustspace-settings.json` 的 `evolve_interval_minutes` 键中，范围为 1..=525600 分钟。可在仪表板 Evolution 页面或通过 `GET`/`PUT /api/v1/settings/evolution-interval` 修改；优先级依次为文件、`RUSTSPACE_EVOLVE_INTERVAL_MINUTES`/`SKILLROUTER_EVOLVE_INTERVAL_MINUTES`、默认 30 分钟。单独运行 `evolve --auto` 只执行一次；`--auto --watch` 会在睡眠期间重新读取间隔。

## 手动与自动流程

手动流程让每个步骤都由操作员控制：`evolve --drain` 重试过期分析、清空接收队列并编写已准入候选项；`evolve --admit ID|all` 为已暂停的候选项重新打开准入；`evolve --apply ID|all` 将暂存内容写入活动技能文件。每条命令都是一次独立决策。

`evolve --auto [--limit N]` 按固定顺序执行一次流程：drain（重试/接收/编写）、`admit all`、再次 drain 以便编写刚准入的候选项，然后对 `staged` 状态的操作执行 `apply all`。`--limit N` 限制两个 drain 步骤。任一步骤失败会记录日志，其余步骤继续执行；单次 `--auto` 在任一步骤或应用失败时以非零状态退出。`--apply all` 只取 `staged` 状态的操作，因此 `failed` 状态的操作会留给手动 `evolve --apply <id>`，流程会打印 `evolve auto: failed actions=N (retry manually: evolve --apply <id>)`。

`evolve --auto --watch` 立即执行第一次流程，然后按配置的间隔重复。可在仪表板 Evolution 页面更改间隔，无需重启，下次流程生效。错误会记录日志，循环继续。`--auto` 不能与 `--drain`、`--apply`、`--admit`、`--source-validated` 或 `--trust` 组合；`--watch` 需要 `--auto`。

## 技能信任状态

信任晋级分四层。**证据：**`provisional` 技能需在最近一次失败后，获得至少两个不同 `task_id` 的成功观察。只有 summary/details 非空时才记录成功；失败始终记录。**静态文件检查：**`validate_existing` 加上 `src/trust_check.rs` 的硬性检查，会拒绝 bidi、零宽和不允许的控制字符、扩展密钥模式以及危险命令（针对根路径的 `rm -rf` 变体、`curl|sh`、`wget|sh`、`base64 -d|sh`、`mkfs`、`dd if=`、fork bomb）。警告不阻止晋级：`sudo`、`chmod 777`、`eval`、机器绝对路径（`/home/`、`/data/`、`C:\Users\`）及描述/步骤质量。警告记录在 `trust_evaluated.metadata.checks.static.warnings`。

**LLM 审核：**配置了策展模型时，LLM 审核是硬门槛。可使用本地或在线模型，审核描述一致性、安全性和具体性；`SKILL.md` 作为数据置于分隔符之间。返回 approve/reject、理由和风险。模型错误或不可用时 fail-closed：记录 `trust_evaluated` 的 `verdict:"error"`，技能保持 `provisional`。出现新观察/文件变更、`protocol|url|model`（不含密钥）fingerprint 改变，或 `RUSTSPACE_TRUST_ERROR_COOLDOWN_MINUTES` 冷却期（默认 60 分钟）到期后重试。供应商错误会脱敏。设置 `trust_semantic=false` 或 `RUSTSPACE_TRUST_SEMANTIC=false` 可仅运行静态检查；配置 LLM 时默认启用语义审核。

**可选模拟：**Evolution 设置中的 `trust_simulate`、环境变量 `RUSTSPACE_TRUST_SIMULATE` 或 CLI `evolve --trust --simulate` 可在静态检查和 LLM 批准后启用模拟。模型生成 `{task, steps, commands}` 计划；命令使用相同硬规则扫描（发现硬性问题时不经裁判直接拒绝），随后裁判验证计划是否遵循步骤且符合技能范围。命令绝不执行。无步骤的空计划会直接拒绝，不调用裁判；非 shell 技能可不提供命令。结果保存在 `trust_evaluated.metadata.checks.simulation`（`kind:"llm_simulation"`）。每个候选需两次模型调用；默认关闭。启用后，会对之前未模拟但已批准的候选重新评估一次。节流依据 `content_hash`、`through_obs_id` 和 `simulate_requested`。

新技能和演进创建的技能从 `provisional` 开始；导入的 `trusted` 不会降级。失败会将非导入或曾晋级技能降级。`skill_events` 记录 `trust_evaluated`、`trust_promoted`、`trust_demoted`。Trust 不过滤搜索/MCP 结果，也不影响排序分数。搜索 API、MCP `search_skills`、CLI `search` 和仪表板结果提供 `trust_state`、`trust_successes`、`trust_failures`，仪表板显示 trust 徽标。

`evolve --auto` 在 apply 后运行 trust 检查，每轮最多使用 12 次模型调用（`RUSTSPACE_TRUST_LLM_CALL_BUDGET`，默认 12），即使关闭 LLM 审核也包括模拟调用。超预算候选延后到下轮，且不消耗候选数量限制。手动 `evolve --trust` 无模型调用预算；`--limit N` 限制候选数。输出：`evolve trust: checked=N promoted=M rejected=R skipped=K deferred=D failed=F`。Deferred 不算错误；`failed>0` 时退出非零。

自动流程保留全部门槛：`admit all` 绝不覆盖被拒绝的候选项，编写验证会在暂存之前执行。只有 `staged` 状态的操作会到达文件系统，因此自动流程是有界的应用，而不是无条件重写。

## 检查证据

使用仪表板中的演进任务、数据包、决策、候选项、审核项、操作和证据引用路由。证据数据库保存准入和验证所用的关联及快照。仪表板预览会执行允许根目录检查。路由见 [HTTP API](HTTP_API.md)，备份和定时编写见[运维](OPERATIONS.md)。

除门槛之外，索引定时器和演进服务单元都不会自行应用更改：索引定时器只重建搜索索引，而演进服务单元要么运行手动流程（仅 `--drain`），要么运行会应用暂存操作的 `--auto --watch` 循环（在门槛通过后）。`fix_skill` 是独立的直接验证重写路径，不使用此暂存应用流程。

## 记录与状态转换

旧版存储保存技能注册表行、任务事件和分析结果。证据存储追踪触发任务、证据包、候选提议、准入决策、验证结果和操作历史。这些记录保留来源信息，审核者可从产物追溯到任务观察和源文件。已部署的列定义见 `schema/store.sql` 和 `schema/evidence.sql`；演进专属持久化由证据架构负责。

触发任务在 `report_task_result` 的接收阶段创建数据包/候选项；重复的任务/会话输入会通过检查点去重。候选决策可保持待处理状态，也可根据类型专属门槛准入、延期或拒绝。编写会生成验证结果和暂存操作。应用会在检查基准状态后记录成功或拒绝。被阻止的候选项仍可连同其决策和原因供检查；修正输入并重新运行接收/准入流程可以产生新结果，而无需绕过门槛。

## 门槛与证据

FIX 会更改现有目标，需要确定技能，并提供技能文件和生命周期证据。DERIVED 会将拟议的专门化关联到父项，并要求提供父项/差异依据。CAPTURED 会引入新技能，必须满足捕获契约，包括源验证和评估证据。`--source-validated` 选项记录的是操作员声明，不会凭空产生源证据。启用编写前，应审核候选类型、数据包引用、准入决策和所需证据。

编写验证会为确定性失败给出令牌：`missing_intent_spec`、`missing_eval_plan`、`missing_positive_trigger_queries`、`missing_negative_trigger_queries`、`missing_success_criteria`；DERIVED 的令牌为 `missing_parent_difference`，CAPTURED 的令牌为 `missing_observed_pattern` 和 `missing_generalization_boundary`。Frontmatter 与内容错误包括 `frontmatter_missing`、`frontmatter_unterminated`、`frontmatter_key_dropped:<key>`、`skill_name_changed:<old>-><new>`、`content_shrank`、`content_grew`、`secret_in_proposed_content`。拒绝记录会将完整列表保存在 `validation_results.deterministic_failures_json`，无需查看模型文本即可诊断。

编写提示会为每种操作类型附带一个最终 JSON 示例，该示例由验证器读取的同一字段列表生成，避免示例与门槛不一致。暂存操作的 `changed_files_json`（操作和验证记录中公开为 `changed_files`）列出模型相对于技能根目录写入的文件：FIX 和 DERIVED 为 `["SKILL.md"]`，CAPTURED 为新文件集合。应用前应结合 `staging_dir`、`base_sha256` 和 `staged_sha256` 一并审核。

编写过程会验证 frontmatter、正文结构、净化处理、大小或操作约束，以及配置的根目录边界。FIX 的语义审核是可选项，且仅产生警告；CAPTURED 在应用前必须获得语义批准。行为评估是可选项，内置工作器不能批准自己的输出。门槛未通过时，提议仍可供诊断；不能仅凭存在暂存文件就推断已获批准。

证据数据库记录决策、验证和操作；旧版存储保留技能/任务版本谱系。仪表板页面和证据引用 API 路由提供审核视图。相应记录见 [HTTP API](HTTP_API.md)、[仪表板](DASHBOARD.md)以及 `schema/` 下的架构文件。将报告 ID 和验证结果与运维变更记录一并保存。

## 过期和失败的分析

任务结果会先持久化，然后才进行模型分析。分析失败或过期的行在经过 `RUSTSPACE_ANALYZE_RETRY_MINUTES` 后仍可重试；`evolve --drain` 会在处理候选项前重试过期分析；建议的接收已在 `report_task_result` 中执行。检查任务报告和分析错误，确认模型端点及凭据，然后重新运行 drain。反复重试并不能证明建议有效：准入和编写门槛仍然适用。

## 应用与回滚规范

执行 `evolve --apply` 前，审核确切的暂存文件、候选决策、验证结果、允许的目标路径和基准哈希。应用会拒绝过期内容或冲突的目标。应用被拒绝或失败时，错误原因保存在 `evolution_actions.failure_reason`，`commit_status` 设为 `failed`；`evolve --apply ID` 会重试失败操作，而 `--apply all` 只选择 `staged` 操作。FIX 会在替换前创建带时间戳的备份；创建操作通过临时同级目录安装，并拒绝已存在的目标。进行多文件运维变更前，保存数据库和技能根目录备份。回滚时先停止相互竞争的写入程序，再恢复匹配的文件备份；若还需回退版本谱系，则恢复一致的数据库快照。应用或恢复后都要重新索引，以协调搜索数据。

仓库中的 `deploy/rustspace-evolve.service` 运行 `evolve --auto --watch`，因此会在门槛通过后应用暂存操作；只运行 `--drain` 的服务永远不会越过暂存边界。两条路径都只通过相同的应用检查到达文件系统。
