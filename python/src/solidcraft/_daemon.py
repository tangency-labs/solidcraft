"""The session daemon: one ``solidcraft-cli mcp`` process that several scripts share, so a design
lives on between them (an agent runs each script as its own process).

``solidcraft-session serve`` starts it and writes ``{"port", "token", "pid"}`` to the session file
(``$SOLIDCRAFT_SESSION``, default ``~/.solidcraft/session.json``, readable by the owner only). A
script's :func:`solidcraft.session` finds the file and connects to ``127.0.0.1:port``. Each request
is one JSON line ``{"token", "tool", "args"}``, answered with ``{"result", "notes", "images"}`` or
``{"error"}``. Only loopback connections that know the token are served."""

from __future__ import annotations

import json
import os
import secrets
import socket
import socketserver
import tempfile
import threading
from contextlib import closing, suppress
from pathlib import Path
from typing import Any, Sequence

from ._mcp import Client, SolidCraftError


def session_file() -> Path:
    env = os.environ.get("SOLIDCRAFT_SESSION")
    return Path(env) if env else Path.home() / ".solidcraft" / "session.json"


def serve(mcp_args: Sequence[str], path: Path | None = None, cli: str | None = None, ready: threading.Event | None = None) -> None:
    """Serve until a ``stop`` request; ``mcp_args`` go to ``solidcraft-cli mcp``."""
    path = path or session_file()
    token = secrets.token_hex(16)
    lock = threading.Lock()

    class Handler(socketserver.StreamRequestHandler):
        def handle(self) -> None:
            for raw in self.rfile:
                try:
                    req = json.loads(raw)
                except ValueError:
                    return
                if not isinstance(req, dict) or not secrets.compare_digest(str(req.get("token", "")), token):
                    self._reply({"error": "bad token"})
                    return
                op = req.get("op")
                if op == "info":
                    self._reply({"result": {"server_version": client.server_version, "instructions": client.instructions}})
                    continue
                if op == "stop":
                    self._reply({"result": "stopping"})
                    threading.Thread(target=server.shutdown, daemon=True).start()
                    return
                try:
                    with lock:
                        result, notes, images = client.call_tool(str(req.get("tool")), req.get("args") or {})
                    self._reply({"result": result, "notes": notes, "images": images})
                except SolidCraftError as e:
                    self._reply({"error": str(e)})

        def _reply(self, msg: dict) -> None:
            self.wfile.write((json.dumps(msg) + "\n").encode("utf-8"))
            self.wfile.flush()

    class Server(socketserver.ThreadingTCPServer):
        daemon_threads = True
        allow_reuse_address = True

    path.parent.mkdir(parents=True, exist_ok=True)
    with closing(Client(mcp_args, cli=cli)) as client, Server(("127.0.0.1", 0), Handler) as server:
        # Keep the rename atomic without taking over a neighbouring file such as session.tmp.
        tmp = tempfile.NamedTemporaryFile(mode="w", dir=path.parent, delete=False)
        try:
            with tmp:
                json.dump({"port": server.server_address[1], "token": token, "pid": os.getpid()}, tmp)
            os.replace(tmp.name, path)
        except BaseException:
            with suppress(OSError):
                os.unlink(tmp.name)
            raise
        try:
            if ready is not None:
                ready.set()
            server.serve_forever()
        finally:
            with suppress(OSError, ValueError):
                current = json.loads(path.read_text())
                if isinstance(current, dict) and current.get("token") == token:
                    path.unlink()


def _endpoint(path: Path | None) -> tuple[int, str]:
    """Read the same session details for both a status probe and a client."""
    path = path or session_file()
    try:
        info = json.loads(path.read_text())
        port, token = info["port"], info["token"]
        if isinstance(port, str) and port.isascii() and port.isdecimal():
            port = int(port)
    except (OSError, ValueError, KeyError, TypeError) as exc:
        raise SolidCraftError(f"cannot read SolidCraft session file {path}") from exc
    if type(port) is not int or not 1 <= port <= 65535:
        raise SolidCraftError(f"invalid port in SolidCraft session file {path}")
    if not isinstance(token, str) or not token or not token.isascii():
        raise SolidCraftError(f"invalid token in SolidCraft session file {path}")
    return port, token


class Remote:
    """A connection to a running session daemon."""

    def __init__(self, path: Path | None = None) -> None:
        port, self._token = _endpoint(path)
        self._sock = socket.create_connection(("127.0.0.1", port), timeout=None)
        try:
            self._file = self._sock.makefile("rwb")
            about = self._request({"op": "info"})["result"]
            self.server_version: str = about.get("server_version", "")
            self.instructions: str = about.get("instructions", "")
        except BaseException:
            self.close()
            raise

    def _request(self, msg: dict) -> dict:
        msg["token"] = self._token
        self._file.write((json.dumps(msg) + "\n").encode("utf-8"))
        self._file.flush()
        line = self._file.readline()
        if not line:
            raise SolidCraftError("the SolidCraft session daemon closed the connection")
        reply = json.loads(line)
        if "error" in reply:
            raise SolidCraftError(reply["error"])
        return reply

    def call_tool(self, name: str, arguments: dict) -> tuple[Any, list[str], list[dict]]:
        r = self._request({"tool": name, "args": arguments})
        return r.get("result"), list(r.get("notes") or []), list(r.get("images") or [])

    def stop(self) -> None:
        try:
            self._request({"op": "stop"})
        except (SolidCraftError, OSError):
            pass

    def close(self) -> None:
        if hasattr(self, "_file"):
            with suppress(OSError):
                self._file.close()
        with suppress(OSError):
            self._sock.close()


def daemon_running(path: Path | None = None) -> bool:
    try:
        port, _ = _endpoint(path)
        with socket.create_connection(("127.0.0.1", port), timeout=1):
            return True
    except (OSError, SolidCraftError):
        return False
