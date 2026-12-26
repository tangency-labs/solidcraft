#!/usr/bin/env python3
"""Report the pixi development environment and check the Rust pin.

`pixi run doctor`. Prints one line per fact and fails (exit 1) only on a problem that changes
what is built: a rustc other than the channel in rust-toolchain.toml, Rust newer than the
Cargo.toml floor is not a problem, but a *different* toolchain from the pinned one is, because
the repository builds on one compiler and CI pins the same; and a missing wasm32 target, which
`cargo xtask wasm`, `trunk` and the web app need. Missing optional tools are warnings.

Standard library only, so it runs in the same environment as everything else (see pixi.toml).
"""

from __future__ import annotations

import glob
import os
import platform
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]

# Where rustup keeps its shims by default; tools run from here are the ones that read
# rust-toolchain.toml.
RUSTUP_BIN = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo")) / "bin"


def run(*args: str) -> str | None:
    """stdout of a command, or None when it is not installed or fails."""
    try:
        done = subprocess.run(
            args, capture_output=True, text=True, timeout=120, cwd=ROOT, check=False
        )
    except (OSError, subprocess.TimeoutExpired):
        return None
    return done.stdout.strip() if done.returncode == 0 else None


def first_version(*args: str) -> str | None:
    """The first version number in a tool's `--version` line: "cargo 1.99.1 (…)" -> "1.99.1"."""
    out = run(*args)
    if out is None:
        return None
    match = re.search(r"\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?", out)
    return match.group(0) if match else out.splitlines()[0]


def pinned_channel() -> str | None:
    """The channel in rust-toolchain.toml, without parsing it as TOML (it needs no more)."""
    try:
        text = (ROOT / "rust-toolchain.toml").read_text(encoding="utf-8")
    except OSError:
        return None
    match = re.search(r'^\s*channel\s*=\s*"([^"]+)"', text, re.MULTILINE)
    return match.group(1) if match else None


def wasm32_target() -> bool:
    """Whether the rustc that runs here has wasm32-unknown-unknown's std.

    The sysroot is authoritative: it is the compiler every cargo command in this environment
    uses. rustup's own listing would answer for the toolchain rustup would pick, which is not the
    same when a system Rust comes first on PATH.
    """
    sysroot = run("rustc", "--print", "sysroot")
    if sysroot:
        return (Path(sysroot) / "lib" / "rustlib" / "wasm32-unknown-unknown").is_dir()
    return False


def chrome() -> str | None:
    """A browser `cargo xtask web-offline-test` accepts (it looks in the usual places)."""
    if os.environ.get("CHROME_BIN"):
        return os.environ["CHROME_BIN"]
    for name in ("google-chrome", "google-chrome-stable", "chromium", "chromium-browser"):
        found = shutil.which(name)
        if found:
            return found
    for pattern in (
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/Applications/Chromium.app/Contents/MacOS/Chromium",
        "/usr/bin/google-chrome*",
        "/snap/bin/chromium",
    ):
        matches = glob.glob(pattern)
        if matches:
            return matches[0]
    return None


def main() -> int:
    pinned = pinned_channel()
    rustc = first_version("rustc", "--version")
    cargo = first_version("cargo", "--version")
    cargo_path = shutil.which("cargo")
    wasm = wasm32_target()

    print(f"platform      {platform.system()} {platform.machine()}, Python {platform.python_version()}")
    print(f"workspace     {ROOT}")
    print(f"pinned Rust   {pinned or 'rust-toolchain.toml: no channel found'}")
    print(f"rustc         {rustc or 'not installed'}" + (f"  ({cargo_path})" if cargo_path else ""))
    print(f"cargo         {cargo or 'not installed'}")
    print(f"wasm32 std    {'installed' if wasm else 'missing (pixi run setup)'}")

    optional = [
        ("mdbook", ["mdbook", "--version"], "cargo xtask book"),
        ("trunk", ["trunk", "--version"], "pixi run web"),
        ("bun", ["bun", "--version"], "pixi run ts-check"),
        ("cargo-nextest", ["cargo", "nextest", "--version"], "pixi run test-ci"),
        ("cargo-deny", ["cargo", "deny", "--version"], "pixi run deny"),
        ("cargo-mutants", ["cargo", "mutants", "--version"], "pixi run mutants"),
        ("pytest", ["python", "-m", "pytest", "--version"], "pixi run python-test"),
        ("gh", ["gh", "--version"], "PR work"),
    ]
    problems: list[str] = []
    warnings: list[str] = []

    # rustfmt and clippy come with rust-toolchain.toml's components, so their absence is a
    # broken toolchain, not an optional tool.
    for label, args in (
        ("rustfmt", ["cargo", "fmt", "--version"]),
        ("clippy", ["cargo", "clippy", "--version"]),
    ):
        version = first_version(*args)
        print(f"{label:<13} {version or 'not found'}")
        if version is None:
            problems.append(f"{label} is missing; run `pixi run setup`")

    for label, args, use in optional:
        version = first_version(*args)
        print(f"{label:<13} {version or 'not found'}")
        if version is None:
            warnings.append(f"{label} is not on PATH, so {use} will not work")

    found = chrome()
    print(f"{'Chrome':<13} {found or 'not found (optional)'}")

    # The pin. CI and every contributor build one compiler; see rust-toolchain.toml's header.
    if not rustc:
        problems.append("rustc is not installed; install rustup (https://rustup.rs), then pixi run setup")
    elif pinned and rustc != pinned:
        problems.append(
            f"rustc {rustc} is not rust-toolchain.toml's {pinned}: put {RUSTUP_BIN} first on PATH "
            f"(pixi activation does this for `pixi run`) or use `rustup run {pinned} cargo ...`"
        )
    if cargo_path and Path(cargo_path).resolve().parent != RUSTUP_BIN.resolve() and pinned:
        warnings.append(
            f"the cargo on PATH is {cargo_path}, outside rustup's {RUSTUP_BIN}; "
            f"runs from your own shell may pick the wrong compiler"
        )
    if os.environ.get("RUSTUP_TOOLCHAIN") and pinned:
        warnings.append(
            f"RUSTUP_TOOLCHAIN={os.environ['RUSTUP_TOOLCHAIN']} overrides rust-toolchain.toml's {pinned}"
        )
    if not wasm:
        problems.append("wasm32-unknown-unknown is missing; run `pixi run setup`")

    for warning in warnings:
        print(f"warning: {warning}")
    for problem in problems:
        print(f"error: {problem}")
    print("ok" if not problems else "not ready")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
