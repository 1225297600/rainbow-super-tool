#!/usr/bin/env bash
# Package one plugin crate into a .rbtp (zip) with plugin.toml + bin/<exe>.
#
#   scripts/package-plugin.sh <plugin-id> <crate-dir> <bin-name> <target|host> <out-dir>
#
# The .rbtp is deterministic enough for sha256 pinning: sorted entries, fixed date.
set -euo pipefail

ID="${1:?usage: package-plugin.sh <id> <crate-dir> <bin-name> <target|host> <out-dir>}"
CRATE_DIR="${2:?}"
BIN_NAME="${3:?}"
TARGET="${4:?}"
OUT_DIR="${5:?}"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

EXE_SUFFIX=""
PKG_NAME="$(python3 - "$CRATE_DIR/Cargo.toml" <<'PY'
import re, sys
print(re.search(r'^name\s*=\s*"([^"]+)"', open(sys.argv[1], encoding="utf-8").read(), re.M).group(1))
PY
)"
case "$TARGET" in
  host) BUILD_ARGS=(--release -p "$PKG_NAME") ; SRC="$ROOT/target/release/$BIN_NAME" ;;
  *windows*) EXE_SUFFIX=".exe"; BUILD_ARGS=(--release --target "$TARGET" -p "$PKG_NAME"); SRC="$ROOT/target/$TARGET/release/$BIN_NAME$EXE_SUFFIX" ;;
  *) BUILD_ARGS=(--release --target "$TARGET" -p "$PKG_NAME"); SRC="$ROOT/target/$TARGET/release/$BIN_NAME" ;;
esac

(cd "$ROOT" && cargo build "${BUILD_ARGS[@]}")
test -f "$SRC" || { echo "missing built plugin binary: $SRC" >&2; exit 1; }

STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
mkdir -p "$STAGE/pkg/bin"
# plugin.toml from the crate dir; version synced from the workspace Cargo.toml
python3 - "$CRATE_DIR/plugin.toml" "$STAGE/pkg/plugin.toml" "$ROOT/Cargo.toml" <<'PY'
import re, sys
src, dst, root_toml = sys.argv[1:4]
text = open(src, encoding="utf-8").read()
m = re.search(r'^version\s*=\s*"([^"]+)"', open(root_toml, encoding="utf-8").read(), re.M)
if m:
    text = re.sub(r'^version\s*=\s*"[^"]*"', f'version = "{m.group(1)}"', text, flags=re.M)
open(dst, "w", encoding="utf-8").write(text)
PY
cp "$SRC" "$STAGE/pkg/bin/$BIN_NAME$EXE_SUFFIX"
chmod 755 "$STAGE/pkg/bin/$BIN_NAME$EXE_SUFFIX"

mkdir -p "$OUT_DIR"
OUT="$OUT_DIR/${ID}-$TARGET.rbtp"
rm -f "$OUT"
python3 - "$STAGE/pkg" "$OUT" <<'PY'
import os, sys, zipfile
root, out = sys.argv[1], sys.argv[2]
with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
    for base, _, files in os.walk(root):
        for f in sorted(files):
            full = os.path.join(base, f)
            rel = os.path.relpath(full, root).replace(os.sep, "/")
            zi = zipfile.ZipInfo(rel, date_time=(2026, 1, 1, 0, 0, 0))
            zi.compress_type = zipfile.ZIP_DEFLATED
            zi.external_attr = (0o755 if rel.startswith("bin/") else 0o644) << 16
            with open(full, "rb") as fh:
                z.writestr(zi, fh.read())
print(out)
PY
