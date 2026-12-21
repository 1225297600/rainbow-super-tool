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
rm -rf target/bundled target/plugin-packages
mkdir -p target/bundled
for spec in \
  "system-info|plugins/system-info|rainbow-plugin-system-info" \
  "stress-test|plugins/stress-test|rainbow-plugin-stress-test" \
  "device-tree|plugins/device-tree|rainbow-plugin-device-tree" \
  "boot-log|plugins/boot-log|rainbow-plugin-boot-log"; do
  IFS='|' read -r id dir bin <<<"$spec"
  bash scripts/package-plugin.sh "$id" "$dir" "$bin" host target/plugin-packages >/dev/null
done
cp target/plugin-packages/system-info-host.rbtp target/bundled/system-info-host.rbtp

echo "==> CLI / TUI / network tests (fixture server, offline)"
python3 scripts/test_tui.py

echo "==> GUI smoke (Xvfb + XTEST)"
bash scripts/test_gui.sh

VER="$(python3 - <<'PY2'
import re
print(re.search(r'^version\s*=\s*"([^"]+)"', open("Cargo.toml").read(), re.M).group(1))
PY2
)"
if [[ -d "release/v$VER" ]]; then
  echo "==> release package smoke (v$VER)"
  bash scripts/smoke_packages.sh "$VER"
else
  echo "==> skip release package smoke: release/v$VER not built yet"
fi

echo "==> all tests passed"
