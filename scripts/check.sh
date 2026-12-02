#!/usr/bin/env bash
# Local quality gate, same checks as CI: tests, clippy (bug lints are errors),
# dependency audit (if cargo-audit is installed) and glyph coverage of the UI.
set -euo pipefail
cd "$(dirname "$0")/.."

echo "== cargo test"
cargo test --release

echo "== cargo clippy (correctness / suspicious = errors)"
cargo clippy --release -- --no-deps -D clippy::correctness -D clippy::suspicious

if command -v cargo-audit >/dev/null 2>&1; then
    echo "== cargo audit"
    cargo audit
else
    echo "== cargo audit skipped (cargo install cargo-audit)"
fi

echo "== UI glyphs covered by egui's bundled fonts"
python3 scripts/check_glyphs.py
echo "All checks passed."
