[English](../HTTP_API.md) | [简体中文](../zh/HTTP_API.md) | Русский

# HTTP API

## Общее поведение

Базовый путь API — `/api/v1`. SPA панели управления использует этот путь по умолчанию; во frontend его можно заменить с помощью `VITE_API_BASE_URL`. Пути маршрутов ниже указаны относительно базового пути.

Ошибки JSON имеют вид `{ "error": "message" }`. Сервис возвращает `404` для неизвестных маршрутов API и отсутствующих записей, `503`, если настроенное legacy-хранилище недоступно или недоступна операция с базой данных API, `500` при сбое блокирующего рабочего процесса или сериализации ответа и `401` при ошибке аутентификации панели управления. В описании отдельных маршрутов указаны дополнительные коды состояния, если они применимы.

Чтобы включить HTTP Basic-аутентификацию для запросов панели управления, задайте `RUSTSPACE_DASHBOARD_AUTH` в формате `user:password`. Передавайте `Authorization: Basic <base64(user:password)>`. Если параметр не задан или пуст, маршруты остаются открытыми; некорректное непустое значение запрещает все защищённые запросы. `GET /api/v1/health` остаётся открытым, даже если аутентификация включена. Ни один другой маршрут API не обходит аутентификацию.

Типы ответов JSON используют стандартные значения JSON: строку, число, логическое значение, объект, массив и `null`. Описанные как необязательные поля могут отсутствовать или иметь значение null, если это указано. Записи, полученные из базы данных, могут содержать пустые строки или массивы, если исходное значение отсутствует.

## Настройки

Для этих маршрутов действует HTTP Basic аутентификация панели, как и для остальных `/api/v1`; ошибки валидации используют общий формат `{ "error": "message" }`.

### `GET /settings/llm`

Возвращает `200` с `{ provider: string|null, protocol: "openai"|"anthropic", url: string, model: string, key_configured: boolean, trust_semantic: boolean, trust_simulate: boolean, overrides: { provider: boolean, protocol: boolean, url: boolean, model: boolean, key: boolean, trust_semantic: boolean, trust_simulate: boolean } }`. Сам ключ API никогда не возвращается. `overrides` равно `true` для поля, значение которого задаёт файл настроек, а не env/дефолт; `overrides.key` равно `true`, когда в файле есть поле `llm_key`, в том числе пустое после `clear_key`.

### `PUT /settings/llm`

Принимает частичный JSON-объект с полями `provider`, `protocol`, `url`, `model`, `key`, `clear_key`, `trust_semantic`, `trust_simulate`; возвращает эффективные настройки выше (включая `overrides`). `null` или пустая строка для provider/protocol/url/model удаляет файловое переопределение и включает env/default. Пустой или отсутствующий `key` не меняет ключ. `clear_key:true` явно сохраняет пустой ключ и запрещает env fallback; если поля ключа в файле нет, env fallback действует. Смена текущего URL без нового непустого `key` или `clear_key:true` возвращает `400` `{ "error": "key_required_for_new_url" }`. Неверные значения дают `400`, ошибка записи — `500`. На Unix файл записывается атомарно с правами `0600`.

### `POST /settings/llm/test`

Проверяет эффективное подключение куратора. Возвращает `200` с `{ ok: true, latency_ms: number }` либо `{ ok: false, error: string }`. Таймаут — около 20 секунд; ключи API редактируются в ошибках.

## Проверка состояния и поиск

### `GET /health`

Параметры запроса и тело отсутствуют. Возвращает `200` со следующими данными:

- `status: string` — `"ok"`, если хранилище открыто.
- `checked_at: string` — метка времени проверки в формате UTC ISO-8601 (например, `2026-12-19T12:00:00.000000Z`).
- `project_root: string` — настроенный корень проекта.
- `db_path: string`, `evidence_db_path: string` — пути к хранилищам.
- `db_exists: boolean`, `evidence_db_exists: boolean` — признаки наличия файлов.
- `frontend_dist_exists: boolean` — доступен ли индекс панели управления.
- `workflow_roots: string[]`, `workflow_count: number` — настроенные корни сценариев и число обнаруженных сценариев.

Возвращает `503`, если legacy-хранилище отсутствует, не настроено или не открывается; `500` — при сбое рабочего процесса.

### `GET /search` — HTML-страница

Автономная HTML-страница поиска, а не маршрут API с JSON. Параметры и тело отсутствуют. Возвращает `200` с типом содержимого `text/html; charset=utf-8`.

### `GET /api/v1/search`

Параметры запроса:

- `q: string` — обязательный текст поиска после удаления пробелов по краям. Пустое или отсутствующее значение возвращает `400` с `{ "error": "empty query" }`.
- `limit: integer` — необязательный параметр, по умолчанию `20`; ограничивается диапазоном `1..=search::MAX_LIMIT`.

Тело запроса отсутствует. Возвращает `200` с `{ results: SearchResult[], count: number, query: string }`. Каждый `SearchResult` содержит `skill_id: string`, `name: string`, `description: string`, `score: number` (округляется до трёх знаков после запятой), `category: string`, а также nullable `trust_state`, `trust_successes`, `trust_failures`. Поля trust информационные и не влияют на ранжирование. Возвращает `503` при сбое доступа к индексу или поиска и `500` при сбое рабочего процесса.

## Обзор и навыки

### `GET /overview`

Параметры и тело отсутствуют. Возвращает `200` с `OverviewResponse`:

- `health: object` — `status: string`, `checked_at: string`, `db_path: string`, `evidence_db_path: string`, `workflow_count: number`, `frontend_dist_exists: boolean`.
- `pipeline: PipelineStage[]` — каждый элемент содержит строки `id`, `title` и `description`.
- `skills: object` — `summary: SkillStats`, `average_score: number`, `top: Skill[]`, `recent: Skill[]`.
- `workflows: object` — `total: number`, `average_success_rate: number`, `measured_count: number`, `average_step_success_rate: number|null` (среднее `step_statistics.success_rate` по измеренным запускам в шкале `0..1`; `null`, когда `measured_count` равен `0`), `recent: WorkflowSummary[]`.

Возвращает `503`, если не удаётся прочитать legacy-хранилище; `500` — при сбое рабочего процесса или сериализации.

### `GET /skills`

Параметры запроса:

- `active_only: boolean` — по умолчанию `true`. Значения `0`, `false`, `no` и `off` (без учёта регистра) означают false; любое другое переданное значение означает true.
- `limit: integer` — по умолчанию `100`, ограничивается диапазоном `1..=500`.
- `sort: string` — по умолчанию `score`; значение `updated` сортирует по времени последнего обновления по убыванию, `name` — по имени по возрастанию, остальные значения используют сортировку по оценке.
- `query: string` — по умолчанию пустая строка; значение обрезается по краям и сопоставляется без учёта регистра с именем навыка, ID, описанием или тегами.

Тело отсутствует. Возвращает `200` с `{ items: Skill[], count: number, active_only: boolean }`. Поля `Skill`:

- `skill_id`, `name`, `description`, `path`, `skill_dir: string`;
- `is_active`, `enabled: boolean`; `trust_state`, `category`, `visibility`, `creator_id: string`;
- `tags: string[]`;
- `lineage: SkillLineageMeta` с полями `origin: string`, `revision_id: string`, `generation: number`, `parent_revision_ids: string[]`, `source_task_id: string|null`, `change_summary: string`, `content_hash: string`, `content_diff: string`, `content_snapshot: Record<string,string>`, `evolution_action_id: string|null`, `provenance_refs: string[]`, `revision_metadata: object`, `created_at: string`, `created_by: string`;
- `origin: string`, `generation: number`, `parent_skill_ids: string[]`;
- `tool_dependencies`, `critical_tools: string[]`;
- `total_selections`, `total_invocations`, `total_applied`, `total_completions`, `total_fallbacks`, `trust_successes`, `trust_failures: number`;
- `first_seen`, `last_updated: string`;
- `applied_rate`, `completion_rate`, `effective_rate`, `fallback_rate`, `score: number`;
- `latest_evolution_action_id: string|null`, `evolution_provenance_refs: string[]`.

Возвращает `503` при сбое хранилища; `500` при сбое рабочего процесса или сериализации JSON.

### `GET /skills/classes`

Параметры запроса:

- `query: string` — по умолчанию пустая строка; значение обрезается по краям и сопоставляется без учёта регистра с именем навыка, ID, описанием или тегами. Класс подходит, если совпадает хотя бы одна его версия; метрики при этом считаются по всем версиям класса.
- `sort: string` — по умолчанию `score`; `score` сортирует по `best_score` по убыванию, затем по `total_selections` по убыванию, затем по имени представителя в нижнем регистре по возрастанию; `updated` — по `latest_updated` по убыванию; `name` — по имени представителя в нижнем регистре по возрастанию.
- `limit: integer` — по умолчанию `50`, ограничивается диапазоном `1..=200`. Нечисловые значения возвращают `400`.
- `offset: integer` — по умолчанию `0`, отрицательные значения приводятся к `0`. Нечисловые значения возвращают `400`.

Классы — неориентированные связные компоненты `skill_lineage_parents` по всем строкам `skill_records`; рёбра на отсутствующие skill ID игнорируются. Тело отсутствует. Возвращает `200` с `{ items: SkillClass[], count: number, total: number, limit: number, offset: number }`; `count` — число элементов страницы, `total` — число классов, подходящих под `query`, до пагинации. Каждый `SkillClass` содержит:

- `class_id: string` — `skill_id` представителя;
- `representative: Skill` — полный объект `Skill` представителя, выбранного так: активные раньше неактивных, затем большее `generation`, больший `score`, более поздний `last_updated`;
- `version_count: number`, `active_count: number` — общее число версий и число активных версий класса;
- `best_score: number`, `average_score: number` — максимум и среднее `score` по всем версиям;
- `latest_updated: string` — максимальный `last_updated` по всем версиям;
- `origins: string[]` — отсортированные уникальные значения `lineage_origin`;
- `tags: string[]` — отсортированные уникальные теги всех версий;
- `total_selections: number` — сумма по всем версиям;
- `trust_uniform: boolean` — все ли версии имеют `trust_state` представителя.

Нечисловые `limit` или `offset` возвращают `400`; сбой хранилища — `503`; сбой рабочего процесса или сериализации JSON — `500`.

### `GET /skills/stats`

Параметры и тело отсутствуют. Возвращает `200` с `SkillStats`:

- `total_skills`, `total_skills_all`, `total_analyses`, `evolution_candidates`, `total_selections`, `total_uses`, `total_applied`, `total_completions`, `total_fallbacks: number`;
- `total_classes: number` — число классов навыков по той же логике, что и `/skills/classes`; `scored_skills: number` — число записей навыков с использованием больше нуля (`MAX(total_selections, invoked events) > 0`);
- `by_category`, `by_origin`, `by_trust_state: Record<string,number>`;
- `total_listed_events`, `total_discovered_events`, `total_invoked_events`, `total_applied_events`, `total_completed_events`, `total_fallback_events: number`;
- `average_score: number`, `skills_with_activity: number`, `skills_with_recent_analysis: number`;
- `top_by_effective_rate: Skill[]` (не более пяти элементов).

Возвращает `503` при сбое хранилища; `500` при сбое рабочего процесса.

### `GET /skills/{skill_id}`

Параметр пути `skill_id: string` задаёт навык. Параметры запроса и тело отсутствуют. Возвращает `200` со всеми перечисленными выше полями `Skill`, а также:

- `recent_analyses: ExecutionAnalysis[]` — не более десяти записей. Каждая содержит `task_id`, `timestamp`, `execution_note`, `analyzed_by`, `analyzed_at: string`; `task_completed: boolean`; `tool_issues: string[]`; `skill_judgments: {skill_id: string, skill_applied: boolean, note: string}[]`; `skill_phase_failed_skill_ids: string[]`; `evolution_suggestions: object[]`.
- `source: SkillSource` — `exists: boolean`, `path: string`, `content: string|null`.

Если ID не существует, возвращает `404` с сообщением об ошибке неизвестного навыка; `503` — при сбое хранилища; `500` — при сбое рабочего процесса.

### `GET /skills/{skill_id}/source`

Параметр пути `skill_id: string`. Параметры запроса и тело отсутствуют. Возвращает `200` с `SkillSource`: `exists: boolean`, `path: string`, `content: string|null`. Если исходный файл отсутствует или не читается, возвращаются `exists: false` и `content: null`; если навык неизвестен — `404`. При сбое хранилища возвращается `503`, при сбое рабочего процесса — `500`.

### `GET /skills/{skill_id}/lineage`

Параметр пути `skill_id: string`. Параметры запроса и тело отсутствуют. Возвращает `200` с `{ skill_id: string, nodes: SkillLineageNode[], edges: SkillLineageEdge[], total_nodes: number }`. Каждый узел содержит `skill_id`, `name`, `description`, `origin`, `created_at`, `visibility`, `trust_state: string`; `generation`, `trust_successes`, `trust_failures`, `total_selections: number`; `is_active`, `enabled: boolean`; `tags: string[]`; `score`, `effective_rate: number`. Каждое ребро содержит `source: string`, `target: string`. Набор узлов включает родительские и дочерние навыки данного навыка. Неизвестный ID возвращает `404`; сбой хранилища — `503`; сбой рабочего процесса — `500`.

## Записи эволюции

Маршруты эволюции, основанные на доказательствах, читают хранилище доказательств. В ответах со списками используется `{ items: T[], count: number }`, если в описании маршрута не указаны дополнительные поля. Если файл базы данных доказательств отсутствует, маршруты списков возвращают пустой список, а маршруты подробных сведений — `404`.

### `GET /evolution/jobs`

Параметры запроса: `status: string` по умолчанию пуст; пустое значение или `all` отключает фильтрацию; `limit: integer` по умолчанию `100`, ограничивается диапазоном `1..=500`. Тело отсутствует. Возвращает `200` с `{items: EvolutionJob[], count: number}`. Каждая задача содержит `job_id`, `trigger_type`, `status`, `reason`, `evidence_profile`, `subprofile`, `idempotency_key`, `created_at: string`; `reason_tags: string[]`; `scope: object`; `manifest_watermark`, `attempts: number`; `locked_at`, `completed_at`, `result_ref`, `error`, `updated_at: string|null`; `profile_fallback: boolean`; а также `packet_ids`, `decision_ids`, `admission_ids`, `candidate_ids`, `validation_ids`, `action_ids: string[]`. Возвращает `503`, если legacy-хранилище недоступно или не удаётся выполнить запрос к хранилищу доказательств; `500` при сбое рабочего процесса.

### `GET /evolution/jobs/{job_id}`

Параметр пути `job_id: string`. Параметры запроса и тело отсутствуют. Возвращает `200` с одной `EvolutionJob`, описанной выше. Неизвестный ID возвращает `404`; сбой хранилища или запроса — `503`; сбой рабочего процесса — `500`.

### `GET /evolution/packets/{packet_id}`

Параметр пути `packet_id: string`. Параметры запроса и тело отсутствуют. Возвращает `200` с объектом пакета, разобранным из сохранённого JSON; маршрут сохраняет поля объекта пакета. Неизвестные данные пакета, некорректные данные или данные, не являющиеся объектом, возвращают `404`. Сбой хранилища или запроса возвращает `503`; сбой рабочего процесса — `500`.

### `GET /evolution/decisions/{decision_id}`

Параметр пути `decision_id: string`. Параметры запроса и тело отсутствуют. Возвращает `200` с объектом, содержащим `decision_id`, `trigger_job_id`, `packet_id`, `proposed_action`, `candidate_policy`, `reason_summary`, `analyzed_by`, `created_at: string`; `target_skill_ids`, `reason_tags`, `risks`, `candidate_ids`, `action_ids: string[]`; `confidence: number`; `source_analysis_id: number|null`; `noop_reason: string|null`; `evidence_claims: {claim: string, refs: string[], confidence: string}[]`; и `admission: Admission|null`. `Admission` содержит `admission_id`, `decision_id`, `packet_id`, `outcome`, `reviewed_by`, `created_at: string`; `hard_failures`, `warnings`, `required_refs_checked: string[]`. Неизвестный ID возвращает `404`; сбой хранилища или запроса — `503`; сбой рабочего процесса — `500`.

### `GET /evolution/candidates`

Параметры запроса: `status: string` по умолчанию `pending`; пустое значение или `all` отключает фильтрацию; `limit: integer` по умолчанию `100`, ограничивается диапазоном `1..=500`. Тело отсутствует. Возвращает `200` с `{items: EvolutionCandidate[], count: number, status: string}`; поле `status` повторяет переданное или заданное по умолчанию значение. Каждый кандидат содержит `candidate_id`, `proposed_action`, `status`, `admission_id`, `decision_id`, `recurrence`, `merge_key`, `created_at`, `updated_at: string`; `source_task_ids`, `target_skill_ids`, `evidence_refs`, `similar_skill_ids`, `needed_evidence: string[]`; `decision_snapshot: object`; `recurrence_count: number`; `promoted_action_id`, `rejection_reason`, `blocked_reason: string|null`; `last_recheck_result: object|null`. Возвращает `503`, если недоступно legacy-хранилище или хранилище доказательств либо произошёл сбой запроса; `500` при сбое рабочего процесса.

### `GET /evolution/candidates/{candidate_id}`

Параметр пути `candidate_id: string`. Параметры запроса и тело отсутствуют. Возвращает `200` с одним `EvolutionCandidate`, описанным выше. Неизвестный ID возвращает `404`; сбой хранилища или запроса — `503`; сбой рабочего процесса — `500`.

### `POST /evolution/candidates/{candidate_id}/reject`

Параметр пути `candidate_id: string`. Необязательное тело JSON `{ "reason": string }`; если причина отсутствует, пуста или имеет тип, отличный от строки, используется значение `"manual reject"`. Сервис задаёт статус `rejected`, обновляет `updated_at` и очищает `promoted_action_id`, `blocked_reason` и `needed_evidence`. Возвращает `200` с обновлённым `EvolutionCandidate`. Неизвестный кандидат или отсутствующее хранилище доказательств возвращают `404`; сбой базы данных — `503`; сбой рабочего процесса — `500`.

### `GET /evolution/review-items`

Параметр запроса: `limit: integer`, по умолчанию `100`, ограничивается диапазоном `1..=500`. Тело отсутствует. Возвращает `200` с `{items: EvolutionReviewItem[], count: number}`. Каждый элемент содержит `item_id`, `item_type` (`candidate`, `admission` или `validation`), `status`, `title`, `summary`, `created_at`, `updated_at: string`; `action_kind: "inspect"`; `approval_available: boolean`; и необязательные `candidate_id`, `decision_id`, `admission_id`, `packet_id`, `validation_id`, `blocking_stage`, `review_note: string`. Сбой хранилища или запроса возвращает `503`; сбой рабочего процесса — `500`.

### `GET /evolution/actions/{action_id}`

Параметр пути `action_id: string`. Параметры запроса и тело отсутствуют. Возвращает `200` с объектом действия: `action_id`, `decision_id`, `trigger_job_id`, `authoring_id`, `validation_id`, `action_type`, `commit_status`, `staging_dir`, `active_target_dir`, `created_at: string`; `skill_id`, `backup_dir`, `failure_reason`, `committed_at: string|null`; `parent_skill_ids`, `changed_files`, `evidence_refs: string[]`; `validation: object|null`; `decision: object|null`; `failures: object[]`. Каждая ошибка также содержит сохранённые поля `failure_id`, `action_id`, `phase`, `status`, `error`, `created_at` и `details: object`. Неизвестный ID возвращает `404`; сбой хранилища или запроса — `503`; сбой рабочего процесса — `500`.

## Сигналы качества

### `GET /quality-signals`

Параметры запроса: `subject_type: string`, `subject_id: string` и `actionability: string` по умолчанию пусты; пустое значение или `all` отключает соответствующий фильтр. `not_triggerable: boolean` по умолчанию равен false (значения `0`, `false`, `no` и `off` означают false; любое другое переданное значение означает true). `limit: integer` по умолчанию `100`, ограничивается диапазоном `1..=500`. Тело отсутствует. Возвращает `200` с `{items: QualitySignalAuditRow[], count: number}`. Каждый элемент содержит `signal_ref`, `signal_type`, `subject_type`, `subject_id`, `tool_key`, `skill_id`, `actionability`, `evidence_status`, `merge_key`, `job_id`, `job_status`, `admission_status`, `not_triggerable_reason: string`; `raw_backref_count: number`; `admission_hard_failures`, `admission_warnings: string[]`. Если индекс сигналов отсутствует, возвращается пустой список. Сбой хранилища или запроса возвращает `503`; сбой рабочего процесса — `500`.

### `GET /quality-signals/jobs`

Параметр запроса `limit: integer` по умолчанию `100`, ограничивается диапазоном `1..=500`. Тело отсутствует. Возвращает `200` с `{items: QualitySignalAuditRow[], count: number}`. Поля совпадают с `/quality-signals`. Список получает записи сигналов из задач сигналов качества; при отсутствии данных индекса сигналы могут содержать пустые метаданные и нулевое число исходных обратных ссылок. Сбой хранилища или запроса возвращает `503`; сбой рабочего процесса — `500`.

## Ссылки на доказательства

### `GET /evidence/refs/{ref_id}`

Параметр пути `ref_id: string`. Параметр запроса `include_preview: boolean` по умолчанию равен true; варианты false — `0`, `false`, `no` и `off` (без учёта регистра). Тело отсутствует. Возвращает `200` с объектом ссылки на доказательство:

- `ref_id`, `ref_type`, `producer`, `created_at`, `reliability`, `role`, `preview: string`;
- `uri`, `session_id`, `task_id`, `parent_task_id`, `turn_id`, `agent_id`, `hash: string|null`;
- `metadata: object`, `raw_backrefs: string[]`, `contains_secret: boolean`;
- `first_seen_watermark`, `last_seen_watermark: number|null`.

Ответ скрывает текст, похожий на секрет, и ключи метаданных. Поле `preview` очищается, если `include_preview=false` или запись помечена как содержащая секретные данные. Неизвестный ID возвращает `404`; сбой хранилища или запроса — `503`; сбой рабочего процесса — `500`.

### `GET /evidence/refs/{ref_id}/preview`

Параметр пути `ref_id: string`. Параметр запроса `max_chars: integer` по умолчанию `2000`, ограничивается диапазоном `0..=8000`. Тело отсутствует. Возвращает `200` с `{ref: EvidenceRef, ref_id: string, source: string, content: string, max_chars: number, original_length: number, truncated: boolean}`. `source` принимает значение `preview` или `file`; в этом ответе `ref.preview` пуст. Текст очищается перед усечением. Неизвестная ссылка возвращает `404`; ссылки, помеченные как содержащие секретные данные, файлы за пределами разрешённых корневых каталогов или доступные для чтения файлы с секретами возвращают `403`. Отсутствующий путь или путь, не являющийся файлом, возвращает `404`. Сбой хранилища или запроса возвращает `503`; сбой рабочего процесса — `500`.

## Сценарии

### `GET /workflows`

Параметры запроса и тело отсутствуют. Возвращает `200` с `{items: WorkflowSummary[], count: number}`. Каждая сводка содержит:

- `id`, `path`, `task_id`, `task_name`, `instruction`, `status: string`;
- `recorded_status: string|null` — сырой `metadata.execution_outcome.status` (`null`, если outcome не записан);
- `statistics_measured: boolean` — true, только когда пошаговая статистика измерена по траектории;
- `step_statistics: {available: boolean, total_steps: number, success_count: number, success_rate: number|null}` — измеренная пошаговая статистика; при `available=false` счётчики равны `0`, а `success_rate` равен `null`. `success_rate` в шкале `0..1`, как `WorkflowSummary.success_rate`. Поля верхнего уровня `status`, `total_steps`, `success_count` и `success_rate` оставлены для совместимости;
- `log_root`, `log_root_label`, `log_folder`, `log_folder_label`, `log_relative_path`, `recording_task_id`, `benchmark_task_id`, `benchmark_task_run_id`, `benchmark_run_name`, `instruction_source: string|null`;
- `iterations`, `execution_time`, `total_steps`, `success_count`, `success_rate`, `agent_action_count`, `screenshot_count: number`;
- `start_time`, `end_time`, `video_url: string|null`;
- `backend_counts`, `tool_counts: Record<string,number>`;
- `has_video: boolean`, `selected_skills: string[]`.

Возвращает `503`, если legacy-хранилище недоступно; `500` при сбое рабочего процесса.

### `GET /workflows/{workflow_id}`

Параметр пути `workflow_id: string`. Параметры запроса и тело отсутствуют. Возвращает `200` со всеми полями `WorkflowSummary`, а также:

- `metadata: object`;
- `statistics: {total_steps: number, success_count: number, success_rate: number, backends: Record<string,number>, tools: Record<string,number>}`;
- `trajectory: object[]`, `plans: object[]`, `decisions: string[]`, `agent_actions: object[]`;
- `agent_statistics: {total_actions: number, by_agent: Record<string,number>, by_type: Record<string,number>}`;
- `timeline: WorkflowTimelineEvent[]`; каждое событие содержит `timestamp`, `type` (`agent_action` или `tool_execution`), `label: string`, `details: object` и необязательные `step: number`, `agent_name`, `agent_type`, `backend`, `status: string`;
- `trace: WorkflowTrace`; `summary` содержит `total_events: number`, `harness_counts: Record<string,number>`, `agents`, `tools: string[]`, `iterations: number[]`, `has_conversation_log`, `has_agent_actions`, `has_tool_trajectory: boolean`, `source_files: Record<string,string>`, `workflow_id: string`. Поле `events` содержит `WorkflowTraceEvent[]`; каждое событие имеет `event_id`, `sequence: number`, `timestamp`, `harness`, `source`, `title`, `summary`, `decision`, `impact: string`; `iteration: number|null`, `status`, `agent_name`, `tool_name`, `backend: string|null`; `based_on: string[]`, `inputs`, `outputs: WorkflowTraceDatum[]`, `metadata`, `raw: object`. Каждый элемент данных содержит `label`, `kind`, `preview: string`, `value: unknown`.
- `artifacts: {init_screenshot_url: string|null, screenshots: {name: string, path: string, url: string}[], video_url: string|null}`.

Неизвестный сценарий возвращает `404`; сбой хранилища — `503`; сбой рабочего процесса — `500`.

### `GET /workflows/{workflow_id}/artifacts/{*artifact_path}`

Параметры пути: `workflow_id: string`, `artifact_path: string` (путь с подстановочным символом может содержать сегменты пути). Параметры запроса и тело отсутствуют. Возвращает `200` с байтами артефакта и типом содержимого, выбранным по расширению файла. Маршрут ограничивает разрешённые пути каталогом сценария. Неизвестный сценарий, отсутствующий файл, путь, не являющийся файлом, или путь за пределами каталога сценария возвращают `404`; сбой хранилища — `503`; при соответствующих условиях сбой рабочего процесса, чтения или ответа возвращает `500`.

## Зарегистрированные маршруты API, которые не использует клиент панели управления

Клиент API панели управления не вызывает `GET /skills/{skill_id}/source`, `GET /quality-signals/jobs`, `GET /evolution/packets/{packet_id}` или `GET /evolution/decisions/{decision_id}`. Эти маршруты зарегистрированы и доступны аутентифицированным клиентам. Автономная HTML-страница `/search` не связана с `/api/v1/search`.
