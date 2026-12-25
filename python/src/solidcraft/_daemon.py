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
from contextlib import closing, contextmanager, suppress
from pathlib import Path
from typing import Any, Iterator, Sequence

from ._mcp import Client, ServerExited, SolidCraftError

ENDED = "SolidCraft has ended. Run 'solidcraft-session stop' and then 'solidcraft-session serve'."
_ALREADY_RUNNING = "A SolidCraft session is already running. Run 'solidcraft-session stop' first."
_STOP_TIMEOUT = 15


class _DaemonUnavailable(SolidCraftError):
    """There is no usable session endpoint or no listener at that endpoint."""


def session_file() -> Path:
    env = os.environ.get("SOLIDCRAFT_SESSION")
    return Path(env) if env else Path.home() / ".solidcraft" / "session.json"


@contextmanager
def _claim(path: Path) -> Iterator[None]:
    """Reserve the name before launching the child, including during startup and cleanup."""
    lock = path.with_name(path.name + ".lock")
    created = True
    try:
        # Windows deletes the exclusive file when the handle closes, even on a crash.
        fd = os.open(lock, os.O_CREAT | os.O_EXCL | os.O_WRONLY | getattr(os, "O_TEMPORARY", 0), 0o600)
    except FileExistsError:
        if os.name == "nt":
            raise SolidCraftError(_ALREADY_RUNNING) from None
        # A killed daemon can leave a lock file, but never a held flock.
        created = False
        try:
            fd = os.open(lock, os.O_RDWR | os.O_NOFOLLOW | os.O_NONBLOCK)
        except FileNotFoundError:
            raise SolidCraftError(_ALREADY_RUNNING) from None
        except OSError as exc:
            raise SolidCraftError(f"could not claim SolidCraft session lock {lock}: {exc}") from exc
    except OSError as exc:
        # On Windows, an O_TEMPORARY lock still pending deletion can also deny this open.
        raise SolidCraftError(f"could not claim SolidCraft session lock {lock}: {exc}") from exc
    try:
        if os.name != "nt":
            import fcntl

            try:
                fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
                # A previous owner may have unlinked this inode between open and flock.
                if not os.path.samefile(lock, fd):
                    raise SolidCraftError(_ALREADY_RUNNING)
            except (BlockingIOError, FileNotFoundError):
                raise SolidCraftError(_ALREADY_RUNNING) from None
            except OSError as exc:
                raise SolidCraftError(f"could not claim SolidCraft session lock {lock}: {exc}") from exc
        try:
            # Also protect sessions started by clients predating the lock.
            existing = connect_daemon(path)
            if existing is not None:
                existing.close()
                raise SolidCraftError(_ALREADY_RUNNING)
            yield
        finally:
            if created and os.name != "nt":
                with suppress(OSError):
                    if os.path.samefile(lock, fd):
                        lock.unlink()
    finally:
        os.close(fd)


def serve(mcp_args: Sequence[str], path: Path | None = None, cli: str | None = None, ready: threading.Event | None = None) -> None:
    """Serve until a ``stop`` request; ``mcp_args`` go to ``solidcraft-cli mcp``."""
    path = path or session_file()
    token = secrets.token_hex(16)
    lock = threading.Lock()
    ended = threading.Event()
    stop_requested = threading.Event()
    stop_complete = threading.Event()
    stop_replied = threading.Event()
    stopped = False

    def has_ended() -> bool:
        return ended.is_set() or not client.is_running()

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
                    info = {"server_version": client.server_version, "instructions": client.instructions}
                    self._reply({"result": {**info, "ended": has_ended()}})
                    continue
                if op == "stop":
                    stop_requested.set()
                    threading.Thread(target=server.shutdown, daemon=True).start()
                    # Acknowledge only after the session file, child and exclusive claim
                    # have been released, so stop followed by serve can start a new session.
                    stop_complete.wait()
                    try:
                        self._reply({"result": "stopping"} if stopped else {"error": "could not stop the SolidCraft session"})
                    finally:
                        stop_replied.set()
                    return
                try:
                    with lock:
                        if has_ended():
                            raise SolidCraftError(ENDED)
                        try:
                            result, notes, images = client.call_tool(str(req.get("tool")), req.get("args") or {})
                        except (OSError, ServerExited) as exc:
                            ended.set()
                            raise SolidCraftError(ENDED) from exc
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
    try:
        with _claim(path), closing(Client(mcp_args, cli=cli)) as client, Server(("127.0.0.1", 0), Handler) as server:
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
        stopped = True
    finally:
        stop_complete.set()
        if stop_requested.is_set():
            # The request handler is a daemon thread. Let it send its reply before we exit.
            stop_replied.wait(1)


def _endpoint(path: Path | None) -> tuple[int, str]:
    """Read the same session details for both a status probe and a client."""
    path = path or session_file()
    try:
        info = json.loads(path.read_text())
        port, token = info["port"], info["token"]
        if isinstance(port, str) and port.isascii() and port.isdecimal():
            port = int(port)
    except (FileNotFoundError, IsADirectoryError, ValueError, KeyError, TypeError) as exc:
        raise _DaemonUnavailable(f"cannot read SolidCraft session file {path}") from exc
    except OSError as exc:
        raise SolidCraftError(f"cannot read SolidCraft session file {path}: {exc}") from exc
    if type(port) is not int or not 1 <= port <= 65535:
        raise _DaemonUnavailable(f"invalid port in SolidCraft session file {path}")
    if not isinstance(token, str) or not token or not token.isascii():
        raise _DaemonUnavailable(f"invalid token in SolidCraft session file {path}")
    return port, token


class Remote:
    """A connection to a running session daemon."""

    def __init__(self, path: Path | None = None, *, timeout: float | None = None) -> None:
        path = path or session_file()
        port, self._token = _endpoint(path)
        try:
            self._sock = socket.create_connection(("127.0.0.1", port), timeout=timeout)
        except OSError as exc:
            raise _DaemonUnavailable("the SolidCraft session daemon is not listening") from exc
        try:
            self._file = self._sock.makefile("rwb")
            about = self._request({"op": "info"}).get("result")
            if not isinstance(about, dict):
                raise SolidCraftError("invalid SolidCraft session information")
            if timeout is not None:
                self._sock.settimeout(None)  # Tool calls can take much longer than the handshake.
            self.ended = about.get("ended", False)
            self.server_version: str = about.get("server_version", "")
            self.instructions: str = about.get("instructions", "")
        except (OSError, ValueError, SolidCraftError) as exc:
            self.close()
            raise SolidCraftError(
                f"could not get information from the SolidCraft session daemon at {path}: {exc}. "
                "End that session, or delete the session file if no SolidCraft session is running."
            ) from exc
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
        if not isinstance(reply, dict):
            raise SolidCraftError("invalid SolidCraft session reply")
        if "error" in reply:
            raise SolidCraftError(reply["error"])
        return reply

    def call_tool(self, name: str, arguments: dict) -> tuple[Any, list[str], list[dict]]:
        r = self._request({"tool": name, "args": arguments})
        return r.get("result"), list(r.get("notes") or []), list(r.get("images") or [])

    def stop(self) -> None:
        try:
            self._sock.settimeout(_STOP_TIMEOUT)
            reply = self._request({"op": "stop"})
        except (OSError, ValueError) as exc:
            raise SolidCraftError("could not stop the SolidCraft session daemon") from exc
        if reply.get("result") != "stopping":
            raise SolidCraftError("the SolidCraft session daemon did not confirm shutdown")

    def close(self) -> None:
        if hasattr(self, "_file"):
            with suppress(OSError):
                self._file.close()
        with suppress(OSError):
            self._sock.close()


def connect_daemon(path: Path | None = None) -> Remote | None:
    """An authenticated connection, including when only the daemon survives for stop."""
    try:
        return Remote(path, timeout=1)
    except _DaemonUnavailable:
        return None


def daemon_running(path: Path | None = None) -> bool:
    remote = connect_daemon(path)
    if remote is None:
        return False
    with closing(remote):
        return not remote.ended
