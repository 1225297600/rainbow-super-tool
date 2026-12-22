#!/usr/bin/env python3
"""CLI / TUI regression tests for Rainbow Super Tool (no GitHub needed).

Run from anywhere:  python3 scripts/test_tui.py
Prints PASS/FAIL per check and exits non-zero if any check failed.
"""

from __future__ import annotations

import json
import re
import shutil
import unicodedata
import subprocess
import sys
import tempfile
import time
import zipfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from testlib import (  # noqa: E402
    BIN_CLI,
    BUNDLED,
    PACKAGES,
    ROOT,
    MockServer,
    TuiSession,
    closed_port,
    clean_env,
    install_plugin_file,
    sha256_bytes,
    wait_until,
)

RESULTS: list[tuple[bool, str, str]] = []
# Main menu layout: 1..4 features, then basic settings starting at index 4.
MAIN_PLUGINS = 4
MAIN_UPDATE = 5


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


def display_width(s: str) -> int:
    """Terminal cell width (CJK/fullwidth = 2 cells, like the TUI assumes)."""
    return sum(2 if unicodedata.east_asian_width(c) in "WF" else 1 for c in s)


def fresh_dir(tag: str) -> Path:
    d = Path(tempfile.mkdtemp(prefix=f"rbt-test-{tag}-"))
    return d


def seed(data_dir: Path):
    """First run: seeds only the bundled default plugin (system-info)."""
    run_cli(["plugin", "list"], data_dir)


def dt_fixture(root: Path) -> Path:
    """Live device-tree directory fixture (used through RBST_DT_DIR)."""
    dt = root / "dt"
    (dt / "node@0").mkdir(parents=True)
    (dt / "model").write_bytes(b"test,board\x00")
    (dt / "compatible").write_bytes(b"acme,testboard\x00")
    (dt / "node@0" / "status").write_bytes(b"okay\x00")
    return dt


def minimal_dtb() -> bytes:
    """Minimal valid FDT blob: / { model = "file,board"; node@0 { status = "okay"; }; }"""
    import struct

    strings = b"model\x00status\x00"
    st = bytearray()

    def tok(t: int):
        st.extend(struct.pack(">I", t))

    def prop(nameoff: int, val: bytes):
        tok(3)
        st.extend(struct.pack(">II", len(val), nameoff))
        st.extend(val)
        while len(st) % 4:
            st.append(0)

    def begin(name: bytes):
        tok(1)
        st.extend(name + b"\x00")
        while len(st) % 4:
            st.append(0)

    begin(b"")
    prop(0, b"file,board\x00")
    begin(b"node@0")
    prop(6, b"okay\x00")
    tok(2)
    tok(2)
    tok(9)
    off_strings = 40
    off_struct = (off_strings + len(strings) + 3) & ~3
    totalsize = off_struct + len(st)
    blob = bytearray()
    for v in (0xD00DFEED, totalsize, off_struct, off_strings, 40, 17, 16, 0, len(strings), len(st)):
        blob.extend(struct.pack(">I", v))
    blob.extend(strings)
    blob.extend(b"\x00" * (off_struct - len(blob)))
    blob.extend(st)
    return bytes(blob)


def test_restart_hint_and_index_install(srv: MockServer):
    data = fresh_dir("index")
    seed(data)
    plist, _ = run_cli(["plugin", "list"], data)
    check("system-info" in plist.stdout and "stress-test" not in plist.stdout,
          "only system-info is bundled as default plugin", plist.stdout)
    p, _ = run_cli(["plugin", "uninstall", "system-info", "--confirm", "system-info"], data)
    check(p.returncode == 0 and "restart" in p.stdout.lower(), "cli uninstall prints restart hint", p.stdout + p.stderr)
    check(not (data / "plugins" / "system-info").exists(), "system-info removed from disk")

    tui = TuiSession(data, {"RBST_INDEX_URL": f"{srv.base}/plugins-index.json"})
    try:
        check(tui.wait_frame(r"Main Menu"), "TUI main menu renders")
        tui.down(MAIN_PLUGINS)
        tui.enter()
        check(tui.wait_frame(r"Plugins"), "TUI plugins page opens")
        # no plugins installed after the uninstall -> row 0 is "install from index"
        tui.enter()
        ok = tui.wait_frame(r"Install plugin from index(?=.*stress-test)(?=.*system-info)", 10)
        check(ok, "index page loads plugins")
        frame = tui.frame()
        # The index lists linux-x64 + linux-arm64 entries; TUI must show only this
        # platform's (1 row per plugin) and selection must line up with the rows.
        rows = re.findall(r"(stress-test|system-info|device-tree|boot-log)\s+9\.9\.9", frame)
        check(sorted(rows) == sorted(["stress-test", "system-info", "device-tree", "boot-log"]),
              "index lists one row per plugin (platform filtered)", str(rows))
        check("linux-arm64" not in frame, "other platform entries are hidden")

        # Down must land on system-info (2nd row) -> Enter opens confirm for system-info
        tui.down()
        frame = tui.frame()
        check(bool(re.search(r"❯[^\n]*system-info", frame)), "cursor reaches system-info row", frame[-300:])
        tui.enter()
        ok = tui.wait_frame(r"Install plugin.*system-info|PENDING|\[y/N\]|Install plugin", 5)
        prompt = tui.frame()
        check(ok and "system-info" in prompt, "Enter on system-info asks to install system-info", prompt[-400:])
        check("[Y] Confirm" in prompt and "[N] Cancel" in prompt,
              "simple confirm shows visible [Y]/[N] answer row", prompt[-400:])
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
        tui.down(MAIN_UPDATE)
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
    install_plugin_file(data, "stress-test")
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


def test_narrow_terminal_layout(srv: MockServer):
    """Every frame must fit the terminal: exact row count, no line wider than
    the terminal (CJK = 2 cells). Long lines used to wrap in real terminals,
    scroll the screen and corrupt frames (e.g. plugin view 'disappearing')."""
    data = fresh_dir("narrow")
    seed(data)
    install_plugin_file(data, "stress-test")
    for rows, cols in [(22, 84), (14, 60)]:
        tui = TuiSession(data, rows=rows, cols=cols)
        try:
            def fits(tag: str) -> bool:
                lines = tui.frame().splitlines()
                overflow = [l for l in lines if display_width(l) > cols]
                ok = len(lines) == rows and not overflow
                check(ok, f"{cols}x{rows} frame fits terminal ({tag})", f"lines={len(lines)} overflow={[display_width(l) for l in overflow][:3]}")
                return ok

            tui.wait_frame(r"Main Menu")
            time.sleep(0.3)
            fits("main")
            tui.down(MAIN_PLUGINS)
            tui.enter()
            tui.wait_frame(r"Plugins")
            for step in range(4):
                tui.down()
                time.sleep(0.15)
                fits(f"plugins sel {step}")
            # walk back to the first installed plugin (sorted: stress-test, system-info)
            for _ in range(4):
                tui.send("\x1b[A")
                time.sleep(0.1)
            tui.enter()
            ok = tui.wait_frame(r"Stress Test \(live\)", 8)
            check(ok, f"{cols}x{rows} plugin view opens with its own title")
            time.sleep(1.5)
            check(bool(re.search(r"Stress Test \(live\)", tui.frame())), f"{cols}x{rows} plugin view stays open (does not disappear)")
            fits("stress view")
        finally:
            tui.quit()
    shutil.rmtree(data, ignore_errors=True)


def test_plugin_confirm_prompt_visible(srv: MockServer):
    """Plugin management confirm prompts must always show the answer row (and
    the typed-token input row), even on a narrow terminal."""
    data = fresh_dir("prompt")
    seed(data)
    env = {"RBST_LANG": "en", "RBST_INDEX_URL": f"{srv.base}/plugins-index.json"}
    for rows, cols in [(22, 84), (14, 60)]:
        tui = TuiSession(data, env, rows=rows, cols=cols)
        try:
            tui.wait_frame(r"Main Menu")
            tui.down(MAIN_PLUGINS)
            tui.enter()
            tui.wait_frame(r"Plugins")
            tui.down()  # skip installed system-info -> install from index
            tui.enter()
            ok = tui.wait_frame(r"Install plugin from index(?s:.*)stress-test", 10)
            check(ok, f"{cols}x{rows} index loads asynchronously (no freeze)", tui.frame()[:300])
            tui.enter()
            ok = tui.wait_frame(r"\[Y\] Confirm", 5)
            frame = tui.frame()
            lines = frame.splitlines()
            fits = len(lines) == rows and all(display_width(l) <= cols for l in lines)
            check(fits, f"{cols}x{rows} simple confirm frame fits terminal", f"lines={len(lines)}")
            check(ok and "[N] Cancel" in frame, f"{cols}x{rows} simple confirm shows visible Y/N row", frame[-300:])
            tui.send("n")
            time.sleep(0.3)
            tui.send("\x1b")  # back to plugins page
            tui.wait_frame(r"Plugins")
            tui.down(3)  # uninstall a plugin…
            tui.enter()
            tui.wait_frame(r"Uninstall a plugin")
            tui.enter()  # uninstall system-info -> typed token prompt
            ok = tui.wait_frame(r"Type token and Enter", 5)
            frame = tui.frame()
            lines = frame.splitlines()
            fits = len(lines) == rows and all(display_width(l) <= cols for l in lines)
            check(fits, f"{cols}x{rows} typed confirm frame fits terminal", f"lines={len(lines)}")
            check(ok and "[system-info]" in frame, f"{cols}x{rows} typed confirm shows token input row", frame[-300:])
            tui.send("\x1b")
            time.sleep(0.2)
        finally:
            tui.quit()
    shutil.rmtree(data, ignore_errors=True)


def test_main_menu_numbering_and_grouping(srv: MockServer):
    """4 features numbered 1.-4. under Features, kept apart from Basic settings."""
    data = fresh_dir("menu")
    seed(data)
    tui = TuiSession(data, rows=26, cols=110)
    try:
        check(tui.wait_frame(r"Main Menu"), "TUI main menu opens")
        f = tui.frame()
        for label in ["1. System Info", "2. Stress Test", "3. Device Tree", "4. Boot History"]:
            check(label in f, f"features numbered: {label}", f[:500])
        check("── Features" in f and "── Basic settings" in f, "features / basic settings headings", f[:500])
        tail = f.split("Basic settings", 1)[1]
        check(not re.search(r"\b[0-9]+\. ", tail), "basic settings entries are not numbered", tail[:300])
        check(f.index("1. System Info") < f.index("Basic settings") < f.index("Plugins"), "features listed before / apart from basic settings")
        numbered = re.findall(r"(?m)^\s*(?:❯ )?(\d+)\. \S", f)
        check(numbered == ["1", "2", "3", "4"], "only the four features are numbered", str(numbered))
    finally:
        tui.kill()
    tui = TuiSession(data, {"RBST_LANG": "zh"}, rows=26, cols=110)
    try:
        check(tui.wait_frame(r"主菜单"), "TUI Chinese main menu opens")
        f = tui.frame()
        for label in ["1. 系统信息", "2. 压力测试", "3. 设备树", "4. 启动记录"]:
            check(label in f, f"Chinese features numbered: {label}", f[:500])
        check("── 功能" in f and "── 基本设置" in f, "Chinese headings", f[:500])
    finally:
        tui.kill()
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


def test_install_from_file_and_security(srv: MockServer):
    data = fresh_dir("fileinstall")
    seed(data)
    tui = TuiSession(data)
    try:
        tui.wait_frame(r"Main Menu")
        tui.down(MAIN_PLUGINS)
        tui.enter()
        tui.wait_frame(r"Plugins")
        # items: [system-info] [index] [install from file] [uninstall] [back]
        tui.down(2)
        tui.enter()
        check(tui.wait_frame(r"Install plugin from file"), "install-from-file page opens")
        tui.send(str(PACKAGES / "stress-test-host.rbtp"))
        time.sleep(0.2)
        tui.enter()
        ok = tui.wait_frame(r"Installed stress-test", 10)
        check(ok, "TUI installs plugin from a local .rbtp file", tui.frame()[-400:])
        check((data / "plugins" / "stress-test" / "bin").exists(), "stress-test files extracted from file install")
        check("stress-test" in tui.frame(), "plugins page lists newly installed stress-test")
    finally:
        tui.quit()

    # CLI install-file: bad packages rejected, nothing extracted
    bad = fresh_dir("badpkg")
    zip_path = bad / "evil.rbtp"
    with zipfile.ZipFile(zip_path, "w") as z:
        z.writestr("plugin.toml", 'id = "evil"\nname = "Evil"\nversion = "1"\nprotocol = 2\nexec = "bin/x"\n')
        z.writestr("../evil.txt", "x")
    p, _ = run_cli(["plugin", "install-file", str(zip_path), "--yes"], data)
    msg = (p.stderr + p.stdout).lower()
    check(p.returncode != 0 and ("unsafe" in msg or "unexpected" in msg), "path-traversal package rejected", msg[-300:])
    check(not (data / "plugins" / "evil").exists(), "rejected package leaves no files")

    old = fresh_dir("oldpkg")
    old_zip = old / "old.rbtp"
    with zipfile.ZipFile(old_zip, "w") as z:
        z.writestr("plugin.toml", 'id = "old-plugin"\nname = "Old"\nversion = "0.1.0"\nprotocol = 1\nexec = "bin/old"\n')
        z.writestr("bin/old", "#!/bin/sh\n")
    p, _ = run_cli(["plugin", "install-file", str(old_zip), "--yes"], data)
    check(p.returncode != 0 and "protocol" in (p.stderr + p.stdout).lower(), "old protocol 1 package rejected (incompatible)", p.stderr[-300:])

    # legacy protocol-1 plugin directory is ignored + reported as incompatible
    legacy = data / "plugins" / "legacy-plugin"
    (legacy / "bin").mkdir(parents=True)
    (legacy / "plugin.toml").write_text('id = "legacy-plugin"\nname = "Legacy"\nversion = "0.3.0"\nprotocol = 1\nexec = "bin/legacy"\n')
    (legacy / "bin" / "legacy").write_text("#!/bin/sh\n")
    pl, _ = run_cli(["plugin", "list", "--json"], data)
    check("legacy-plugin" not in pl.stdout, "incompatible legacy plugin not listed as installed")
    shutil.rmtree(bad, ignore_errors=True)
    shutil.rmtree(old, ignore_errors=True)
    shutil.rmtree(data, ignore_errors=True)


def test_device_tree_view_and_export(srv: MockServer):
    data = fresh_dir("dtree")
    seed(data)
    install_plugin_file(data, "device-tree")
    fixture_root = fresh_dir("dtfix")
    dt = dt_fixture(fixture_root)
    env = {"RBST_DT_DIR": str(dt)}
    tui = TuiSession(data, env)
    try:
        tui.wait_frame(r"Main Menu")
        tui.down(2)
        tui.enter()
        ok = tui.wait_frame(r"Device Tree \(DTS\) \(live\)", 8)
        check(ok, "device-tree view opens from main menu")
        frame = tui.frame()
        check("test,board" in frame and "node@0" in frame, "device tree model + top-level node shown", frame[:600])
        check("[E] Export DTS" in frame, "export action shown in view", frame[:500])
        tui.send("e")
        ok = tui.wait_frame(r"Exported DTS to", 8)
        check(ok, "pressing E exports the DTS", tui.frame()[-400:])
        exports = list((data / "exports").glob("*.dts"))
        check(len(exports) == 1, "exported .dts file created under data/exports", str(list((data / "exports").glob('*'))))
        if exports:
            text = exports[0].read_text()
            check('/dts-v1/;' in text and 'model = "test,board";' in text and 'node@0 {' in text and 'status = "okay";' in text,
                  "exported DTS contains the tree", text[:300])
    finally:
        tui.quit()

    out = data / "explicit.dts"
    p, _ = run_cli(["plugin", "action", "device-tree", "export", "--arg", json.dumps({"path": str(out)})], data, env)
    check(p.returncode == 0 and out.exists(), "CLI action device-tree export writes to explicit path", p.stderr[-300:])
    if out.exists():
        check('compatible = "acme,testboard";' in out.read_text(), "CLI exported DTS has compatible property")

    # Hosts without a kernel DT (x86/ACPI): probe fallback + open a .dtb file.
    dtb = fixture_root / "file.dtb"
    dtb.write_bytes(minimal_dtb())
    tui = TuiSession(data, {"RBST_LANG": "en"})
    try:
        tui.wait_frame(r"Main Menu")
        tui.down(2)
        tui.enter()
        ok = tui.wait_frame(r"Device Tree \(DTS\) \(live\)", 8)
        check(ok, "device-tree opens for probe fallback")
        frame = tui.frame()
        check("no device tree on this system" not in frame,
              "x86/ACPI host no longer shows a refusal, it reverse-probes", frame[:400])
        check("Open .dtb file" in frame and "Default export path" in frame,
              "reverse-probed view exposes probe source + actions", frame[:500])
        tui.send("o")
        ok = tui.wait_frame(r"Open \.dtb file:.*Enter = OK", 5)
        check(ok, "load action opens a text prompt in the TUI", tui.frame()[-300:])
        tui.send(str(dtb))
        tui.send("\r")
        ok = tui.wait_frame(r"Loaded DTB", 8)
        check(ok and "file,board" in tui.frame(), "TUI loads a .dtb file and shows its model", tui.frame()[:500])
        tui.send("e")
        ok = tui.wait_frame(r"Exported DTS to", 8)
        exported = [p.read_text() for p in (data / "exports").glob("*.dts")]
        check(ok and any('model = "file,board";' in t for t in exported),
              ".dtb loaded in TUI exports as DTS with its contents")
    finally:
        tui.quit()
    shutil.rmtree(fixture_root, ignore_errors=True)
    shutil.rmtree(data, ignore_errors=True)


def test_boot_log_view(srv: MockServer):
    """Real journalctl on the host: list boots, enter one, read logs, go back."""
    if shutil.which("journalctl") is None:
        check(True, "SKIP boot-log TUI test: journalctl not installed")
        return
    data = fresh_dir("bootlog")
    seed(data)
    install_plugin_file(data, "boot-log")
    tui = TuiSession(data, {"RBST_LANG": "en"})
    try:
        tui.wait_frame(r"Main Menu")
        tui.down(3)
        tui.enter()
        ok = tui.wait_frame(r"Boot History \(journalctl\) \(live\)", 8)
        check(ok, "boot-log view opens from main menu")
        ok = tui.wait_frame(r"boot\s+0(?s:.*)(→|Refresh boot list)", 8)
        frame = tui.frame()
        check(ok and "[F] Refresh boot list" in frame, "boot list shows entries + refresh action", frame[:600])
        check(bool(re.search(r"boot\s+-?\d+.*(CST|UTC|→)", frame)), "boot rows carry start/end times", frame[:500])
        tui.enter()  # select first boot (current)
        ok = tui.wait_frame(r"Back to boot list(?s:.*)(Boot ID|Lines)", 15)
        frame = tui.frame()
        check(ok, "Enter on a boot opens its journal log view", frame[:600])
        check("[B] Back to boot list" in frame and "[E] Errors only" in frame, "log view exposes back + errors actions", frame[:600])
        check("newest line first" in frame, "log view documents newest-first order", frame[:600])
        ts = re.findall(r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}[+-]\d{4}", frame)
        check(len(ts) >= 2 and ts[0] >= ts[-1], "journal lines are reversed (newest first)", str(ts[:3]))
        tui.send("b")
        ok = tui.wait_frame(r"Refresh boot list", 8)
        check(ok, "'b' returns to the boot list")
    finally:
        tui.quit()
    shutil.rmtree(data, ignore_errors=True)


def test_network_paths(srv: MockServer):
    data = fresh_dir("net")
    seed(data)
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

    p, dt = run_cli(["update", "check"], data, {"RBST_UPDATE_URL": f"{srv.base}/slow-update.json"})
    check(p.returncode == 0 and "9.9.9" in p.stdout and dt >= srv.slow_delay * 0.8,
          "slow feed waits and succeeds", f"dt={dt:.1f}s out={p.stdout[:120]}")

    p, _ = run_cli(["update", "download", "--yes"], data, {"RBST_UPDATE_URL": f"{srv.base}/update-badsha.json"})
    check(p.returncode != 0 and "sha256 mismatch" in (p.stderr + p.stdout).lower(), "update sha256 mismatch rejected", p.stderr[-200:])
    check(not (data / "cache" / "downloads" / "fake-bad.deb").exists(), "rejected download not kept")

    p, _ = run_cli(["update", "download", "--yes"], data, {"RBST_UPDATE_URL": f"{srv.base}/update.json"})
    check(p.returncode == 0 and "%" in p.stdout and "downloaded" in p.stdout.lower(), "cli update download prints progress", p.stdout[-200:])

    data2 = fresh_dir("net-plug")
    seed(data2)
    p, _ = run_cli(["plugin", "install", "stress-test", "--yes"], data2, {"RBST_INDEX_URL": f"{srv.base}/badsha-index.json"})
    check(p.returncode != 0 and "sha256 mismatch" in (p.stderr + p.stdout).lower(), "plugin install bad sha rejected", p.stderr[-200:])
    p, _ = run_cli(["plugin", "install", "stress-test", "--yes"], data2, {"RBST_INDEX_URL": f"{srv.base}/plugins-index.json"})
    check(p.returncode == 0 and (data2 / "plugins" / "stress-test").exists(), "plugin install via CLI index succeeds", p.stderr[-200:])
    shutil.rmtree(data, ignore_errors=True)
    shutil.rmtree(data2, ignore_errors=True)


def main() -> int:
    if not BIN_CLI.exists():
        print(f"missing {BIN_CLI}; run: cargo build -p rainbow-cli", file=sys.stderr)
        return 2
    if not (BUNDLED / "system-info-host.rbtp").exists():
        print("missing plugin packages in target/bundled; run scripts/package-plugin.sh first", file=sys.stderr)
        return 2
    for pid in ["system-info", "stress-test", "device-tree", "boot-log"]:
        if not (PACKAGES / f"{pid}-host.rbtp").exists():
            print(f"missing plugin package {pid} in target/plugin-packages", file=sys.stderr)
            return 2
    srv = MockServer()
    try:
        for fn in (
            test_restart_hint_and_index_install,
            test_update_check_and_download,
            test_stress_zh_start_stop,
            test_narrow_terminal_layout,
            test_plugin_confirm_prompt_visible,
            test_main_menu_numbering_and_grouping,
            test_language_persistence,
            test_install_from_file_and_security,
            test_device_tree_view_and_export,
            test_boot_log_view,
            test_network_paths,
        ):
            print(f"== {fn.__name__}")
            try:
                fn(srv)
            except Exception as e:
                check(False, f"{fn.__name__} raised", repr(e))
    finally:
        srv.close()
    failed = [r for r in RESULTS if not r[0]]
    print(f"\n{len(RESULTS) - len(failed)}/{len(RESULTS)} checks passed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
