<p align="center"><img src="docs/assets/banner.svg" alt="RustSpace" width="900"></p>

# RustSpace

[![CI](https://github.com/Rahspide/rustspace/actions/workflows/ci.yml/badge.svg)](https://github.com/Rahspide/rustspace/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

RustSpace — сервис на Rust для разработчиков, которым нужно индексировать навыки агентов, искать их и проверять их эволюцию через MCP и веб-панель.

<p align="center"><img src="docs/assets/overview-dark.png" alt="Обзор панели RustSpace" width="900"></p>

[English](README.md) | [简体中文](README.zh-CN.md) | [Русский](README.ru.md)

## Возможности

- Индексирует локальные файлы `SKILL.md` в SQLite и выполняет поиск через FTS5 и, при необходимости, эмбеддинги; если эмбеддинги не настроены, использует лексический поиск.
- Предоставляет поиск навыков, выполнение задач, передачу результатов задач и исправление навыков через MCP по Streamable HTTP. Исходные облачные инструменты OpenSpace доступны для совместимости и работают с совместимым сервером, адрес которого задаёт пользователь в `RUSTSPACE_CLOUD_URL`: проверка ключа, поиск навыка, деталь навыка, импорт пакета навыков и пакета дерева, загрузка своего навыка. Адрес не встроен, ключ необязателен.
- Находит локальные серверы моделей на этом компьютере и в сети для установщика: `./scripts/find-llm.sh` или `./scripts/install.sh --llm-provider auto`.
- Показывает на панели навыки, запуски, доказательства и кандидатов на эволюцию.
- Записывает доказательства выполнения задач и подготавливает предложенные изменения навыков для явной проверки; применение подготовленных изменений требует явной команды `evolve --apply`.
- Предоставляет команды CLI для индексирования, поиска, метрик и рабочих процессов эволюции.

## Быстрый старт

Скопируйте эту команду и передайте агенту или выполните её самостоятельно.

```sh
git clone https://github.com/Rahspide/rustspace.git && cd rustspace && ./scripts/install.sh
```

Для интерактивной настройки запусти `./scripts/install.sh --configure`.

Скрипт работает без вопросов: создаёт токен, запускает службу, индексирует навыки и выводит параметры подключения. Мастер интерактивной настройки спрашивает провайдера модели; нужен только ключ. Подробности и параметры запуска приведены в [руководстве по установке для агентов](docs/ru/AGENT_INSTALL.md).

<details><summary>Ручная установка</summary>

Файл Compose публикует MCP на `127.0.0.1:8081`, а панель — на `127.0.0.1:7788`. Откройте `http://127.0.0.1:7788/`, чтобы просмотреть панель. Укажите `SKILLS_DIR` в `.env`, чтобы сканировать другой каталог навыков; по умолчанию используется `./fixtures/demo-skills`.

Если задан `RUSTSPACE_MCP_TOKEN`, обработчик MCP отклоняет запросы без корректного bearer-токена. Если токен не задан, аутентификация отключена, поэтому перед публикацией MCP за пределами доверенной локальной среды задайте непустой токен. `RUSTSPACE_MCP_ALLOWED_HOSTS` добавляет допустимые значения Host; Compose разрешает `localhost:8081` и `127.0.0.1:8081`. Необязательный `RUSTSPACE_MCP_INTERNAL_ADDR` запускает отдельный обработчик без проверки токена; привязывайте его только к доверенному интерфейсу.

```sh
cp .env.example .env
# Перед запуском задайте непустой RUSTSPACE_MCP_TOKEN в .env.
docker compose build
docker compose run --rm rustspace rustspace index
docker compose up -d
```

</details>

## Подключение агента

Используйте конечную точку MCP `http://127.0.0.1:8081/mcp` и передавайте настроенный bearer-токен.

OpenCode (`opencode.json`):

```json
{
  "mcp": {
    "rustspace": {
      "type": "remote",
      "url": "http://127.0.0.1:8081/mcp"
    }
  }
}
```

Если настроена аутентификация, добавьте `headers`. Чтобы отключить запись сервера, установите `disabled` в `true`.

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

Настройка Claude Code через командную строку:

```sh
claude mcp add --transport http rustspace http://127.0.0.1:8081/mcp
```

Если настроена аутентификация, добавьте `--header "Authorization: Bearer YOUR_TOKEN"`. Можно также добавить сервер в `.mcp.json`:

```json
{
  "mcpServers": {
    "rustspace": {
      "type": "http",
      "url": "http://127.0.0.1:8081/mcp"
    }
  }
}
```

Для аутентификации по токену добавьте объект `headers` со значением bearer для `Authorization`. В другом MCP-клиенте настройте сервер Streamable HTTP по адресу `/mcp` и передавайте в запросах `Authorization: Bearer <token>`.

## Скриншоты

| Навыки | Сведения о навыке |
|---|---|
| ![Навыки](docs/assets/skills.png) | ![Сведения о навыке](docs/assets/skill-detail.png) |

| Эволюция | Запуски |
|---|---|
| ![Эволюция](docs/assets/evolution.png) | ![Запуски](docs/assets/runs.png) |

| Трасса | Обзор в светлой теме | Мобильный экран |
|---|---|---|
| ![Трасса](docs/assets/trace.png) | ![Обзор в светлой теме](docs/assets/overview-light.png) | ![Мобильный экран](docs/assets/mobile.png) |

## Архитектура

RustSpace разделяет индексирование навыков, службу MCP, панель и хранилище эволюции с доказательствами. См. [Архитектуру](docs/ru/ARCHITECTURE.md).

## Документация

См. [индекс документации](docs/ru/README.md): начало работы, конфигурация, инструменты MCP, CLI, панель, HTTP API, поиск, эволюция, эксплуатация, архитектура, миграция, устранение неполадок, разработка и установка для агентов.

## Участие в разработке

См. [CONTRIBUTING.md](CONTRIBUTING.md) с инструкциями по проверкам и участию в разработке. О сообщении уязвимостей читайте в [SECURITY.md](SECURITY.md).

## Лицензия и авторство

RustSpace — версия [OpenSpace](https://github.com/HKUDS/OpenSpace) на Rust. Исходный проект создан Data Intelligence Lab@HKU и распространяется по лицензии MIT. Версию на Rust создал Rahspide. См. [LICENSE](LICENSE) и [NOTICE](NOTICE).
