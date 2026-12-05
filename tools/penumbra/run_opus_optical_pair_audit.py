#!/usr/bin/env python3
"""Compare staged camera-relative optical–non-optical contacts in two precisions."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess

from opus_release_gates import _read_json, need

PAIR_LIMIT = 4096
PAIR_FILE_LIMIT = 1 << 20
WORLD_LIMIT = 128 << 20
POSITIVE = re.compile(r"[1-9][0-9]{0,11}")
NATURAL = re.compile(r"0|[1-9][0-9]{0,11}")
WITNESS = re.compile(r"Some\(\[([0-9]+), ([0-9]+)\]\)")
CLASS_NAMES = ("transverse", "coplanar_area", "coplanar_boundary", "boundary_or_unresolved")


def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def read_pairs(directory):
    pairs = _read_json(directory / "private-other-pairs.json", None, PAIR_FILE_LIMIT)
    need(type(pairs) is list and 0 < len(pairs) <= PAIR_LIMIT, "invalid staged pair count")
    result = []
    for row in pairs:
        need(type(row) is list and len(row) == 2, "invalid staged pair shape")
        a, b = row
        need(type(a) is str and type(b) is str and re.fullmatch(r"shell-[0-9]{2,8}", a)
             and re.fullmatch(r"other-[0-9]{3,8}", b), "invalid or reversed staged pair labels")
        result.append((a, b))
    need(len(set(result)) == len(result), "duplicate staged pair")
    return result


def parse_report(text, bits, classify=False):
    lines = text.splitlines()
    need(bool(lines), "missing native pair report")
    fields = lines[0].split("\t")
    need(len(fields) == 7 and fields[:2] == ["pair", f"f{bits}"],
         "native pair identity does not match the query")
    _, precision, n, m, visits, tested, hit = fields
    need(POSITIVE.fullmatch(n) and POSITIVE.fullmatch(m) and NATURAL.fullmatch(visits)
         and NATURAL.fullmatch(tested), "invalid native pair counters")
    n, m, visits, tested = map(int, (n, m, visits, tested))
    need(tested <= visits and tested <= n*m, "impossible native pair counters")
    pair = WITNESS.fullmatch(hit)
    need(hit == "None" or (pair and tested > 0 and int(pair[1]) < n and int(pair[2]) < m),
         "malformed native witness or facet indices")
    result = dict(precision=precision, triangles=[n, m], indices_found=hit != "None",
                  visits=visits, candidate_pairs_tested=tested, witness=hit)
    if classify:
        need(len(lines) >= 3, "missing native contact classes")
        tag, *counts = lines[1].split("\t")
        need(tag == "contact_classes" and len(counts) == 4 and all(NATURAL.fullmatch(v) for v in counts),
             "invalid native contact classes")
        counts = tuple(map(int, counts))
        need(sum(counts) <= tested and (sum(counts) > 0) == result["indices_found"],
             "native classes contradict the witness")
        support = lines[2].split("\t")
        need(len(support) == 2 and support[0] == "support_plane_matches" and support[1] in "0123"
             and len(support[1]) == 1, "invalid support-plane report")
        result.update(classes=dict(zip(CLASS_NAMES, counts)), support_plane_matches=int(support[1]))
    return result


def compare(binary, directory, classify=False):
    pairs = read_pairs(directory)
    counts = dict(contact_confirmed_both=0, no_surface_contact_both=0,
                  contact_F64_only=0, contact_F32_only=0)
    names = {(False, False): "no_surface_contact_both", (True, True): "contact_confirmed_both",
             (True, False): "contact_F64_only", (False, True): "contact_F32_only"}
    details, paths = [], {}
    classes_changed = 0
    for a, b in pairs:
        statuses = []
        for bits in (64, 32):
            shell, subject = (directory / f"{label}.world{bits}" for label in (a, b))
            for path in (shell, subject):
                if path not in paths:
                    need(path.is_file() and not path.is_symlink() and 0 < path.stat().st_size <= WORLD_LIMIT,
                         "invalid staged mesh length or file type")
                    paths[path] = digest(path)
            flag = "classify-contact" if classify else "pair"
            process = subprocess.run([binary, f"--{flag}-f{bits}", shell, subject],
                                     capture_output=True, check=True, text=True, timeout=45)
            result = parse_report(process.stdout, bits, classify)
            statuses.append(result | dict(shell_sha256=paths[shell], subject_sha256=paths[subject]))
        need(statuses[0]["triangles"] == statuses[1]["triangles"], "pair topology count changed with precision")
        key = names[tuple(s["indices_found"] for s in statuses)]
        counts[key] += 1
        if classify:
            classes_changed += statuses[0]["classes"] != statuses[1]["classes"]
        details.append(dict(private_labels=[a, b], classification=key, diagnostics=statuses))
    need(all(value == digest(path) for path, value in paths.items()), "pair input changed during audit")
    report = {"scope": "surface contacts only; no opaque closure or containment certification",
              "tested": len(pairs), **counts}
    if classify:
        report["pairs_whose_contact_class_counts_differ"] = classes_changed
    return report, details


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for n in ("binary", "directory", "private_receipt"):
        p.add_argument(n, type=Path)
    p.add_argument("--classify", action="store_true", help="use the native full contact classifier")
    args = p.parse_args()
    try:
        summary, details = compare(args.binary, args.directory, args.classify)
        with args.private_receipt.open("x") as f:
            json.dump(details, f, indent=2)
    except (ValueError, OSError, subprocess.SubprocessError):
        p.exit(2, "Optical pair audit refused; check the staged inputs and native witness.\n")
    print(json.dumps(summary, indent=2))
