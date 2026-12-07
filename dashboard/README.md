# Dashboard

The frontend is the OpenSpace dashboard by Data Intelligence Lab@HKU, licensed under MIT; see [LICENSE](LICENSE). Source: [HKUDS/OpenSpace](https://github.com/HKUDS/OpenSpace), `apps/dashboard`. The bundled icon is from the same upstream repository and covered by its MIT license. Third-party notices and licenses are listed in the repository [NOTICE](../NOTICE).

## Build

Requires Node.js 20 or later. From this directory:

```bash
npm ci
npm run build
```

The build writes `dist/`. The Rust dashboard serves that directory when `SKILLROUTER_DASHBOARD_DIST` points to it; the production Compose mount already uses `dashboard/dist`. The standalone `/search` page does not require the dashboard build. The Vite development server (`npm run dev`) proxies `/api` to `http://127.0.0.1:7788` by default; `VITE_API_PROXY_TARGET` can override it.

The container build does not rebuild dashboard assets: the existing production image and mount are unchanged. Rebuild the static files separately when changing the frontend.
