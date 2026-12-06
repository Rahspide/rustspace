# Contributing

Build with `cargo build`. Before submitting, run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test --quiet`. These are the intended CI gates; no CI workflow is configured in this fork. Use Conventional Commits (`fix:`, `feat:`, `docs:`, etc.). Evolution must never auto-apply; preserve explicit operator approval and test safety gates when changing it.
