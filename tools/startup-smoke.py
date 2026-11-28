#!/usr/bin/env python3
"""Start the app the way people do, draw a frame and quit, on Linux and macOS.

The same check as tools/windows-startup-smoke.ps1: each case starts the app with a fresh
settings folder and the control channel on, takes a screenshot through it (the first frame on
screen), quits through it, and passes when the app exits cleanly with no crash report. It prints
the time from start to the first frame, for comparing our own window runner (the default) with
eframe's (`SOLIDCRAFT_WINDOW_RUNNER=eframe`).

Usage: startup-smoke.py APP [--runs N]
On Linux without a display, run it under `xvfb-run -a`.
"""

import json
import os
import pathlib
import shutil
import socket
import subprocess
import sys
import tempfile
import time

CASES = [
    ("default (our own window runner)", {}),
    ("eframe window runner", {"SOLIDCRAFT_WINDOW_RUNNER": "eframe"}),
]


def free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def run_case(app: str, name: str, extra: dict) -> tuple[bool, str, float]:
    root = pathlib.Path(tempfile.mkdtemp(prefix="solidcraft-startup-"))
    try:
        home = root / "home"
        crashes = root / "crashes"
        home.mkdir()
        crashes.mkdir()
        port = free_port()
        token = "5ca1ab1e" * 4  # the app takes 32 hex characters or more
        env = dict(os.environ)
        env.update({
            "HOME": str(home),
            "XDG_CONFIG_HOME": str(home / ".config"),
            "XDG_DATA_HOME": str(home / ".local" / "share"),
            "SOLIDCRAFT_CRASH_DIR": str(crashes),
            "SOLIDCRAFT_CONTROL_TOKEN": token,
        })
        env.pop("SOLIDCRAFT_WINDOW_RUNNER", None)
        env.update(extra)
        start = time.monotonic()
        # The app's output goes to a file: a pipe nobody reads would fill and stall it.
        log = open(root / "app.log", "w")
        proc = subprocess.Popen([app, "--sample", "--control", str(port)], env=env, stdout=log, stderr=subprocess.STDOUT)
        ok, why, first = False, "", 0.0
        try:
            sock = None
            deadline = time.monotonic() + 180
            while sock is None and time.monotonic() < deadline and proc.poll() is None:
                try:
                    sock = socket.create_connection(("127.0.0.1", port), timeout=2)
                except OSError:
                    time.sleep(0.5)
            if sock is None:
                raise RuntimeError(f"no control channel (exited: {proc.poll() is not None})")
            sock.settimeout(120)
            reader = sock.makefile("r")
            shot = root / "shot.png"
            sock.sendall((json.dumps({"id": 1, "token": token, "method": "ui.screenshot", "params": {"path": str(shot)}}) + "\n").encode())
            reply = reader.readline()
            if '"ok":true' not in reply.replace(" ", "") or not shot.exists():
                raise RuntimeError(f"no frame drawn: {reply.strip()}")
            first = (time.monotonic() - start) * 1000
            sock.sendall((json.dumps({"id": 2, "method": "app.quit", "params": {"force": True}}) + "\n").encode())
            reader.readline()
            sock.close()
            code = proc.wait(timeout=60)
            if code != 0:
                raise RuntimeError(f"exit code {code}")
            ok = True
        except Exception as e:  # noqa: BLE001 - every failure is reported as the case's
            why = str(e)
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait()
        log.close()
        err = (root / "app.log").read_text(errors="replace")
        if ok and any(crashes.rglob("report.json")):
            ok, why = False, "a crash report was written"
        if not ok:
            print(err[-4000:])
        return ok, why, first
    finally:
        shutil.rmtree(root, ignore_errors=True)


def main() -> int:
    if len(sys.argv) < 2:
        print(__doc__)
        return 2
    app = sys.argv[1]
    runs = int(sys.argv[sys.argv.index("--runs") + 1]) if "--runs" in sys.argv else 1
    failed = []
    for name, extra in CASES:
        times = []
        for _ in range(runs):
            ok, why, first = run_case(app, name, extra)
            if not ok:
                print(f"FAIL: {name}: {why}")
                failed.append(name)
                break
            times.append(first)
        if times:
            print(f"PASS: {name}: start to first frame {', '.join(f'{t:.0f}' for t in times)} ms")
    if failed:
        print("failed: " + ", ".join(failed))
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
