#!/usr/bin/env python3
"""Is this change exactly a release's version PR (docs/releasing.md, "Choose and prepare the version")?

    python3 -I scripts/ci/release_pr.py --base BASE_SHA --head HEAD_SHA [--branch BRANCH]

Prints `release=<version>` when HEAD is its merge base with BASE plus nothing but the release steps,
else `release=` (the reason goes to stderr). The steps are replayed here, not trusted from a title:
  1. root Cargo.toml: the `[workspace.package]` version, and nothing else;
  2. Cargo.lock: that version on the workspace's own packages (no `source`), as
     `cargo update --workspace --offline` writes it, and nothing else;
  3. scripts/fold-format-pending.sh, run on the merge base itself: the pending design and drawing
     format changes move to their `v<N>/` folder, the pending kernel result changes fold into
     `BASE` in crates/kernel/src/result_versions.rs;
  4. text that names a moved file may say `v<N>/<file>` where it said `pending/<file>`, and only that.
HEAD's tree must equal that result path for path. With --branch, the branch must be
`release-<version>` for the version HEAD's Cargo.toml names. Any other difference, a failed step or
an error prints `release=`.

A fold-only release PR is the same with the version unchanged (steps 1 and 2 change nothing): the
version is already on main and a late format or result change is folded into it (0.69.0's welds
fold, #35762). It must fold something, and with --branch its branch is `release-<version>-<what>`
(release-0.69.0-welds-fold). It takes the same fast path as a version PR.

CI (Select checks) uses it two ways, and both leave the full suite to the merge batch, which tests
the release PR alone before it lands:
  - a pull request from the release account on its release-<version> branch runs only the
    repository checks (the batch runs everything);
  - a push to main that the batch already tested and that only changes a cache key because of the
    version bump builds the caches (`warm`) instead of testing the same commit a third time.
"""
import argparse
import os
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib

VERSION = re.compile(r"\d+\.\d+\.\d+(?:-rc\.\d+)?")
# What the release steps read and write; everything else must be unchanged (or a moved file's name).
STEP_PATHS = [
    "Cargo.toml",
    "Cargo.lock",
    "crates/doc/build.rs",
    "crates/doc/src/format",
    "crates/doc/src/drawing/format",
    "crates/kernel/src/result_versions.rs",
    "crates/kernel/src/result_versions",
    "scripts/fold-format-pending.sh",
    "scripts/fold-result-versions-pending.sh",
]


class NotRelease(Exception):
    pass


def git(*args, cwd=None, binary=False):
    out = subprocess.run(["git", *args], cwd=cwd, capture_output=True, check=True).stdout
    return out if binary else out.decode()


def blob(rev, path):
    """The bytes of path at rev, or None when it has no such file."""
    p = subprocess.run(["git", "cat-file", "blob", f"{rev}:{path}"], capture_output=True)
    return p.stdout if p.returncode == 0 else None


def workspace_version(cargo_toml):
    try:
        return tomllib.loads(cargo_toml.decode())["workspace"]["package"]["version"]
    except (KeyError, tomllib.TOMLDecodeError, UnicodeDecodeError) as e:
        raise NotRelease(f"no [workspace.package] version ({e})")


def bump_manifest(text, old, new):
    """Cargo.toml with the [workspace.package] version old -> new (that line only)."""
    lines = text.split("\n")
    section = None
    for i, line in enumerate(lines):
        s = line.strip()
        if s.startswith("["):
            section = s
        elif section == "[workspace.package]" and re.fullmatch(r'version\s*=\s*"' + re.escape(old) + r'"', s):
            lines[i] = line.replace(f'"{old}"', f'"{new}"')
            return "\n".join(lines)
    raise NotRelease(f'Cargo.toml: no version = "{old}" in [workspace.package]')


def bump_lock(text, old, new):
    """Cargo.lock with every package that has no `source` (the workspace's own) at old -> new."""
    out, block = [], []

    def flush():
        if block and block[0] == "[[package]]" and not any(b.startswith("source = ") for b in block):
            block[:] = [f'version = "{new}"' if b == f'version = "{old}"' else b for b in block]
        out.extend(block)
        block.clear()

    for line in text.split("\n"):
        if line == "[[package]]" or line.startswith("[") and not line.startswith("[[package]]"):
            flush()
        block.append(line)
    flush()
    return "\n".join(out)


def tree_files(root):
    files = {}
    for d, dirs, names in os.walk(root):
        dirs[:] = [x for x in dirs if not (d == root and x == ".git")]
        for n in names:
            p = os.path.join(d, n)
            with open(p, "rb") as f:
                files[os.path.relpath(p, root)] = f.read()
    return files


def replay(base, old, new):
    """({path: bytes} of STEP_PATHS at base, the same after the release steps)."""
    paths = [p for p in STEP_PATHS if subprocess.run(["git", "cat-file", "-e", f"{base}:{p}"], capture_output=True).returncode == 0]
    for need in ("Cargo.toml", "Cargo.lock", "scripts/fold-format-pending.sh"):
        if need not in paths:
            raise NotRelease(f"{need} missing at {base}")
    tmp = tempfile.mkdtemp(prefix="release-pr-")
    try:
        tar = subprocess.run(["git", "archive", "--format=tar", base, "--", *paths], capture_output=True, check=True).stdout
        subprocess.run(["tar", "-x", "-C", tmp], input=tar, check=True)
        before = tree_files(tmp)
        env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
        env.update(GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1")
        for args in (["init", "-q"], ["add", "-A"]):
            subprocess.run(["git", *args], cwd=tmp, env=env, capture_output=True, check=True)
        fold = subprocess.run(["bash", "scripts/fold-format-pending.sh"], cwd=tmp, env=env, capture_output=True, text=True)
        if fold.returncode != 0:
            raise NotRelease(f"fold-format-pending.sh failed on {base}: {fold.stderr.strip()[-300:]}")
        for name, bump in (("Cargo.toml", bump_manifest), ("Cargo.lock", bump_lock)):
            p = os.path.join(tmp, name)
            with open(p, encoding="utf-8") as f:
                text = f.read()
            with open(p, "w", encoding="utf-8") as f:
                f.write(bump(text, old, new))
        return before, tree_files(tmp)
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


def check(base, head, branch=None):
    """The release version when head is exactly base's release, else raises NotRelease."""
    mb = git("merge-base", base, head).strip()
    old = workspace_version(blob(mb, "Cargo.toml") or b"")
    new = workspace_version(blob(head, "Cargo.toml") or b"")
    if not VERSION.fullmatch(new):
        raise NotRelease(f"version {new!r} is not X.Y.Z or X.Y.Z-rc.N")
    # A fold-only release PR (the version already bumped on main, a late format or result change
    # folded into it): the same steps with the version unchanged, on a release-<version>-<what> branch.
    fold_only = new == old
    if branch is not None:
        want = rf"release-{re.escape(new)}-[a-z0-9][a-z0-9.-]*" if fold_only else re.escape(f"release-{new}")
        if not re.fullmatch(want, branch):
            raise NotRelease(f"branch {branch!r} is not release-{new}" + ("-<what> (a fold-only PR)" if fold_only else ""))
    before, after = replay(mb, old, new)
    if fold_only and before == after:
        raise NotRelease(f"the version stays {old} and there is nothing pending to fold")
    # Files the fold moved out of a pending/ folder: (name, the v<N> folder it went to).
    moved = []
    for p in sorted(set(before) - set(after)):
        m = re.fullmatch(r"(.*)/pending/([^/]+)", p)
        if m:
            moved += [(m.group(2), q.split("/")[-2]) for q in set(after) - set(before)
                      if re.fullmatch(re.escape(m.group(1)) + r"/v\d+/" + re.escape(m.group(2)), q)]
    changed = set(git("diff", "--no-renames", "--name-only", "-z", mb, head).split("\0")) - {""}
    changed |= {p for p in set(before) | set(after) if before.get(p) != after.get(p)}
    notes = []
    for p in sorted(changed):
        want = after.get(p) if p in before or p in after else blob(mb, p)
        have = blob(head, p)
        if want == have:
            continue
        if want is not None and have is not None and moved:
            try:
                text = have.decode()
                for name, folder in moved:
                    text = text.replace(f"{folder}/{name}", f"pending/{name}")
                if text.encode() == want:
                    notes.append(p)
                    continue
            except UnicodeDecodeError:
                pass
        state = "added" if want is None else "deleted" if have is None else "changed"
        raise NotRelease(f"{p} is {state} beyond the release steps")
    if notes:
        print(f"moved files' new folders named in: {', '.join(notes)}", file=sys.stderr)
    step = f"{new} (fold only)" if fold_only else f"{old} -> {new}"
    print(f"{step}; {len(moved)} pending format change(s) folded; tree matches the release steps", file=sys.stderr)
    return new


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--base", required=True)
    ap.add_argument("--head", required=True)
    ap.add_argument("--branch")
    a = ap.parse_args()
    try:
        version = check(a.base, a.head, a.branch)
    except (NotRelease, subprocess.CalledProcessError, OSError) as e:
        detail = e.stderr.decode(errors="replace").strip() if isinstance(e, subprocess.CalledProcessError) and e.stderr else e
        print(f"not a release version PR: {detail}", file=sys.stderr)
        version = ""
    print(f"release={version}")


if __name__ == "__main__":
    main()
