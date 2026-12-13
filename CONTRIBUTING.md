# Contributing

Keep changes focused and preserve the safety gates around evidence review and evolution. Do not make evolution apply skill changes automatically. Add or update tests for behavior changes.

Run the CI checks from the repository root:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
TMPDIR=$(mktemp -d) python3 tests/test_parity_judged.py
cd dashboard && npm ci && npm run build
```

The dashboard build updates `dashboard/dist`. Include rebuilt assets only when the change requires them. Use Conventional Commit messages such as `fix:`, `feat:`, and `docs:`. Report security issues privately as described in [SECURITY.md](SECURITY.md).
