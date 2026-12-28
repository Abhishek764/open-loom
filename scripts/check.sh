#!/usr/bin/env sh
# Run before every commit: format, lint, test. The three run side by side, so clippy
# keeps its own build folder (cargo locks a build folder while it is in use).
set -u
logs=$(mktemp -d)
jobs=$(( ($(nproc 2>/dev/null || echo 4) + 1) / 2 ))

cargo fmt --all -- --check >"$logs/fmt" 2>&1 & fmt=$!
CARGO_TARGET_DIR=target/clippy cargo clippy --profile lint -j "$jobs" --workspace --all-targets -- -D warnings >"$logs/clippy" 2>&1 & clippy=$!
cargo test -j "$jobs" --workspace >"$logs/test" 2>&1 & test=$!

failed=0
for job in "fmt $fmt" "clippy $clippy" "test $test"; do
    set -- $job
    if wait "$2"; then
        echo "ok    $1"
    else
        echo "FAIL  $1"
        cat "$logs/$1"
        failed=1
    fi
done
rm -rf "$logs"
exit $failed
