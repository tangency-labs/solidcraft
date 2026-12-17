"""The docking scenario on the desktop: SolidCraft's app with its control port, docking FieldCraft's
app, which takes its own control port from the environment SolidCraft starts it with. The host's
requests go to SolidCraft's port, the guest's to FieldCraft's, wherever FieldCraft shows.

python3 -I desktop.py <solidcraft> <fieldcraft> <out dir> [scenario.json]

Run it on a display of its own (run-desktop.sh starts a headless Weston). The apps keep their
settings, token and caches under <out dir>/home. Exit status 0 when every test passed.
"""

import json
import os
import secrets
import socket
import subprocess
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import scenario  # noqa: E402

# Ports of this run's own, away from the apps' defaults and from any preview server's.
HOST_PORT = 27941
GUEST_PORT = 27942
# A request that does not answer within this is the app's fault, reported as its reply.
REQUEST_WAIT = 300
# How long SolidCraft may take to open its window and its control port.
START_WAIT = 300


class Channel:
    """One app's control port: JSON lines, one request at a time, with a token on the first."""

    def __init__(self, port, token):
        self.port = port
        self.token = token
        self.sock = None
        self.buf = b""
        self.next_id = 0

    def connect(self):
        self.sock = socket.create_connection(("127.0.0.1", self.port), timeout=REQUEST_WAIT)
        self.buf = b""

    def request(self, method, params):
        if self.sock is None:
            try:
                self.connect()
            except OSError as e:
                return {"ok": False, "error": f"port {self.port}: {e}"}
        self.next_id += 1
        message = {"id": self.next_id, "method": method, "params": params}
        if self.token is not None:
            message["token"] = self.token
        try:
            self.sock.sendall(json.dumps(message).encode() + b"\n")
            while True:
                while b"\n" not in self.buf:
                    chunk = self.sock.recv(1 << 16)
                    if not chunk:
                        raise ConnectionError("closed")
                    self.buf += chunk
                line, self.buf = self.buf.split(b"\n", 1)
                reply = json.loads(line)
                if reply.get("id") == self.next_id:
                    return {key: reply[key] for key in ("ok", "result", "error") if key in reply}
        except (OSError, ConnectionError, ValueError) as e:
            self.sock = None
            return {"ok": False, "error": f"port {self.port}: {e}"}


class Desktop:
    """The scenario's driver on the desktop: SolidCraft started by `start`, with its environment."""

    def __init__(self, token, program, env, out):
        self.host_channel = Channel(HOST_PORT, token)
        self.guest_channel = Channel(GUEST_PORT, None)
        self.program = program
        self.env = env
        self.out = out
        self.solidcraft = None

    def start(self):
        """Start SolidCraft and wait for its control port; whether it opened."""
        log = open(os.path.join(self.out, "solidcraft.log"), "a")
        self.solidcraft = subprocess.Popen([self.program, "--control", str(HOST_PORT)], env=self.env, stdout=log, stderr=subprocess.STDOUT)
        self.host_channel.sock = None
        self.guest_channel.sock = None
        end = time.time() + START_WAIT
        while not self.host("ui.inspect", {}).get("ok"):
            if time.time() > end or self.solidcraft.poll() is not None:
                return False
            time.sleep(1)
        return True

    def stop(self):
        if self.solidcraft is None:
            return
        self.solidcraft.terminate()
        try:
            self.solidcraft.wait(30)
        except subprocess.TimeoutExpired:
            self.solidcraft.kill()

    def restart(self):
        """Quit SolidCraft as its user does (it keeps its preferences), and start it again."""
        self.host("app.quit", {"ask": False, "force": True})
        try:
            self.solidcraft.wait(START_WAIT)
        except subprocess.TimeoutExpired:
            return False
        return self.start()

    def host(self, method, params):
        reply = self.host_channel.request(method, params)
        # A request SolidCraft hands to the app inside (`app.dock.*`) answers when the app does: past
        # the channel's wait it says so, and its answer comes from `control.pending`.
        if not reply.get("ok") and str(reply.get("error", "")).startswith("timeout:") and "control.pending" in reply["error"]:
            end = time.time() + REQUEST_WAIT
            while time.time() < end:
                pending = self.host_channel.request("control.pending", {})
                result = pending.get("result") or {}
                if result.get("done"):
                    return result["reply"]
                if result.get("pending") is None:
                    break
                time.sleep(0.1)
        return reply

    def guest(self, method, params):
        return self.guest_channel.request(method, params)

    def screenshot(self, name):
        """The host's window as the user sees it (its control channel's `ui.screenshot`), written
        to `name` in the run's folder."""
        path = os.path.join(self.out, name)
        reply = self.host("ui.screenshot", {"path": path})
        if not reply.get("ok"):
            raise RuntimeError(f"ui.screenshot: {reply.get('error')}")
        with open(path, "rb") as f:
            return f.read()

    def drag(self, x0, y0, x1, y1):
        """A middle drag from (x0, y0) to (x1, y1) in the host's window points, as the user's
        mouse makes it (the host's control channel's `ui.drag`)."""
        reply = self.host("ui.drag", {"x0": x0, "y0": y0, "x1": x1, "y1": y1, "button": "middle", "steps": 20})
        if not reply.get("ok"):
            raise RuntimeError(f"ui.drag: {reply.get('error')}")
        # The window takes the queued input a frame at a time: the drag is over once it has all.
        end = time.time() + REQUEST_WAIT
        while (self.host("ui.inspect", {}).get("result") or {}).get("input_pending", 0) > 0:
            if time.time() > end:
                raise RuntimeError("the window did not take the drag")
            time.sleep(0.1)

    def open_design(self, path):
        """Open the design file at `path` in a tab of its own, as File › Open does. A large design
        is still opening when the channel's wait ends: what it brings is read from the logs."""
        reply = self.host_channel.request("engine.execute", {"command": "doc.open", "params": {"path": path, "new_tab": True}})
        if not reply.get("ok") and not str(reply.get("error", "")).startswith("timeout:"):
            raise RuntimeError(f"doc.open: {reply.get('error')}")

    def close_guest_window(self):
        """Close the guest's window of its own as its user does (its title bar's close)."""
        reply = self.guest("app.quit", {})
        if not reply.get("ok"):
            raise RuntimeError(f"app.quit: {reply.get('error')}")

    def logged(self):
        """Every line the apps logged so far: SolidCraft's output and its log, and FieldCraft's log."""
        lines = []
        for path in ("solidcraft.log", "home/.local/share/solidcraft/logs/solidcraft.log", "tmp/fieldcraft-automation/logs/fieldcraft.log"):
            try:
                with open(os.path.join(self.out, path), errors="replace") as f:
                    lines.extend(f.read().splitlines())
            except FileNotFoundError:
                pass
        return lines

    def guest_instance(self):
        """FieldCraft's process: SolidCraft's child."""
        children = subprocess.run(["pgrep", "-P", str(self.solidcraft.pid)], capture_output=True, text=True).stdout.split()
        return f"process {','.join(children) or 'none'}"


def main():
    solidcraft, fieldcraft, out = sys.argv[1], sys.argv[2], os.path.abspath(sys.argv[3])
    path = sys.argv[4] if len(sys.argv) > 4 else os.path.join(os.path.dirname(os.path.abspath(__file__)), "docking.json")
    with open(path) as f:
        steps = json.load(f)
    home = f"{out}/home"
    os.makedirs(home, exist_ok=True)
    token = secrets.token_hex(32)
    env = dict(os.environ)
    env.update({
        "HOME": home,
        "XDG_CONFIG_HOME": f"{home}/.config",
        "XDG_DATA_HOME": f"{home}/.local/share",
        "XDG_CACHE_HOME": f"{home}/.cache",
        "SOLIDCRAFT_CONTROL_TOKEN": token,
        # SolidCraft docks this FieldCraft, which inherits its control port from here.
        "CRAFT_DOCK_FIELDCRAFT": fieldcraft,
        "FIELDCRAFT_CONTROL_PORT": str(GUEST_PORT),
        "RUST_LOG": env.get("RUST_LOG", "info"),
        # FieldCraft keeps its log under the temporary folder: this run's own.
        "TMPDIR": f"{out}/tmp",
    })
    os.makedirs(f"{out}/tmp", exist_ok=True)
    log = open(f"{out}/scenario.txt", "w")

    def say(line):
        print(line, flush=True)
        log.write(line + "\n")
        log.flush()

    open(f"{out}/solidcraft.log", "w").close()
    driver = Desktop(token, solidcraft, env, out)
    try:
        if not driver.start():
            say(f"FAIL SolidCraft did not open its control port (exit {driver.solidcraft.poll()})")
            return 1
        run = scenario.Run(driver, "desktop", say)
        tests = run.run(steps)
        return 0 if scenario.report(tests, out, "desktop", run.measured) else 1
    finally:
        driver.stop()


if __name__ == "__main__":
    sys.exit(main())
