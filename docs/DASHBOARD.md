English | [简体中文](../zh/DASHBOARD.md) | [Русский](../ru/DASHBOARD.md)

# Dashboard

The dashboard listens at `127.0.0.1:7788` by default. `RUSTSPACE_DASHBOARD_ADDR` changes the bind address. The standalone search page is `/search`; the React application routes to Dashboard, Evolution, Skills, Workflows, and workflow detail/agent trace views.

## Build and serve the frontend

```sh
cd dashboard
npm ci
npm run build
```

The build runs TypeScript checking followed by Vite and writes `dashboard/dist`. Point `RUSTSPACE_DASHBOARD_DIST` at that directory to serve the built application. Without a configured existing distribution, the API reports that no dashboard distribution is configured. For frontend development:

```sh
cd dashboard
npm ci
npm run dev
```

Vite is the development server. The Rust service still provides the API separately; configure the frontend API base as defined in `dashboard/src/api/client.ts` when needed.

## Theme, language, authentication

The stylesheet defines a dark theme by default and supports a light theme. The dashboard supports English (`en`), Simplified Chinese (`zh`), and Russian (`ru`). It persists the selected language in local storage under `rustspace-lang`.

Set `RUSTSPACE_DASHBOARD_AUTH` to `user:password` to enable Basic authentication. A malformed setting fails closed. `/api/v1/health` remains unauthenticated; protect the listener with network controls even when Basic auth is enabled. Unset auth means the dashboard is open.

For API routes, see [HTTP API](HTTP_API.md). For listener and network guidance, see [Operations](OPERATIONS.md).
