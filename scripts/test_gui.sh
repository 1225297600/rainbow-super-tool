#!/usr/bin/env bash
# GUI smoke test wrapper: needs Xvfb + xvfb-run + python3-xlib.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

if ! command -v xvfb-run >/dev/null 2>&1; then
  echo "SKIP GUI test: xvfb-run not installed"
  exit 0
fi
python3 - <<'PY' >/dev/null 2>&1 || { echo "SKIP GUI test: python3-xlib not installed"; exit 0; }
import Xlib
PY

xvfb-run -a -s "-screen 0 1400x950x24" python3 scripts/test_gui.py
