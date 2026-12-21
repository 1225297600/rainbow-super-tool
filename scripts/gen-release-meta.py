#!/usr/bin/env python3
"""Write release metadata for release/v<ver>/ and the repo plugin index.

  update.json      update feed consumed by `rbt update check` / the GUI Update page
  SHA256SUMS       checksums of every file in release/v<ver>/
  plugins/index.json (repo) plugin download index pointing at the GitHub Release assets
"""
import hashlib
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
REPO_URL = "https://github.com/1225297600/rainbow-super-tool"
RELEASES_URL = f"{REPO_URL}/releases/download"


def sha256(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def main() -> None:
    ver = sys.argv[1] if len(sys.argv) > 1 else "0.1.0"
    out = ROOT / "release" / f"v{ver}"
    assert out.is_dir(), f"missing {out}"
    base = f"{RELEASES_URL}/v{ver}"

    def asset(platform: str, path: Path) -> dict:
        return {
            "platform": platform,
            "name": path.name,
            "url": f"{base}/{path.name}",
            "sha256": sha256(path),
            "size": path.stat().st_size,
        }

    linux_dir, win_dir, plug_dir = out / "linux", out / "win", out / "plugins"
    assets = []
    for p in sorted(linux_dir.iterdir()) if linux_dir.is_dir() else []:
        if p.name.startswith("rainbow-super-tool_") and p.name.endswith(".deb"):
            assets.append(asset("linux-x64", p))
        elif p.name.startswith("rbt_") and p.name.endswith(".deb"):
            assets.append(asset("linux-x64-cli", p))
    for p in sorted(win_dir.iterdir()) if win_dir.is_dir() else []:
        if p.name.endswith("-setup.exe"):
            assets.append(asset("windows-x64", p))
        elif p.name.startswith("rbt-") and p.name.endswith(".zip"):
            assets.append(asset("windows-x64-cli", p))

    update = {
        "version": ver,
        "published_at": "",
        "notes": f"v{ver}: Stress Test plugin (CPU / GPU / disk / memory stress with usage, temperature, disk throughput and OS latency curves) and GPU info in System Info.",
        "assets": assets,
    }
    (out / "update.json").write_text(json.dumps(update, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")

    # SHA256SUMS for every artifact in the release dir (excluding itself)
    lines = []
    for d in [linux_dir, win_dir, plug_dir]:
        if not d.is_dir():
            continue
        for p in sorted(d.iterdir()):
            if p.is_file():
                lines.append(f"{sha256(p)}  {p.relative_to(out)}")
    (out / "SHA256SUMS").write_text("\n".join(lines) + "\n", encoding="utf-8")

    # plugin index (repo file) — one entry per platform package
    plugin_meta = {
        "system-info": (
            "System Info",
            "Hardware, resources, GPU, OS and network information with live refresh",
        ),
        "stress-test": (
            "Stress Test",
            "CPU / GPU / disk / memory stress with live usage, temperature and OS latency curves",
        ),
    }
    entries = []
    for p in sorted(plug_dir.iterdir()) if plug_dir.is_dir() else []:
        if not p.name.endswith(".rbtp"):
            continue
        plat = "linux-x64" if p.name.endswith("-linux-x64.rbtp") else (
            "windows-x64" if p.name.endswith("-windows-x64.rbtp") else "any"
        )
        pid = next((k for k in plugin_meta if p.name.startswith(k + "-")), None)
        if pid is None:
            print(f"warning: unknown plugin package {p.name}", file=sys.stderr)
            continue
        name, desc = plugin_meta[pid]
        entries.append(
            {
                "id": pid,
                "name": name,
                "version": ver,
                "description": desc,
                "url": f"{base}/{p.name}",
                "sha256": sha256(p),
                "protocol": 1,
                "platform": plat,
            }
        )
    index = {"plugins": entries}
    idx_text = json.dumps(index, indent=2, ensure_ascii=False) + "\n"
    idx_path = ROOT / "plugins" / "index.json"
    idx_path.parent.mkdir(parents=True, exist_ok=True)
    idx_path.write_text(idx_text, encoding="utf-8")
    # also published as a release asset — the binary's default index URL
    (out / "plugins-index.json").write_text(idx_text, encoding="utf-8")
    print(
        f"wrote {out/'update.json'}, {out/'SHA256SUMS'}, {idx_path}, {out/'plugins-index.json'}"
    )


if __name__ == "__main__":
    main()
