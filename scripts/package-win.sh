#!/usr/bin/env bash
# Package the Windows artifacts for release v<ver> — GUI and CLI are separate:
#   release/v<ver>/win/rainbow-super-tool-<ver>-win-x64.zip       (GUI only)
#   release/v<ver>/win/rainbow-super-tool-<ver>-win-x64-setup.exe (NSIS, GUI only)
#   release/v<ver>/win/rbt-<ver>-win-x64.zip                      (CLI only)
#   release/v<ver>/plugins/<id>-<ver>-windows-x64.rbtp
# Expects `cargo build --release --target x86_64-pc-windows-gnu -p rainbow-cli -p rainbow-gui`
# and scripts/package-plugin.sh ... x86_64-pc-windows-gnu to have run already.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
VER="${1:?usage: package-win.sh <version>}"
cd "$ROOT"

TARGET=x86_64-pc-windows-gnu
OUT="$ROOT/release/v$VER"
BIN_CLI="$ROOT/target/$TARGET/release/rbt.exe"
BIN_GUI="$ROOT/target/$TARGET/release/rainbow-super-tool.exe"
PLUGIN_IDS=(system-info stress-test)
test -f "$BIN_CLI" && test -f "$BIN_GUI" || { echo "missing Windows binaries (cargo build --target $TARGET --release)" >&2; exit 1; }
for id in "${PLUGIN_IDS[@]}"; do
  test -f "$ROOT/target/bundled-win/$id-$TARGET.rbtp" || { echo "missing plugin package: $id" >&2; exit 1; }
done
command -v makensis >/dev/null || { echo "makensis (NSIS) not installed" >&2; exit 1; }

mkdir -p "$OUT/win" "$OUT/plugins"

stage_common() {
  local stage="$1"
  mkdir -p "$stage/plugins"
  cp README.md "$stage/README.md"
  cp LICENSE "$stage/LICENSE"
  cp -r docs "$stage/docs"
  for id in "${PLUGIN_IDS[@]}"; do
    mkdir -p "$stage/plugins/$id" "$stage/docs/plugins/$id"
    cp "plugins/$id/README.md" "$stage/plugins/$id/README.md"
    cp "plugins/$id/README.md" "$stage/docs/plugins/$id/README.md"
  done
}

zip_dir() {
  local base="$1" top="$2" out="$3"
  rm -f "$out"
  python3 - "$base" "$top" "$out" <<'PY'
import os, sys, zipfile
base, top, out = sys.argv[1:4]
root = os.path.join(base, top)
with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
    for d, _, files in os.walk(root):
        for f in sorted(files):
            full = os.path.join(d, f)
            z.write(full, os.path.join(top, os.path.relpath(full, root)))
print(out)
PY
}

for id in "${PLUGIN_IDS[@]}"; do
  cp "$ROOT/target/bundled-win/$id-$TARGET.rbtp" "$OUT/plugins/$id-$VER-windows-x64.rbtp"
done

# ============================== CLI only ======================================
CLI_STAGE="$ROOT/target/package/win/rbt-$VER-win-x64"
rm -rf "$CLI_STAGE"
mkdir -p "$CLI_STAGE"
stage_common "$CLI_STAGE"
cp "$BIN_CLI" "$CLI_STAGE/rbt.exe"
for id in "${PLUGIN_IDS[@]}"; do
  cp "$ROOT/target/bundled-win/$id-$TARGET.rbtp" "$CLI_STAGE/plugins/$id.rbtp"
done
zip_dir "$ROOT/target/package/win" "rbt-$VER-win-x64" "$OUT/win/rbt-$VER-win-x64.zip"

# ============================== GUI only ======================================
STAGE="$ROOT/target/package/win/rainbow-super-tool-$VER-win-x64"
rm -rf "$STAGE"
mkdir -p "$STAGE"
stage_common "$STAGE"
cp "$BIN_GUI" "$STAGE/rainbow-super-tool.exe"
for id in "${PLUGIN_IDS[@]}"; do
  cp "$ROOT/target/bundled-win/$id-$TARGET.rbtp" "$STAGE/plugins/$id.rbtp"
done

ZIP="$OUT/win/rainbow-super-tool-$VER-win-x64.zip"
zip_dir "$ROOT/target/package/win" "rainbow-super-tool-$VER-win-x64" "$ZIP"

# ---- NSIS installer (GUI) ----
LOGO_NSH="$(mktemp --suffix=.nsh)"
trap 'rm -f "$LOGO_NSH"' EXIT
python3 - assets/branding/logo.txt "$LOGO_NSH" <<'PY'
import sys
lines = open(sys.argv[1], encoding="utf-8").read().rstrip("\n").split("\n")
text = "$\\r$\\n".join(lines)
open(sys.argv[2], "w", encoding="utf-8").write(f'!define LOGOTXT "{text}"\n')
PY
SETUP="$OUT/win/rainbow-super-tool-$VER-win-x64-setup.exe"
makensis -V2 \
  "-DVERSION=$VER" \
  "-DINPUT_DIR=$STAGE" \
  "-DOUTFILE=$SETUP" \
  "-DICON=$ROOT/assets/branding/rainbow.ico" \
  "-DLOGO_NSH=$LOGO_NSH" \
  "$ROOT/packaging/win/rainbow-super-tool.nsi"
echo "windows packages written to $OUT/win"
