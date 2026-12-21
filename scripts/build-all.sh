#!/usr/bin/env bash
# Single source of truth for every generated artifact (Linux x64 only).
#
#   scripts/build-all.sh [version]
#
# Produces:
#   release/v<ver>/linux/rainbow-super-tool_<ver>_amd64.deb       (GUI only)
#   release/v<ver>/linux/rainbow-super-tool-<ver>-linux-x64.tar.gz
#   release/v<ver>/linux/rbt_<ver>_amd64.deb                      (CLI only)
#   release/v<ver>/linux/rbt-<ver>-linux-x64.tar.gz
#   release/v<ver>/plugins/<id>-<ver>-linux-x64.rbtp              (all 4 plugins)
#   release/v<ver>/update.json
#   release/v<ver>/SHA256SUMS
#   plugins/index.json            (repo file: plugin download index)
#
# Only system-info is bundled inside the installers; the other plugins
# (stress-test, device-tree, boot-log) are published as Release assets and
# installed from the plugin index. `release/` is gitignored; publishing
# uploads the files with scripts/publish-release.sh <ver>.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

VER="${1:-$(python3 - <<'PY'
import re
print(re.search(r'^version\s*=\s*"([^"]+)"', open("Cargo.toml").read(), re.M).group(1))
PY
)}"
echo "==> building Rainbow Super Tool v$VER"

# ---- tests + formatting gate -------------------------------------------------
cargo fmt --all -- --check >/dev/null || { echo "cargo fmt needed: run 'cargo fmt --all'" >&2; exit 1; }
cargo test --workspace --quiet

OUT="release/v$VER"
rm -rf "$OUT"
mkdir -p "$OUT/linux" "$OUT/plugins"

# id|source dir|binary name — every plugin package (only system-info is bundled
# into the installers; the rest are index/release assets)
PLUGIN_SPECS=(
  "system-info|plugins/system-info|rainbow-plugin-system-info"
  "stress-test|plugins/stress-test|rainbow-plugin-stress-test"
  "device-tree|plugins/device-tree|rainbow-plugin-device-tree"
  "boot-log|plugins/boot-log|rainbow-plugin-boot-log"
)

rm -rf target/bundled target/plugin-packages
for spec in "${PLUGIN_SPECS[@]}"; do
  IFS='|' read -r id dir bin <<<"$spec"
  echo "==> plugin package: $id"
  bash scripts/package-plugin.sh "$id" "$dir" "$bin" host target/plugin-packages
done
# only system-info is bundled into the installers
mkdir -p target/bundled
cp target/plugin-packages/system-info-host.rbtp target/bundled/system-info-host.rbtp
echo "==> cargo build --release"
cargo build --release -p rainbow-cli -p rainbow-gui
bash scripts/package-linux.sh "$VER"

echo "==> release metadata (update.json, SHA256SUMS, plugins/index.json)"
python3 scripts/gen-release-meta.py "$VER"

echo "==> done:"
ls -la "$OUT/linux" "$OUT/plugins"
