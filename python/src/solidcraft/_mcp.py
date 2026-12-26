"""A minimal MCP client over stdio to ``solidcraft-cli mcp --structured``.

One JSON-RPC message per line. ``--structured`` makes every tool result carry its reply as data
(``structuredContent: {"result", "notes"?}``), so nothing here parses text."""

from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import sys
import threading
from contextlib import suppress
from typing import Any, Sequence

from . import _download

PROTOCOL = "2025-06-18"
_PINNED_CLI_VALUES = frozenset({"pinned", "package"})


class SolidCraftError(RuntimeError):
    """A tool or command that SolidCraft refused or that failed; the message is SolidCraft's."""


class ServerExited(SolidCraftError):
    """The MCP server closed its output before replying."""


def _version_tuple(text: str) -> tuple[int, int] | None:
    m = re.search(r"(\d+)\.(\d+)", text)
    return (int(m.group(1)), int(m.group(2))) if m else None


def path_cli_ok(path: str, version: str, where: str = "found on PATH") -> tuple[bool, str]:
    """Whether a ``solidcraft-cli`` found on PATH (or ``where``) may stand in for this package's own
    version: it must start and be the same minor version or newer. Returns (usable, why not)."""
    try:
        r = subprocess.run([path, "--version"], capture_output=True, text=True, timeout=30, check=False)
    except (OSError, subprocess.SubprocessError) as e:
        return False, f"{path} ({where}) cannot start: {e}"
    if r.returncode != 0:
        why = (r.stderr.strip().splitlines() or [f"exit status {r.returncode}"])[-1]
        return False, f"{path} ({where}) failed to start: {why}"
    want, got = _version_tuple(version), _version_tuple(r.stdout)
    if want and got and got < want:
        return False, f"{path} ({where}) is {r.stdout.strip()}, older than this package's {version}"
    return True, ""


def installed_app_clis() -> list[str]:
    """Where an installed SolidCraft app keeps its ``solidcraft-cli``, best first. That file is a
    small launcher beside the app that runs the app itself as the CLI (``SolidCraft --cli``), so an
    installed app needs no second copy.
    Places a package puts on ``PATH`` anyway (``/usr/bin``) are listed too, for a ``PATH`` that
    lacks them (a launcher started from a desktop menu)."""
    home = os.path.expanduser("~")
    if os.name == "nt":
        roots = [os.environ.get("ProgramFiles"), os.environ.get("LOCALAPPDATA") and os.path.join(os.environ["LOCALAPPDATA"], "Programs")]
        return [os.path.join(r, "SolidCraft", _download.EXE) for r in roots if r]
    if sys.platform == "darwin":
        bundle = os.path.join("SolidCraft.app", "Contents", "MacOS", "solidcraft-cli")
        return [os.path.join("/Applications", bundle), os.path.join(home, "Applications", bundle)]
    # The deb, rpm and Arch packages; the Snap's command; the AppImage's wrapper; Nix; FreeBSD.
    return [
        "/usr/bin/solidcraft-cli",
        "/usr/local/bin/solidcraft-cli",
        "/snap/bin/solidcraft.cli",
        os.path.join(os.environ.get("XDG_BIN_HOME") or os.path.join(home, ".local", "bin"), "solidcraft-cli"),
        os.path.join(home, ".nix-profile", "bin", "solidcraft-cli"),
    ]


def locate_cli(pinned: bool = False) -> tuple[str, str]:
    """``(path, where it came from)`` of the ``solidcraft-cli`` to run.

    By default (``pinned=False``), this checks ``$SOLIDCRAFT_CLI``, one bundled in the package,
    the one downloaded earlier for this version, one on ``PATH`` of the same minor version or
    newer, the installed SolidCraft app's of the same minor version or newer
    (``installed_app_clis``), and then downloads this version's own (``_download``).

    With ``pinned=True`` (or ``SOLIDCRAFT_CLI=package`` / ``SOLIDCRAFT_CLI=pinned``), only this
    package's own version is used: bundled, cached for this version, or downloaded, skipping any
    ``PATH`` or installed-app binary (and ignoring ``$SOLIDCRAFT_CLI`` when ``pinned=True``)."""
    if not pinned:
        env = os.environ.get("SOLIDCRAFT_CLI")
        if env in _PINNED_CLI_VALUES:
            pinned = True
        elif env:
            return env, "SOLIDCRAFT_CLI"
    bundled = os.path.join(os.path.dirname(os.path.abspath(__file__)), "bin", _download.EXE)
    if os.path.isfile(bundled):
        return bundled, "bundled in this package"
    version = _download.package_version()
    cached = _download.cached(version)
    if cached:
        return cached, "downloaded for this version"
    skipped = ""
    if not pinned:
        found = shutil.which("solidcraft-cli")
        if found:
            ok, skipped = path_cli_ok(found, version)
            if ok:
                return found, "found on PATH"
        for app in installed_app_clis():
            if os.path.isfile(app) and os.access(app, os.X_OK) and app != found:
                ok, why = path_cli_ok(app, version, "the installed SolidCraft app")
                if ok:
                    return app, "the installed SolidCraft app"
                skipped = f"{skipped}; {why}" if skipped else why
    if not version:
        if pinned:
            raise SolidCraftError(
                f"cannot locate this package's solidcraft-cli: this checkout has no generated bindings; {_download.HINT}"
            )
        raise SolidCraftError(f"solidcraft-cli not found; {skipped + '; ' if skipped else ''}{_download.HINT}")
    if _download.disabled():
        if pinned:
            raise SolidCraftError(
                f"solidcraft-cli {version} is not cached and SOLIDCRAFT_NO_DOWNLOAD is set; {_download.HINT}"
            )
        raise SolidCraftError(
            f"solidcraft-cli not found and SOLIDCRAFT_NO_DOWNLOAD is set; {skipped + '; ' if skipped else ''}{_download.HINT}"
        )
    try:
        return _download.download(version), "downloaded for this version"
    except _download.DownloadError as e:
        raise SolidCraftError(f"{e}; {skipped + '; ' if skipped else ''}{_download.HINT}") from e


def find_cli(pinned: bool = False) -> str:
    """The ``solidcraft-cli`` to run (``locate_cli``'s order); may download it the first time.
    A bare ``SOLIDCRAFT_CLI`` command name is returned as set (resolve it with ``shutil.which``
    before opening or statting it). Pass ``pinned=True`` to always return the file path of this
    package's own version."""
    return locate_cli(pinned=pinned)[0]


def _resolve_cli(cli: str | None) -> str:
    if not cli:
        return find_cli()
    if isinstance(cli, str) and cli in _PINNED_CLI_VALUES:
        return find_cli(pinned=True)
    return cli


class Client:
    """One ``solidcraft-cli mcp`` process and its MCP session."""

    def __init__(self, args: Sequence[str], cli: str | None = None) -> None:
        argv = [_resolve_cli(cli), "mcp", "--structured", *args]
        self._p = subprocess.Popen(
            argv,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
            encoding="utf-8",
            bufsize=1,
        )
        self._next = 0
        self._lock = threading.Lock()
        try:
            init = self._rpc("initialize", {"protocolVersion": PROTOCOL, "capabilities": {}, "clientInfo": {"name": "solidcraft-python", "version": "0"}})
            self.server_version: str = init.get("serverInfo", {}).get("version", "")
            self.instructions: str = init.get("instructions", "")
            self._send({"jsonrpc": "2.0", "method": "notifications/initialized"})
        except BaseException:
            # There is no Session yet to release the server. Keep the original handshake error.
            with suppress(OSError):
                self.close()
            raise

    def is_running(self) -> bool:
        return self._p.poll() is None

    def _send(self, msg: dict) -> None:
        if self._p.stdin is None:
            raise SolidCraftError("the SolidCraft MCP server has no input")
        self._p.stdin.write(json.dumps(msg) + "\n")
        self._p.stdin.flush()

    def _rpc(self, method: str, params: dict) -> Any:
        with self._lock:
            self._next += 1
            n = self._next
            self._send({"jsonrpc": "2.0", "id": n, "method": method, "params": params})
            while True:
                line = self._p.stdout.readline() if self._p.stdout else ""
                if not line:
                    raise ServerExited("the SolidCraft MCP server exited")
                msg = json.loads(line)
                if msg.get("id") != n:
                    continue
                if "error" in msg:
                    err = msg["error"]
                    raise SolidCraftError(err.get("message", str(err)) if isinstance(err, dict) else str(err))
                return msg.get("result", {})

    def call_tool(self, name: str, arguments: dict) -> tuple[Any, list[str], list[dict]]:
        """``(result, notes, images)`` of a tool; raises :class:`SolidCraftError` on an error result."""
        r = self._rpc("tools/call", {"name": name, "arguments": arguments})
        if "structuredContent" not in r and not r.get("isError"):
            raise SolidCraftError(
                f"solidcraft-cli {self.server_version} sends no structured results (`mcp --structured` needs a newer SolidCraft); "
                "set SOLIDCRAFT_CLI to a newer solidcraft-cli"
            )
        data = r.get("structuredContent") or {}
        result = data.get("result")
        notes = list(data.get("notes") or [])
        images = [c for c in r.get("content", []) if c.get("type") == "image"]
        if r.get("isError"):
            msg = result if isinstance(result, str) else json.dumps(result)
            raise SolidCraftError(f"{name}: {msg}")
        return result, notes, images

    def list_tools(self) -> list[dict]:
        return list(self._rpc("tools/list", {}).get("tools", []))

    def close(self) -> None:
        # A server that has already exited still leaves both ends of our pipes open.
        if self._p.stdin is not None:
            with suppress(OSError):
                self._p.stdin.close()
        try:
            if self._p.poll() is None:
                try:
                    self._p.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    self._p.kill()
                    self._p.wait()
        finally:
            if self._p.stdout is not None:
                self._p.stdout.close()
