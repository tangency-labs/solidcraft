# solidcraft (Python)

Drive [SolidCraft](https://github.com/tangency-labs/solidcraft) from Python. Every engine command
and every MCP tool is a typed method, generated from the build, and NumPy, SciPy or pandas values
can be passed straight in.

```python
import numpy as np
import solidcraft as sc

with sc.session() as d:
    d.cmd.solid.box(length=60, width=40, height=8, body_name="Plate")
    a = np.linspace(0, 2 * np.pi, 6, endpoint=False)
    for p in np.column_stack([30 + 15 * np.cos(a), 20 + 15 * np.sin(a), np.full(6, 8.0)]):
        d.cmd.solid.hole(position=p, diameter=4)
    print(d.changes())
```

`sc.session()` uses a running session daemon (`solidcraft-session serve`) when there is one, so
several scripts work on one design, and otherwise starts its own headless SolidCraft. It talks to
`solidcraft-cli mcp --structured`, the same MCP server agents use. Design notes: `docs/python-api.md`.

```sh
pip install solidcraft
uvx solidcraft mcp     # the MCP server over stdio: command "uvx", args ["solidcraft", "mcp"]
```

The `solidcraft` command runs `solidcraft-cli` with the same arguments and exit code
(`uvx solidcraft --version`).

The package is pure Python and carries no binary. The first run downloads this version's
`solidcraft-cli` for your platform (100 to 250 MB, once) from the GitHub release, checks
it against the release's `SHA256SUMS.txt`, and keeps it in your user cache. An installed
SolidCraft of the same minor version or newer is used instead, with no second copy: a
`solidcraft-cli` on `PATH`, or the one the app installs beside itself (a small launcher that
runs the app as the CLI, `SolidCraft --cli`). The places it looks: `/Applications` and `~/Applications` on macOS;
`/usr/bin`, `/usr/local/bin`, `/snap/bin/solidcraft.cli`, `~/.local/bin` (the AppImage's
wrapper) and `~/.nix-profile/bin` on Linux and FreeBSD; `Program Files\SolidCraft` and
`%LocalAppData%\Programs\SolidCraft` on Windows. `SOLIDCRAFT_CLI` overrides all of them.
To always run this package's own `solidcraft-cli` version instead of a newer installed one, set
`SOLIDCRAFT_CLI=package` (or `SOLIDCRAFT_CLI=pinned`), pass `cli="pinned"` to `sc.headless()` or
`sc.connect()`, or call `sc.find_cli(pinned=True)` to get its file path (`sc.find_cli()` uses the
default lookup order and returns a bare `SOLIDCRAFT_CLI` command name as set).
Offline: `solidcraft install-cli --from <archive>` puts a
downloaded archive in the cache; `SOLIDCRAFT_NO_DOWNLOAD=1` turns the download off.
`solidcraft install-cli` also copies the CLI to `~/.local/bin` (it never edits `PATH`).

The generated bindings come from `cargo xtask python` and are not committed.
