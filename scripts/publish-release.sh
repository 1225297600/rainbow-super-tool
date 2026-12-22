#!/usr/bin/env bash
# Publish release/v<ver>/ to the GitHub Releases page.
#
#   TAG_PUSH=1 bash scripts/publish-release.sh <ver>
#
# - Creates tag v<ver> and the GitHub Release (if missing)
# - Uploads every file in release/v<ver>/{linux,plugins} plus update.json & SHA256SUMS
# - Auth: token from ~/.git-credentials (https://user:TOKEN@github.com)
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
VER="${1:?usage: publish-release.sh <version>}"
TAG="v$VER"
OUT="$ROOT/release/$TAG"
REPO="1225297600/rainbow-super-tool"
test -d "$OUT" || { echo "missing $OUT (run scripts/build-all.sh $VER first)" >&2; exit 1; }

TOKEN="$(python3 - <<'PY'
import re, os
p = os.path.expanduser("~/.git-credentials")
for line in open(p):
    m = re.match(r"https://[^:]+:([^@]+)@github\.com", line.strip())
    if m:
        print(m.group(1)); break
PY
)"
test -n "$TOKEN" || { echo "no github token in ~/.git-credentials" >&2; exit 1; }

API="https://api.github.com/repos/$REPO"
AUTH=(-H "Authorization: Bearer $TOKEN" -H "Accept: application/vnd.github+json")

if [[ "${TAG_PUSH:-0}" == "1" ]]; then
  echo "==> git push (main + tag $TAG)"
  (cd "$ROOT" && git push origin main && git tag -f "$TAG" && git push -f origin "$TAG")
fi

# --- create release if missing -------------------------------------------------
RELEASE_ID="$(curl -sS "${AUTH[@]}" "$API/releases/tags/$TAG" | python3 -c 'import sys,json
try:
    d=json.load(sys.stdin); print(d.get("id") or "")
except Exception: print("")')"
if [[ -z "$RELEASE_ID" ]]; then
  echo "==> creating release $TAG"
  NOTES="$(python3 - "$VER" <<'PY'
import sys
v = sys.argv[1]
print(f"""## Rainbow Super Tool v{v}

**彩虹超级工具箱**：硬件体检、压力测试、插件扩展，图形界面 + 命令行双形态。

### 功能亮点
1. **系统信息**：架构 / CPU 型号与大小核 / 频率缓存 / 主板 BIOS、CPU·内存·磁盘·温度实时用量、GPU（型号 / 驱动 / 显存 / 占用 / 温度）、系统版本、网卡 MAC/IP/收发速率
2. **压力测试**：任选 CPU / GPU / 磁盘 / 内存加压，强度 10–100%、时长可调，实时曲线显示用量、温度、磁盘吞吐、OS 延迟
3. **设备树**：反推系统设备树——读实时 FDT/实时树、打开任意本地 `.dtb` 文件反推，或在 x86/ACPI 等没有内核设备树的主机从 DMI/命令行/内存/CPU/PCI/ACPI 探测生成近似 DTS；显示节点/属性并导出 `.dts` 文件
4. **启动记录**：列出前几次启动/重启时间，进入某次启动查看该次 journal 日志（最新日志在最上面，按 syslog 优先级着色：红=错误、橙=警告、灰=调试）
- **插件管理**：确认弹窗的 `[Y] 确认 / [N] 取消` 与确认词输入行始终可见；索引加载/插件安装后台执行不卡界面
- **插件化**：安装包默认只带系统信息插件；压力测试、设备树、启动记录在「插件」页或 `rbt plugin install` 按需安装，也可从本地 .rbtp 文件安装
- **图形界面与命令行分开打包**：GUI 安装包只含图形界面，CLI 安装包只含 `rbt`（轻量，Linux .deb 仅依赖 libc）
- **操作保护**：卸载插件需输入插件 id，应用更新需输入 INSTALL，启动压测需二次确认；全程操作日志
- **更新**：GUI 更新页与 `rbt update check / download`；应用更新为预留流程
- 文档：README 含界面截图与插件索引，插件开发指南见 docs/plugin-development.md

### 安装
- 图形界面（Linux）：`sudo apt install ./rainbow-super-tool_{v}_amd64.deb`；便携版 `rainbow-super-tool-{v}-linux-x64.tar.gz`
- 命令行（Linux）：`sudo apt install ./rbt_{v}_amd64.deb`；便携版 `rbt-{v}-linux-x64.tar.gz`
- 其他插件（压力测试 / 设备树 / 启动记录）：在「插件」页从索引安装，或下载对应的 `<id>-{v}-linux-x64.rbtp`，用 `rbt plugin install-file <path> --yes` 安装
""")
PY
)"
  BODY="$(python3 -c 'import json,sys; print(json.dumps({"tag_name": sys.argv[1], "name": "Rainbow Super Tool " + sys.argv[1], "body": sys.stdin.read(), "draft": False, "prerelease": False}))' "$TAG" <<<"$NOTES")"
  RESP="$(curl -sS -X POST "${AUTH[@]}" "$API/releases" -d "$BODY")"
  RELEASE_ID="$(python3 -c 'import sys,json; d=json.load(sys.stdin); print(d.get("id") or ""); 
import sys
if not d.get("id"): sys.stderr.write(json.dumps(d))' <<<"$RESP")"
  test -n "$RELEASE_ID" || { echo "create release failed: $RESP" >&2; exit 1; }
else
  echo "==> release $TAG exists (id $RELEASE_ID)"
fi

# --- upload assets -------------------------------------------------------------
UPLOAD="https://uploads.github.com/repos/$REPO/releases/$RELEASE_ID/assets"

# delete existing assets with the same names first (re-publish is idempotent)
EXISTING="$(curl -sS "${AUTH[@]}" "$API/releases/$RELEASE_ID/assets")"
while read -r aid aname; do
  [[ -z "${aid:-}" ]] && continue
  echo "  replace existing asset $aname"
  curl -sS -X DELETE "${AUTH[@]}" "$API/releases/assets/$aid" >/dev/null
done < <(python3 -c 'import json,sys
for a in json.loads(sys.argv[1]) if isinstance(json.loads(sys.argv[1]), list) else []:
    print(a["id"], a["name"])' "$EXISTING")

upload() {
  local file="$1" name
  name="$(basename "$file")"
  echo "  upload $name"
  local resp
  resp="$(curl -sS -X POST "${AUTH[@]}" -H "Content-Type: application/octet-stream" \
    --data-binary "@$file" "$UPLOAD?name=$name")"
  python3 -c 'import sys,json
d=json.load(sys.stdin)
if "browser_download_url" not in d: sys.stderr.write("upload failed: "+json.dumps(d)+"\n"); sys.exit(1)
print("   ->", d["browser_download_url"])' <<<"$resp"
}

for d in linux plugins; do
  [[ -d "$OUT/$d" ]] || continue
  for f in "$OUT/$d"/*; do
    [[ -f "$f" ]] && upload "$f"
  done
done
upload "$OUT/update.json"
upload "$OUT/plugins-index.json"
upload "$OUT/SHA256SUMS"
echo "==> done: https://github.com/$REPO/releases/tag/$TAG"
