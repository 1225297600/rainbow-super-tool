#!/usr/bin/env bash
# Package the Linux artifacts for release v<ver>:
#   release/v<ver>/linux/rainbow-super-tool_<ver>_amd64.deb
#   release/v<ver>/linux/rainbow-super-tool-<ver>-linux-x64.tar.gz
#   release/v<ver>/plugins/system-info-<ver>-linux-x64.rbtp
# Expects `cargo build --release -p rainbow-cli -p rainbow-gui` and
# scripts/package-plugin.sh (host) to have run already.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
VER="${1:?usage: package-linux.sh <version>}"
cd "$ROOT"

OUT="$ROOT/release/v$VER"
BIN_CLI="$ROOT/target/release/rbt"
BIN_GUI="$ROOT/target/release/rainbow-super-tool"
PLUGIN_IDS=(system-info stress-test)
test -f "$BIN_CLI" && test -f "$BIN_GUI" || { echo "missing release binaries (cargo build --release)" >&2; exit 1; }
for id in "${PLUGIN_IDS[@]}"; do
  test -f "$ROOT/target/bundled/$id-host.rbtp" || { echo "missing plugin package: $id" >&2; exit 1; }
done

STAGE="$ROOT/target/package/linux/rainbow-super-tool-$VER-linux-x64"
rm -rf "$STAGE"
mkdir -p "$STAGE/plugins" "$OUT/linux" "$OUT/plugins"

cp "$BIN_CLI" "$STAGE/rbt"
cp "$BIN_GUI" "$STAGE/rainbow-super-tool"
for id in "${PLUGIN_IDS[@]}"; do
  cp "$ROOT/target/bundled/$id-host.rbtp" "$STAGE/plugins/$id.rbtp"
  cp "$ROOT/target/bundled/$id-host.rbtp" "$OUT/plugins/$id-$VER-linux-x64.rbtp"
done
cp README.md "$STAGE/README.md"
cp LICENSE "$STAGE/LICENSE"
cp -r docs "$STAGE/docs"
for id in "${PLUGIN_IDS[@]}"; do
  mkdir -p "$STAGE/plugins/$id" "$STAGE/docs/plugins/$id"
  cp "plugins/$id/README.md" "$STAGE/plugins/$id/README.md"
  cp "plugins/$id/README.md" "$STAGE/docs/plugins/$id/README.md"
done

# ---- tar.gz ----
tar -C "$ROOT/target/package/linux" -czf "$OUT/linux/rainbow-super-tool-$VER-linux-x64.tar.gz" \
  "rainbow-super-tool-$VER-linux-x64"

# ---- .deb ----
DEB="$ROOT/target/package/deb"
rm -rf "$DEB"
mkdir -p "$DEB/DEBIAN" "$DEB/usr/bin" \
  "$DEB/usr/lib/rainbow-super-tool/plugins" \
  "$DEB/usr/share/applications" \
  "$DEB/usr/share/icons/hicolor/256x256/apps" \
  "$DEB/usr/share/doc/rainbow-super-tool"

cp "$BIN_CLI" "$DEB/usr/bin/rbt"
cp "$BIN_GUI" "$DEB/usr/bin/rainbow-super-tool"
for id in "${PLUGIN_IDS[@]}"; do
  cp "$ROOT/target/bundled/$id-host.rbtp" "$DEB/usr/lib/rainbow-super-tool/plugins/$id.rbtp"
done
cp packaging/linux/rainbow-super-tool.desktop "$DEB/usr/share/applications/"
cp assets/branding/rainbow-256.png "$DEB/usr/share/icons/hicolor/256x256/apps/rainbow-super-tool.png"
cp README.md LICENSE "$DEB/usr/share/doc/rainbow-super-tool/"
cp -r docs "$DEB/usr/share/doc/rainbow-super-tool/docs"
for id in "${PLUGIN_IDS[@]}"; do
  mkdir -p "$DEB/usr/share/doc/rainbow-super-tool/plugins/$id"
  cp "plugins/$id/README.md" "$DEB/usr/share/doc/rainbow-super-tool/plugins/$id/README.md"
done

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
Homepage: https://github.com/1225297600/rainbow-super-tool
Description: Rainbow Super Tool — cross-platform system toolbox (GUI + CLI + plugins)
 A GUI (egui) and an independent CLI (rbt, menuconfig-style TUI) that share a
 plugin host. Features such as System Info are delivered as plugins; the
 system-info plugin is bundled as the default plugin.
 The CLI can be installed and used without the GUI: rbt sysinfo / plugin / log / update.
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
