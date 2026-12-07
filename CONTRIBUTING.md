# Contributing

Run the CI checks from the repository root:

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
TMPDIR=$(mktemp -d) python3 tests/test_parity_judged.py
cd dashboard && npm ci --registry=https://registry.npmmirror.com && npm run build
```

The dashboard build writes `dashboard/dist`; do not commit rebuilt assets unless the change requires them. The demo Compose configuration uses bundled demo skills and requires no personal data. Use Conventional Commits (`fix:`, `feat:`, `docs:`, etc.). Evolution must never auto-apply; preserve explicit operator approval and test safety gates when changing it. Report security issues privately as described in [SECURITY.md](SECURITY.md).
