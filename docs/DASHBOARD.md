English | [简体中文](../zh/DASHBOARD.md) | [Русский](../ru/DASHBOARD.md)

# Dashboard

The Rust service serves the dashboard API and, when configured, the built single-page application. The listener defaults to `127.0.0.1:7788`; `RUSTSPACE_DASHBOARD_ADDR` sets its bind address. The standalone search page is available at `/search` without the frontend build.

## Pages and routes

The frontend uses browser routes under `/`. `/` redirects to `/dashboard`.

| Route | Page | Content |
|---|---|---|
| `/dashboard` | Dashboard | Overview metrics and summary data. |
| `/evolution` | Evolution | Evolution activity and review information. |
| `/skills` | Skills | Searchable/listed skills and their status. |
| `/skills/:skillId` | Skill detail | One skill's details, lineage and evolution history. |
| `/workflows` | Workflows | Workflow list and status. |
| `/workflows/:workflowId` | Workflow detail | Workflow information and artifact links. |
| `/workflows/:workflowId/trace` | Agent trace | A workflow's agent activity trace. |
| `/search` | Standalone search | Search page served directly by the Rust service. |

The API routes live under `/api/v1`. They include health, search, overview, skills and lineage, evolution jobs/packets/decisions/candidates/reviews/actions, quality signals, evidence references, and workflows/artifacts. The SPA's route and data contract remain unchanged in the dashboard redesign. The API reads dashboard records from the configured legacy store. The `/api/v1/search` endpoint instead searches RustSpace's own index. If a valid frontend distribution is unavailable, the service serves a configuration message or static-directory fallback rather than the SPA.

## Theme and language

The target dashboard uses a dark theme by default and offers a light theme. Theme and language controls appear in the top navigation, alongside the page links and the “About” link. The language choices are English, 简体中文, and Русский. The navigation labels and page content use the selected language. Routes and API data do not change with these presentation settings.

## Authentication

Set `RUSTSPACE_DASHBOARD_AUTH` to `user:password` to enable HTTP Basic authentication. An unset or blank value leaves the dashboard open. A malformed nonblank value fails closed: requests are refused. `/api/v1/health` remains unauthenticated for health probes; other routes require valid Basic credentials. The middleware also protects the standalone search page and static frontend routes.

## Serve a production build

Build the frontend from the `dashboard` directory:

```sh
cd dashboard
npm ci
npm run build
```

The `build` script runs TypeScript checking and then Vite; Vite writes the `dist` output. Set `RUSTSPACE_DASHBOARD_DIST` to the built `dist` directory before starting the Rust service. The service uses this directory to serve the frontend assets and falls back to `index.html` for SPA routes when that file exists. Without a configured usable `dist`, API routes still run, but the application UI is unavailable.

## Development server

Run Vite from `dashboard`:

```sh
cd dashboard
npm ci
npm run dev
```

The Vite server provides the frontend during development; the Rust service must run separately to provide `/api/v1`. The frontend API base defaults to `/api/v1`; its development proxy target defaults to `http://127.0.0.1:7788`. `VITE_API_BASE_URL` and `VITE_API_PROXY_TARGET` configure those values. `VITE_HOST` and `VITE_PORT` configure the displayed development host and port; their defaults are `127.0.0.1` and `3888`.

For endpoint details, see [HTTP API](HTTP_API.md). For listener guidance, see [Operations](OPERATIONS.md).
