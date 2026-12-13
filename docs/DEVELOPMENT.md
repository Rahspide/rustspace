English | [简体中文](../zh/DEVELOPMENT.md) | [Русский](../ru/DEVELOPMENT.md)

# Development

## Repository layout

- `src/`: Rust service, index/search, MCP, dashboard API, evolution, metrics.
- `dashboard/`: React, TypeScript, Vite frontend.
- `fixtures/`: tool schemas and sample skills/data.
- `schema/`: SQLite schemas.
- `deploy/`: service and timer examples.
- `tests/`, `tools/`: integration checks and operational utilities.

## Build and checks

```sh
cargo build
cargo test
cargo fmt --check
cargo clippy --all-targets
```

Run the frontend checks/build with:

```sh
cd dashboard
npm ci
npm run build
```

The frontend build runs TypeScript checking and Vite bundling. Use `npm run dev` for the Vite development server; run the Rust service separately for API requests.

## CI

Review the repository CI configuration under `.github/workflows/` for the checks executed on changes. Keep Rust tests and frontend TypeScript/build checks passing. Avoid adding dependencies for functionality already covered by the standard library or existing crates.
