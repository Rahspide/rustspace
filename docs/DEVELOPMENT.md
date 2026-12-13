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

## Repository structure

`src/` contains the Rust binary and library modules. Search and index behavior lives in `search.rs` and `index.rs`; server routes live in `mcp.rs` and `dashboard.rs`; evolution is split across intake, triage, and authoring modules. `schema/` contains SQL for registry and evidence stores. `dashboard/` is the React/TypeScript client. `fixtures/` provides schemas and sample inputs; `tests/` and `tools/` contain integration and operational utilities. `deploy/` holds service/timer examples, not automatically installed units.

## Dashboard work

Install the checked-in dashboard dependencies with `npm ci` from `dashboard/`. Use `npm run dev` while running RustSpace separately with API access configured. Make frontend changes in the dashboard source, not generated `dist/` output. Run `npm run build` to type-check and create the static distribution; point `RUSTSPACE_DASHBOARD_DIST` at that output when testing the service's static-file path. Verify API behavior and frontend behavior separately so a Vite build does not mask a server-route failure.

## CI and release checks

Inspect `.github/workflows/` for the repository's actual CI jobs; keep local claims aligned with those workflow commands. CI configuration can change, so use the workflow files as the source of truth rather than assuming every local command runs in CI. Before release, run formatting, tests, Clippy, and the dashboard build; inspect `git diff --check`, review dependency changes, and confirm the generated frontend is reproducible. Run parity when a baseline and endpoint are available, and retain the report with the revision.

## Change checklist

- Keep SQLite schema changes compatible with existing stores; `init` is provisioning, not a migration framework.
- Preserve the separation between index, legacy registry, and evidence databases.
- Add or update a focused Rust test for changed search, indexing, authorization, or evolution behavior.
- Verify documented environment variables and CLI flags in source before changing docs.
- Review deployment templates for bind addresses, authentication, writable mounts, and timer behavior.
- Build the Rust binary and dashboard from the intended commit before tagging or deployment.
- Record parity limitations when its baseline is unavailable; never report an unrun comparison as passing.

## CI

Review the repository CI configuration under `.github/workflows/` for the checks executed on changes. Keep Rust tests and frontend TypeScript/build checks passing. Avoid adding dependencies for functionality already covered by the standard library or existing crates.
