#!/usr/bin/env bash
# Release-artifact smoke test (Linux x64): unpack the real installers, run the
# CLI inside them, install the index plugins from the release .rbtp files and
# verify the GUI/CLI split layout. Works offline.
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

find_one() { ls "$1"/$2 2>/dev/null | head -1 || true; }
ALL_PLUGINS=(system-info stress-test device-tree boot-log)
INDEX_PLUGINS=(stress-test device-tree boot-log)

# ---------- release plugin packages ----------
for id in "${ALL_PLUGINS[@]}"; do
  PKG="$OUT/plugins/$id-$VER-linux-x64.rbtp"
  if [[ -f "$PKG" ]]; then
    LIST="$(python3 -c "import zipfile,sys; print('\n'.join(zipfile.ZipFile(sys.argv[1]).namelist()))" "$PKG")"
    check "plugin package $id has plugin.toml + bin" "grep -q '^plugin.toml$' <<<'$LIST' && grep -q '^bin/rainbow-plugin-$id$' <<<'$LIST'"
  else
    fail "plugin package $id present" "$PKG missing"
  fi
done
check "no windows plugin packages in release" "! ls '$OUT/plugins' | grep -q 'windows'"

# ---------- Linux CLI .deb ----------
CLI_DEB="$(find_one "$OUT/linux" "rbt_${VER}_amd64.deb")"
if [[ -n "$CLI_DEB" ]]; then
  DEBROOT="$TMP/cli-deb"
  dpkg-deb -x "$CLI_DEB" "$DEBROOT"
  check "cli deb contains rbt binary" "test -x '$DEBROOT/usr/bin/rbt'"
  check "cli deb has no GUI binary" "! test -e '$DEBROOT/usr/bin/rainbow-super-tool'"
  check "cli deb bundles only system-info" "test -f '$DEBROOT/usr/lib/rainbow-super-tool/plugins/system-info.rbtp' && [[ ! -e '$DEBROOT/usr/lib/rainbow-super-tool/plugins/stress-test.rbtp' && ! -e '$DEBROOT/usr/lib/rainbow-super-tool/plugins/device-tree.rbtp' && ! -e '$DEBROOT/usr/lib/rainbow-super-tool/plugins/boot-log.rbtp' ]]"
  DATA="$TMP/cli-deb-data"
  RBT="env -u RBST_BUNDLED_DIR -u RBST_LANG RBST_DATA_DIR=$DATA $DEBROOT/usr/bin/rbt"
  VOUT="$($RBT version 2>&1 || true)"
  check "cli deb rbt version runs" "grep -q 'Rainbow Super Tool $VER' <<<'$VOUT'"
  PLIST="$($RBT plugin list 2>&1 || true)"
  check "cli deb seeds only system-info" "grep -q 'system-info' <<<'$PLIST' && ! grep -q 'stress-test' <<<'$PLIST'"
  SYS="$($RBT sysinfo --once 2>&1 || true)"
  check "cli deb sysinfo --once works" "grep -q 'CPU model' <<<'$SYS' && grep -q 'Network' <<<'$SYS'"
  ZHS="$(env -u RBST_BUNDLED_DIR RBST_LANG=zh RBST_DATA_DIR=$DATA $DEBROOT/usr/bin/rbt version 2>&1 || true)"
  check "cli deb zh runtime works" "grep -q '作者' <<<'$ZHS'"
  DEPS="$(dpkg-deb -f "$CLI_DEB" Depends)"
  check "cli deb depends only on libc/libgcc" "[[ '$DEPS' != *'libx11'* && '$DEPS' != *'libgl'* ]]"
  # install the other plugins from the release .rbtp files (the "install from file" path)
  for id in "${INDEX_PLUGINS[@]}"; do
    IO="$($RBT plugin install-file "$OUT/plugins/$id-$VER-linux-x64.rbtp" --yes 2>&1 || true)"
    check "cli deb install-file $id" "grep -q 'installed $id' <<<'$IO'"
  done
  PLIST2="$($RBT plugin list 2>&1 || true)"
  printf '%s\n' "$PLIST2" > "$TMP/plist2.txt"
  check "cli deb plugin list shows all 4 after install-file" "python3 -c 'import sys; t=open(sys.argv[1]).read(); assert all(i in t for i in sys.argv[2:])' '$TMP/plist2.txt' ${ALL_PLUGINS[*]}"
  check "only system-info is marked default" "python3 - '$TMP/plist2.txt' '$VER' <<'PY'
import sys
ls=[l for l in open(sys.argv[1]).read().splitlines() if sys.argv[2] in l]
d=[l for l in ls if '[default]' in l]
assert len(d)==1 and 'system-info' in d[0], (ls,d)
PY"
  DT="$($RBT plugin run device-tree 2>&1 || true)"
  check "device-tree plugin runs" "grep -q 'Device Tree' <<<'$DT'"
  BL="$($RBT plugin run boot-log 2>&1 || true)"
  check "boot-log plugin runs" "grep -q 'Boot History' <<<'$BL'"
  ST="$($RBT plugin run stress-test 2>&1 || true)"
  check "stress-test plugin runs" "grep -q 'Stress Test' <<<'$ST'"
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
  check "gui deb bundles only system-info" "test -f '$DEBROOT/usr/lib/rainbow-super-tool/plugins/system-info.rbtp' && [[ ! -e '$DEBROOT/usr/lib/rainbow-super-tool/plugins/stress-test.rbtp' && ! -e '$DEBROOT/usr/lib/rainbow-super-tool/plugins/device-tree.rbtp' && ! -e '$DEBROOT/usr/lib/rainbow-super-tool/plugins/boot-log.rbtp' ]]"
  check "gui deb ships all plugin docs" "for id in ${ALL_PLUGINS[*]}; do test -f \"\$DEBROOT/usr/share/doc/rainbow-super-tool/plugins/\$id/README.md\" || exit 1; done"
else
  fail "gui deb present" "rainbow-super-tool_${VER}_amd64.deb missing"
fi

# ---------- Linux tarballs ----------
CLI_TGZ="$(find_one "$OUT/linux" "rbt-${VER}-linux-x64.tar.gz")"
if [[ -n "$CLI_TGZ" ]]; then
  tar -C "$TMP" -xzf "$CLI_TGZ"
  B="$TMP/rbt-${VER}-linux-x64"
  check "cli tar has rbt + bundled plugin + docs" "test -x '$B/rbt' && test -f '$B/plugins/system-info.rbtp' && [[ ! -e '$B/plugins/stress-test.rbtp' ]] && test -f '$B/README.md' && test -f '$B/docs/plugin-development.md' && test -f '$B/docs/plugins/device-tree/README.md' && test -f '$B/docs/plugins/boot-log/README.md'"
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
  check "gui tar has GUI binary + bundled plugin + docs" "test -x '$B/rainbow-super-tool' && test -f '$B/plugins/system-info.rbtp' && [[ ! -e '$B/plugins/stress-test.rbtp' ]] && test -f '$B/README.md'"
  check "gui tar has no CLI binary" "! test -e '$B/rbt'"
else
  fail "gui tar present" "rainbow-super-tool-${VER}-linux-x64.tar.gz missing"
fi

check "no windows artifacts in release dir" "[[ ! -d '$OUT/win' ]] && ! ls '$OUT/linux' | grep -Eq 'win|exe'"

# ---------- metadata ----------
UPD="$OUT/update.json"
if [[ -f "$UPD" ]]; then
  check "update.json lists only Linux GUI/CLI assets" "python3 - '$UPD' '$VER' <<'PY'
import json,sys
d=json.load(open(sys.argv[1])); v=sys.argv[2]
plats={a['platform']: a['name'] for a in d['assets']}
assert d['version']==v, d['version']
assert plats.get('linux-x64')==f'rainbow-super-tool_{v}_amd64.deb', plats
assert plats.get('linux-x64-cli')==f'rbt_{v}_amd64.deb', plats
assert set(plats)=={'linux-x64','linux-x64-cli'}, plats
PY"
else
  fail "update.json present" "missing"
fi

IDX="$OUT/plugins-index.json"
if [[ -f "$IDX" ]]; then
  check "plugins-index lists 4 plugins for linux-x64, protocol 2" "python3 - '$IDX' '$VER' <<'PY'
import json,sys
e=json.load(open(sys.argv[1]))['plugins']; v=sys.argv[2]
assert len(e)==4, len(e)
ids={x['id'] for x in e}
assert ids=={'system-info','stress-test','device-tree','boot-log'}, ids
for x in e:
    assert x['platform']=='linux-x64', x
    assert x['protocol']==2, x
    assert x['version']==v, x
    assert f'v{v}/' in x['url'], x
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
files=[str(p.relative_to(out)) for d in ('linux','plugins') for p in (out/d).iterdir() if p.is_file()]
assert files, 'no artifacts found'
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
