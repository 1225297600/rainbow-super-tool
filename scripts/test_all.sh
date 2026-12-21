#!/usr/bin/env bash
# Full local test run: fmt -> unit tests -> build debug -> package plugins ->
# TUI/network tests -> GUI smoke -> release package smoke (if a release dir exists).
# Never publishes anything.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

echo "==> cargo fmt --check"
cargo fmt --all -- --check

echo "==> cargo test --workspace"
cargo test --workspace --quiet

echo "==> build debug binaries + plugin packages"
cargo build --quiet -p rainbow-cli -p rainbow-gui
bash scripts/package-plugin.sh system-info plugins/system-info rainbow-plugin-system-info host target/bundled >/dev/null
bash scripts/package-plugin.sh stress-test plugins/stress-test rainbow-plugin-stress-test host target/bundled >/dev/null

echo "==> CLI / TUI / network tests (fixture server, offline)"
python3 scripts/test_tui.py

echo "==> GUI smoke (Xvfb + XTEST)"
bash scripts/test_gui.sh

if ls -d release/v* >/dev/null 2>&1; then
  echo "==> release package smoke"
  bash scripts/smoke_packages.sh
fi

echo "==> all tests passed"
