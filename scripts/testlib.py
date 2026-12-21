#!/usr/bin/env python3
"""Shared helpers for Rainbow Super Tool integration tests (stdlib only).

- MockServer: local HTTP server with a plugin index, update feed, fake
  installer and streaming .rbtp files, so tests never depend on GitHub.
- TuiSession: drive the `rbt` TUI through a pty and read back rendered frames.
- env helpers with proxy/language variables stripped.
"""

from __future__ import annotations

import fcntl
import hashlib
import http.server
import json
import os
import pty
import re
import select
import signal
import socket
import struct
import subprocess
import sys
import termios
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BIN_CLI = ROOT / "target" / "debug" / "rbt"
BIN_GUI = ROOT / "target" / "debug" / "rainbow-super-tool"
BUNDLED = ROOT / "target" / "bundled"
PACKAGES = ROOT / "target" / "plugin-packages"

ANSI_RE = re.compile(r"\x1b\[[0-9;?]*[A-Za-z]")
CLEAN_ENV_KEYS = [
    "RBST_LANG",
    "RBST_PROXY",
    "HTTPS_PROXY",
    "https_proxy",
    "ALL_PROXY",
    "all_proxy",
    "HTTP_PROXY",
    "http_proxy",
    "RBST_BUNDLED_DIR",
    "RBST_INDEX_URL",
    "RBST_UPDATE_URL",
    "RBST_DATA_DIR",
    "RBST_PAGE",
]


def strip_ansi(data: bytes | str) -> str:
    if isinstance(data, bytes):
        data = data.decode("utf-8", "replace")
    return ANSI_RE.sub("", data).replace("\r", "")


def clean_env(**extra: str) -> dict[str, str]:
    env = os.environ.copy()
    for k in CLEAN_ENV_KEYS:
        env.pop(k, None)
    env.update(extra)
    return env


def sha256_bytes(b: bytes) -> str:
    return hashlib.sha256(b).hexdigest()


def wait_until(pred, timeout: float = 10.0, interval: float = 0.1) -> bool:
    deadline = time.time() + timeout
    while time.time() < deadline:
        if pred():
            return True
        time.sleep(interval)
    return False


def closed_port() -> int:
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    return port


class MockServer:
    """Local fixture server for index / update / plugin packages."""

    FAKE_FORMAT = "fake-installer-check:v1"

    def __init__(self, rbtp_dir: Path | None = None, fake_size: int = 1_500_000):
        self.rbtp_dir = rbtp_dir or PACKAGES
        size = fake_size
        seed = hashlib.sha256(b"rbt-test-installer").digest()
        blocks = []
        h = seed
        total = 0
        while total < size:
            h = hashlib.sha256(h).digest()
            chunk = (h * (64 // len(h) + 1))[:64]
            blocks.append(chunk)
            total += len(chunk)
        self.fake = b"".join(blocks)[:size]
        self.fake_sha = sha256_bytes(self.fake)
        self.requests: list[str] = []
        self.slow_delay = 1.5
        outer = self

        class Handler(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, *a):  # keep test output clean
                pass

            def _send(self, data: bytes, ctype: str = "application/octet-stream"):
                self.send_response(200)
                self.send_header("Content-Type", ctype)
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)

            def _json(self, obj):
                self._send(json.dumps(obj).encode(), "application/json")

            def do_GET(self):
                outer.requests.append(self.path)
                p = self.path.split("?")[0]
                base = f"http://127.0.0.1:{outer.port}"
                if p == "/plugins-index.json":
                    self._json({"plugins": outer.index_entries(base, bad_sha=False)})
                elif p == "/badsha-index.json":
                    self._json({"plugins": outer.index_entries(base, bad_sha=True)})
                elif p == "/update.json":
                    self._json(outer.update_payload(base, bad_sha=False))
                elif p == "/update-badsha.json":
                    self._json(outer.update_payload(base, bad_sha=True))
                elif p == "/slow-update.json":
                    time.sleep(outer.slow_delay)
                    self._json(outer.update_payload(base, bad_sha=False))
                elif p == "/fake.deb":
                    # stream in 64 KiB chunks with a small delay so the TUI/GUI
                    # can paint progress frames
                    self.send_response(200)
                    self.send_header("Content-Type", "application/octet-stream")
                    self.send_header("Content-Length", str(len(outer.fake)))
                    self.end_headers()
                    chunk = 64 * 1024
                    for i in range(0, len(outer.fake), chunk):
                        try:
                            self.wfile.write(outer.fake[i : i + chunk])
                            self.wfile.flush()
                        except (BrokenPipeError, ConnectionResetError):
                            return
                        time.sleep(0.025)
                elif p.endswith(".rbtp"):
                    pid = p.lstrip("/").removesuffix(".rbtp")
                    f = outer.rbtp_dir / f"{pid}-host.rbtp"
                    if not f.exists():
                        self.send_error(404)
                        return
                    self._send(f.read_bytes())
                else:
                    self.send_error(404)

        self.httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.port = self.httpd.server_address[1]
        self.thread = threading.Thread(target=self.httpd.serve_forever, daemon=True)
        self.thread.start()

    @property
    def base(self) -> str:
        return f"http://127.0.0.1:{self.port}"

    def index_entries(self, base: str, bad_sha: bool) -> list[dict]:
        entries = []
        for pid, name, desc in [
            ("stress-test", "Stress Test", "CPU / GPU / disk / memory stress"),
            ("system-info", "System Info", "Hardware, resources, OS and network"),
            ("device-tree", "Device Tree", "Reverse-engineer the live device tree and export .dts"),
            ("boot-log", "Boot History", "Recent boot / restart times with journal logs"),
        ]:
            f = self.rbtp_dir / f"{pid}-host.rbtp"
            if not f.exists():
                continue
            sha = sha256_bytes(f.read_bytes())
            if bad_sha:
                sha = "00" * 32
            # Both platforms are listed (like the real release index) so tests
            # can verify that only this platform's entries are shown.
            for plat, pkg in [
                ("linux-x64", f"{pid}.rbtp"),
                ("linux-arm64", f"{pid}.rbtp"),
            ]:
                entries.append(
                    {
                        "id": pid,
                        "name": name,
                        "version": "9.9.9",
                        "description": desc,
                        "url": f"{base}/{pkg}",
                        "sha256": sha,
                        "protocol": 2,
                        "platform": plat,
                    }
                )
        return entries

    def update_payload(self, base: str, bad_sha: bool) -> dict:
        sha = "00" * 32 if bad_sha else self.fake_sha
        name = "fake-bad.deb" if bad_sha else "fake.deb"
        return {
            "version": "9.9.9",
            "notes": "fixture release notes",
            "published_at": "2026-01-01",
            "assets": [
                {
                    "platform": "linux-x64",
                    "name": name,
                    "url": f"{base}/fake.deb",
                    "sha256": sha,
                },
                {
                    "platform": "linux-arm64",
                    "name": "fake-arm.deb",
                    "url": f"{base}/fake.deb",
                    "sha256": sha,
                },
            ],
        }

    def close(self):
        self.httpd.shutdown()
        self.httpd.server_close()


def install_plugin_file(data_dir: Path, plugin_id: str):
    """Install a plugin from the locally built .rbtp (test setup helper)."""
    env = clean_env(RBST_DATA_DIR=str(data_dir), RBST_BUNDLED_DIR=str(BUNDLED))
    subprocess.run(
        [str(BIN_CLI), "plugin", "install-file", str(PACKAGES / f"{plugin_id}-host.rbtp"), "--yes"],
        env=env,
        cwd=str(ROOT),
        capture_output=True,
        text=True,
        check=False,
    )


class TuiSession:
    """Drive `rbt` (no args => TUI) through a pty."""

    def __init__(
        self,
        data_dir: Path,
        env_extra: dict[str, str] | None = None,
        rows: int = 44,
        cols: int = 140,
        binary: Path | None = None,
    ):
        binary = binary or BIN_CLI
        env = clean_env(
            TERM="xterm-256color",
            RBST_DATA_DIR=str(data_dir),
            RBST_BUNDLED_DIR=str(BUNDLED),
        )
        if env_extra:
            env.update(env_extra)
        self.master, slave = pty.openpty()
        fcntl.ioctl(
            slave, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0)
        )
        self.proc = subprocess.Popen(
            [str(binary)],
            stdin=slave,
            stdout=slave,
            stderr=slave,
            env=env,
            cwd=str(ROOT),
            close_fds=True,
            preexec_fn=os.setsid,
        )
        os.close(slave)
        self.buf = bytearray()
        self.lock = threading.Lock()
        self._stop = False
        self._reader = threading.Thread(target=self._read_loop, daemon=True)
        self._reader.start()

    def _read_loop(self):
        while not self._stop:
            try:
                r, _, _ = select.select([self.master], [], [], 0.1)
            except (OSError, ValueError):
                break
            if not r:
                continue
            try:
                data = os.read(self.master, 65536)
            except OSError:
                break
            if not data:
                break
            with self.lock:
                self.buf.extend(data)

    def raw_mark(self) -> int:
        with self.lock:
            return len(self.buf)

    def text(self, since: int = 0) -> str:
        with self.lock:
            return strip_ansi(bytes(self.buf[since:]))

    def send(self, keys: str):
        os.write(self.master, keys.encode())

    def down(self, n: int = 1, pause: float = 0.12):
        for _ in range(n):
            self.send("\x1b[B")
            time.sleep(pause)

    def enter(self, pause: float = 0.2):
        self.send("\r")
        time.sleep(pause)

    def wait(self, pattern: str, timeout: float = 10.0) -> bool:
        rx = re.compile(pattern, re.S)
        return wait_until(lambda: bool(rx.search(self.text())), timeout=timeout)

    def frame(self) -> str:
        """Contents of the last full-screen frame (TUI clears before drawing)."""
        with self.lock:
            raw = bytes(self.buf)
        return strip_ansi(raw.split(b"\x1b[2J")[-1])

    def wait_frame(self, pattern: str, timeout: float = 10.0) -> bool:
        rx = re.compile(pattern, re.S)
        return wait_until(lambda: bool(rx.search(self.frame())), timeout=timeout)

    def wait_since(self, mark: int, pattern: str, timeout: float = 10.0) -> bool:
        rx = re.compile(pattern, re.S)
        return wait_until(lambda: bool(rx.search(self.text(mark))), timeout=timeout)

    def quit(self, timeout: float = 3.0):
        """Try graceful quit, then kill the process group."""
        try:
            self.send("q")
        except OSError:
            pass
        if not wait_until(lambda: self.proc.poll() is not None, timeout=timeout):
            self.kill()
        self._stop = True
        try:
            os.close(self.master)
        except OSError:
            pass

    def kill(self):
        try:
            os.killpg(os.getpgid(self.proc.pid), signal.SIGKILL)
        except (ProcessLookupError, PermissionError):
            pass
        try:
            self.proc.wait(timeout=2)
        except Exception:
            pass
        self._stop = True
