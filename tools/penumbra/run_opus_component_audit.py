#!/usr/bin/env python3
"""Run the native component witness on non-contact pairs from the exact contact audit."""
import argparse
import json
from pathlib import Path
import re
import subprocess
from run_opus_optical_pair_audit import digest

SAFE_ID = re.compile(r"(shell-[0-9]{2}|other-[0-9]{3})\Z")

def classify(binary, world, prior, invalid_shells):
    cases=json.loads(prior.read_text())
    assert len(cases)<=4096
    witnesses=[]
    aggregate={"pairs":len(cases),"noncontact_certificates_consumed":0,"surface_contact_or_uncertain_pairs_skipped":0,
               "unqualified_optical_shell_pairs_skipped":0,"outside_both":0,"embedded_both":0,
               "mixed_both":0,"unresolved_or_disagreement":0}
    totals={"f64":[0,0,0],"f32":[0,0,0]}
    cached = {}
    before = {}
    def freeze(path, want):
        if path not in before: before[path]=digest(path)
        assert before[path]==want, "component audit requires identical non-contact input bytes"
    for case in cases:
        shell,other=case['private_labels']
        assert SAFE_ID.fullmatch(shell) and SAFE_ID.fullmatch(other)
        if case["classification"]!="no_surface_contact_both":
            aggregate["surface_contact_or_uncertain_pairs_skipped"]+=1
            continue
        if shell in invalid_shells:
            aggregate["unqualified_optical_shell_pairs_skipped"]+=1
            continue
        receipts={d["precision"]:d for d in case["diagnostics"]}
        assert set(receipts)=={"f32","f64"}
        assert all(not d["indices_found"] for d in receipts.values())
        available = True
        for bits in (64,32):
            a=world/f"{shell}.world{bits}"
            b=world/f"{other}.world{bits}"
            freeze(a,receipts[f"f{bits}"]["shell_sha256"])
            freeze(b,receipts[f"f{bits}"]["subject_sha256"])
            if a not in cached:
                cached[a]=subprocess.run([binary,"--certify-shell",a],capture_output=True,text=True,check=True,timeout=60).stdout.strip()
                assert cached[a]=="certified" or cached[a].startswith("refused: ")
            available = available and cached[a]=="certified"
        if not available:
            aggregate["unqualified_optical_shell_pairs_skipped"]+=1
            continue
        aggregate["noncontact_certificates_consumed"]+=1
        rows=[]
        for bits in (64,32):
            out=subprocess.run([binary,world/f"{shell}.world{bits}",world/f"{other}.world{bits}"],
              capture_output=True,text=True,check=True,timeout=45)
            prec,n_out,n_in,n_amb,visits=out.stdout.strip().split("\t")
            assert prec==f"f{bits}"
            counts=list(map(int,(n_out,n_in,n_amb)))
            assert sum(counts)>0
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
    assert all(want==digest(path) for path,want in before.items()), "component input changed during audit"
    assert len(witnesses)+aggregate["unqualified_optical_shell_pairs_skipped"]+aggregate["surface_contact_or_uncertain_pairs_skipped"]==len(cases)
    return aggregate,witnesses

if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    for n in ("binary","private_directory","private_contact_receipt","private_output"):
        p.add_argument(n,type=Path)
    p.add_argument("--exclude-uncertified-shell",action="append",default=[])
    a=p.parse_args()
    summary,detail=classify(a.binary,a.private_directory,a.private_contact_receipt,set(a.exclude_uncertified_shell))
    with a.private_output.open("x") as f: json.dump(detail,f,indent=2)
    print(json.dumps(summary,indent=2))
