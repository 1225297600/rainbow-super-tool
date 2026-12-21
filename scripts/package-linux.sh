#!/usr/bin/env bash
# Package the Linux artifacts for release v<ver> — GUI and CLI are separate:
#   release/v<ver>/linux/rainbow-super-tool_<ver>_amd64.deb       (GUI only)
#   release/v<ver>/linux/rainbow-super-tool-<ver>-linux-x64.tar.gz
#   release/v<ver>/linux/rbt_<ver>_amd64.deb                      (CLI only)
#   release/v<ver>/linux/rbt-<ver>-linux-x64.tar.gz
#   release/v<ver>/plugins/<id>-<ver>-linux-x64.rbtp
# Expects `cargo build --release -p rainbow-cli -p rainbow-gui` and
# scripts/package-plugin.sh (host) to have run already.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
VER="${1:?usage: package-linux.sh <version>}"
cd "$ROOT"

OUT="$ROOT/release/v$VER"
BIN_CLI="$ROOT/target/release/rbt"
BIN_GUI="$ROOT/target/release/rainbow-super-tool"
PLUGIN_IDS=(system-info stress-test device-tree boot-log)
# Only system-info ships inside the installers; the rest install from the index.
BUNDLED_IDS=(system-info)
test -f "$BIN_CLI" && test -f "$BIN_GUI" || { echo "missing release binaries (cargo build --release)" >&2; exit 1; }
pkg_path() {
  local id="$1"
  for b in "${BUNDLED_IDS[@]}"; do
    if [[ "$b" == "$id" ]]; then echo "$ROOT/target/bundled/$id-host.rbtp"; return; fi
  done
  echo "$ROOT/target/plugin-packages/$id-host.rbtp"
}
for id in "${PLUGIN_IDS[@]}"; do
  test -f "$(pkg_path "$id")" || { echo "missing plugin package: $id" >&2; exit 1; }
done

mkdir -p "$OUT/linux" "$OUT/plugins"

# shared docs + bundled plugin packages for a staging directory
stage_common() {
  local stage="$1"
  mkdir -p "$stage/plugins"
  cp README.md "$stage/README.md"
  cp LICENSE "$stage/LICENSE"
  cp -r docs "$stage/docs"
  for id in "${BUNDLED_IDS[@]}"; do
    cp "$ROOT/target/bundled/$id-host.rbtp" "$stage/plugins/$id.rbtp"
  done
  for id in "${PLUGIN_IDS[@]}"; do
    mkdir -p "$stage/docs/plugins/$id"
    cp "plugins/$id/README.md" "$stage/docs/plugins/$id/README.md"
    if [[ "$id" == "$(BUNDLED_IDS[0])" ]] || [[ " ${BUNDLED_IDS[*]} " == *" $id "* ]]; then
      mkdir -p "$stage/plugins/$id"
      cp "plugins/$id/README.md" "$stage/plugins/$id/README.md"
    fi
  done
}

deb_docs() {
  local debroot="$1" docdir="$2"
  cp README.md LICENSE "$docdir/"
  cp -r docs "$docdir/docs"
  for id in "${PLUGIN_IDS[@]}"; do
    mkdir -p "$docdir/plugins/$id"
    cp "plugins/$id/README.md" "$docdir/plugins/$id/README.md"
  done
}

# ---- plugin packages for the release page ------------------------------------
for id in "${PLUGIN_IDS[@]}"; do
  cp "$(pkg_path "$id")" "$OUT/plugins/$id-$VER-linux-x64.rbtp"
done

# ============================== CLI only ======================================
CLI_STAGE="$ROOT/target/package/linux/rbt-$VER-linux-x64"
rm -rf "$CLI_STAGE"
mkdir -p "$CLI_STAGE"
stage_common "$CLI_STAGE"
cp "$BIN_CLI" "$CLI_STAGE/rbt"
tar -C "$ROOT/target/package/linux" -czf "$OUT/linux/rbt-$VER-linux-x64.tar.gz" \
  "rbt-$VER-linux-x64"

DEB="$ROOT/target/package/deb-rbt"
rm -rf "$DEB"
mkdir -p "$DEB/DEBIAN" "$DEB/usr/bin" \
  "$DEB/usr/lib/rainbow-super-tool/plugins" \
  "$DEB/usr/share/doc/rbt"
cp "$BIN_CLI" "$DEB/usr/bin/rbt"
for id in "${BUNDLED_IDS[@]}"; do
  cp "$ROOT/target/bundled/$id-host.rbtp" "$DEB/usr/lib/rainbow-super-tool/plugins/$id.rbtp"
done
deb_docs "$DEB" "$DEB/usr/share/doc/rbt"

INSTALL_KB=$(du -sk "$DEB/usr" | cut -f1)
cat > "$DEB/DEBIAN/control" <<EOF
Package: rbt
Version: $VER
Section: utils
Priority: optional
Architecture: amd64
Maintainer: zzl+why <1225297600@qq.com>
Installed-Size: $INSTALL_KB
Depends: libc6 (>= 2.34), libgcc-s1
Homepage: https://github.com/1225297600/rainbow-super-tool
Description: Rainbow Super Tool CLI (rbt) — menuconfig-style TUI toolbox
 Command-line toolbox: system info, stress test and plugin management in a
 menuconfig-style terminal UI. Bundled plugin: system-info; stress-test, device-tree and
 boot-log install on demand from the plugin index.
 Works without the GUI; the GUI is packaged separately.
EOF
dpkg-deb --root-owner-group --build "$DEB" "$OUT/linux/rbt_${VER}_amd64.deb"

# ============================== GUI only ======================================
GUI_STAGE="$ROOT/target/package/linux/rainbow-super-tool-$VER-linux-x64"
rm -rf "$GUI_STAGE"
mkdir -p "$GUI_STAGE"
stage_common "$GUI_STAGE"
cp "$BIN_GUI" "$GUI_STAGE/rainbow-super-tool"
tar -C "$ROOT/target/package/linux" -czf "$OUT/linux/rainbow-super-tool-$VER-linux-x64.tar.gz" \
  "rainbow-super-tool-$VER-linux-x64"

DEB="$ROOT/target/package/deb-gui"
rm -rf "$DEB"
mkdir -p "$DEB/DEBIAN" "$DEB/usr/bin" \
  "$DEB/usr/lib/rainbow-super-tool/plugins" \
  "$DEB/usr/share/applications" \
  "$DEB/usr/share/icons/hicolor/256x256/apps" \
  "$DEB/usr/share/doc/rainbow-super-tool"
cp "$BIN_GUI" "$DEB/usr/bin/rainbow-super-tool"
for id in "${BUNDLED_IDS[@]}"; do
  cp "$ROOT/target/bundled/$id-host.rbtp" "$DEB/usr/lib/rainbow-super-tool/plugins/$id.rbtp"
done
cp packaging/linux/rainbow-super-tool.desktop "$DEB/usr/share/applications/"
cp assets/branding/rainbow-256.png "$DEB/usr/share/icons/hicolor/256x256/apps/rainbow-super-tool.png"
deb_docs "$DEB" "$DEB/usr/share/doc/rainbow-super-tool"

INSTALL_KB=$(du -sk "$DEB/usr" | cut -f1)
cat > "$DEB/DEBIAN/control" <<EOF
Package: rainbow-super-tool
Version: $VER
Section: utils
Priority: optional
Architecture: amd64
Maintainer: zzl+why <1225297600@qq.com>
Installed-Size: $INSTALL_KB
Depends: libc6 (>= 2.34), libgcc-s1, libx11-6, libxcursor1, libxrandr2, libxi6, libxkbcommon0, libgl1, libegl1, libfontconfig1
Recommends: xdg-utils
Suggests: rbt
Homepage: https://github.com/1225297600/rainbow-super-tool
Description: Rainbow Super Tool — cross-platform system toolbox (GUI)
 Graphical toolbox: system info, stress test, plugin management, operation log
 and updates. Bundled plugin: system-info; stress-test, device-tree and boot-log
 install on demand from the plugin index.
 The command-line interface is packaged separately (rbt).
EOF

cat > "$DEB/DEBIAN/postrm" <<'EOF'
#!/bin/sh
set -e
# keep user data (~/.local/share/rainbow-super-tool); only refresh launcher caches
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database -q /usr/share/applications || true
fi
exit 0
EOF
chmod 755 "$DEB/DEBIAN/postrm"

dpkg-deb --root-owner-group --build "$DEB" "$OUT/linux/rainbow-super-tool_${VER}_amd64.deb"
echo "linux packages written to $OUT/linux"
