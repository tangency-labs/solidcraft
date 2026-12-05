#!/usr/bin/env python3
"""Fresh native CPU topology audit behind the exact authored Opus IV gate."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import tempfile

from opus_release_gates import BASE, Refused, compare, need, read
from opus_mesh_provenance import compare as compare_mesh_bytes


def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").digest()


def parse_receipt(output, expected):
    found = {}
    for line in output.splitlines():
        row = line.split("\t")
        need(len(row) >= 3 and row[0] in expected and row[0] not in found,
             "duplicate/unknown native shell")
        need(int(row[2]) == expected[row[0]], "native shell triangle count changed")
        if row[1] == "pass":
            need(len(row) == 9, "malformed native pass receipt")
        else:
            need(row[1] == "refused" and len(row) == 5 and row[3] == "InvalidScene",
                 "malformed/unhandled native refusal")
        found[row[0]] = row[1]
    need(found.keys() == expected.keys(), "native receipt missed authored shells")
    return found


def run(authoritative, candidate, inventory, setup, native_audit, evidence, budget=30):
    need(1 <= budget <= 120, "unexpected timeout")
    files = (authoritative, candidate, inventory, setup)
    start = [digest(p) for p in files]
    pins = read(evidence / "opus-full-original-audit.json")
    need(start[2].hex() == pins["inventory_sha256"] and start[3].hex() == pins["setup_sha256"],
         "source capture not pinned")
    scene, shot = read(inventory), read(setup)
    compare(scene, shot, scene, shot, "iv")
    provenance = compare_mesh_bytes(authoritative, candidate)
    need(provenance["source_meshes"] == provenance["candidate_meshes"] == BASE["body_count"]
         and provenance["original_mesh_provenance_gate_passed"], "not the authored mesh topology")
    script = Path(__file__).with_name("prepare_opus_optical_audit.py")
    with tempfile.TemporaryDirectory(prefix="penumbra-iv-topology-") as work:
        import sys
        staged = Path(work) / "staged"
        p = subprocess.run([sys.executable, str(script), str(candidate), str(inventory), str(setup), str(staged)],
                           capture_output=True, check=True, timeout=budget)
        summary = json.loads(p.stdout)
        need(summary["shells"] == BASE["optical_bodies"] and summary["source_files_unchanged"]
             and summary["authored_counts_match_native_inventory"], "bad private staging receipt")
        # No private stage/triangles/outputs persisted across this invocation.
        sizes = {}
        for path in staged.glob("*.tri"):
            n = path.stat().st_size
            need(n > 8 and (n-8) % 36 == 0, "malformed private staged shell")
            sizes[path.name] = (n-8)//36
        need(len(sizes) == BASE["optical_bodies"] and sum(sizes.values()) == 192198,
             "incomplete optical inventory")
        p = subprocess.run([str(native_audit), str(staged)], capture_output=True, check=True,
                           timeout=budget, text=True)
        statuses = parse_receipt(p.stdout, sizes)
        refusals = [s for s in statuses if statuses[s] == "refused"]
        exact = []
        for s in refusals:
            witness = staged / (Path(s).stem + ".tri64")
            if not witness.is_file():
                continue
            p = subprocess.run([str(native_audit), "--witness", str(witness)], capture_output=True,
                               check=True, timeout=budget, text=True)
            match = re.fullmatch(r"original_f64_bruteforce Some\(\[\d+, \d+\]\) \((\d+)\)\n"
                                 r"clipped_crossing_length_mm (\d+(?:\.\d+)?)\n?", p.stdout)
            need(match and int(match.group(1)) == sizes[s] and float(match.group(2)) > 0,
                 "native Float64 topology witness not proved")
            exact.append(float(match.group(2)))
    need(start == [digest(p) for p in files], "archive or capture changed during audit")
    return {
        "source_bytes_unchanged": True, "authoritative_capture_pins_verified": True,
        "reference_shells": len(statuses), "reference_optical_triangles": sum(sizes.values()),
        "native_f32_shell_passes": len(statuses)-len(refusals),
        "native_f32_shell_refusals": len(refusals),
        "native_f64_source_crossings_proven": len(exact),
        "native_f64_crossing_length_mm": exact,
        "original_render_qualified": False,
        "scope": "native_cpu_body_local_topology_not_full_scene_admission",
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("authoritative", "candidate", "inventory", "setup", "native_audit"):
        parser.add_argument(name, type=Path)
    parser.add_argument("--evidence", type=Path, default=Path(__file__).with_name("evidence"))
    p = parser.parse_args()
    try:
        summary = run(p.authoritative.resolve(), p.candidate.resolve(), p.inventory.resolve(),
                      p.setup.resolve(), p.native_audit.resolve(), p.evidence.resolve())
    except (Refused, KeyError, TypeError, ValueError, OSError, subprocess.SubprocessError):
        parser.exit(2, "Native Opus IV topology gate refused invalid or incomplete inputs.\n")
    print(json.dumps(summary, indent=2, allow_nan=False))


if __name__ == "__main__":
    main()
