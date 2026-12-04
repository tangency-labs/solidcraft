#!/usr/bin/env python3
"""Compare staged camera-relative optical–non-optical contacts in two precisions."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess

def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f,"sha256").hexdigest()

def compare(binary, directory):
    pairs=json.loads((directory/"private-other-pairs.json").read_text())
    assert len(pairs)<=4096
    counts={"contact_confirmed_both":0,"no_surface_contact_both":0,
            "contact_F64_only":0,"contact_F32_only":0}
    details=[]
    paths={}
    for a,b in pairs:
        assert all(x.startswith(("shell-","other-")) and x.rsplit("-",1)[1].isdigit() for x in (a,b))
        statuses=[]
        for bits in (64,32):
            shell=directory/f"{a}.world{bits}"
            subject=directory/f"{b}.world{bits}"
            for path in (shell,subject):
                if path not in paths:
                    paths[path]=digest(path)
            result=subprocess.run([binary,f"--pair-f{bits}",shell,subject],capture_output=True,check=True,text=True,timeout=45)
            pair,precision,n,m,visits,tested,hit=result.stdout.splitlines()[0].split("\t")
            assert pair=="pair" and precision==f"f{bits}"
            statuses.append({"precision":precision,"indices_found":hit!="None",
                "visits":int(visits),"candidate_pairs_tested":int(tested),"witness":hit,"shell_sha256":paths[shell],"subject_sha256":paths[subject]})
        found=tuple(s["indices_found"] for s in statuses)
        key={(False,False):"no_surface_contact_both",(True,True):"contact_confirmed_both",
             (True,False):"contact_F64_only",(False,True):"contact_F32_only"}[found]
        counts[key]+=1
        details.append({"private_labels":[a,b],"classification":key,"diagnostics":statuses})
    assert all(value==digest(path) for path,value in paths.items()), "pair input changed during audit"
    return {"scope":"surface contacts only; no opaque closure or containment certification",
            "tested":len(pairs),**counts},details

if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    for n in ("binary","directory","private_receipt"):p.add_argument(n,type=Path)
    a=p.parse_args()
    summary,details=compare(a.binary,a.directory)
    with a.private_receipt.open("x") as f:json.dump(details,f,indent=2)
    print(json.dumps(summary,indent=2))
