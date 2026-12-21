#!/usr/bin/env bash
# Publish release/v<ver>/ to the GitHub Releases page.
#
#   TAG_PUSH=1 bash scripts/publish-release.sh <ver>
#
# - Creates tag v<ver> and the GitHub Release (if missing)
# - Uploads every file in release/v<ver>/{linux,win,plugins} plus update.json & SHA256SUMS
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

- GUI (egui) + CLI `rbt` (menuconfig-style TUI), Linux .deb / tar.gz and Windows NSIS installer / portable zip
- Plugin host (external processes, stdio JSON-RPC); default plugins: System Info (hardware / resources / GPU / OS / network, live refresh) and Stress Test (CPU / GPU / disk / memory load, intensity + duration, live usage / temperature / disk throughput / OS latency curves)
- GPU info in System Info (nvidia-smi / sysfs / WMI); `rbt plugin action` for scripting plugin actions
- Operation log, typed confirmation for destructive operations (start stress test = simple confirm), Update page + `rbt update` commands
- v0.2.1: System Info is opened from the Plugins page (no standalone tab), Stress Test page has fixed 1 s sampling without refresh controls, uninstalling a plugin prompts to restart the program

### Install
- Linux: `sudo apt install ./rainbow-super-tool_{v}_amd64.deb` (CLI: `rbt`, GUI: `rainbow-super-tool`)
- Windows: run `rainbow-super-tool_{v}-win-x64-setup.exe` (unsigned GNU build)""")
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

for d in linux win plugins; do
  [[ -d "$OUT/$d" ]] || continue
  for f in "$OUT/$d"/*; do
    [[ -f "$f" ]] && upload "$f"
  done
done
upload "$OUT/update.json"
upload "$OUT/plugins-index.json"
upload "$OUT/SHA256SUMS"
echo "==> done: https://github.com/$REPO/releases/tag/$TAG"
