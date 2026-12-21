# Single source of truth for every generated artifact.
#
#   scripts/build-all.sh [version]
#
# Produces (Linux host, builds both platforms):
#   release/v<ver>/linux/rainbow-super-tool_<ver>_amd64.deb
#   release/v<ver>/linux/rainbow-super-tool-<ver>-linux-x64.tar.gz
#   release/v<ver>/win/rainbow-super-tool-<ver>-win-x64-setup.exe
#   release/v<ver>/win/rainbow-super-tool-<ver>-win-x64.zip
#   release/v<ver>/plugins/system-info-<ver>-linux-x64.rbtp
#   release/v<ver>/plugins/system-info-<ver>-windows-x64.rbtp
#   release/v<ver>/update.json
#   release/v<ver>/SHA256SUMS
#   plugins/index.json           (repo file: plugin download index)
#
# release/ is gitignored (binaries never go into git); publishing uploads the
# files to the GitHub Release page: scripts/publish-release.sh <ver>
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

ONLY=""
if [[ "${1:-}" == "--only" ]]; then
  ONLY="${2:?--only linux|win}"
  shift 2
fi

VER="${1:-$(python3 - <<'PY'
import re
print(re.search(r'^version\s*=\s*"([^"]+)"', open("Cargo.toml").read(), re.M).group(1))
PY
)}"
echo "==> building Rainbow Super Tool v$VER"

# ---- tests + formatting gate -------------------------------------------------
cargo fmt --all -- --check >/dev/null || { echo "cargo fmt needed: run 'cargo fmt --all'" >&2; exit 1; }
cargo test --workspace --quiet

WIN_TARGET=x86_64-pc-windows-gnu
OUT="release/v$VER"
mkdir -p "$OUT/linux" "$OUT/win" "$OUT/plugins"

# id|source dir|binary name — every bundled plugin
PLUGIN_SPECS=(
  "system-info|plugins/system-info|rainbow-plugin-system-info"
  "stress-test|plugins/stress-test|rainbow-plugin-stress-test"
)

build_linux() {
  for spec in "${PLUGIN_SPECS[@]}"; do
    IFS='|' read -r id dir bin <<<"$spec"
    echo "==> [linux] plugin package: $id"
    bash scripts/package-plugin.sh "$id" "$dir" "$bin" host target/bundled
  done
  echo "==> [linux] cargo build --release"
  cargo build --release -p rainbow-cli -p rainbow-gui
  bash scripts/package-linux.sh "$VER"
}

build_win() {
  for spec in "${PLUGIN_SPECS[@]}"; do
    IFS='|' read -r id dir bin <<<"$spec"
    echo "==> [win] plugin package: $id ($WIN_TARGET)"
    bash scripts/package-plugin.sh "$id" "$dir" "$bin" "$WIN_TARGET" target/bundled-win
  done
  echo "==> [win] cargo build --release --target $WIN_TARGET"
  cargo build --release --target "$WIN_TARGET" -p rainbow-cli -p rainbow-gui
  bash scripts/package-win.sh "$VER"
}

case "$ONLY" in
  linux) build_linux ;;
  win) build_win ;;
  "") build_linux; build_win ;;
  *) echo "unknown --only value: $ONLY" >&2; exit 2 ;;
esac

echo "==> release metadata (update.json, SHA256SUMS, plugins/index.json)"
python3 scripts/gen-release-meta.py "$VER"

echo "==> done:"
ls -la "$OUT/linux" "$OUT/win" "$OUT/plugins"
