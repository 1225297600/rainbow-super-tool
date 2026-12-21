#!/usr/bin/env bash
# Release-artifact smoke test: unpack the real installers, run the CLI inside
# them, and verify the GUI/CLI split layout. Works offline.
#
#   scripts/smoke_packages.sh [version]     (default: newest release/v* dir)
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

if [[ $# -ge 1 ]]; then
  VER="$1"
else
  VER="$(ls -d release/v* 2>/dev/null | sort -V | tail -1 | sed 's|release/v||')"
fi
test -n "$VER" || { echo "no release/v* directory and no version given" >&2; exit 2; }
OUT="$ROOT/release/v$VER"
test -d "$OUT" || { echo "missing $OUT" >&2; exit 2; }

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
FAIL=0
pass() { echo "PASS  $1"; }
fail() { echo "FAIL  $1  [$2]"; FAIL=1; }
check() { if eval "$2"; then pass "$1"; else fail "$1" "$2"; fi; }

# find the produced asset with a glob (tolerates naming tweaks)
find_one() { ls "$1"/$2 2>/dev/null | head -1 || true; }

# ---------- Linux CLI .deb ----------
CLI_DEB="$(find_one "$OUT/linux" "rbt_${VER}_amd64.deb")"
if [[ -n "$CLI_DEB" ]]; then
  DEBROOT="$TMP/cli-deb"
  dpkg-deb -x "$CLI_DEB" "$DEBROOT"
  check "cli deb contains rbt binary" "test -x '$DEBROOT/usr/bin/rbt'"
  check "cli deb has no GUI binary" "! test -e '$DEBROOT/usr/bin/rainbow-super-tool'"
  check "cli deb bundles both plugins" "test -f '$DEBROOT/usr/lib/rainbow-super-tool/plugins/system-info.rbtp' && test -f '$DEBROOT/usr/lib/rainbow-super-tool/plugins/stress-test.rbtp'"
  DATA="$TMP/cli-deb-data"
  VOUT="$(env -u RBST_BUNDLED_DIR -u RBST_LANG RBST_DATA_DIR="$DATA" "$DEBROOT/usr/bin/rbt" version 2>&1 || true)"
  check "cli deb rbt version runs" "grep -q 'Rainbow Super Tool $VER' <<<'$VOUT'"
  PLIST="$(env -u RBST_BUNDLED_DIR -u RBST_LANG RBST_DATA_DIR="$DATA" "$DEBROOT/usr/bin/rbt" plugin list 2>&1 || true)"
  check "cli deb seeds both plugins" "grep -q 'system-info' <<<'$PLIST' && grep -q 'stress-test' <<<'$PLIST'"
  SYS="$(env -u RBST_BUNDLED_DIR -u RBST_LANG RBST_DATA_DIR="$DATA" "$DEBROOT/usr/bin/rbt" sysinfo --once 2>&1 || true)"
  check "cli deb sysinfo --once works" "grep -q 'CPU model' <<<'$SYS' && grep -q 'Network' <<<'$SYS'"
  ZHS="$(env -u RBST_BUNDLED_DIR RBST_LANG=zh RBST_DATA_DIR="$DATA" "$DEBROOT/usr/bin/rbt" version 2>&1 || true)"
  check "cli deb zh runtime works" "grep -q '作者' <<<'$ZHS'"
  DEPS="$(dpkg-deb -f "$CLI_DEB" Depends)"
  check "cli deb depends only on libc/libgcc" "[[ '$DEPS' != *'libx11'* && '$DEPS' != *'libgl'* ]]"
else
  fail "cli deb present" "rbt_${VER}_amd64.deb missing"
fi

# ---------- Linux GUI .deb ----------
GUI_DEB="$(find_one "$OUT/linux" "rainbow-super-tool_${VER}_amd64.deb")"
if [[ -n "$GUI_DEB" ]]; then
  DEBROOT="$TMP/gui-deb"
  dpkg-deb -x "$GUI_DEB" "$DEBROOT"
  check "gui deb contains GUI binary" "test -x '$DEBROOT/usr/bin/rainbow-super-tool'"
  check "gui deb has no CLI binary" "! test -e '$DEBROOT/usr/bin/rbt'"
  check "gui deb has desktop entry + icon" "test -f '$DEBROOT/usr/share/applications/rainbow-super-tool.desktop' && test -f '$DEBROOT/usr/share/icons/hicolor/256x256/apps/rainbow-super-tool.png'"
  check "gui deb bundles both plugins" "test -f '$DEBROOT/usr/lib/rainbow-super-tool/plugins/system-info.rbtp' && test -f '$DEBROOT/usr/lib/rainbow-super-tool/plugins/stress-test.rbtp'"
else
  fail "gui deb present" "rainbow-super-tool_${VER}_amd64.deb missing"
fi

# ---------- Linux tarballs ----------
CLI_TGZ="$(find_one "$OUT/linux" "rbt-${VER}-linux-x64.tar.gz")"
if [[ -n "$CLI_TGZ" ]]; then
  tar -C "$TMP" -xzf "$CLI_TGZ"
  B="$TMP/rbt-${VER}-linux-x64"
  check "cli tar has rbt + plugins + docs" "test -x '$B/rbt' && test -f '$B/plugins/system-info.rbtp' && test -f '$B/README.md' && test -f '$B/plugins/stress-test/README.md' && test -f '$B/docs/plugin-development.md'"
  check "cli tar has no GUI binary" "! test -e '$B/rainbow-super-tool'"
  VOUT="$(env -u RBST_BUNDLED_DIR -u RBST_LANG RBST_DATA_DIR="$TMP/tar-cli-data" "$B/rbt" version 2>&1 || true)"
  check "cli tar rbt runs" "grep -q 'Rainbow Super Tool $VER' <<<'$VOUT'"
else
  fail "cli tar present" "rbt-${VER}-linux-x64.tar.gz missing"
fi

GUI_TGZ="$(find_one "$OUT/linux" "rainbow-super-tool-${VER}-linux-x64.tar.gz")"
if [[ -n "$GUI_TGZ" ]]; then
  tar -C "$TMP" -xzf "$GUI_TGZ"
  B="$TMP/rainbow-super-tool-${VER}-linux-x64"
  check "gui tar has GUI binary + plugins + docs" "test -x '$B/rainbow-super-tool' && test -f '$B/plugins/stress-test.rbtp' && test -f '$B/README.md'"
  check "gui tar has no CLI binary" "! test -e '$B/rbt'"
else
  fail "gui tar present" "rainbow-super-tool-${VER}-linux-x64.tar.gz missing"
fi

# ---------- Windows zips / setup ----------
WIN_CLI="$OUT/win/rbt-${VER}-win-x64.zip"
if [[ -f "$WIN_CLI" ]]; then
  LIST="$(python3 -c "import zipfile,sys; print('\n'.join(zipfile.ZipFile(sys.argv[1]).namelist()))" "$WIN_CLI")"
  check "win cli zip has rbt.exe + plugins" "grep -q 'rbt.exe' <<<'$LIST' && grep -q 'plugins/system-info.rbtp' <<<'$LIST' && grep -q 'plugins/stress-test.rbtp' <<<'$LIST'"
  check "win cli zip has no GUI exe" "! grep -q 'rainbow-super-tool.exe' <<<'$LIST'"
  python3 -c "import zipfile,sys; zipfile.ZipFile(sys.argv[1]).extract('rbt-${VER}-win-x64/rbt.exe', sys.argv[2])" "$WIN_CLI" "$TMP"
  check "win rbt.exe is PE32+" "file '$TMP/rbt-${VER}-win-x64/rbt.exe' | grep -q 'PE32+'"
else
  fail "win cli zip present" "rbt-${VER}-win-x64.zip missing"
fi

WIN_GUI="$OUT/win/rainbow-super-tool-${VER}-win-x64.zip"
if [[ -f "$WIN_GUI" ]]; then
  LIST="$(python3 -c "import zipfile,sys; print('\n'.join(zipfile.ZipFile(sys.argv[1]).namelist()))" "$WIN_GUI")"
  check "win gui zip has GUI exe + plugins + docs" "grep -q 'rainbow-super-tool.exe' <<<'$LIST' && grep -q 'plugins/stress-test.rbtp' <<<'$LIST' && grep -q 'README.md' <<<'$LIST'"
  check "win gui zip has no CLI exe" "! grep -q '/rbt.exe' <<<'$LIST'"
else
  fail "win gui zip present" "rainbow-super-tool-${VER}-win-x64.zip missing"
fi

SETUP="$OUT/win/rainbow-super-tool-${VER}-win-x64-setup.exe"
if [[ -f "$SETUP" ]]; then
  check "win GUI setup is a Windows PE executable" "file '$SETUP' | grep -Eq 'PE32(\+)? executable'"
else
  fail "win GUI setup present" "rainbow-super-tool-${VER}-win-x64-setup.exe missing"
fi

# ---------- metadata ----------
UPD="$OUT/update.json"
if [[ -f "$UPD" ]]; then
  check "update.json separates GUI and CLI assets" "python3 - '$UPD' '$VER' <<'PY'
import json,sys
d=json.load(open(sys.argv[1])); v=sys.argv[2]
plats={a['platform']: a['name'] for a in d['assets']}
assert d['version']==v, d['version']
assert plats.get('linux-x64')==f'rainbow-super-tool_{v}_amd64.deb', plats
assert plats.get('linux-x64-cli')==f'rbt_{v}_amd64.deb', plats
assert 'windows-x64' in plats and plats['windows-x64']==f'rainbow-super-tool-{v}-win-x64-setup.exe', plats
assert plats.get('windows-x64-cli')==f'rbt-{v}-win-x64.zip', plats
PY"
else
  fail "update.json present" "missing"
fi

IDX="$OUT/plugins-index.json"
if [[ -f "$IDX" ]]; then
  check "plugins-index has both plugins for both platforms" "python3 - '$IDX' <<'PY'
import json,sys
e=json.load(open(sys.argv[1]))['plugins']
pairs={(x['id'],x['platform']) for x in e}
assert {('system-info','linux-x64'),('system-info','windows-x64'),('stress-test','linux-x64'),('stress-test','windows-x64')} <= pairs, pairs
PY"
else
  fail "plugins-index.json present" "missing"
fi

if [[ -f "$OUT/SHA256SUMS" ]]; then
  check "SHA256SUMS covers every artifact" "python3 - '$OUT' <<'PY'
import hashlib,sys,pathlib
out=pathlib.Path(sys.argv[1])
sums={}
for line in (out/'SHA256SUMS').read_text().splitlines():
    if line.strip():
        h,p=line.split(None,1); sums[p.strip()]=h
files=[str(p.relative_to(out)) for d in ('linux','win','plugins') for p in (out/d).iterdir() if p.is_file()]
for rel in files:
    assert rel in sums, f'missing checksum for {rel}'
    h=hashlib.sha256((out/rel).read_bytes()).hexdigest()
    assert h==sums[rel], f'checksum mismatch for {rel}'
PY"
else
  fail "SHA256SUMS present" "missing"
fi

echo
if [[ $FAIL -eq 0 ]]; then
  echo "smoke_packages: all checks passed for v$VER"
else
  echo "smoke_packages: FAILURES for v$VER"
fi
exit $FAIL
