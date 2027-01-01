"""``solidcraft-session``: start or stop the session daemon that keeps one design across scripts.

    solidcraft-session serve [--in design.sc] [--allow-path DIR]... [--connect HOST:PORT]
    solidcraft-session stop
    solidcraft-session status
"""

from __future__ import annotations

import os
import sys
from contextlib import closing

from ._daemon import ENDED, connect_daemon, serve, session_file
from ._mcp import SolidCraftError


def main(argv: list[str] | None = None) -> int:
    args = list(sys.argv[1:] if argv is None else argv)
    op = args.pop(0) if args else "status"
    if op == "serve":
        mcp: list[str] = []
        i = 0
        connect = False
        allowed = False
        while i < len(args):
            a = args[i]
            if a in ("--in", "--allow-path", "--connect", "--token") and i + 1 < len(args):
                mcp += [a, args[i + 1]]
                connect = connect or a == "--connect"
                allowed = allowed or a == "--allow-path"
                i += 2
            else:
                print(f"solidcraft-session: unknown argument {a}", file=sys.stderr)
                return 2
        if not connect:
            mcp.insert(0, "--headless")
        if not allowed:
            mcp += ["--allow-path", os.getcwd()]
        try:
            serve(mcp)
        except SolidCraftError as exc:
            print(f"solidcraft-session: {exc}", file=sys.stderr)
            return 1
        return 0
    if op in ("stop", "status"):
        try:
            remote = connect_daemon()
        except SolidCraftError as exc:
            print(f"solidcraft-session: {exc}", file=sys.stderr)
            return 1
        if remote is None:
            if op == "stop":
                return 0
            print(f"not running ({session_file()})")
            return 1
        with closing(remote):
            if op == "stop":
                try:
                    remote.stop()
                except SolidCraftError as exc:
                    print(f"solidcraft-session: {exc}", file=sys.stderr)
                    return 1
                return 0
            print(f"{ENDED if remote.ended else 'running'} ({session_file()})")
            return 1 if remote.ended else 0
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main())
