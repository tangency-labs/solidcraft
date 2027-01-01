"""A SolidCraft session: every MCP tool as a method, every command under ``cmd``, and a report
of what changed."""

from __future__ import annotations

import atexit
import json
import os
import sys
from typing import Any, Collection, Sequence

from ._encode import plain
from ._mcp import Client, SolidCraftError
from ._types import _UNSET

try:
    from ._generated import VERSION
    from ._generated.commands import NULLABLE as COMMAND_NULLABLE
    from ._generated.commands import INDEX, Commands
    from ._generated.tools import NULLABLE as TOOL_NULLABLE
    from ._generated.tools import Tools
except ImportError as e:  # pragma: no cover - a source checkout before `cargo xtask python`
    raise ImportError("solidcraft's generated bindings are missing: run `cargo xtask python` in the SolidCraft checkout") from e


def _arguments(args: dict[str, Any], extra: dict[str, Any], nullable: Collection[str]) -> dict[str, Any]:
    return {k: plain(v, k) for k, v in {**args, **extra}.items() if v is not _UNSET and (v is not None or k in nullable)}


class Session(Tools):
    """One design session. Use :func:`solidcraft.session` (or :func:`headless`) to make one.

    - ``d.measure()``, ``d.body_topology(body=...)``, ``d.save(path=...)``: the MCP tools.
    - ``d.cmd.solid.box(length=..., ...)``: the engine commands, by id (``help(d.cmd.solid)``).
    - ``d.call("solid.box", length=10, ...)``: a command by its id string.
    - ``d.changes()``: what changed since the session started (or since ``d.mark()``).
    """

    def __init__(self, transport: Any, report: bool = False, owns: bool = True) -> None:
        self._t = transport
        self._owns = owns
        self._closed = False
        self.notes: list[str] = []
        self.images: list[dict] = []
        self.cmd = Commands(self._command)
        self.server_version: str = getattr(transport, "server_version", "")
        if self.server_version and VERSION and self.server_version != VERSION:
            print(
                f"solidcraft: the bindings are for SolidCraft {VERSION}, the server is {self.server_version}; "
                "a command that changed may refuse its arguments",
                file=sys.stderr,
            )
        self._report = report
        self._start = self._snapshot() if report else None
        self._mark = self._start
        if report:
            atexit.register(self._report_at_exit)

    # -- calling --------------------------------------------------------------------------

    def tool(self, name: str, **args: Any) -> Any:
        """Call an MCP tool by name (``d.tool("measure", summary=True)``); plugin tools too."""
        return self.tool_call(name, args, {})

    def tool_call(self, name: str, args: dict[str, Any], extra: dict[str, Any]) -> Any:
        merged = _arguments(args, extra, TOOL_NULLABLE.get(name, ()))
        result, notes, images = self._t.call_tool(name, merged)
        self.notes, self.images = notes, images
        return result

    def _command(self, command: str, params: dict[str, Any], extra: dict[str, Any]) -> Any:
        merged = _arguments(params, extra, COMMAND_NULLABLE.get(command, ()))
        return self.tool_call("execute", {"command": command, "params": merged}, {})

    def call(self, command: str, **params: Any) -> Any:
        """Run an engine command by its id: ``d.call("solid.box", length=10, width=10, height=5)``."""
        return self._command(command, params, {})

    def describe(self, command: str) -> Any:
        """A command's documentation and input and output schemas."""
        return self.tool_call("describe_command", {"id": command, "schemas": True}, {})

    # -- what changed ---------------------------------------------------------------------

    def _snapshot(self) -> dict[str, dict]:
        try:
            m = self.tool_call("measure", {}, {})
        except SolidCraftError:
            return {}
        parts: dict[str, str] = {}
        try:
            comps = self._command("component.list", {"compact": True, "bodies": True}, {}).get("components", [])
            parts = {b: c["name"] for c in comps if c.get("parent") is not None for b in c.get("bodies", [])}
        except (SolidCraftError, AttributeError):
            pass
        inertia = self._inertia()
        out = {}
        for b in (m or {}).get("bodies", []):
            bb = b.get("bbox") or {}
            out[b["name"]] = {
                "volume": _num(b.get("volume_mm3")),
                "bbox": [_num(bb.get("min")), _num(bb.get("max"))] if bb else None,
                "faces": b.get("faces"),
                # As measured: rounding first would hide a small move. See :func:`_moved`.
                "com": b.get("center_of_mass"),
                "inertia": inertia.get(b["name"]),
                "part": parts.get(b["name"]),
            }
        return out

    def _inertia(self) -> dict[str, list]:
        """Each body's inertia per unit mass, for the names one placement only has."""
        try:
            rows = self._command("component.properties", {"component": "root"}, {}).get("bodies", [])
        except (SolidCraftError, AttributeError):
            return {}
        names = [b.get("name") for b in rows]
        # The tensor scales with the mass, which a material or ``body.mass`` changes without moving anything.
        return {
            b["name"]: [[x / b["mass_g"] for x in row] for row in b["inertia_g_mm2"]]
            for b in rows
            if b.get("inertia_g_mm2") and b.get("mass_g") and names.count(b.get("name")) == 1
        }

    def mark(self) -> None:
        """Start :meth:`changes` from now."""
        self._mark = self._snapshot()

    def changes(self, since: dict | None = None) -> str:
        """New (+), changed (~) and removed (-) bodies with volume, bounding box and faces."""
        before = since if since is not None else (self._mark if self._mark is not None else {})
        return _summary(before, self._snapshot())

    def _report_at_exit(self) -> None:
        if self._closed or self._start is None:
            return
        try:
            print("\n[SolidCraft] " + _summary(self._start, self._snapshot()).replace("\n", "\n[SolidCraft] "))
        except Exception as e:  # noqa: BLE001 - never hide the script's own output
            print(f"[SolidCraft] could not report changes: {e}")

    # -- lifetime -------------------------------------------------------------------------

    def close(self) -> None:
        if self._closed:
            return
        if self._report:
            self._report_at_exit()
        self._closed = True
        self._t.close()

    def __enter__(self) -> "Session":
        return self

    def __exit__(self, *exc: Any) -> None:
        self.close()


def _num(v: Any) -> Any:
    if isinstance(v, float):
        r = round(v, 4)
        return int(r) if r == int(r) else r
    if isinstance(v, list):
        return [_num(x) for x in v]
    return v


def _moved(a: list | None, b: list | None) -> bool:
    """Whether two centres of mass differ by more than a rebuild's own noise, 1e-6 mm (as a delta)."""
    if a is None or b is None:
        return a is not b
    return any(abs(x - y) > 1e-6 for x, y in zip(a, b))


def _respread(a: list | None, b: list | None) -> bool:
    """Whether an inertia tensor moved by more than 1e-6 of its trace (as a batch report)."""
    if a is None or b is None:
        return False
    limit = 1e-6 * max(abs(sum(t[i][i] for i in range(3))) for t in (a, b))
    return any(abs(x - y) > limit for p, q in zip(a, b) for x, y in zip(p, q))


def _line(n: str, a: dict) -> str:
    bb = f"{a['bbox'][0]}..{a['bbox'][1]}" if a.get("bbox") else "None..None"
    part = f"  part {a['part']}" if a.get("part") else ""
    return f"{n}: vol {a['volume']}  bbox {bb}  faces {a['faces']}{part}"


def _summary(before: dict, after: dict) -> str:
    lines = []
    new = [n for n in after if n not in before]
    groups: dict[tuple, list[str]] = {}
    for n in new:
        a = after[n]
        size = tuple(round(q - p, 4) for p, q in zip(*a["bbox"])) if a.get("bbox") else ()
        groups.setdefault((a["volume"], a["faces"], size), []).append(n)
    for (vol, faces, size), names in groups.items():
        if len(names) >= 3:
            corners = " ".join(str(after[n]["bbox"][0]) for n in names if after[n].get("bbox"))
            lines.append(f"+ {len(names)} alike ({names[0]} .. {names[-1]}): vol {vol} each, faces {faces}, size {list(size)}, min corners {corners}")
        else:
            lines += ["+ " + _line(n, after[n]) for n in names]
    for n, a in after.items():
        b = before.get(n)
        if b is None:
            continue
        moved = _moved(b.get("com"), a.get("com"))
        respread = _respread(b.get("inertia"), a.get("inertia"))
        if moved or respread or {**b, "com": None, "inertia": None} != {**a, "com": None, "inertia": None}:
            line = f"~ {n}: vol {b['volume']} -> " + _line(n, a).split(": vol ", 1)[1]
            # A hole or boss moved inside a body changes nothing else.
            if moved:
                was, now = ([round(x, 6) for x in c] if c else c for c in (b.get("com"), a.get("com")))
                line += f"  centre of mass {was} -> {now}"
            # Holes moved apart evenly change nothing else.
            elif respread:
                line += "  inertia changed"
            lines.append(line)
    gone = [n for n in before if n not in after]
    lines += [f"- {n} (gone)" for n in gone] if len(gone) <= 4 else [f"- {len(gone)} bodies gone: {', '.join(gone)}"]
    total = round(sum(a["volume"] or 0 for a in after.values()), 3)
    lines.append(f"bodies now: {len(after)}, total volume {total}" if lines else f"no geometry changed; bodies: {len(after)}, total volume {total}")
    return "\n".join(lines)


def find(word: str = "", limit: int = 20, width: int = 300) -> str:
    """Commands whose id, label or parameter docs contain ``word``: ``id (label): parameters``,
    each cut at ``width`` characters (``help(d.cmd.<area>.<name>)`` has the rest)."""
    w = word.lower()
    hits = [(i, label, p) for i, label, p in INDEX if w in i.lower() or w in label.lower() or w in p.lower()]
    hits.sort(key=lambda h: (w not in h[0].lower(), h[0]))
    out = "\n".join(f"{i} ({label}): {p if len(p) <= width else p[:width] + ' ...'}" for i, label, p in hits[:limit])
    more = len(hits) - limit
    return (out + (f"\n... {more} more; use a longer word" if more > 0 else "")) or f"no command matches {word!r}"


def headless(design: str | None = None, allow_paths: Sequence[str] = (), report: bool = False, cli: str | None = None, extra_args: Sequence[str] = ()) -> Session:
    """A session on its own headless SolidCraft (closed with the session).
    Pass ``cli="pinned"`` (or ``cli="package"``) to run this package's own ``solidcraft-cli`` version."""
    args = ["--headless"]
    if design:
        args += ["--in", design]
    for p in [os.getcwd(), *allow_paths]:
        args += ["--allow-path", p]
    return Session(Client([*args, *extra_args], cli=cli), report=report)


def connect(
    address: str,
    token: str | None = None,
    report: bool = False,
    cli: str | None = None,
    allow_paths: Sequence[str] = (),
    extra_args: Sequence[str] = (),
) -> Session:
    """A session on a running SolidCraft window (its control channel at ``address``).
    ``allow_paths`` are folders the script may open designs from and save into.
    Pass ``cli="pinned"`` (or ``cli="package"``) to run this package's own ``solidcraft-cli`` version."""
    args = ["--connect", address] + (["--token", token] if token else [])
    for p in allow_paths:
        args += ["--allow-path", p]
    return Session(Client([*args, *extra_args], cli=cli), report=report)


def session(report: bool | None = None) -> Session:
    """The session daemon's design when one runs (``solidcraft-session serve``), else a headless
    one. ``report`` (default: ``$SOLIDCRAFT_REPORT``, on with a daemon) prints what changed when
    the script ends."""
    from ._daemon import ENDED, connect_daemon

    if report is None:
        env = os.environ.get("SOLIDCRAFT_REPORT")
        report = env.strip().lower() in ("1", "true", "yes", "on") if env is not None else None
    remote = connect_daemon()
    if remote is not None:
        if remote.ended:
            remote.close()
            raise SolidCraftError(ENDED)
        s = Session(remote, report=True if report is None else report, owns=False)
    else:
        s = headless(report=bool(report))
    atexit.register(s.close)
    return s


__all__ = ["Session", "SolidCraftError", "headless", "connect", "session", "find"]
