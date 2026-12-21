#!/usr/bin/env python3
"""CLI / TUI regression tests for Rainbow Super Tool (no GitHub needed).

Run from anywhere:  python3 scripts/test_tui.py
Prints PASS/FAIL per check and exits non-zero if any check failed.
"""

from __future__ import annotations

import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from testlib import (  # noqa: E402
    BIN_CLI,
    BUNDLED,
    ROOT,
    MockServer,
    TuiSession,
    closed_port,
    clean_env,
    sha256_bytes,
    wait_until,
)

RESULTS: list[tuple[bool, str, str]] = []


def check(ok: bool, name: str, detail: str = ""):
    RESULTS.append((ok, name, detail))
    print(f"{'PASS' if ok else 'FAIL'}  {name}" + (f"  [{detail}]" if detail and not ok else ""))


def run_cli(args: list[str], data_dir: Path, env: dict[str, str] | None = None, timeout: float = 30):
    e = clean_env(RBST_DATA_DIR=str(data_dir), RBST_BUNDLED_DIR=str(BUNDLED))
    if env:
        e.update(env)
    t0 = time.time()
    p = subprocess.run(
        [str(BIN_CLI)] + args, env=e, cwd=str(ROOT), capture_output=True, text=True, timeout=timeout
    )
    return p, time.time() - t0


def fresh_dir(tag: str) -> Path:
    d = Path(tempfile.mkdtemp(prefix=f"rbt-test-{tag}-"))
    return d


def seed(data_dir: Path):
    run_cli(["plugin", "list"], data_dir)


def test_restart_hint_and_index_install(srv: MockServer):
    data = fresh_dir("index")
    seed(data)
    p, _ = run_cli(["plugin", "uninstall", "system-info", "--confirm", "system-info"], data)
    check(p.returncode == 0 and "restart" in p.stdout.lower(), "cli uninstall prints restart hint", p.stdout + p.stderr)
    check(not (data / "plugins" / "system-info").exists(), "system-info removed from disk")

    tui = TuiSession(data, {"RBST_INDEX_URL": f"{srv.base}/plugins-index.json"})
    try:
        check(tui.wait_frame(r"Main Menu"), "TUI main menu renders")
        tui.down(2)
        tui.enter()
        check(tui.wait_frame(r"Plugins"), "TUI plugins page opens")
        # installed list has only stress-test after the uninstall -> sel 1 = index page
        tui.down()
        tui.enter()
        ok = tui.wait_frame(r"Install plugin from index(?=.*stress-test)(?=.*system-info).*Enter Select", 10)
        check(ok, "index page loads both plugins")
        frame = tui.frame()
        # The index lists linux + windows entries; TUI must show only this platform's
        # (1 row per plugin) and selection must line up with what is rendered.
        n_stress = len(re.findall(r"stress-test", frame))
        n_sys = len(re.findall(r"system-info", frame))
        check(n_stress == 1 and n_sys == 1, "index lists one row per plugin (platform filtered)", f"stress={n_stress} sysinfo={n_sys}")

        # Down must land on system-info (2nd row) -> Enter opens confirm for system-info
        tui.down()
        frame = tui.frame()
        check(bool(re.search(r"❯[^\n]*system-info", frame)), "cursor reaches system-info row", frame[-300:])
        tui.enter()
        ok = tui.wait_frame(r"Install plugin.*system-info|PENDING|\[y/N\]|Install plugin", 5)
        prompt = tui.frame()
        check(ok and "system-info" in prompt, "Enter on system-info asks to install system-info", prompt[-400:])
        tui.send("y")
        installed = wait_until(lambda: (data / "plugins" / "system-info" / "bin").exists(), 10)
        check(installed, "system-info installed from local index via TUI")
        check(
            any(p.endswith(".rbtp") for p in srv.requests),
            "index install fetched .rbtp from mock server",
        )
    finally:
        tui.quit()
        shutil.rmtree(data, ignore_errors=True)


def test_update_check_and_download(srv: MockServer):
    data = fresh_dir("update")
    seed(data)
    tui = TuiSession(data, {"RBST_UPDATE_URL": f"{srv.base}/update.json"})
    frames_seen: list[str] = []
    try:
        tui.wait_frame(r"Main Menu")
        tui.down(3)
        tui.enter()
        check(tui.wait_frame(r"Update"), "TUI update page opens")
        tui.enter()  # Check for updates (async)
        ok = tui.wait_frame(r"update available(?s:.*)9\.9\.9", 8)
        check(ok, "async update check reports 9.9.9", tui.frame()[-400:])

        tui.down()  # Download update
        tui.enter()
        check(tui.wait_frame(r"Download", 5), "download confirm dialog opens")
        tui.send("y")
        target = data / "cache" / "downloads" / "fake.deb"
        deadline = time.time() + 12
        saw_progress = False
        while time.time() < deadline:
            fr = tui.frame()
            frames_seen.append(fr)
            if re.search(r"Downloading.*\d+%", fr):
                saw_progress = True
            if target.exists() and target.stat().st_size == len(srv.fake):
                break
            time.sleep(0.05)
        check(saw_progress, "download shows progress frames in TUI", str(len(frames_seen)))
        ok = target.exists() and sha256_bytes(target.read_bytes()) == srv.fake_sha
        check(ok, "downloaded installer saved and sha256 matches")
        check(tui.wait_frame(r"Downloaded", 5), "TUI reports Downloaded path")
    finally:
        tui.quit()
        shutil.rmtree(data, ignore_errors=True)


def test_stress_zh_start_stop(srv: MockServer):
    data = fresh_dir("stress")
    seed(data)
    tui = TuiSession(data, {"RBST_LANG": "zh"})
    try:
        check(tui.wait_frame(r"主菜单"), "TUI renders Chinese main menu with RBST_LANG=zh")
        tui.down()  # Stress Test
        tui.enter()
        check(tui.wait_frame(r"\[x\] CPU(?s:.*)强度"), "stress page opens (zh)")
        tui.down(6)  # Start row (rows 0-3 targets, 4 intensity, 5 duration, 6 Start)
        tui.enter()
        check(tui.wait_frame(r"启动压力测试"), "stress start confirm shows in Chinese")
        tui.send("y")
        ok = tui.wait_frame(r"运行中|\brunning\b", 10)
        check(ok, "stress reports running in Chinese UI", tui.frame()[-500:])
        tui.down()  # Stop row
        tui.enter()
        ok = tui.wait_frame(r"已停止|stopped", 10)
        check(ok, "stress stops from TUI", tui.frame()[-500:])
    finally:
        tui.quit()
        shutil.rmtree(data, ignore_errors=True)


def test_language_persistence(srv: MockServer):
    data = fresh_dir("lang")
    seed(data)
    tui = TuiSession(data)
    try:
        tui.wait_frame(r"Main Menu")
        tui.send("L")
        check(tui.wait_frame(r"主菜单"), "L toggles TUI language to Chinese")
        tui.quit()
    finally:
        tui.kill()
    settings = (data / "settings.toml").read_text(encoding="utf-8")
    check('lang = "zh"' in settings, "language toggle written to settings.toml", settings)

    p, _ = run_cli(["version"], data)
    check("作者" in p.stdout, "next launch starts in Chinese from saved setting", p.stdout[:200])
    p, _ = run_cli(["version"], data, {"RBST_LANG": "en"})
    check("Author" in p.stdout, "RBST_LANG=en overrides saved language for one run", p.stdout[:200])
    p, _ = run_cli(["version"], data)
    check("作者" in p.stdout, "env override is not persisted", p.stdout[:200])
    shutil.rmtree(data, ignore_errors=True)


def test_network_paths(srv: MockServer):
    data = fresh_dir("net")
    seed(data)
    # connection refused -> quick, actionable error with proxy hint
    p, dt = run_cli(
        ["update", "check"],
        data,
        {"RBST_UPDATE_URL": f"http://127.0.0.1:{closed_port()}/update.json"},
        timeout=20,
    )
    msg = (p.stderr + p.stdout).lower()
    check(p.returncode != 0, "unreachable feed returns non-zero")
    check(dt < 12, "unreachable feed fails fast (<12s)", f"{dt:.1f}s")
    check("hint" in msg and "proxy" in msg, "unreachable feed error carries proxy hint", msg[-300:])

    # slow feed: must wait for response instead of failing early
    p, dt = run_cli(["update", "check"], data, {"RBST_UPDATE_URL": f"{srv.base}/slow-update.json"})
    check(p.returncode == 0 and "9.9.9" in p.stdout and dt >= srv.slow_delay * 0.8,
          "slow feed waits and succeeds", f"dt={dt:.1f}s out={p.stdout[:120]}")

    # bad sha for update -> rejected, nothing written
    p, _ = run_cli(["update", "download", "--yes"], data, {"RBST_UPDATE_URL": f"{srv.base}/update-badsha.json"})
    check(p.returncode != 0 and "sha256 mismatch" in (p.stderr + p.stdout).lower(), "update sha256 mismatch rejected", p.stderr[-200:])
    check(not (data / "cache" / "downloads" / "fake-bad.deb").exists(), "rejected download not kept")

    # CLI progress output (non-tty -> 10% steps)
    p, _ = run_cli(["update", "download", "--yes"], data, {"RBST_UPDATE_URL": f"{srv.base}/update.json"})
    check(p.returncode == 0 and "%" in p.stdout and "downloaded" in p.stdout.lower(), "cli update download prints progress", p.stdout[-200:])

    # plugin install: bad sha rejected
    data2 = fresh_dir("net-plug")
    run_cli(["plugin", "uninstall", "system-info", "--confirm", "system-info"], data2) if False else None
    seed(data2)
    p, _ = run_cli(["plugin", "install", "system-info", "--yes"], data2, {"RBST_INDEX_URL": f"{srv.base}/badsha-index.json"})
    check(p.returncode != 0 and "sha256 mismatch" in (p.stderr + p.stdout).lower(), "plugin install bad sha rejected", p.stderr[-200:])
    # already installed -> uninstall then good install via CLI index
    run_cli(["plugin", "uninstall", "system-info", "--confirm", "system-info"], data2)
    p, _ = run_cli(["plugin", "install", "system-info", "--yes"], data2, {"RBST_INDEX_URL": f"{srv.base}/plugins-index.json"})
    check(p.returncode == 0 and (data2 / "plugins" / "system-info").exists(), "plugin install via CLI index succeeds", p.stderr[-200:])
    shutil.rmtree(data, ignore_errors=True)
    shutil.rmtree(data2, ignore_errors=True)


def main() -> int:
    if not BIN_CLI.exists():
        print(f"missing {BIN_CLI}; run: cargo build -p rainbow-cli", file=sys.stderr)
        return 2
    if not (BUNDLED / "system-info-host.rbtp").exists():
        print("missing plugin packages in target/bundled; run scripts/package-plugin.sh first", file=sys.stderr)
        return 2
    srv = MockServer()
    try:
        for fn in (
            test_restart_hint_and_index_install,
            test_update_check_and_download,
            test_stress_zh_start_stop,
            test_language_persistence,
            test_network_paths,
        ):
            print(f"== {fn.__name__}")
            try:
                fn(srv)
            except Exception as e:  # keep going, report as failure
                check(False, f"{fn.__name__} raised", repr(e))
    finally:
        srv.close()
    failed = [r for r in RESULTS if not r[0]]
    print(f"\n{len(RESULTS) - len(failed)}/{len(RESULTS)} checks passed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
