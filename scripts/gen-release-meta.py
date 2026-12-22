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

PLUGIN_META = {
    "system-info": (
        "System Info",
        "Hardware, resources, GPU, OS and network information with live refresh",
    ),
    "stress-test": (
        "Stress Test",
        "CPU / GPU / disk / memory stress with live usage, temperature and OS latency curves",
    ),
    "device-tree": (
        "Device Tree",
        "Reverse-engineer the live device tree (FDT) and export it as a .dts file",
    ),
    "boot-log": (
        "Boot History",
        "Recent boot / restart times with each boot's journal logs",
    ),
}


def sha256(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def main() -> None:
    ver = sys.argv[1] if len(sys.argv) > 1 else "0.4.1"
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

    linux_dir, plug_dir = out / "linux", out / "plugins"
    assets = []
    for p in sorted(linux_dir.iterdir()) if linux_dir.is_dir() else []:
        if p.name.startswith("rainbow-super-tool_") and p.name.endswith(".deb"):
            assets.append(asset("linux-x64", p))
        elif p.name.startswith("rbt_") and p.name.endswith(".deb"):
            assets.append(asset("linux-x64-cli", p))

    update = {
        "version": ver,
        "published_at": "",
        "notes": (
            f"v{ver}: system info, stress test, device tree (DTS export) and boot history plugins; "
            "GUI and CLI packaged separately (Linux x64)."
        ),
        "assets": assets,
    }
    (out / "update.json").write_text(
        json.dumps(update, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
    )

    # SHA256SUMS for every artifact in the release dir (excluding itself)
    lines = []
    for d in [linux_dir, plug_dir]:
        if not d.is_dir():
            continue
        for p in sorted(d.iterdir()):
            if p.is_file():
                lines.append(f"{sha256(p)}  {p.relative_to(out)}")
    (out / "SHA256SUMS").write_text("\n".join(lines) + "\n", encoding="utf-8")

    # plugin index (repo file) — linux-x64 packages only
    entries = []
    for p in sorted(plug_dir.iterdir()) if plug_dir.is_dir() else []:
        if not p.name.endswith(".rbtp"):
            continue
        if not p.name.endswith("-linux-x64.rbtp"):
            print(f"warning: non linux-x64 package ignored: {p.name}", file=sys.stderr)
            continue
        pid = next((k for k in PLUGIN_META if p.name.startswith(k + "-")), None)
        if pid is None:
            print(f"warning: unknown plugin package {p.name}", file=sys.stderr)
            continue
        name, desc = PLUGIN_META[pid]
        entries.append(
            {
                "id": pid,
                "name": name,
                "version": ver,
                "description": desc,
                "url": f"{base}/{p.name}",
                "sha256": sha256(p),
                "protocol": 2,
                "platform": "linux-x64",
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
