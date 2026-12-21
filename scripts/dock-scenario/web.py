"""The docking scenario in the browser: SolidCraft's page in Chrome's headless shell, driven over
the DevTools pipe. The host's requests go to `window.solidcraft` in the page, the guest's to
`window.fieldcraft` in FieldCraft's page: its `iframe` while docked, the window the page opened
while undocked. Every target's console goes to console.txt.

python3 -I web.py <chrome> <SolidCraft page URL> <out dir> [scenario.json] [FieldCraft origin]

The servers are the caller's (run-web.sh). Exit status 0 when every test passed.
"""

import base64
import json
import os
import shutil
import subprocess
import sys
import threading
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import scenario  # noqa: E402

# A request that does not answer within this is the app's fault, reported as its reply.
REQUEST_WAIT = 300
# How long the host page may take to load and start its app.
START_WAIT = 600


class Chrome:
    """Chrome's headless shell over `--remote-debugging-pipe`, every target's console recorded."""

    def __init__(self, chrome, out, guest):
        """`guest`: the guest's origin, whose pages' JavaScript contexts are kept: framed in the
        host's page it may run in the host's own process (two ports of one host are one site)."""
        os.makedirs(out, exist_ok=True)
        self.guest = guest
        # The guest's contexts (its page's main world) by (session, frame): newest last.
        self.contexts = {}
        self.out = out
        to_r, self.to_w = os.pipe()
        self.from_r, from_w = os.pipe()

        def child_fds():
            # Chrome reads commands on fd 3 and writes replies on fd 4; pipes are close-on-exec.
            read, write = os.dup(to_r), os.dup(from_w)
            os.dup2(read, 3)
            os.dup2(write, 4)
            os.set_inheritable(3, True)
            os.set_inheritable(4, True)

        self.proc = subprocess.Popen(
            [chrome, "--remote-debugging-pipe", "--no-sandbox", f"--user-data-dir={out}/profile", "--use-angle=swiftshader",
             "--enable-unsafe-swiftshader", "--window-size=1440,900", "--hide-scrollbars", "about:blank"],
            close_fds=False, stdout=subprocess.DEVNULL, stderr=open(f"{out}/chrome-stderr.txt", "w"), preexec_fn=child_fds)
        os.close(to_r)
        os.close(from_w)
        self.writer = os.fdopen(self.to_w, "wb")
        self.reader = os.fdopen(self.from_r, "rb")
        self.t0 = time.time()
        self.console = open(f"{out}/console.txt", "w")
        self.lines = []
        self.replies = {}
        self.cond = threading.Condition()
        self.next_id = 0
        # Every attached target by session: its label ("host page", "iframe <url>", "popup").
        self.sessions = {}
        self.popup = {"target": None, "session": None}
        threading.Thread(target=self.pump, daemon=True).start()

    def record(self, line):
        stamp = f"{time.time() - self.t0:8.2f}s {line}"
        with self.cond:
            self.lines.append(stamp)
            self.cond.notify_all()
        self.console.write(stamp + "\n")
        self.console.flush()

    def send(self, method, params=None, session=None):
        with self.cond:
            self.next_id += 1
            i = self.next_id
        message = {"id": i, "method": method, "params": params or {}}
        if session:
            message["sessionId"] = session
        self.writer.write(json.dumps(message).encode() + b"\0")
        self.writer.flush()
        return i

    def call(self, method, params=None, session=None, timeout=60):
        i = self.send(method, params, session)
        end = time.time() + timeout
        with self.cond:
            while i not in self.replies:
                if not self.cond.wait(max(0.0, end - time.time())):
                    raise TimeoutError(method)
            return self.replies.pop(i)

    def pump(self):
        buf = b""
        while True:
            chunk = self.reader.read1(1 << 16)
            if not chunk:
                return
            buf += chunk
            while b"\0" in buf:
                raw, buf = buf.split(b"\0", 1)
                message = json.loads(raw)
                if "id" in message:
                    with self.cond:
                        self.replies[message["id"]] = message
                        self.cond.notify_all()
                else:
                    self.on_event(message)

    def on_event(self, message):
        method, params, session = message.get("method"), message.get("params", {}), message.get("sessionId")
        where = self.sessions.get(session, "?")
        if method == "Runtime.executionContextCreated":
            context = params.get("context", {})
            aux = context.get("auxData", {})
            if context.get("origin") == self.guest and aux.get("isDefault"):
                with self.cond:
                    self.contexts[(session, aux.get("frameId"))] = context["id"]
        elif method == "Runtime.executionContextDestroyed":
            with self.cond:
                self.contexts = {key: id for key, id in self.contexts.items() if not (key[0] == session and id == params.get("executionContextId"))}
        elif method == "Runtime.executionContextsCleared":
            with self.cond:
                self.contexts = {key: id for key, id in self.contexts.items() if key[0] != session}
        elif method == "Runtime.consoleAPICalled":
            text = " ".join(str(a.get("value", a.get("description", ""))) for a in params.get("args", []))
            self.record(f"[{where}] console.{params.get('type')}: {text}")
        elif method == "Page.javascriptDialogOpening":
            # The user answers a page's question (leave with unsaved changes?) as asked: yes.
            self.record(f"[{where}] dialog {params.get('type')}: {params.get('message')}")
            self.send("Page.handleJavaScriptDialog", {"accept": True}, session)
        elif method == "Debugger.paused":
            frames = [f"{f.get('functionName') or '?'} ({f.get('url', '').rsplit('/', 1)[-1]})" for f in params.get("callFrames", [])[:40]]
            self.record(f"[{where}] stopped in: " + " <- ".join(frames))
            self.send("Debugger.resume", {}, session)
        elif method == "Runtime.exceptionThrown":
            d = params.get("exceptionDetails", {})
            self.record(f"[{where}] exception: {d.get('text')} {d.get('exception', {}).get('description', '')}")
        elif method == "Network.requestWillBeSent" and params.get("request", {}).get("url", "").endswith("_bg.wasm"):
            self.record(f"[{where}] net wasm start {params['request']['url'].rsplit('/', 1)[-1]}")
        elif method == "Target.targetCreated":
            info = params["targetInfo"]
            if info.get("type") == "page" and info.get("openerId") and self.popup["target"] is None:
                self.popup["target"] = info["targetId"]
                self.record(f"popup opened {info['url']}")
                threading.Thread(target=self.attach_popup, args=(info["targetId"],), daemon=True).start()
        elif method == "Target.targetDestroyed" and params.get("targetId") == self.popup["target"]:
            self.record("popup closed")
            self.popup.update(target=None, session=None)
        elif method == "Target.detachedFromTarget":
            self.sessions.pop(params.get("sessionId"), None)
        elif method == "Target.attachedToTarget":
            info = params["targetInfo"]
            sid = params["sessionId"]
            self.sessions[sid] = f"{info['type']} {info['targetId']}"
            self.record(f"attached {info['type']} {info['url']}")
            threading.Thread(target=self.enable, args=(sid, True), daemon=True).start()

    def enable(self, sid, waiting):
        for m in ("Runtime.enable", "Log.enable", "Network.enable"):
            self.send(m, {}, sid)
        self.send("Target.setAutoAttach", {"autoAttach": True, "waitForDebuggerOnStart": waiting, "flatten": True}, sid)
        if waiting:
            self.send("Runtime.runIfWaitingForDebugger", {}, sid)

    def attach_popup(self, target_id):
        sid = self.call("Target.attachToTarget", {"targetId": target_id, "flatten": True})["result"]["sessionId"]
        self.sessions[sid] = f"popup {target_id}"
        self.send("Page.enable", {}, sid)
        self.enable(sid, False)
        self.send("Emulation.setDeviceMetricsOverride", {"width": 1200, "height": 800, "deviceScaleFactor": 1, "mobile": False}, sid)
        self.popup["session"] = sid
        self.record("popup attached")

    def open(self, url):
        self.call("Target.setDiscoverTargets", {"discover": True})
        target = self.call("Target.createTarget", {"url": "about:blank"})["result"]["targetId"]
        self.page = self.call("Target.attachToTarget", {"targetId": target, "flatten": True})["result"]["sessionId"]
        self.sessions[self.page] = "host page"
        for m in ("Page.enable", "Runtime.enable", "Log.enable", "Network.enable"):
            self.call(m, {}, self.page)
        self.call("Target.setAutoAttach", {"autoAttach": True, "waitForDebuggerOnStart": True, "flatten": True}, self.page)
        self.call("Emulation.setDeviceMetricsOverride", {"width": 1440, "height": 900, "deviceScaleFactor": 1, "mobile": False}, self.page)
        self.call("Page.navigate", {"url": url}, self.page)
        self.record(f"navigated to {url}")

    def evaluate(self, session, expression, timeout=REQUEST_WAIT, context=None):
        params = {"expression": expression, "returnByValue": True, "awaitPromise": True}
        if context is not None:
            params["contextId"] = context
        try:
            reply = self.call("Runtime.evaluate", params, session, timeout)
        except TimeoutError:
            # A page that does not answer is busy: say where its script is, then fail.
            self.send("Debugger.enable", {}, session)
            self.send("Debugger.pause", {}, session)
            time.sleep(5)
            raise
        result = reply.get("result", {})
        if "exceptionDetails" in result:
            return {"ok": False, "error": "exception: " + json.dumps(result["exceptionDetails"].get("exception", {}).get("description", ""))[:400]}
        if "error" in reply:
            return {"ok": False, "error": f"devtools: {reply['error']}"}
        return result.get("result", {}).get("value")

    def screenshot(self, session, path):
        reply = self.call("Page.captureScreenshot", {"format": "png"}, session)
        with open(path, "wb") as f:
            f.write(base64.b64decode(reply["result"]["data"]))

    def close(self):
        self.proc.terminate()
        self.proc.wait(10)


def request_in(global_name, method, params):
    """A page's control request through its `window.<global_name>.request`, as a reply."""
    call = json.dumps(method) + ", " + json.dumps(params)
    return (f"(async () => {{ const api = window.{global_name}; if (!api) return {{ok: false, error: 'no window.{global_name}'}};"
            f" try {{ return {{ok: true, result: await api.request({call})}}; }}"
            f" catch (e) {{ return {{ok: false, error: String(e && e.message || e)}}; }} }})()")


# The host page's frame counter: each animation frame its main thread draws, and the longest gap
# between two (a long one is a frame the page could not draw, its thread busy).
FRAMES_START = """(() => { const f = window.__dockFrames = {n: 0, longest: 0, last: performance.now(), on: true};
  const tick = (t) => { if (!f.on) return; f.longest = Math.max(f.longest, t - f.last); f.last = t; f.n += 1; requestAnimationFrame(tick); };
  requestAnimationFrame(tick); return true; })()"""
FRAMES_STOP = """(() => { const f = window.__dockFrames; if (!f) return null; f.on = false;
  f.longest = Math.max(f.longest, performance.now() - f.last); return {n: f.n, longest: Math.round(f.longest)}; })()"""


class Web:
    """The scenario's driver in the browser."""

    def __init__(self, chrome):
        self.chrome = chrome
        self.out = chrome.out

    def guest_page(self):
        """FieldCraft's page, as (session, context): the window the host page opened, else the
        newest frame of FieldCraft's origin (in a target of its own, or in the host page's)."""
        popup = self.chrome.popup["session"]
        with self.chrome.cond:
            contexts = list(self.chrome.contexts.items())
        if popup:
            return popup, next((id for (sid, _), id in reversed(contexts) if sid == popup), None)
        for (sid, _), id in reversed(contexts):
            if sid in self.chrome.sessions and sid != popup:
                return sid, id
        return None

    def host(self, method, params):
        return self.chrome.evaluate(self.chrome.page, request_in("solidcraft", method, params))

    def guest(self, method, params):
        page = self.guest_page()
        if page is None:
            return {"ok": False, "error": "no FieldCraft page"}
        sid, context = page
        return self.chrome.evaluate(sid, request_in("fieldcraft", method, params), context=context)

    def frames_start(self):
        return self.chrome.evaluate(self.chrome.page, FRAMES_START)

    def frames_stop(self):
        return self.chrome.evaluate(self.chrome.page, FRAMES_STOP)

    def screenshot(self, name):
        """The host's page as the user sees it, written to `name` in the run's folder."""
        path = os.path.join(self.chrome.out, name)
        self.chrome.call("Page.bringToFront", {}, self.chrome.page)
        time.sleep(1)
        self.chrome.screenshot(self.chrome.page, path)
        with open(path, "rb") as f:
            return f.read()

    def drag(self, x0, y0, x1, y1):
        """A middle drag from (x0, y0) to (x1, y1) in the host's points, as the browser's mouse
        makes it: it goes to whatever the page shows there."""
        # A point is the host's zoom in CSS pixels: its pixels per point over the device's ratio.
        inspect = self.host("ui.inspect", {})
        ratio = self.chrome.evaluate(self.chrome.page, "window.devicePixelRatio", 60) or 1
        zoom = ((inspect.get("result") or {}).get("dock", {}).get("pixels_per_point") or ratio) / ratio
        steps = 20
        mouse = lambda kind, x, y, **more: self.chrome.call(
            "Input.dispatchMouseEvent", {"type": kind, "x": x * zoom, "y": y * zoom, "button": "middle", **more}, self.chrome.page)
        mouse("mouseMoved", x0, y0, buttons=0)
        mouse("mousePressed", x0, y0, buttons=4, clickCount=1)
        for i in range(1, steps + 1):
            mouse("mouseMoved", x0 + (x1 - x0) * i / steps, y0 + (y1 - y0) * i / steps, buttons=4)
            time.sleep(1 / 60)
        mouse("mouseReleased", x1, y1, buttons=0, clickCount=1)

    def open_design(self, path):
        """Drop the design file at `path` on the host's page, as the user brings a file in."""
        with open(path, "rb") as f:
            data = base64.b64encode(f.read()).decode()
        name = os.path.basename(path)
        script = (
            "(() => { const bytes = Uint8Array.from(atob(" + json.dumps(data) + "), c => c.charCodeAt(0));"
            " const dt = new DataTransfer(); dt.items.add(new File([bytes], " + json.dumps(name) + "));"
            " const canvas = document.querySelector('canvas');"
            " for (const type of ['dragenter', 'dragover', 'drop']) canvas.dispatchEvent(new DragEvent(type, {dataTransfer: dt, bubbles: true, cancelable: true}));"
            " return true; })()"
        )
        if self.chrome.evaluate(self.chrome.page, script) is not True:
            raise RuntimeError(f"the page did not take the drop of {name}")

    def close_guest_window(self):
        """Close the guest's window of its own as its user does."""
        target = self.chrome.popup["target"]
        if target is None:
            raise RuntimeError("the guest has no window of its own")
        self.chrome.call("Target.closeTarget", {"targetId": target})

    def close_guest_window_silently(self):
        """Close the guest's window of its own with its page unable to say anything as it goes
        (no message leaves it), as a page that dies does."""
        session = self.chrome.popup["session"]
        target = self.chrome.popup["target"]
        if session is None:
            raise RuntimeError("the guest has no window of its own")
        self.chrome.evaluate(session, "MessagePort.prototype.postMessage = function () {}; true")
        self.chrome.call("Target.closeTarget", {"targetId": target})

    def hover_file(self, path, rect):
        """Hold a file dragged from the computer over the middle of `rect` (the host's points), as
        the user does before dropping it; `None` lets it go."""
        inspect = self.host("ui.inspect", {})
        ratio = self.chrome.evaluate(self.chrome.page, "window.devicePixelRatio", 60) or 1
        zoom = ((inspect.get("result") or {}).get("dock", {}).get("pixels_per_point") or ratio) / ratio
        x, y, w, h = rect
        at = {"x": (x + w / 2) * zoom, "y": (y + h / 2) * zoom}
        if path is None:
            self.chrome.call("Input.dispatchDragEvent", {"type": "dragCancel", **at, "data": {"items": [], "dragOperationsMask": 1}}, self.chrome.page)
            return
        data = {"items": [], "files": [path], "dragOperationsMask": 1}
        for kind in ("dragEnter", "dragOver"):
            self.chrome.call("Input.dispatchDragEvent", {"type": kind, **at, "data": data}, self.chrome.page)

    def screenshot_guest_window(self, name):
        """The guest's window of its own as its user sees it, written to `name` in the run's folder."""
        session = self.chrome.popup["session"]
        if session is None:
            raise RuntimeError("the guest has no window of its own")
        self.chrome.screenshot(session, os.path.join(self.chrome.out, name))

    def restart(self):
        """Load the host page again (it keeps its preferences in the page's storage); whether it
        started."""
        # A mark the page loaded again no longer has.
        self.chrome.evaluate(self.chrome.page, "window.scenarioBeforeRestart = true")
        self.chrome.call("Page.reload", {}, self.chrome.page)
        end = time.time() + START_WAIT
        while self.chrome.evaluate(self.chrome.page, "!!window.solidcraft && !window.scenarioBeforeRestart", 60) is not True:
            if time.time() > end:
                return False
            time.sleep(1)
        return True

    def logged(self):
        """Every line the pages logged so far (the guest's frame logs in the host page's target)."""
        with self.chrome.cond:
            return list(self.chrome.lines)

    def guest_instance(self):
        """FieldCraft's page now, and how many times a FieldCraft app was loaded: a page loaded again
        or a new page is another instance."""
        page = self.guest_page()
        loads = sum("net wasm start fieldcraft-web" in line for line in self.chrome.lines)
        return f"{page} after {loads} loads"


def main():
    chrome_path, url, out = sys.argv[1], sys.argv[2], sys.argv[3]
    path = sys.argv[4] if len(sys.argv) > 4 else os.path.join(os.path.dirname(os.path.abspath(__file__)), "docking.json")
    with open(path) as f:
        steps = json.load(f)
    guest = sys.argv[5] if len(sys.argv) > 5 else "http://127.0.0.1:8891"
    chrome = Chrome(chrome_path, out, guest)
    log = open(f"{out}/scenario.txt", "w")

    def say(line):
        print(line, flush=True)
        log.write(line + "\n")
        log.flush()

    try:
        chrome.open(url)
        end = time.time() + START_WAIT
        while chrome.evaluate(chrome.page, "!!window.solidcraft", 60) is not True:
            if time.time() > end:
                say("FAIL the host page did not start")
                return 1
            time.sleep(1)
        run = scenario.Run(Web(chrome), "web", say)
        tests = run.run(steps)
        chrome.screenshot(chrome.page, f"{out}/host-at-end.png")
        return 0 if scenario.report(tests, out, "web", run.measured) else 1
    finally:
        chrome.close()
        # The browser's profile lives as long as the run (a restart reopens it), and goes with it.
        shutil.rmtree(f"{out}/profile", ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())
