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

`task_id` обрезается по краям и должен быть непустым. Любое значение `status`, кроме `success` и `failed`, приводит к ошибке. Для неизвестной задачи возвращается `{"error":"unknown task_id: ...","status":"error"}`. Анализ ограничен 60 секундами. Если анализ обнаруживает предложения, приём в эволюцию запускается в режиме best-effort; сбой приёма не отменяет записанный отчёт. При `RUSTSPACE_CLOUD_TELEMETRY=on` и настроенном облаке отчёт также отправляет событие `task-reported`: `status`, `task_id`, `request_id`, `occurred_at` и `redaction_level: "redacted"` с `redaction_performed_by: "client"`. Сводка и подробности не отправляются. Ошибка отправки только записывается в debug-журнал и не меняет ответ; без флага или при `off` сеть не используется.

## Инструменты облачной совместимости

Настройки: `RUSTSPACE_CLOUD_URL` (адрес), `RUSTSPACE_CLOUD_API_KEY` (необязательно), `RUSTSPACE_CLOUD_AGENT_NAME`, `RUSTSPACE_CLOUD_MODE` и `RUSTSPACE_CLOUD_TELEMETRY` (по умолчанию `off`). Адрес не встроен и никакой сервис не подразумевается: сервер запускаете вы и имя даёте вы. Протокол совместим с OpenSpace cloud API — сервис исходного проекта здесь только источник протокола, и ничто в этой сборке на него не указывает. Перенесено двадцать действий: вызовы учётной записи и ключей агента (`register_user`, `login_user`, `bootstrap_agent_key`, `list_agents`, `create_agent`, `rotate_agent_key`, `auth_me`), проверка ключа, получение проекций и дерева пакетов (`recall`, `pull_projection`, `package_root`, `package_children`, `domain_index`, `subtree_for_upload`), поиск и детали навыка, импорт bundle, загрузка навыка и события телеметрии. Неперенесена только загрузка артефактов трасс (`POST /api/v2/telemetry/task-trace-artifacts`, multipart). `cloud_auth_flow` с действием `status` сообщает режим и недостающие настройки.

Автоматическая телеметрия включается только явно: если `RUSTSPACE_CLOUD_TELEMETRY` не задана или равна `off`, `report_task_result` и `evolve --apply` ничего не отправляют. Оригинальный клиент отправляет телеметрию самостоятельно и не имеет такого инструмента; `cloud_telemetry` — дополнительная возможность этой сборки. Тело автоматического события включает `status`, `task_id` при наличии, `request_id`, `occurred_at` и стандартные настройки редактирования; сводка, подробности и текст навыка не передаются. Ошибка отправки только попадает в debug-журнал и не меняет ответ инструмента.

`RUSTSPACE_CLOUD_URL` обязателен для любого вызова, а ключ — нет: собственный сервер может не требовать учётных данных. При режиме `off` или без адреса любое облачное действие останавливается на `cloud is not configured: set RUSTSPACE_CLOUD_URL and RUSTSPACE_CLOUD_MODE=live (see docs/CONFIGURATION.md); the API key is optional and the address is yours to choose` (перечисляются только отсутствующие настройки), и ни один запрос не покидает процесс.

Базовый адрес может быть `http://` или `https://`; клиент дописывает `/api/v2` для операций чтения и входа, а для вызовов агента — `/api/v1`. Для HTTPS клиент отправляет SNI по имени хоста (для IP-литерала SNI не отправляется), проверяет цепочку по корневым сертификатам Mozilla, вкомпилированным в бинарник (`webpki-roots`), и при неудачной проверке останавливается, называя причину сбоя TLS:

```json
{"status":"error","code":"CLOUD_UNAVAILABLE","message":"TLS refused by cloud.example:443: invalid peer certificate: UnknownIssuer","retryable":true}
```

Каждый вызов несёт `User-Agent: RustSpace-Client/0.1` и `Accept: application/json`; `X-API-Key: <RUSTSPACE_CLOUD_API_KEY>` отправляется только при заданном ключе, а без ключа запрос не несёт заголовка авторизации вовсе. Три конечные точки входа — исключение: они не отправляют никаких учётных данных, даже настроенный ключ. Вызовы агента используют `Authorization: Bearer <access_token>` из `login_user` или `X-API-Key: <api_key>` для `auth_me`. Тела JSON добавляют `Content-Type: application/json`. Ключ и пароль не попадают в журнал, не возвращаются и не отражаются в ответах: поля ответа, содержащие ключ или пароль, заменяются на `<redacted>` при успехе и ошибке. Наличие ключа сообщают только `api_key_configured` и `key_configured`. Вызовы JSON прерываются через 30 секунд.

Ошибка сервера сохраняет свою форму: `status: "error"`, `status_code` и те из полей, которые несут тело или заголовки, — `code` (`code`, `error_code`, `error`, `type`), `message` (`message` или `detail`), `retryable`, `field_errors`, `suggested_action`, `request_id` (`request_id`, `trace_id` или заголовок `X-Request-ID`). `retryable` по умолчанию `true` для 5xx. Локальный сбой (отказ в соединении, таймаут, не-JSON тело) сообщается кодом `CLOUD_UNAVAILABLE` или `CLOUD_NON_JSON_RESPONSE` с причиной в сообщении.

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

Допустимые действия: `status`, `verify_agent_key`, `bootstrap_agent_key`, `list_agents`, `login_user`, `register_user`, `rotate_agent_key`. Действие `status` сообщает режим, задан ли адрес и задан ли ключ, имя агента, недостающие для `live` настройки (сначала `RUSTSPACE_CLOUD_URL`, затем `RUSTSPACE_CLOUD_MODE=live`) и какие облачные действия перенесены в эту сборку.

#### Учётные записи и ключи агентов

Семь действий обращаются к API учётных записей, каждое выполняет один запрос. Первые три используют `/api/v2/auth/*` без учётных данных; остальные четыре — `/api/v1` с bearer-токеном пользователя из `login_user`. Добавлены два аргумента, отсутствующие в зафиксированной схеме: `access_token` (токен из ответа `login_user`) и `api_key` (ключ агента, только для `auth_me`).

| Действие | Запрос | Результат |
|---|---|---|
| `register_user` | `POST /api/v2/auth/users/register` с `{email,password}` | Созданная учётная запись; `name` принимается схемой, но не отправляется, как и в оригинале. |
| `login_user` | `POST /api/v2/auth/users/login` с `{email,password}` | Пара токенов и учётная запись; её `access_token` нужен для четырёх действий с агентами. |
| `bootstrap_agent_key` | `POST /api/v2/auth/agent-bootstrap` с `{email,password,agent_name}` | Владелец и новый агент с одноразовым `api_key`. |
| `list_agents` | `GET /api/v1/agents`, bearer | Список агентов владельца. |
| `create_agent` | `POST /api/v1/agents` с `{name}`, bearer | Новый агент и его одноразовый `api_key`. |
| `rotate_agent_key` | `POST /api/v1/agents/{agent_id}/rotate-key`, bearer | Новый одноразовый `api_key`; старый становится недействительным. |
| `auth_me` | `GET /api/v1/auth/me`, bearer или `X-API-Key` | Principal, которому принадлежит учётный токен. |

```json
{"action":"bootstrap_agent_key","email":"a@b.c","password":"correct horse","agent_name":"my-agent"}
```

`api_key` в ответах bootstrap, create и rotate — единственная копия: сервер показывает его один раз, а эта сборка ничего не сохраняет. Чтобы использовать ключ в облачных вызовах, самостоятельно задайте `RUSTSPACE_CLOUD_API_KEY`. Ответ bootstrap содержит владельца и агента вместе с ключом; `list_agents` никогда не возвращает ключи.

Проверка входных данных происходит до открытия соединения. `email` обрезается по краям и должен быть непустым; длина `password` должна составлять от 8 до 72 символов, значение отправляется без изменений; `agent_name` по умолчанию берётся из `RUSTSPACE_CLOUD_AGENT_NAME`, явное пустое значение отклоняется; `name`, `agent_id` и `access_token` должны быть непустыми. Отказ возвращает `{"status":"error","code":"CLOUD_INVALID_ARGUMENT","message":"...","retryable":false}`. `agent_id` кодируется как `urllib.parse.quote(value, safe="")`: например, `ag 1/2` приводит к `POST /api/v1/agents/ag%201%2F2/rotate-key`.

Ответы возвращаются без изменений, как пришли от сервера. Для ошибки сохраняется её формат, но пароль заменяется на `<redacted>`, поэтому сервер не сможет добавить его в историю даже при отражении в ответе:

```json
{"status":"error","status_code":401,"code":"BAD_CREDENTIALS","message":"wrong password for <redacted>","request_id":"r_1"}
```

Не перенесён окружающий процесс: регистрация или повторное использование учётной записи при занятом адресе, сохранение ключа в файл учётных данных (`persist`, `credentials_path`) и резервный вызов `rotate_agent_key` при конфликте имени во время bootstrap. Выполните шаги вручную: `login_user`, затем `list_agents`, затем `rotate_agent_key`.

`verify_agent_key` отправляет `GET /api/v2/smoke` на заданный адрес, с ключом только если он задан, и не требует `email`.

Успешная проверка возвращает:

```json
{"status":"success","action":"verify_agent_key","ok":true,"method":"v2_smoke","key_configured":true,"response_code":200,"body":"{\"principal\":{\"agent_id\":\"agent_01\"}}"}
```

`body` — первые 500 символов ответа. Ответ 401 или 403 означает, что сервер отклонил запрос; причина не додумывается, потому что ключ необязателен:

```json
{"status":"error","action":"verify_agent_key","ok":false,"message":"сервер отклонил запрос (401/403): the server rejected the request; set RUSTSPACE_CLOUD_API_KEY if it requires one","key_configured":false,"response_code":401,"response":{"status":"error","status_code":401,"code":"UNAUTHORIZED","message":"denied"}}
```

Любой другой статус или мёртвое соединение возвращают полезную нагрузку ошибки, описанную выше. Недопустимое действие возвращает полезную нагрузку `status: "error"` со списком допустимых действий. `persist` и `credentials_path` принимаются схемой, но не используются: данные не записываются никуда вне ответа.

Пример запроса:

```json
{"action":"verify_agent_key"}
```

Пример текста ответа:

```json
{"status":"success","action":"verify_agent_key","ok":true,"method":"v2_smoke","key_configured":true,"response_code":200,"body":"{\"ok\":true}"}
```

### `cloud_browse_skills`

| Аргумент | Тип | Обязательный | По умолчанию |
|---|---|---:|---|
| `action` | string | Да | — |
| `query` | string or null | Нет | `null` |
| `search_id` | string or null | Нет | `null` |
| `package_ids` | array of strings or null | Нет | `null` |
| `package_id` | string or null | Нет | `null` |
| `snapshot_version` | string or null | Нет | `null` |
| `cloud_skill_id` | string or null | Нет | `null` |
| `target_dir` | string or null | Нет | `null` |
| `local_category` | string or null | Нет | `null` |
| `local_category_path` | string or null | Нет | `null` |
| `limit` | integer | Нет | `8` |
| `audience` | string | Нет | `requester_visible` |
| `artifact_filter` | string | Нет | `downloadable_only` |
| `max_packages_per_pull` | integer | Нет | `40` |
| `max_skills_per_pull` | integer | Нет | `40` |
| `child_packages_cursor` | string or null | Нет | `null` |
| `child_packages_limit` | integer | Нет | `50` |
| `skills_cursor` | string or null | Нет | `null` |
| `skills_limit` | integer | Нет | `50` |

Курсоры и лимиты страниц используются только действием `package_children`, но принимаются инструментом, поскольку опубликованная схема повторяет исходную и не перечисляет эти аргументы.

Допустимые действия: `local_placement`, `local_taxonomy`, `recall`, `pull_projection`, `package_root`, `package_children`, `domain_index`, `subtree_for_upload`, `search_skills`, `fetch_skill_detail`, `import_skill`, `import_package_bundle`. Действия дерева пакетов, включая `subtree_for_upload`, добавлены в этой сборке: исходный сервер их не поддерживает, поэтому его ответ о неизвестном действии по-прежнему перечисляет только действия, поддерживаемые исходным сервером. Рекомендуемая последовательность — `recall`, `pull_projection`, `search_skills`, `fetch_skill_detail`, `local_placement`, `import_skill`; если поисковый запрос неизвестен, вместо первых двух используйте описанную ниже цепочку дерева пакетов. Для неизвестного действия возвращаются `status: "error"`, код `UNKNOWN_CLOUD_BROWSE_ACTION`, переданное действие, список допустимых действий и рекомендуемая последовательность. Рекомендуемая последовательность: `recall`, `pull_projection`, `search_skills`, `fetch_skill_detail`, `local_placement`, `import_skill`.

Для `local_taxonomy` и `local_placement`, если настроенное legacy-хранилище существует, возвращается `{"error":"local taxonomy is not ported: use the dashboard skills list in this build","status":"error"}`. Если хранилище отсутствует или не существует, возвращается `{"error":"unable to open database file","status":"error"}`. Эти два действия остаются локальными и облачных настроек не требуют.

`search_skills` отправляет `POST /api/v2/skills/search` с `request_id` (генерируется как `skill-search-<hex>`), `query` (обрезанный, обязательный), `audience`, `limit` в пределах 1–50, `artifact_filter` и `package_id`, только если он задан. Ответ облака возвращается как пришёл: `results[]` (`cloud_skill_id`, `title`, `summary`, `package_id`, `package_path`, `effective_visibility`, `manifest_hash`, `downloadable`, `metadata_only`, `score`, `snippet`), а также `audience`, `root_package_id`, `root_package_path`, `skill_search_id`, `requested_mode`, `served_mode`, `semantic_status`, `fallback_reason`.

Пример запроса:

```json
{"action":"search_skills","query":"validate imported CSV rows","limit":5}
```

Пример текста ответа:

```json
{"results":[{"cloud_skill_id":"cs_7f21","title":"CSV row validator","summary":"Checks rows before import","package_id":"pk_3","package_path":"root/data/quality","effective_visibility":"public","manifest_hash":"mh_9c","downloadable":true,"metadata_only":false,"score":0.83,"snippet":"validate rows"}],"audience":"requester_visible","root_package_id":"pk_1","root_package_path":"root","skill_search_id":"ss_5b","requested_mode":"semantic","served_mode":"lexical","semantic_status":"degraded","fallback_reason":"embedding_unavailable"}
```

`fetch_skill_detail` отправляет `GET /api/v2/skills/{cloud_skill_id}`, кодируя идентификатор так же, как `urllib.parse.quote(value, safe="")`, и возвращает ответ облака без изменений: `authored_metadata{name,description}`, `title`, `summary`, `package_id`, `package_path`, `manifest_hash`.

Пример запроса:

```json
{"action":"fetch_skill_detail","cloud_skill_id":"cs_7f21"}
```

Пример текста ответа:

```json
{"authored_metadata":{"name":"csv-row-validator","description":"Checks rows before import"},"title":"CSV row validator","summary":"Checks rows before import","package_id":"pk_3","package_path":"root/data/quality","manifest_hash":"mh_9c"}
```

Для своих действий `query` и `cloud_skill_id` обязательны; без них инструмент возвращает полезную нагрузку `CLOUD_UNAVAILABLE` и ничего не отправляет. `recall` отправляет `POST /api/v2/recall/search` с `request_id` (генерируется с префиксом `recall-`), обязательным `query`, `audience` (по умолчанию `requester_visible`), `limit` от 1 до 50 (по умолчанию 10, значение не ограничивается автоматически) и необязательным `task_id`. Ответ возвращается без изменений и содержит ранжированный `packages[]` и `search_id` для следующего шага.

Пример запроса:

```json
{"action":"recall","query":"validate imported CSV rows","limit":5}
```

`pull_projection` отправляет `POST /api/v2/packages/pull` с `request_id` (префикс `package-pull-`), обязательным непустым `search_id` из предыдущего `recall`, списком `package_ids` (от 1 до 50 непустых ID из результата recall) и `audience`. Ответ `pulls[]` возвращается без изменений; каждый элемент указывает на bundle для последующего `import_package_bundle`.

Пример запроса:

```json
{"action":"pull_projection","search_id":"s_5b","package_ids":["pk_3"]}
```

Пустые `query` или `search_id`, `limit` вне диапазона 1–50, пустой `package_ids`, пустой ID или более 50 ID отклоняются до отправки запроса с кодом `CLOUD_INVALID_ARGUMENT` и сообщением о нарушенном ограничении.

Цепочка получения и импорта: `recall` → `pull_projection` → `import_package_bundle`.

#### `package_root`, `package_children`, `domain_index` и `subtree_for_upload`

Дерево пакетов позволяет начать без поискового запроса и показывает размещение для загрузки: `package_root` → `package_children` (постранично) → `import_package_bundle`; для выбора назначения используйте `domain_index` → выбор поддомена → `import_package_bundle`. Каждый ответ возвращается как получен; здесь формируется только запрос.

`package_root` отправляет `GET /api/v2/packages/root` без аргументов: возвращает корень дерева и `package_id` для `package_children`.

Пример запроса:

```json
{"action":"package_root"}
```

`package_children` отправляет `GET /api/v2/packages/{package_id}/children`, кодируя ID как `urllib.parse.quote(value, safe="")`. Дочерние пакеты и навыки разбиваются на страницы независимо, с отдельными курсорами и лимитами: `audience` (по умолчанию `requester_visible`), `child_packages_cursor` и `skills_cursor` (в первой странице отсутствуют, затем берутся из предыдущего ответа), `child_packages_limit` и `skills_limit` (от 1 до 200, по умолчанию 50). Пустые курсоры исключаются из запроса.

Пример запроса:

```json
{"action":"package_children","package_id":"pk_3","audience":"requester_visible","child_packages_limit":50,"skills_limit":50}
```

`domain_index` отправляет `GET /api/v2/packages/domain-index` без аргументов и возвращает индекс целиком: `snapshot_version` и `nodes[]` с `package_id`, `package_path` и `package_kind` (узлы поддоменов включены отдельно). Эти данные нужны для выбора назначения при загрузке навыка.

`subtree_for_upload` отправляет `GET /api/v2/packages/{package_id}/subtree-for-upload`, кодируя ID тем же способом; если передан `snapshot_version` (из `domain_index`), он добавляется в query, иначе строка запроса отсутствует. Это серверное чтение размещения поддерева перед загрузкой; ответ возвращается без изменений.

Пример запроса:

```json
{"action":"subtree_for_upload","package_id":"pk_3","snapshot_version":"sv_2026_12_14"}
```

Пустой `package_id` или лимит страницы вне диапазона 1–200 отклоняется до отправки запроса с `CLOUD_INVALID_ARGUMENT` и сообщением о допустимой границе. Выбранный пакет импортируется через `import_package_bundle` с его `package_id`.

`package_id` должен быть непустым; некорректный аргумент отклоняется до отправки с `CLOUD_INVALID_ARGUMENT`.

Пример запроса:

```json
{"action":"domain_index"}
```

#### `import_skill` и `import_package_bundle`

Оба скачивают zip и пишут его содержимое в `target_dir`: `import_skill` отправляет `GET /api/v2/skills/{cloud_skill_id}/bundle?audience=…` (предел 120 с), `import_package_bundle` — `GET /api/v2/packages/{cloud_package_id}/bundle?audience=…` (предел 180 с). `audience` по умолчанию `requester_visible`, оба идентификатора кодируются процентно. Если `target_dir` не задан, пакет попадает в `imports/` рядом с базой индекса (в каталог из `RUSTSPACE_DB`), и этот каталог создаётся.

Распаковка ограничена и отклоняет всё, что могло бы оказаться вне `target_dir`: абсолютные имена, компоненты `..`, обратные слэши, `:` и управляющие символы в имени, записи-символьные ссылки. Каждое имя проверяется до записи первого байта, поэтому враждебный пакет не оставляет следов на диске. Пределы: 64 МиБ zip, 2000 файлов, 32 МиБ на файл, 64 МиБ распакованного суммарно; ответ ограничен 65 МиБ, считая с первого байта. Если сервер передаёт больше, поток прерывается с `CLOUD_RESPONSE_TOO_LARGE` (тот же код возвращается для JSON-ответа сверх лимита), без буферизации всего ответа. Для каждого файла при распаковке проверяются CRC-32 и несжатый размер по центральному каталогу архива; проверка выполняется потоково, по одному файлу. Несовпадение контрольной суммы возвращает `CLOUD_BUNDLE_CRC` с именем файла, ожидаемой и фактической суммами; несовпадение размера — `CLOUD_BUNDLE_SIZE_MISMATCH`. Не перенесено: локальные классификаторы категорий.

Пример запроса:

```json
{"action":"import_skill","cloud_skill_id":"cs_7f21","audience":"requester_visible","target_dir":"/data/skills/cloud"}
```

Пример текста ответа:

```json
{"status":"success","action":"import_skill","api_version":"v2","audience":"requester_visible","target_dir":"/data/skills/cloud","target_dir_defaulted":false,"bundle_bytes":1841,"file_count":2,"files":["SKILL.md","refs/rows.md"],"local_skills":[{"local_skill_id":"cs_7f21__imp_1f2e3d4c","cloud_skill_id":"cs_7f21","local_path":"/data/skills/cloud","sync_state":"clean","last_pulled_at":"2026-12-14T03:47:23Z"}],"next":"run `rustspace index` so the imported skills reach the search index","cloud_skill_id":"cs_7f21"}
```

Поддерево пакета отвечает так же, с `"action":"import_package_bundle"` и `"cloud_package_id"`; `local_skills` содержит отдельную привязку для каждого импортированного навыка:

```json
{"action":"import_package_bundle","cloud_package_id":"pk_3","target_dir":"/data/skills/cloud"}
```

Отказы имеют `status: "error"` и не повторяются, а код называет причину: `CLOUD_BUNDLE_UNSAFE_PATH`, `CLOUD_BUNDLE_TOO_LARGE`, `CLOUD_BUNDLE_INVALID`, `CLOUD_BUNDLE_EMPTY`, `CLOUD_BUNDLE_CRC`, `CLOUD_BUNDLE_SIZE_MISMATCH`, `CLOUD_IMPORT_TARGET`, `CLOUD_IMPORT_WRITE`. Ошибка сервера сообщается в обычной форме, с `status_code`.

#### Local-to-cloud mapping store

Таблица привязок — `skill_cloud_bindings` исходного клиента в legacy-хранилище (`RUSTSPACE_LEGACY_STORE`, по умолчанию `skillrouter.db`). Укажите `openspace.db`, чтобы использовать общий файл и схему с Python-клиентом, и оба клиента увидят общие записи:

| Колонка | Значение |
|---|---|
| `local_skill_id` | Первичный ключ: `<имя каталога>__imp_<8 hex>`, создаётся при первом импорте и сохраняется при повторных. |
| `cloud_skill_id` | Уникальный идентификатор облачного навыка, из которого получен этот каталог. |
| `local_path` | Абсолютный путь каталога, куда извлечён навык. |
| `package_id_at_pull`, `package_path_at_pull`, `package_snapshot_version_at_pull` | Метаданные пакета при получении. |
| `current_package_id`, `current_package_path` | Текущий пакет навыка. |
| `source_cloud_skill_id`, `manifest_hash`, `local_content_hash` | Данные о происхождении загрузки. |
| `sync_state` | `clean`, `dirty`, `conflict`, `uploaded` или `metadata_only`. |
| `last_pulled_at`, `last_pushed_at` | Временные метки ISO-8601 UTC (`…Z`). |

После успешного `import_skill` или `import_package_bundle` записывается `sync_state='clean'`, время в `last_pulled_at`, а `package_path_at_pull` и `current_package_path` получают значение `cloud_package_id`, под которым импортирован пакет. Повторный импорт обновляет строку по `local_skill_id` через upsert, не создавая дубликат. Данные, отсутствующие в ответе bundle (отдельный ID пакета, версия снимка, хеши), остаются `NULL` — значения не угадываются.

Bundle навыка связывается как один навык с запрошенным cloud ID. Bundle пакета связывается отдельно для каждого каталога под `skills/`, названного cloud ID навыка, как в исходном клиенте. Bundle без одной из этих структур не создаёт привязок.

Таблица позволяет загружать `fix` и `derive`: `parent_local_skill_ids` разрешаются через неё в `requested_parent_cloud_skill_ids`. Если записи нет, загрузка завершается с `CLOUD_PARENT_IDS_UNRESOLVED` и перечисляет `missing_parent_local_skill_ids`; сначала импортируйте или загрузите родительский навык. Не перенесена только загрузка артефактов трасс (`POST /api/v2/telemetry/task-trace-artifacts`), multipart. Запись sidecar-файлов `.cloud_skill.json` и `.upload_meta.json` и обновление состояния привязки при загрузке также отсутствуют.

### `cloud_telemetry`

Инструмент намеренно отправляет одно событие телеметрии. Исходный клиент отправляет телеметрию самостоятельно и такого инструмента не имеет; это дополнение данной сборки.

| Аргумент | Тип | Обязательный | По умолчанию | Описание |
|---|---|---:|---|---|
| `event` | string | Да | — | Одно из `action-step-reported`, `task-reported`, `skill-use-reported`, `evolve-reported`, `usage-reported`. |
| `payload` | object | Да | — | Тело события, передаётся без изменений. |
| `task_id` | string or null | Нет | `null` | Добавляется в тело, если в `payload` нет `task_id`. |
| `status` | string or null | Нет | `null` | Добавляется в тело, если в `payload` нет `status`. |

Пример:

```json
{"event":"usage-reported","payload":{"cloud_skill_id":"cs_7f21","usage_count":1,"status":"ok"},"task_id":"task_0123456789abcdef01234567"}
```

Имя события проверяется до построения пути; неизвестное событие отклоняется локально с `CLOUD_INVALID_ARGUMENT` и перечнем допустимых значений. `payload` должен быть объектом; отсутствие или неверный тип также отклоняется локально. Если отсутствуют `request_id` и `occurred_at`, они добавляются автоматически: ID имеет вид `rustspace:<event>:<sha256-prefix>` и повторяется при повторе того же отчёта, время — RFC 3339 UTC. Остальные поля передаются без изменений, ответ сервера возвращается как получен.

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

Инструмент проверяет, что в `skill_dir` есть файл `SKILL.md`. Без `skill_dir` возвращается `{"error":"skill_dir is required"}`; без файла — `{"error":"SKILL.md not found in <dir>"}`. Если файл есть, а облако не настроено, ответ такой:

```json
{"error":"cloud is not configured: set RUSTSPACE_CLOUD_URL and RUSTSPACE_CLOUD_MODE=live (see docs/CONFIGURATION.md); the API key is optional and the address is yours to choose"}
```

С заданными настройками загрузка идёт в одном порядке и останавливается на первой непройденной проверке:

1. **Аргументы.** `visibility` — `public` или `private` (по умолчанию `private`); `origin` — `imported`, `captured`/`capture`, `derived`/`derive` или `fixed`/`fix` (по умолчанию `imported`). Размещение задаётся либо `cloud_package_id`, либо парой `cloud_parent_package_id` и `cloud_new_package_segment` — никогда обеими формами сразу. Для origin, отличного от `fix`, размещение в пакете обязательно. `imported` и `capture` не должны нести `parent_local_skill_ids`.
2. **Локальное доверие.** У каталога навыка должна быть запись в legacy-хранилище (`RUSTSPACE_LEGACY_STORE`, по умолчанию `skillrouter.db` рядом с индексом) с `trust_state` = `trusted` и путём, равным этому каталогу (или его `SKILL.md`). Запись ищется по сайдкару `.skill_id`, если он есть в каталоге, иначе по пути и `is_active = 1`. Хранилище, созданное до появления столбца `trust_state`, считается доверенным — так же, как в оригинале. Отказы: `SKILL_TRUST_UNKNOWN`, `SKILL_RECORD_PATH_MISMATCH`, `SKILL_NOT_TRUSTED` (с `required_trust_state` и `actual_trust_state`).
3. **Секреты.** Каждый текстовый файл (`SKILL.md` и обычные текстовые расширения) проверяется теми же двумя детекторами, что и остальной крейт: маркерами приватных ключей и префиксов токенов из эволюционного гейта и набором шаблонов редактора. Совпадение даёт `SKILL_UPLOAD_REDACTION_BLOCKED` со списком файлов — имена файлов, никогда значения.
4. **Сеть.** `POST /api/v2/skills/upload` как `multipart/form-data` (предел 180 с): `submitted_skill_id`, `origin_type`, `requested_visibility`, а также, если заданы, `owner_agent_id`, `requested_package_id`, `requested_parent_package_id`, `requested_new_package_segment`, `snapshot_version_used`, `content_diff`, плюс одна часть `files` на каждый файл с путём внутри каталога навыка. Для `fix` или `derive` каждое значение `parent_local_skill_ids` разрешается через хранилище привязок в облачный ID и отправляется отдельной частью `requested_parent_cloud_skill_ids`; для `derive` нужен хотя бы один родитель, для `fix` — ровно один. Сайдкары (`.skill_id`, `.cloud_skill.json`, `.upload_meta.json`) не отправляются, символьные ссылки внутри каталога пропускаются. Каталог ограничен 64 МиБ.

Ответ несёт то, что вернул сервер: `cloud_skill_id`, `package_id`, `package_path`, `manifest_hash`.

Пример запроса:

```json
{"skill_dir":"/skills/testing","visibility":"private","origin":"imported","cloud_package_id":"pk_3"}
```

Пример текста ответа:

```json
{"status":"success","action":"upload_skill","api_version":"v2","cloud_skill_id":"cs_9","package_id":"pk_3","package_path":"root/data/quality","manifest_hash":"mh_1","local_skill_id":"testing__imp_1a2b","requested_visibility":"private","file_count":3}
```

Каталог с `API_KEY=…` или блоком приватного ключа отвечает:

```json
{"status":"error","code":"SKILL_UPLOAD_REDACTION_BLOCKED","message":"skill upload blocked: secret-like content was found in skill files; remove or redact it before uploading","files":["SKILL.md"],"suggested_action":"remove_or_redact_skill_secrets_then_retry_upload_skill","retryable":false}
```

Не перенесены запись сайдкаров `.upload_meta.json` и `.cloud_skill.json` после успеха и обновление строки привязки при загрузке (`sync_state='uploaded'`). Серверное чтение размещения доступно отдельно как действие `subtree_for_upload`; сама загрузка его не вызывает. Если родительских навыков нет в хранилище привязок, загрузка `fix`/`derive` завершается с `CLOUD_PARENT_IDS_UNRESOLVED` и перечисляет их в `missing_parent_local_skill_ids`; сначала импортируйте bundle родителя, чтобы создать привязку.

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
