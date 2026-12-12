#!/usr/bin/env python3
"""Build the kernel case gallery (GitHub Pages) from the case entries beside it.

    python3 crates/solidcore/tests/kernel_cases_gallery/build.py              # -> bin/gallery/
    python3 crates/solidcore/tests/kernel_cases_gallery/build.py --out DIR

Standard library only. Reads `../kernel_cases/<area>/<case>.json` with the render beside it and
`../kernel_cases_known_failing/`. Output is deterministic: sorted, and the only date is HEAD's
commit date. Case text is HTML-escaped before a small markdown subset (inline code, bold, italic,
http(s) links) is applied, so no raw HTML from the data reaches the page.
"""
import argparse
import collections
import html
import json
import os
import pathlib
import re
import shutil
import subprocess

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parents[3]  # solidcore/, above crates/solidcore/tests/kernel_cases_gallery
REPO = os.environ.get("GITHUB_REPOSITORY", "tangency-labs/solidcore")
REPO_URL = f"https://github.com/{REPO}"

esc = html.escape


def head_info():
    sha, date = subprocess.run(["git", "-C", str(ROOT), "log", "-1", "--format=%H %cI"], check=True,
                               capture_output=True, text=True).stdout.split()
    return sha, date


KERNEL_CASES = HERE.parent / "kernel_cases"
KNOWN_FAILING_CASES = HERE.parent / "kernel_cases_known_failing"
CASE_STATUS_TEXT = {"pass": "passes", "refused": "refused as expected", "failing": "known failing"}
CASE_STATUS_CLASS = {"pass": "PASS", "refused": "REFUSED", "failing": "FAIL"}


def load_gallery():
    """{area: [case]} for the case gallery: every case of each area that has a render.

    A render is `<area>/<case>.jpg` beside the case's entry. A case's status comes from the
    data alone: listed in kernel_cases_known_failing/ -> failing (with its reason); `expected.outcome`
    "refused" -> refused as expected; otherwise it passes.
    """
    listed = {p.relative_to(KNOWN_FAILING_CASES).with_suffix("").as_posix(): json.loads(p.read_text())
              for p in KNOWN_FAILING_CASES.rglob("*.json")}
    areas = sorted({p.parent for p in KERNEL_CASES.rglob("*.jpg")})
    gallery = {}
    for d in areas:
        area = d.relative_to(KERNEL_CASES).as_posix()
        cases = []
        for f in sorted(d.glob("*.json")):
            if f.name.endswith(".bodies.json"):
                continue
            e = json.loads(f.read_text())
            name = e.get("case", f.stem)
            expected = e.get("expected") or {}
            kf = listed.get(f"{area}/{name}")
            if kf:
                status, detail = "failing", kf.get("reason", "")
            elif expected.get("outcome") == "refused":
                status, detail = "refused", expected.get("refusal", "")
            else:
                status, detail = "pass", ""
            img = f.with_suffix(".jpg")
            cases.append({"case": name, "what": e.get("what", ""), "note": e.get("gallery_note", ""),
                          "status": status, "detail": detail,
                          "issue": kf.get("issue", "") if kf else "",
                          "image": img if img.exists() else None})
        gallery[area] = cases
    return gallery


def gallery_body(gallery):
    counts = collections.Counter(c["status"] for cs in gallery.values() for c in cs)
    total = sum(counts.values())
    sections = []
    for area, cases in gallery.items():
        tid = "cases-" + re.sub(r"[^a-z0-9]+", "-", area.lower())
        rows = []
        for c in cases:
            img = (f'<img src="cases/{esc(area)}/{esc(c["case"])}.jpg" width="240" loading="lazy" alt="{esc(c["case"])}">'
                   if c["image"] else '<span class="muted">no render</span>')
            if c["status"] == "failing":
                issue = c["issue"]
                # `issue` is `<repo>#<n>` (a repository of the organisation) or "to file".
                ref = re.fullmatch(r"([\w.-]+)#(\d+)", issue)
                issue_html = ""
                if ref:
                    url = f"https://github.com/{REPO.split('/')[0]}/{ref.group(1)}/issues/{ref.group(2)}"
                    issue_html = f' (<a href="{esc(url)}">{esc(issue)}</a>)'
                det = f'<div class="small">{inline(c["detail"])}{issue_html}</div>'
            elif c["status"] == "refused" and c["detail"]:
                det = f'<div class="small">the refusal names “{inline(c["detail"])}”</div>'
            else:
                det = ""
            note = f'<div class="small">{inline(c["note"])}</div>' if c["note"] else ""
            rows.append(
                f'<tr data-status="{c["status"]}"><td class="render">{img}</td>'
                f'<td><code>{esc(c["case"])}</code><div>{inline(c["what"])}</div>{note}</td>'
                f'<td data-v="{c["status"]}"><span class="v v-{CASE_STATUS_CLASS[c["status"]]}">'
                f'{CASE_STATUS_TEXT[c["status"]]}</span>{det}</td></tr>')
        ac = collections.Counter(c["status"] for c in cases)
        opts = "".join(f'<option value="{k}">{CASE_STATUS_TEXT[k]} ({ac[k]})</option>'
                       for k in CASE_STATUS_TEXT if ac[k])
        sections.append(f"""<section>
<h2 id="{esc(area)}">{esc(area)}</h2>
<p class="muted">{len(cases)} cases from <a href="{REPO_URL}/tree/main/crates/solidcore/tests/kernel_cases/{esc(area)}"><code>crates/solidcore/tests/kernel_cases/{esc(area)}/</code></a>.</p>
<div class="filters" data-table="{tid}">
<label>Search <input type="search" name="q" placeholder="case or text"></label>
<label>Status <select name="status"><option value="">all</option>{opts}</select></label>
<span class="count" aria-live="polite"></span>
</div>
<div class="scroll"><table id="{tid}" class="sortable gallery"><thead><tr><th>Render</th>
<th data-sort="text">Case</th><th data-sort="text">Status</th></tr></thead>
<tbody>{"".join(rows)}</tbody></table></div>
</section>""")
    return f"""
<h1>Kernel cases</h1>
<p class="muted">Every case of the kernel corpus's areas that have renders, with its render, what it is and its
status: {counts["pass"]} pass, {counts["refused"]} are refused as they expect, {counts["failing"]} are known failing
({total} in all). Generated from the entries in
<a href="{REPO_URL}/tree/main/crates/solidcore/tests/kernel_cases"><code>crates/solidcore/tests/kernel_cases/</code></a>
and <a href="{REPO_URL}/tree/main/crates/solidcore/tests/kernel_cases_known_failing"><code>kernel_cases_known_failing/</code></a>:
a case on that list is known failing, with its reason; a case whose <code>expected.outcome</code> is
<code>refused</code> is refused as expected; any other case passes. A render is
<code>&lt;area&gt;/&lt;case&gt;.jpg</code> beside the case; a refused or stopped case shows the part as it was before
the operation.</p>
{"".join(sections)}
"""



# ---------------------------------------------------------------- markdown subset

def inline(text):
    """Escape `text`, then render `code`, **bold**, *italic* and http(s) links."""
    out = []
    for i, part in enumerate(re.split(r"(`[^`]*`)", text)):
        if i % 2:
            out.append(f"<code>{esc(part[1:-1])}</code>")
            continue
        s = esc(part, quote=False)
        s = re.sub(r"\[([^\]]+)\]\((https?://[^)\s]+)\)",
                   lambda m: f'<a href="{esc(m.group(2))}">{m.group(1)}</a>', s)
        s = re.sub(r"\*\*(.+?)\*\*", r"<strong>\1</strong>", s)
        s = re.sub(r"(?<![\w*])\*(?!\s)(.+?)(?<!\s)\*(?![\w*])", r"<em>\1</em>", s)
        out.append(s)
    return "".join(out)


def page(body, head_sha, head_date):
    return f"""<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Kernel cases · solidcore</title>
<meta name="description" content="Every kernel case with a render, and whether it passes, is refused as expected or is known failing.">
<link rel="stylesheet" href="assets/style.css">
<link rel="icon" href="assets/logo.svg" type="image/svg+xml">
</head>
<body>
<header class="top"><div class="wrap">
<a class="brand" href="index.html"><img src="assets/logo.svg" alt="" width="28" height="28">solidcore</a>
<nav><a href="{REPO_URL}">GitHub</a></nav>
</div></header>
<main class="wrap">
{body}
</main>
<footer class="wrap">Generated from <a href="{REPO_URL}/tree/{head_sha}"><code>{head_sha[:8]}</code></a>
({esc(head_date)}) by <code>crates/solidcore/tests/kernel_cases_gallery/build.py</code>.
Apache-2.0. Not affiliated with or endorsed by NVIDIA.</footer>
<script src="assets/app.js"></script>
</body>
</html>
"""


def build(out):
    head_sha, head_date = head_info()
    gallery = load_gallery()
    if out.exists():
        shutil.rmtree(out)
    (out / "assets").mkdir(parents=True)
    for f in ("style.css", "app.js"):
        shutil.copy(HERE / f, out / "assets" / f)
    shutil.copy(ROOT / "assets/logo.svg", out / "assets/logo.svg")
    for area, cases in gallery.items():
        for c in cases:
            if c["image"]:
                dst = out / "cases" / area / f'{c["case"]}.jpg'
                dst.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy(c["image"], dst)
    text = page(gallery_body(gallery), head_sha, head_date)
    # cases.html keeps the address the docs link to; index.html is the same page.
    (out / "cases.html").write_text(text)
    (out / "index.html").write_text(text)
    return sum(len(cs) for cs in gallery.values())


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--out", default=str(ROOT / "bin/gallery"))
    a = ap.parse_args()
    n = build(pathlib.Path(a.out).resolve())
    print(f"gallery: {n} kernel cases -> {a.out}")


if __name__ == "__main__":
    main()
