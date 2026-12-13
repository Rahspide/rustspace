[English](../MCP_TOOLS.md) | [简体中文](../zh/MCP_TOOLS.md) | Русский

# Инструменты MCP

RustSpace предоставляет Model Context Protocol через Streamable HTTP по адресу `/mcp`. Адрес прослушивания по умолчанию — `127.0.0.1:8081`; настройте его параметром `RUSTSPACE_MCP_ADDR`. Необязательный параметр `RUSTSPACE_MCP_INTERNAL_ADDR` запускает второй обработчик с теми же маршрутами MCP и списком разрешённых хостов, но без проверки bearer-токена. Внешний обработчик требует `Authorization: Bearer <token>`, если задан `RUSTSPACE_MCP_TOKEN`. Пустой токен не позволяет запустить сервер; если параметр не задан, проверка подлинности отключена. `GET /healthz` возвращает `{"status":"ok"}`.

По умолчанию сервер разрешает хосты `localhost`, `127.0.0.1` и `::1`. `RUSTSPACE_MCP_ALLOWED_HOSTS` добавляет список хостов через запятую. Укажите в URL клиента путь `/mcp`. Храните bearer-токен в хранилище секретов клиента или в конфигурации, получающей значения из окружения.

## Подключение клиента

### OpenCode

Добавьте удалённый сервер MCP в конфигурацию OpenCode. Передавайте заголовок только если обработчик требует проверку подлинности:

```json
{
  "mcp": {
    "rustspace": {
      "type": "remote",
      "url": "http://127.0.0.1:8081/mcp",
      "headers": { "Authorization": "Bearer YOUR_TOKEN" }
    }
  }
}
```

Если проверка подлинности отключена, опустите `headers`. В примере указан стандартный адрес loopback; используйте адрес, доступный процессу OpenCode.

### Claude Code

Зарегистрируйте конечную точку HTTP:

```sh
claude mcp add --transport http rustspace http://127.0.0.1:8081/mcp
```

Если проверка подлинности включена, настройте заголовок bearer средствами заголовков или секретов, поддерживаемыми вашей версией Claude Code. Не помещайте настоящий токен в общие файлы.

### Универсальные клиенты MCP

Выберите Streamable HTTP, инициализируйте сеанс MCP, затем вызовите `tools/list` и `tools/call`. Передавайте аргументы инструмента как объект JSON и добавляйте заголовок Authorization с bearer-токеном, если он требуется. Результаты вызова инструмента содержат один текстовый блок с сериализованным JSON. На уровне протокола вызов считается успешным, даже если JSON содержит ошибку приложения; проверяйте поля `error` или `status`.

## Соглашения о результатах

Каждый вызов возвращает один текстовый блок MCP с JSON, сериализованным в текст, и значением `isError` равным false. Большинство сбоев представлены данными JSON, а не ошибками протокола MCP. Опубликованные схемы выходных данных семи инструментов совместимости оборачивают текст полезной нагрузки в обязательную строку `result`. `get_skill`, `list_skills` и `report_task_result` — инструменты RustSpace; их сериализованные данные также приходят в текстовом блоке.

Схемы ниже различают обязательные и необязательные аргументы. Значение по умолчанию `null` означает, что аргумент можно опустить и реализация сочтёт его отсутствующим. Типы JSON: `string`, `integer`, `boolean` и массивы строк.

## Локальные инструменты

### `search_skills`

Ищет навыки в локальном индексе. Реализация использует гибридный поиск и возвращает лучшие результаты в порядке убывания оценки.

| Аргумент | Тип | Обязательный | По умолчанию | Описание |
|---|---|---:|---|---|
| `query` | string | Да | — | Текст поиска. |
| `limit` | integer | Нет | `20` | Максимальное число результатов; не более 100. |

Поля ответа:

| Поле | Тип | Значение |
|---|---|---|
| `results` | array | Результаты поиска. |
| `results[].skill_id` | string | Идентификатор навыка в индексе. |
| `results[].name` | string | Название навыка. |
| `results[].description` | string | Описание навыка. |
| `results[].source` | string | Метка источника, сейчас `openspace-local`. |
| `results[].score` | number | Оценка результата поиска. |
| `count` | integer | Число возвращённых результатов. |
| `source` | string | Источник ответа, сейчас `local`. |

Пример запроса:

```json
{"query":"write a unit test","limit":5}
```

Пример текста ответа:

```json
{"results":[{"skill_id":"testing","name":"testing","description":"Testing procedures","source":"openspace-local","score":0.72}],"count":1,"source":"local"}
```

Оценки и результаты зависят от текущего индекса и служб поиска. При ошибке поиска возвращается `{"error":"..."}`. По умолчанию запрошенное ограничение равно 20 и не может превышать `MAX_LIMIT` (100).

### `get_skill`

Читает навык из индекса по имени без отдельного обращения к файловой системе. Сначала выполняется точное совпадение имени, затем — поиск без учёта регистра. Тело содержит не более 20 000 символов Unicode.

| Аргумент | Тип | Обязательный | По умолчанию | Описание |
|---|---|---:|---|---|
| `name` | string | Да | — | Название навыка, например полученное при поиске или просмотре списка. |

Поля ответа:

| Поле | Тип | Значение |
|---|---|---|
| `skill_id` | string | Идентификатор в индексе. |
| `name` | string | Найденное название навыка. |
| `description` | string | Описание из индекса. |
| `path` | string | Путь к файлу навыка из индекса. |
| `category` | string | Категория из индекса. |
| `body` | string | Тело из индекса, обрезанное после 20 000 символов. |

Пример запроса:

```json
{"name":"testing"}
```

Пример текста ответа:

```json
{"skill_id":"testing","name":"testing","description":"Testing procedures","path":"/skills/testing/SKILL.md","category":"workflow","body":"# Testing\n..."}
```

Если имя не указано, возвращается `{"error":"name is required"}`. Если имени нет в индексе, возвращается `{"error":"skill not found: <name>"}`. Путь — это метаданные; инструмент возвращает тело навыка из индекса, а не читает путь, переданный вызывающей стороной.

### `list_skills`

Выводит навыки из индекса в алфавитном порядке по имени. По умолчанию запрос включает только строки, у которых флаги `is_active` и `enabled` равны true.

| Аргумент | Тип | Обязательный | По умолчанию | Описание |
|---|---|---:|---|---|
| `category` | string | Нет | `null` | Оставить только точное совпадение категории. |
| `limit` | integer | Нет | `100` | Максимальное число строк на странице. |
| `offset` | integer | Нет | `0` | Число совпадающих строк, которые нужно пропустить. |
| `include_inactive` | boolean | Нет | `false` | Если true, включить неактивные или отключённые строки. |

Поля ответа:

| Поле | Тип | Значение |
|---|---|---|
| `items` | array | Строки на этой странице. |
| `items[].name` | string | Название навыка. |
| `items[].description` | string | Описание навыка. |
| `items[].category` | string | Категория. |
| `items[].is_active` | boolean | Флаг активности из индекса. |
| `count` | integer | Число строк на этой странице. |
| `total` | integer | Число строк, соответствующих фильтрам, до разбиения на страницы. |

Пример запроса:

```json
{"category":"workflow","limit":20,"offset":0,"include_inactive":false}
```

Пример текста ответа:

```json
{"items":[{"name":"testing","description":"Testing procedures","category":"workflow","is_active":true}],"count":1,"total":1}
```

`include_inactive` включает строки, у которых `is_active=0` или `enabled=0`. Большие беззнаковые значения limit и offset перед запросом ограничиваются максимальным знаковым 64-битным значением SQLite.

### `execute_task`

Выбирает локальный навык для задачи и возвращает вызывающей стороне инструкции навыка. Выполнение делегируется: собственный сеанс вызывающей стороны следует возвращённым инструкциям. Инструмент не запускает отдельный цикл агента.

| Аргумент | Тип | Обязательный | По умолчанию | Описание |
|---|---|---:|---|---|
| `task` | string | Да | — | Описание задачи. Не должно быть пустым. |
| `skill_name` | string | Нет | — | Выбрать этот навык напрямую: сначала точное имя, затем поиск без учёта регистра. |

Ответ при выбранном навыке:

| Поле | Тип | Значение |
|---|---|---|
| `status` | string | `success`. |
| `mode` | string | `delegated`. |
| `skill` | object | Метаданные выбранного навыка: `skill_id`, `name`, `description`, `path`, `category`. |
| `response` | string | Тело навыка и инструкции для выполнения задачи вызывающей стороной. |
| `skills_used` | array of strings | Названия выбранных навыков. |
| `evolved_skills` | array | В этой реализации пусто. |
| `upload_ready` | boolean | В этой реализации `false`. |
| `next` | string | Указание выполнить навык в сеансе вызывающей стороны. |
| `task_id` | string | Идентификатор для передачи в `report_task_result`. |

Пример запроса:

```json
{"task":"Add validation to the CSV import","skill_name":"csv"}
```

Пример текста ответа:

```json
{"status":"success","mode":"delegated","skill":{"skill_id":"csv","name":"csv","description":"CSV handling","path":"/skills/csv/SKILL.md","category":"workflow"},"response":"# Skill: csv\n...\n## Now do this\n...","skills_used":["csv"],"evolved_skills":[],"upload_ready":false,"next":"run the skill in the caller's session","task_id":"task_0123456789abcdef01234567"}
```

Исходный `execute_task` OpenSpace также принимал аргументы `workspace_dir`, `max_iterations`, `skill_dirs` и `search_scope`; RustSpace их не принимает и не использует. Если `skill_name` не задан, реализация ищет навык по задаче и выбирает лучший результат, только если его оценка не ниже 0.35. Иначе возвращаются `status: "no_match"`, до трёх названий кандидатов с описаниями и подсказка. Если `skill_name` задан, реализация напрямую выбирает указанный навык: сначала ищет точное имя, затем — без учёта регистра. Поле `response` содержит не более 20 000 символов тела. Реализация по возможности записывает данные о вызове.

### `fix_skill`

Просит настроенную модель переписать файл `SKILL.md` одного навыка в заданном направлении. Проверенный вариант сохраняется в резервной копии и записывается атомарно; отклонённый вариант не заменяет файл.

| Аргумент | Тип | Обязательный | По умолчанию | Описание |
|---|---|---:|---|---|
| `skill_dir` | string | Да в опубликованной схеме | — | Каталог навыка. Реализация также принимает альтернативный аргумент `skill_name`. |
| `direction` | string | Да | — | Запрошенное изменение. Не должно быть пустым. |
| `skill_name` | string | Нет, расширение реализации | — | Найти навык через индекс, если `skill_dir` не задан. |

Ответ после записи:

| Поле | Тип | Значение |
|---|---|---|
| `status` | string | `fixed`. |
| `skill` | object | Метаданные навыка: `skill_id`, `name`, `description`, `path`, `category`. |
| `changed_files` | array of strings | Содержит `SKILL.md`. |
| `backup` | string | Путь к резервной копии до исправления. |
| `summary` | string | Изменение числа символов и запрошенное направление. |
| `task_id` | string | Идентификатор для `report_task_result`. |

Отклонённый вывод модели возвращает `{"status":"rejected","reason":"...","task_id":"..."}`. Для остальных сбоев возвращаются `status: "error"` и поле `error`.

Пример запроса:

```json
{"skill_dir":"/skills/testing","direction":"Clarify when to use table-driven tests"}
```

Пример текста ответа:

```json
{"status":"fixed","skill":{"skill_id":"testing","name":"testing","description":"Testing procedures","path":"/skills/testing/SKILL.md","category":"workflow"},"changed_files":["SKILL.md"],"backup":"/skills/testing/SKILL.md.bak-pre-fix-20261206T074530Z","summary":"rewrote SKILL.md (400 -> 430 chars) per: Clarify when to use table-driven tests","task_id":"task_0123456789abcdef01234567"}
```

Целевой каталог должен находиться внутри настроенного корня навыков и содержать `SKILL.md`. URL настроенной LLM не должен быть пустым. Валидатор отклоняет пустой вывод, файл целиком в блоке кода, некорректный или отсутствующий frontmatter, пустое тело, удалённые или изменённые по типу исходные ключи frontmatter, а также варианты короче половины или длиннее удвоенного числа символов исходного текста. Инструмент по возможности записывает сведения о сбое. Тайм-аут обращения к модели — 120 секунд.

### `report_task_result`

Записывает сигнал о завершении вызывающей стороны для `task_id`, полученного от `execute_task` или `fix_skill`. Инструмент сохраняет строку анализа и пытается выполнить один анализ моделью; строка остаётся, если анализ или разбор завершается ошибкой.

| Аргумент | Тип | Обязательный | По умолчанию | Описание |
|---|---|---:|---|---|
| `task_id` | string | Да | — | Непустой идентификатор задачи, возвращённый инструментом задачи. |
| `status` | string, `success` или `failed` | Да | — | Успешно ли выполнена задача. |
| `summary` | string | Нет | `""` | Краткое описание результата. |
| `details` | string | Нет | `null` | Дополнительный контекст, если нужен. |

Поля ответа для записанного отчёта:

| Поле | Тип | Значение |
|---|---|---|
| `status` | string | `recorded`. |
| `task_id` | string | Записанный идентификатор. |
| `analyzed` | boolean | Завершился ли анализ моделью. |
| `reason` | string, необязательный | Причина сбоя анализа; отсутствует, если причины нет. |

Пример запроса:

```json
{"task_id":"task_0123456789abcdef01234567","status":"success","summary":"Added the validation and tests."}
```

Пример текста ответа:

```json
{"status":"recorded","task_id":"task_0123456789abcdef01234567","analyzed":true}
```

`task_id` обрезается по краям и должен быть непустым. Любое значение `status`, кроме `success` и `failed`, приводит к ошибке. Для неизвестной задачи возвращается `{"error":"unknown task_id: ...","status":"error"}`. Анализ ограничен 60 секундами. Если анализ обнаруживает предложения, приём в эволюцию запускается в режиме best-effort; сбой приёма не отменяет записанный отчёт.

## Инструменты облачной совместимости

Настройки облака задаются через `RUSTSPACE_CLOUD_URL`, `RUSTSPACE_CLOUD_API_KEY`, `RUSTSPACE_CLOUD_AGENT_NAME` и `RUSTSPACE_CLOUD_MODE`. `cloud_auth_flow` с действием `status` показывает режим и недостающие настройки. При режиме `off` или без ключа инструменты сообщают «облако не настроено»; при `live` и заданном ключе — «настроено, но клиент не входит в эту сборку». Клиент облака исходного проекта не перенесён, поэтому в этой сборке нет HTTPS-клиента. Сервис `open-space.cloud` работает. Остальные облачные операции не выполняют аутентификацию, просмотр, импорт или загрузку и не обращаются к облаку.

### `cloud_auth_flow`

| Аргумент | Тип | Обязательный | По умолчанию |
|---|---|---:|---|
| `action` | string | Да | — |
| `email` | string or null | Нет | `null` |
| `password` | string or null | Нет | `null` |
| `name` | string or null | Нет | `null` |
| `agent_name` | string | Нет | `rustspace-local-agent` |
| `agent_id` | string or null | Нет | `null` |
| `persist` | boolean | Нет | `true` |
| `credentials_path` | string or null | Нет | `null` |

Действие `status` показывает режим облака и недостающие настройки. Остальные допустимые действия: `bootstrap_agent_key`, `list_agents`, `login_user`, `register_user`, `rotate_agent_key`, `verify_agent_key`. При недопустимом действии возвращаются данные `status: "error"` со списком допустимых действий. Для допустимого действия также требуется непустой `email`; иначе возвращается `email is required`. При корректных аргументах возвращается в точности:

```json
{"error":"cloud auth is not configured: this build runs without the OpenSpace cloud backend","status":"error"}
```

Пример запроса:

```json
{"action":"list_agents","email":"user@example.invalid"}
```

Пример текста ответа:

```json
{"error":"cloud auth is not configured: this build runs without the OpenSpace cloud backend","status":"error"}
```

В этой сборке инструмент не использует пароль, имя, данные агента, параметр сохранения или путь к учётным данным для облачных операций.

### `cloud_browse_skills`

| Аргумент | Тип | Обязательный | По умолчанию |
|---|---|---:|---|
| `action` | string | Да | — |
| `query` | string or null | Нет | `null` |
| `search_id` | string or null | Нет | `null` |
| `package_ids` | array of strings or null | Нет | `null` |
| `package_id` | string or null | Нет | `null` |
| `cloud_skill_id` | string or null | Нет | `null` |
| `target_dir` | string or null | Нет | `null` |
| `local_category` | string or null | Нет | `null` |
| `local_category_path` | string or null | Нет | `null` |
| `limit` | integer | Нет | `8` |
| `audience` | string | Нет | `requester_visible` |
| `artifact_filter` | string | Нет | `downloadable_only` |
| `max_packages_per_pull` | integer | Нет | `40` |
| `max_skills_per_pull` | integer | Нет | `40` |

Допустимые действия: `local_placement`, `local_taxonomy`, `recall`, `pull_projection`, `search_skills`, `fetch_skill_detail`, `import_skill`, `import_package_bundle`. Для неизвестного действия возвращаются `status: "error"`, код `UNKNOWN_CLOUD_BROWSE_ACTION`, переданное действие, список допустимых действий и рекомендуемая последовательность. Рекомендуемая последовательность: `recall`, `pull_projection`, `search_skills`, `fetch_skill_detail`, `local_placement`, `import_skill`.

Для `local_taxonomy` и `local_placement`, если настроенное legacy-хранилище существует, возвращается `{"error":"local taxonomy is not ported: use the dashboard skills list in this build","status":"error"}`. Если хранилище отсутствует или не существует, возвращается `{"error":"unable to open database file","status":"error"}`. Для любого другого допустимого действия возвращается:

```json
{"error":"cloud browsing is not configured: this build runs without the OpenSpace cloud backend","status":"error"}
```

Пример запроса:

```json
{"action":"search_skills","query":"testing","limit":8}
```

Пример текста ответа:

```json
{"error":"cloud browsing is not configured: this build runs without the OpenSpace cloud backend","status":"error"}
```

### `upload_skill`

| Аргумент | Тип | Обязательный | По умолчанию |
|---|---|---:|---|
| `skill_dir` | string | Да | — |
| `visibility` | string | Нет | `private` |
| `cloud_package_path` | string or null | Нет | `null` |
| `cloud_package_id` | string or null | Нет | `null` |
| `cloud_parent_package_id` | string or null | Нет | `null` |
| `cloud_new_package_segment` | string or null | Нет | `null` |
| `cloud_sub_domain_package_id` | string or null | Нет | `null` |
| `cloud_package_query` | string or null | Нет | `null` |
| `cloud_package_path_prefix` | string or null | Нет | `null` |
| `cloud_package_limit` | integer | Нет | `12` |
| `origin` | string or null | Нет | `null` |
| `parent_local_skill_ids` | array of strings or null | Нет | `null` |
| `owner_agent_id` | string or null | Нет | `null` |
| `submitted_skill_id` | string or null | Нет | `null` |
| `content_diff` | string or null | Нет | `null` |

Инструмент проверяет, что `skill_dir` содержит файл `SKILL.md`, затем сообщает, что загрузка недоступна. Если `skill_dir` не указан, возвращается `{"error":"skill_dir is required"}`; если файл отсутствует — `{"error":"SKILL.md not found in <dir>"}`. Если файл есть, ответ выглядит так:

```json
{"error":"cloud upload is not configured: this build runs without the OpenSpace cloud backend"}
```

Пример запроса:

```json
{"skill_dir":"/skills/testing","visibility":"private"}
```

Пример текста ответа:

```json
{"error":"cloud upload is not configured: this build runs without the OpenSpace cloud backend"}
```

## Типичные сценарии

### Поиск навыка

Вызовите `search_skills` с запросом, описывающим задачу. Используйте `get_skill`, чтобы получить полные метаданные и тело перспективного результата из индекса; используйте `list_skills` для просмотра категорий или постраничного вывода.

```json
{"query":"validate imported CSV rows","limit":5}
```

### Выполнение задачи с навыком

Вызовите `execute_task` с конкретным описанием задачи. Следуйте возвращённому полю `response` в сеансе вызывающей стороны. Если автоматический подбор возвращает `no_match`, изучите `candidates`, уточните запрос или явно выберите навык аргументом `skill_name`, поддерживаемым реализацией.

```json
{"task":"Validate imported CSV rows and add tests"}
```

### Отчёт о результате

После выполнения задачи вызовите `report_task_result`, передав полученный `task_id`, значение `success` или `failed` и краткое фактическое резюме. Добавьте `details`, если дополнительный контекст поможет анализу.

```json
{"task_id":"task_0123456789abcdef01234567","status":"success","summary":"Added row validation and tests; test suite passed."}
```

### Предложение исправления навыка

Вызовите `fix_skill`, передав каталог навыка и конкретное направление изменения. Проверьте результат: `fixed` содержит путь к резервной копии; `rejected` объясняет, почему кандидат не прошёл проверку. Передайте результат задачи через `report_task_result`.

```json
{"skill_dir":"/skills/testing","direction":"Add explicit guidance for table-driven tests"}
```
