#!/usr/bin/env python3
"""GUI smoke test for Rainbow Super Tool using Xvfb + XTEST + Xlib window checks.

Run through scripts/test_gui.sh (it wraps xvfb-run). Requires python3-xlib.
Checks:
  - main window launches on the Plugins page
  - clicking "Open" spawns a plugin in its OWN native window (and its process)
  - multiple plugin windows can be open at once
  - closing a plugin window shuts its plugin process down
  - toggling 中文 persists to settings.toml and the next launch starts in Chinese
"""

from __future__ import annotations

import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from testlib import (  # noqa: E402
    BIN_GUI,
    BUNDLED,
    ROOT,
    MockServer,
    clean_env,
    wait_until,
)

try:
    from Xlib import X, XK, display
    from Xlib.ext import xtest
except Exception as e:  # pragma: no cover
    print(f"SKIP GUI test: python3-xlib not available ({e})")
    sys.exit(0)

RESULTS: list[tuple[bool, str, str]] = []


def check(ok: bool, name: str, detail: str = ""):
    RESULTS.append((ok, name, detail))
    print(f"{'PASS' if ok else 'FAIL'}  {name}" + (f"  [{detail}]" if detail and not ok else ""))


d = display.Display()


def window_title(win) -> str:
    try:
        for name in ("_NET_WM_NAME", "WM_NAME"):
            atom = d.intern_atom(name)
            prop = win.get_full_property(atom, 0)
            if prop and prop.value:
                v = prop.value
                if isinstance(v, bytes):
                    return v.decode("utf-8", "ignore")
                return str(v)
    except Exception:
        pass
    return ""


def all_windows():
    out = []

    def walk(w):
        try:
            children = w.query_tree().children
        except Exception:
            return
        for c in children:
            out.append(c)
            walk(c)

    walk(d.screen().root)
    return out


def find_windows(substr: str):
    res = []
    for w in all_windows():
        t = window_title(w)
        if substr in t:
            res.append((w, t))
    return res


def wait_window(substr: str, timeout: float = 10.0):
    deadline = time.time() + timeout
    while time.time() < deadline:
        found = find_windows(substr)
        if found:
            return found[0]
        time.sleep(0.2)
    return None


def click(x: int, y: int):
    xtest.fake_input(d, X.MotionNotify, x=x, y=y)
    d.sync()
    time.sleep(0.12)
    xtest.fake_input(d, X.ButtonPress, 1)
    d.sync()
    time.sleep(0.06)
    xtest.fake_input(d, X.ButtonRelease, 1)
    d.sync()
    time.sleep(0.4)


def origin(win) -> tuple[int, int]:
    g = win.get_geometry()
    return g.x, g.y


def close_window(win):
    wm_protocols = d.intern_atom("WM_PROTOCOLS")
    wm_delete = d.intern_atom("WM_DELETE_WINDOW")
    from Xlib import protocol

    ev = protocol.event.ClientMessage(
        window=win,
        client_type=wm_protocols,
        data=(32, [wm_delete, X.CurrentTime, 0, 0, 0]),
    )
    win.send_event(ev, event_mask=X.NoEventMask)
    d.flush()


def plugin_procs(data_dir: Path, plugin_id: str) -> int:
    needle = str(data_dir).encode()
    needle2 = f"plugins/{plugin_id}".encode()
    n = 0
    for p in Path("/proc").iterdir():
        if not p.name.isdigit():
            continue
        try:
            cmd = (p / "cmdline").read_bytes()
        except Exception:
            continue
        if needle in cmd and needle2 in cmd:
            n += 1
    return n


def launch(data_dir: Path, srv: MockServer, extra_env: dict[str, str] | None = None):
    env = clean_env(
        RBST_DATA_DIR=str(data_dir),
        RBST_BUNDLED_DIR=str(BUNDLED),
        RBST_PAGE="plugins",
        RBST_INDEX_URL=f"{srv.base}/plugins-index.json",
        RBST_UPDATE_URL=f"{srv.base}/update.json",
    )
    if extra_env:
        env.update(extra_env)
    return subprocess.Popen(
        [str(BIN_GUI)], env=env, cwd=str(ROOT), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL
    )


def main() -> int:
    if not BIN_GUI.exists():
        print(f"missing {BIN_GUI}; run: cargo build -p rainbow-gui", file=sys.stderr)
        return 2
    data = Path(tempfile.mkdtemp(prefix="rbt-test-gui-"))
    srv = MockServer()
    app = None
    try:
        app = launch(data, srv)
        main_win = wait_window("Rainbow Super Tool", 12)
        check(main_win is not None, "GUI main window launches")
        if main_win is None:
            return 1
        win, title = main_win
        ox, oy = origin(win)
        geom = win.get_geometry()
        # Main window is 1180x760; "Open" buttons sit on the first two plugin rows.
        click(ox + 1060, oy + 139)
        stress = wait_window("Stress Test", 8)
        check(stress is not None, "Open stress-test spawns its own window", str(find_windows("Rainbow")))
        check(wait_until(lambda: plugin_procs(data, "stress-test") >= 1, 5), "stress-test plugin process is running")

        click(ox + 1060, oy + 197)
        sysinfo = wait_window("System Info", 8)
        check(sysinfo is not None, "Open system-info spawns a second window")
        check(wait_until(lambda: plugin_procs(data, "system-info") >= 1, 5), "system-info plugin process is running")
        plug_windows = [t for _, t in find_windows("· Rainbow Super Tool")]
        check(len(plug_windows) == 2, "two plugin windows open at once", str(plug_windows))

        if stress is not None:
            close_window(stress[0])
            gone = wait_until(lambda: not find_windows("Stress Test"), 5)
            check(gone, "closing the plugin window closes it")
            check(wait_until(lambda: plugin_procs(data, "stress-test") == 0, 5), "closing the window stops its plugin process")

        # Language toggle -> persisted + next launch starts in Chinese
        click(ox + 1160, oy + 17)
        zh_ok = wait_until(lambda: bool(find_windows("彩虹超级工具箱")), 5)
        check(zh_ok, "clicking 中文 switches the UI to Chinese")
        settings = data / "settings.toml"
        ok = settings.exists() and 'lang = "zh"' in settings.read_text(encoding="utf-8")
        check(ok, "language toggle written once to settings.toml", settings.read_text(encoding="utf-8") if settings.exists() else "missing")

        app.terminate()
        try:
            app.wait(timeout=5)
        except subprocess.TimeoutExpired:
            app.kill()
        time.sleep(0.5)

        app = launch(data, srv)
        zh = wait_window("彩虹超级工具箱", 12)
        check(zh is not None, "next launch starts in Chinese from saved setting")
    finally:
        if app is not None and app.poll() is None:
            app.terminate()
            try:
                app.wait(timeout=5)
            except Exception:
                app.kill()
        srv.close()
        shutil.rmtree(data, ignore_errors=True)
    failed = [r for r in RESULTS if not r[0]]
    print(f"\n{len(RESULTS) - len(failed)}/{len(RESULTS)} checks passed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
