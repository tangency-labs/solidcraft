#!/usr/bin/env python3
"""Run the native component witness on non-contact pairs from the exact contact audit."""
import argparse
import json
from pathlib import Path
import re
import subprocess
import tempfile
from opus_release_gates import _read_json, need
from run_opus_optical_pair_audit import MeshSnapshots, PAIR_LIMIT

SHELL_ID = re.compile(r"shell-[0-9]{2,8}")
SUBJECT_ID = re.compile(r"other-[0-9]{3,8}")
SHA = re.compile(r"[0-9a-f]{64}")

def classify(binary, world, prior, invalid_shells):
    with tempfile.TemporaryDirectory(prefix="penumbra-component-") as private:
        return _classify(Path(binary).resolve(strict=True), world, prior, invalid_shells,
                         MeshSnapshots(Path(private)))


def _classify(binary, world, prior, invalid_shells, snapshots):
    cases = _read_json(prior, None, 16 << 20)
    need(type(cases) is list and 0 < len(cases) <= PAIR_LIMIT, "invalid contact receipt count")
    witnesses=[]
    aggregate={"pairs":len(cases),"noncontact_certificates_consumed":0,"surface_contact_or_uncertain_pairs_skipped":0,
               "unqualified_optical_shell_pairs_skipped":0,"outside_both":0,"embedded_both":0,
               "mixed_both":0,"unresolved_or_disagreement":0}
    totals={"f64":[0,0,0],"f32":[0,0,0]}
    cached = {}
    seen = set()
    for case in cases:
        shell, other = case["private_labels"]
        need(isinstance(shell, str) and SHELL_ID.fullmatch(shell)
             and isinstance(other, str) and SUBJECT_ID.fullmatch(other), "invalid or reversed component labels")
        need((shell, other) not in seen, "duplicate component case")
        seen.add((shell, other))
        need(case["classification"] in ("no_surface_contact_both", "contact_confirmed_both",
             "contact_F64_only", "contact_F32_only"), "unknown contact classification")
        if case["classification"]!="no_surface_contact_both":
            aggregate["surface_contact_or_uncertain_pairs_skipped"]+=1
            continue
        if shell in invalid_shells:
            aggregate["unqualified_optical_shell_pairs_skipped"]+=1
            continue
        receipts={d["precision"]:d for d in case["diagnostics"]}
        need(len(case["diagnostics"]) == 2 and set(receipts) == {"f32", "f64"},
             "invalid non-contact precisions")
        need(all(d["indices_found"] is False and d["witness"] == "None"
                 and all(isinstance(d.get(key), str) and SHA.fullmatch(d[key])
                         for key in ("shell_sha256", "subject_sha256")) for d in receipts.values()),
             "invalid non-contact certificate")
        inputs = {}
        available = True
        for bits in (64,32):
            row = receipts[f"f{bits}"]
            a, _ = snapshots.get(world / f"{shell}.world{bits}", row["shell_sha256"])
            b, _ = snapshots.get(world / f"{other}.world{bits}", row["subject_sha256"])
            inputs[bits] = (a, b)
            if a not in cached:
                cached[a]=subprocess.run([binary,"--certify-shell",a],capture_output=True,text=True,check=True,timeout=60).stdout.strip()
                need(cached[a] == "certified" or cached[a].startswith("refused: "), "invalid shell result")
            available = available and cached[a]=="certified"
        if not available:
            aggregate["unqualified_optical_shell_pairs_skipped"]+=1
            continue
        aggregate["noncontact_certificates_consumed"]+=1
        rows=[]
        for bits in (64,32):
            out=subprocess.run([binary, *inputs[bits]],
              capture_output=True,text=True,check=True,timeout=45)
            prec,n_out,n_in,n_amb,visits=out.stdout.strip().split("\t")
            need(prec == f"f{bits}", "wrong native component precision")
            counts=list(map(int,(n_out,n_in,n_amb)))
            need(min(*counts, int(visits)) >= 0 and sum(counts) > 0, "invalid native component counters")
            totals[prec]=[a+b for a,b in zip(counts,totals[prec])]
            verdict="unresolved" if counts[2] else ("mixed" if all(counts[:2]) else ("inside" if counts[1] else "outside"))
            rows.append({"precision":prec,"counts_out_in_unresolved":counts,
                         "triangle_visits":int(visits),"verdict":verdict})
        a,b=rows
        if a["verdict"]!=b["verdict"] or a["verdict"]=="unresolved" or a["counts_out_in_unresolved"]!=b["counts_out_in_unresolved"]:
            verdict="unresolved_or_disagreement"
        else:
            verdict={"outside":"outside_both","inside":"embedded_both","mixed":"mixed_both"}[a["verdict"]]
        aggregate[verdict]+=1
        witnesses.append({"private_labels":[shell,other],"classification":verdict,"diagnostics":rows})
    aggregate["component_checks_out_in_unresolved"]=totals
    aggregate["placed_shell_precisions_certified"]=sum(s=="certified" for s in cached.values())
    aggregate["placed_shell_precisions_refused"]=sum(s!="certified" for s in cached.values())
    need(len(witnesses) + aggregate["unqualified_optical_shell_pairs_skipped"]
         + aggregate["surface_contact_or_uncertain_pairs_skipped"] == len(cases), "incomplete component report")
    return aggregate,witnesses

if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    for n in ("binary","private_directory","private_contact_receipt","private_output"):
        p.add_argument(n,type=Path)
    p.add_argument("--exclude-uncertified-shell",action="append",default=[])
    a=p.parse_args()
    try:
        summary, detail = classify(a.binary, a.private_directory, a.private_contact_receipt,
                                   set(a.exclude_uncertified_shell))
        with a.private_output.open("x") as f:
            json.dump(detail, f, indent=2)
    except (ValueError, KeyError, TypeError, OSError, subprocess.SubprocessError):
        p.exit(2, "Optical component audit refused; check the staged inputs and contact receipt.\n")
    print(json.dumps(summary,indent=2))
