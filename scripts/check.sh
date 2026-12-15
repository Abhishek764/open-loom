#!/usr/bin/env sh
# Run before every commit: format, lint, test.
set -e
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
