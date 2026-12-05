#!/usr/bin/env python3
"""Read-only, aggregate mesh provenance for two SolidCraft save containers.

The first input must be the authoritative Opus IV archive chosen by the
caller. This tool verifies referenced content, not external authorization.
It never extracts an archive or emits its blobs, paths, hashes or geometry.
"""
import argparse
from collections import Counter
import hashlib
import json
from pathlib import Path
import re
import struct
import zipfile

from opus_release_gates import Refused, need, object_without_duplicate_keys, pin

BLOB = re.compile(r"blobs/([a-f0-9]{64})\.mesh")
MAX_DOCUMENT = 32 << 20
MAX_MESH = 32 << 20
MAX_REFERENCED_MESH_BYTES = 192 << 20
MAX_MEMBERS = 4096


def debug_never(value):
    raise Refused("nonfinite document JSON")


def indexed_rows(rows):
    out = {}
    for value in rows:
        key = value["id"]
        need(type(key) is int and key >= 0 and key not in out, "invalid document instance identity")
        out[key] = value
    return out


def asset(archive, infos, member):
    m = BLOB.fullmatch(member)
    need(m and member in infos, "unresolved mesh blob")
    nbytes = infos[member].file_size
    need(24 <= nbytes <= MAX_MESH and not infos[member].flag_bits & 1, "mesh blob budget/encoding")
    raw = archive.read(infos[member])
    whole = hashlib.sha256(raw).hexdigest()
    need(whole == m.group(1), "mesh byte digest disagrees with content address")
    magic, p, t = struct.unpack_from("<8sQQ", raw)
    need(magic in (b"SCMESH01", b"SCMESH02") and p > 0 and t > 0 and p % 3 == t % 3 == 0,
         "invalid mesh section format")
    start = 32 if magic == b"SCMESH02" else 24
    need(len(raw) >= start, "truncated mesh header")
    normals = struct.unpack_from("<Q", raw, 24)[0] if start == 32 else 0
    d = start + 8*p
    e = d + 4*t
    need(e + normals*8 == len(raw) and normals in (0, t*3), "invalid mesh byte counts")
    data = memoryview(raw)
    need(all(i < p//3 for (i,) in struct.iter_unpack("<I", data[d:e])), "invalid mesh triangle index")
    return (whole, nbytes, hashlib.sha256(data[start:d]).digest(),
            hashlib.sha256(data[d:e]).digest(), hashlib.sha256(data[e:]).digest(), p//3, t//3)


def inspect(path):
    with zipfile.ZipFile(path, "r") as archive:
        rows = archive.infolist()
        need(len(rows) <= MAX_MEMBERS, "too many archive members")
        infos = {x.filename:x for x in rows}
        need(len(infos) == len(rows) and "document.json" in infos, "invalid archive member identity")
        doc = infos["document.json"]
        need(0 < doc.file_size <= MAX_DOCUMENT and not doc.flag_bits & 1, "document budget/encoding")
        document = json.loads(archive.read(doc), object_pairs_hook=object_without_duplicate_keys,
                              parse_constant=debug_never)
        features = indexed_rows(document["features"])
        occurrences = indexed_rows(document["occurrences"])
        meshes, cached = {}, {}
        budget = 0
        for k, f in features.items():
            for m in f.get("meshes", []):
                key = (k, m["name"])
                need(isinstance(key[1], str) and key[1] and key not in meshes, "ambiguous mesh definition")
                need(m.get("positions") == [] and m.get("triangles") == [] and not m.get("corner_normals"),
                     "inline or ambiguous geometry is not covered")
                ref = m["mesh_blob"]
                if ref not in cached:
                    need(ref in infos, "missing mesh blob")
                    budget += infos[ref].file_size
                    need(budget <= MAX_REFERENCED_MESH_BYTES, "aggregate mesh budget")
                    cached[ref] = asset(archive, infos, ref)
                meshes[key] = cached[ref]
        return document, features, occurrences, meshes


def row_without_mesh_payloads(row):
    compare = {k:v for k,v in row.items() if k != "meshes"}
    if "meshes" in row:
        compare["meshes"] = [{k:v for k,v in m.items() if k != "mesh_blob"} for m in row["meshes"]]
    return compare


def compare(source, candidate):
    old_doc, old_features, old_occ, a = inspect(source)
    new_doc, new_features, new_occ, b = inspect(candidate)
    need(bool(a), "source archive has no referenced meshes")
    matched = a.keys() & b.keys()
    mutations = Counter()
    for key in matched:
        x, y = a[key], b[key]
        if x[0] != y[0]:
            mutations["changed_blobs"] += 1
            if x[2] != y[2]: mutations["positions_changed"] += 1
            if x[3] != y[3]: mutations["triangle_indices_changed"] += 1
            if x[4] != y[4]: mutations["corner_normals_changed"] += 1
            if x[5:] != y[5:]: mutations["vertex_or_triangle_count_changed"] += 1
            if x[2:] == y[2:]: mutations["encoding_only_changed"] += 1
    def changes(before, after, project=lambda row: row):
        return sum(k not in after or pin(project(row)) != pin(project(after[k])) for k,row in before.items())
    feature_edits = changes(old_features, new_features, row_without_mesh_payloads)
    occurrence_edits = changes(old_occ, new_occ)
    setup = old_doc["render"]["setups"]["OPUS Master"]
    candidate_master = new_doc["render"]["setups"].get("OPUS Master")
    master_equal = pin(setup) == pin(candidate_master)
    identical = len(matched) - mutations["changed_blobs"]
    return {
        "source_meshes": len(a), "candidate_meshes": len(b),
        "original_meshes_byte_identical": identical,
        "original_meshes_missing": len(a)-len(matched),
        "added_meshes": len(b)-len(matched),
        **{k:mutations[k] for k in ("changed_blobs", "positions_changed", "triangle_indices_changed",
                                   "corner_normals_changed", "vertex_or_triangle_count_changed", "encoding_only_changed")},
        "changed_or_missing_source_feature_metadata": feature_edits,
        "changed_or_missing_source_occurrences": occurrence_edits,
        "original_master_setup_equal": master_equal,
        "all_original_meshes_byte_identical": identical == len(a),
        "original_mesh_provenance_gate_passed": identical == len(a) and not feature_edits and
                                               not occurrence_edits and master_equal,
        "render_qualified": False,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--require-unchanged-originals", action="store_true")
    args = parser.parse_args()
    try:
        vs = compare(args.source, args.candidate)
    except (OSError, KeyError, TypeError, ValueError, UnicodeError, zipfile.BadZipFile, struct.error):
        parser.exit(2, "Opus container refused; check format, content addressing and capture provenance.\n")
    print(json.dumps(vs, indent=2))
    if args.require_unchanged_originals and not vs["original_mesh_provenance_gate_passed"]:
        parser.exit(1, "At least one original mesh or authored binding changed.\n")


if __name__ == "__main__":
    main()
