"""The docking scenario's steps, run against one platform's driver.

The scenario (docking.json) says what the user and an agent do and what each app must then show,
in the apps' own control requests: SolidCraft's (the host) and FieldCraft's (the guest). A driver
says how a request reaches each app on its platform (desktop.py: their control ports; web.py:
`window.solidcraft` and `window.fieldcraft` in the browser) and which instance of the guest runs.
Everything else is here, so both platforms run the same checks.

A step is a list, its kind first:

  ["test", name]                        the checks until the next "test" are this test's
  ["host", method, params]              send a request to the host; its reply is the last reply
  ["guest", method, params]             the same to the guest, wherever it is now
  ["guest_start", method, params]       send it to the guest and go on while it runs (its reply is not read)
  ["until", app, method, params, text, seconds]
                                        send it every second until the reply holds `text`
  ["until_changed", app, method, params, path, name, seconds]
                                        ... until the value at `path` differs from the one kept as `name`
  ["until_equal", app, method, params, path, name, seconds]
                                        ... until the value at `path` equals the one kept as `name`
  ["keep", path, name]                  keep the value at `path` of the last reply as `name`
  ["count", path, item, n]              the list at `path` of the last reply holds `item` n times
  ["expect", text]                      the last reply holds `text`
  ["expect_not", text]                  the last reply does not hold `text`
  ["guest_is", name]                    the guest is the instance kept as `name` (none kept: keep it)
  ["drawn", path]                       the guest's drawing shows in the host's window, as the user sees
                                        it, across the rect at `path` of the host's ui.inspect
                                        (`dock.panel`, `dock.ribbon`): ink in most of its columns
  ["orbit", path]                       a middle drag across the middle of the rect at `path` of the host's
                                        ui.inspect turns the view: its pixels change, and once the drag
                                        has ended they stay as the drag left them
  ["close_guest_window"]                the user closes the guest's window of its own
  ["close_guest_window_silently"]       the guest's window of its own goes without its page saying a word
  ["hover_file", path, rect_path]       a file (`path` from the repository's root; null: none) held over the
                                        middle of the rect at `rect_path` of the host's ui.inspect, not dropped
  ["screenshot", name]                  the host's window as the user sees it, to `name` in the run's folder
  ["screenshot_guest_window", name]     the guest's window of its own, the same way
  ["restart"]                           the host app closes as its user closes it and starts again
  ["log_clean", text]                   no line either app logged holds `text` (`graphics device error`)
  ["save_reply", name]                  write the last reply whole to `name` in the run's folder
  ["mark"]                              what the apps logged so far is before the next "logged"
  ["logged", text, n, seconds]          wait until the apps logged `text` n times since the last mark;
                                        the lines go to the run's timing.txt (what the apps measured)
  ["open_design", path]                 the user opens the design file at `path` (from the repository's
                                        root) in the host, in a tab of its own
  ["frames_start"]                      the host's page starts counting the frames it draws (web)
  ["frames_longest", what]              ... and stops: how many it drew and the longest, measured for `what`;
                                        the host must have drawn some
  ["sleep", seconds]

A reply is `{"ok": true, "result": ...}` or `{"ok": false, "error": "..."}`; "holds" means its JSON
text contains `text`. `path` is a dotted path into the result (`dock.camera`). A step whose last
element is an object `{"on": "desktop"}` (or "web") runs only on that platform: the spec's own
exceptions, never a way around a failure.
"""

import collections
import json
import os
import struct
import threading
import time
import zlib

# A pixel this many levels from the rect's own colour (its most common) on some channel is ink: text,
# an icon, an edge. Less is the card's shading and anti-aliasing at its rim.
INK_LEVELS = 24
# The guest's ribbon or view, drawn, puts ink across most of its rect's width (its tabs and buttons
# run along it); the host's card left empty shows ink only under its own few controls.
DRAWN_SPAN = 0.5
# A drag across a third of the view turns the design by about a third of a turn: the design and the
# grid under it move in well over a tenth of the view's pixels.
ORBIT_MOVED = 0.1
# Once the drag has ended the view holds still: between two looks after it, what changes is at most a
# tenth of what the drag changed (the view snapping back, or still moving, changes as much again).
ORBIT_SETTLED = 0.1
# How long after the drag each look waits: the guest's last frames of the drag and a view sent back
# by the other app arrive within a few frames.
ORBIT_SETTLE_SECONDS = 2


def png_pixels(data):
    """An 8-bit RGB or RGBA PNG as (width, height, channels, rows of bytes)."""
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError("not a PNG")
    at, idat, header = 8, b"", None
    while at < len(data):
        length, kind = struct.unpack(">I4s", data[at:at + 8])
        body = data[at + 8:at + 8 + length]
        if kind == b"IHDR":
            header = struct.unpack(">IIBBBBB", body)
        elif kind == b"IDAT":
            idat += body
        at += 12 + length
    width, height, depth, colour, _, _, interlace = header
    if depth != 8 or colour not in (2, 6) or interlace:
        raise ValueError(f"a PNG of depth {depth}, colour type {colour}, interlace {interlace}")
    channels = 3 if colour == 2 else 4
    raw, stride, rows, prev = zlib.decompress(idat), width * channels, [], bytearray(width * channels)
    for y in range(height):
        kind, line = raw[y * (stride + 1)], bytearray(raw[y * (stride + 1) + 1:(y + 1) * (stride + 1)])
        for i in range(stride):
            left = line[i - channels] if i >= channels else 0
            up, up_left = prev[i], prev[i - channels] if i >= channels else 0
            if kind == 1:
                line[i] = (line[i] + left) & 255
            elif kind == 2:
                line[i] = (line[i] + up) & 255
            elif kind == 3:
                line[i] = (line[i] + (left + up) // 2) & 255
            elif kind == 4:
                p = left + up - up_left
                pa, pb, pc = abs(p - left), abs(p - up), abs(p - up_left)
                line[i] = (line[i] + (left if pa <= pb and pa <= pc else up if pb <= pc else up_left)) & 255
        rows.append(bytes(line))
        prev = line
    return width, height, channels, rows


def ink_span(png, rect, scale):
    """The share of the columns of `png` inside `rect` ([x, y, w, h] in points, `scale` pixels each)
    that hold ink: a pixel INK_LEVELS from the rect's most common colour."""
    width, height, channels, rows = png_pixels(png)
    x0, y0 = max(0, int(rect[0] * scale)), max(0, int(rect[1] * scale))
    x1, y1 = min(width, int((rect[0] + rect[2]) * scale)), min(height, int((rect[1] + rect[3]) * scale))
    if x1 <= x0 or y1 <= y0:
        return 0.0
    pixel = lambda x, y: rows[y][x * channels:x * channels + 3]
    ground = collections.Counter(pixel(x, y) for y in range(y0, y1) for x in range(x0, x1)).most_common(1)[0][0]
    ink = lambda p: max(abs(a - b) for a, b in zip(p, ground)) >= INK_LEVELS
    inked = sum(any(ink(pixel(x, y)) for y in range(y0, y1)) for x in range(x0, x1))
    return inked / (x1 - x0)


def changed_share(before, after, rect, scale):
    """The share of the pixels inside `rect` ([x, y, w, h] in points, `scale` pixels each) that
    differ between two PNGs of one screen by INK_LEVELS on some channel."""
    (width, height, channels, a), (_, _, _, b) = png_pixels(before), png_pixels(after)
    x0, y0 = max(0, int(rect[0] * scale)), max(0, int(rect[1] * scale))
    x1, y1 = min(width, int((rect[0] + rect[2]) * scale)), min(height, int((rect[1] + rect[3]) * scale))
    if x1 <= x0 or y1 <= y0:
        return 0.0
    changed = sum(
        max(abs(p - q) for p, q in zip(a[y][x * channels:x * channels + 3], b[y][x * channels:x * channels + 3])) >= INK_LEVELS
        for y in range(y0, y1)
        for x in range(x0, x1)
    )
    return changed / ((x1 - x0) * (y1 - y0))


def at(value, path):
    """The value at dotted `path` in `value`, None when it is not there."""
    for key in path.split(".") if path else []:
        if isinstance(value, dict):
            value = value.get(key)
        elif isinstance(value, list) and key.isdigit() and int(key) < len(value):
            value = value[int(key)]
        else:
            return None
    return value


class Run:
    """One run of the scenario through `driver` on `platform`, its lines going to `log`."""

    def __init__(self, driver, platform, log):
        self.driver = driver
        self.platform = platform
        self.log = log
        self.last = None
        self.kept = {}
        self.tests = []
        self.t0 = time.time()
        # What the apps measured themselves, as they logged it ("logged"), and the lines logged
        # before the last "mark".
        self.measured = []
        self.marked = []

    def say(self, line):
        self.log(f"{time.time() - self.t0:8.2f}s {line}")

    def check(self, ok, what):
        self.say(f"  {'ok  ' if ok else 'FAIL'} {what}")
        if self.tests:
            self.tests[-1]["checks"] += 1
            if not ok:
                self.tests[-1]["failed"].append(what)
        return ok

    def request(self, app, method, params):
        reply = self.driver.host(method, params) if app == "host" else self.driver.guest(method, params)
        self.last = reply
        return reply

    def text(self):
        return json.dumps(self.last, sort_keys=True)

    def step(self, step):
        if step and isinstance(step[-1], dict) and "on" in step[-1]:
            if step[-1]["on"] != self.platform:
                return
            step = step[:-1]
        kind, args = step[0], step[1:]
        if kind == "test":
            self.close_test()
            self.tests.append({"name": args[0], "start": time.time(), "checks": 0, "failed": []})
            self.say(f"TEST {args[0]}")
        elif kind == "guest_start":
            threading.Thread(target=self.request, args=("guest", args[0], args[1]), daemon=True).start()
            self.say(f"  guest {args[0]} {json.dumps(args[1])[:200]} started")
        elif kind in ("host", "guest"):
            reply = self.request(kind, args[0], args[1])
            self.say(f"  {kind} {args[0]} {json.dumps(args[1])[:200]} -> {json.dumps(reply)[:400]}")
        elif kind == "until":
            app, method, params, text, seconds = args
            end = time.time() + seconds
            while True:
                self.request(app, method, params)
                if text in self.text() or time.time() > end:
                    break
                time.sleep(1)
            self.check(text in self.text(), f"{app} {method} holds {text!r} within {seconds} s: {self.text()[:400]}")
        elif kind == "until_changed":
            app, method, params, path, name, seconds = args
            before = self.kept.get(name)
            end = time.time() + seconds
            while True:
                self.request(app, method, params)
                now = at((self.last or {}).get("result"), path)
                if (now is not None and now != before) or time.time() > end:
                    break
                time.sleep(1)
            self.check(now is not None and now != before, f"{app} {method} {path} changed from {json.dumps(before)[:200]} to {json.dumps(now)[:200]}")
        elif kind == "until_equal":
            app, method, params, path, name, seconds = args
            want = self.kept.get(name)
            end = time.time() + seconds
            while True:
                self.request(app, method, params)
                now = at((self.last or {}).get("result"), path)
                if (now is not None and now == want) or time.time() > end:
                    break
                time.sleep(1)
            self.check(now is not None and now == want, f"{app} {method} {path} is {json.dumps(want)[:200]} (now {json.dumps(now)[:200]})")
        elif kind == "count":
            path, item, n = args
            items = at((self.last or {}).get("result"), path)
            found = items.count(item) if isinstance(items, list) else None
            self.check(found == n, f"{path} holds {item!r} {n} times (found {found}: {json.dumps(items)[:300]})")
        elif kind == "keep":
            path, name = args
            self.kept[name] = at((self.last or {}).get("result"), path)
            self.say(f"  keep {path} as {name}: {json.dumps(self.kept[name])[:200]}")
        elif kind == "expect":
            self.check(args[0] in self.text(), f"holds {args[0]!r}")
        elif kind == "expect_not":
            self.check(args[0] not in self.text(), f"does not hold {args[0]!r}")
        elif kind == "guest_is":
            now = self.driver.guest_instance()
            if args[0] not in self.kept:
                self.kept[args[0]] = now
                self.say(f"  the guest is {now!r}, kept as {args[0]}")
            else:
                self.check(now == self.kept[args[0]], f"the guest is still {self.kept[args[0]]!r} (now {now!r})")
        elif kind == "drawn":
            path = args[0]
            inspect = self.request("host", "ui.inspect", {})
            rect = at(inspect.get("result"), path)
            scale = at(inspect.get("result"), "dock.pixels_per_point") or 1.0
            if not isinstance(rect, list):
                self.check(False, f"the host shows no {path}: {json.dumps(at(inspect.get('result'), 'dock'))}")
                return
            png = self.driver.screenshot(f"{path.replace('.', '-')}.png")
            span = ink_span(png, rect, scale)
            self.check(span > DRAWN_SPAN, f"{path} {rect} is drawn: ink in {span:.0%} of its columns (more than {DRAWN_SPAN:.0%})")
        elif kind == "save_reply":
            with open(os.path.join(self.driver.out, args[0]), "w") as f:
                json.dump(self.last, f, indent=1)
        elif kind == "mark":
            self.marked = list(self.driver.logged())
        elif kind == "logged":
            text, n, seconds = args
            before = sum(text in line for line in self.marked)
            end = time.time() + seconds
            while True:
                found = [line for line in self.driver.logged() if text in line][before:]
                if len(found) >= n or time.time() > end:
                    break
                time.sleep(1)
            self.check(len(found) >= n, f"the apps logged {text!r} {len(found)} times since the mark (at least {n})")
            self.measured.extend(found[:n])
            for line in found[:n]:
                self.say(f"  measured: {line.strip()[:300]}")
        elif kind == "open_design":
            path = os.path.join(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))), args[0])
            self.driver.open_design(path)
        elif kind == "log_clean":
            found = [line for line in self.driver.logged() if args[0] in line]
            self.check(not found, f"the apps logged no {args[0]!r} ({len(found)} lines){': ' + found[0][:300] if found else ''}")
        elif kind == "orbit":
            path = args[0]
            inspect = self.request("host", "ui.inspect", {})
            rect = at(inspect.get("result"), path)
            scale = at(inspect.get("result"), "dock.pixels_per_point") or 1.0
            if not isinstance(rect, list):
                self.check(False, f"the host shows no {path}: {json.dumps(at(inspect.get('result'), 'dock'))}")
                return
            name = path.replace(".", "-")
            before = self.driver.screenshot(f"{name}-before-orbit.png")
            x, y, w, h = rect
            self.driver.drag(x + w / 3, y + h / 2, x + 2 * w / 3, y + h / 2)
            time.sleep(ORBIT_SETTLE_SECONDS)
            after = self.driver.screenshot(f"{name}-after-orbit.png")
            time.sleep(ORBIT_SETTLE_SECONDS)
            later = self.driver.screenshot(f"{name}-later-orbit.png")
            moved, settled = changed_share(before, after, rect, scale), changed_share(after, later, rect, scale)
            self.check(moved > ORBIT_MOVED, f"the drag turned the view: {moved:.0%} of {path} changed (more than {ORBIT_MOVED:.0%})")
            self.check(settled <= ORBIT_SETTLED * moved, f"the view stays as the drag left it: {settled:.1%} changed later, {moved:.0%} by the drag")
        elif kind == "close_guest_window":
            self.driver.close_guest_window()
        elif kind == "close_guest_window_silently":
            self.driver.close_guest_window_silently()
        elif kind == "hover_file":
            path = args[0] and os.path.join(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))), args[0])
            rect = at(self.driver.host("ui.inspect", {}).get("result"), args[1])
            self.driver.hover_file(path, rect)
        elif kind == "screenshot":
            self.driver.screenshot(args[0])
        elif kind == "screenshot_guest_window":
            self.driver.screenshot_guest_window(args[0])
        elif kind == "restart":
            # The host app closed as its user closes it, and started again on what it kept.
            self.check(self.driver.restart(), "the host started again")
        elif kind == "frames_start":
            self.check(self.driver.frames_start() is True, "the host's page counts its frames")
        elif kind == "frames_longest":
            frames = self.driver.frames_stop() or {}
            line = f"host frames during {args[0]}: {frames.get('n')} drawn, the longest {frames.get('longest')} ms"
            self.measured.append(line)
            self.say(f"  measured: {line}")
            self.check(bool(frames.get("n")), f"the host drew frames during {args[0]}: {json.dumps(frames)}")
        elif kind == "sleep":
            time.sleep(args[0])
        else:
            raise ValueError(f"unknown step {kind!r}")

    def close_test(self):
        if self.tests and "seconds" not in self.tests[-1]:
            test = self.tests[-1]
            test["seconds"] = round(time.time() - test.pop("start"), 2)
            test["passed"] = not test["failed"]
            self.say(f"{'PASS' if test['passed'] else 'FAIL'} {test['name']} ({test['seconds']} s)")

    def run(self, steps):
        """Run every step; a step that raises fails its test and the run goes on."""
        for step in steps:
            try:
                self.step(step)
            except Exception as e:  # noqa: BLE001 - one step's fault fails its test, not the run
                self.check(False, f"{step[0]} raised {type(e).__name__}: {e}")
        self.close_test()
        return self.tests


def report(tests, out_dir, platform, measured=()):
    """Write results.json and timing.txt beside the run's logs, with what the apps measured
    (`measured`, their log lines); return whether every test passed."""
    with open(f"{out_dir}/results.json", "w") as f:
        json.dump({"platform": platform, "tests": tests, "measured": list(measured)}, f, indent=1)
    with open(f"{out_dir}/timing.txt", "w") as f:
        for test in tests:
            f.write(f"{test['seconds']:8.2f} s {'PASS' if test['passed'] else 'FAIL'} {test['name']}\n")
        for line in measured:
            f.write(f"measured: {line.strip()}\n")
    return all(test["passed"] for test in tests)
