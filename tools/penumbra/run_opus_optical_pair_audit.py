#!/usr/bin/env python3
"""Compare staged camera-relative optical–non-optical contacts in two precisions."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess

def require(condition, message):
    if not condition:
        raise ValueError(message)

def valid_pair(shell, other):
    if re.fullmatch(r"shell-[0-9]{2}", shell) is None:
        return False
    if re.fullmatch(r"other-[0-9]{3,4}", other) is None:
        return False
    index = int(other[6:])
    return index < 1024 and other == f"other-{index:03}"

def checker_command(binary):
    # argparse must preserve the spelling: Path("./checker") drops "./".
    command = os.fspath(binary)
    return Path(command).resolve(strict=True) if os.path.dirname(command) else command

def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f,"sha256").hexdigest()

def compare(binary, directory):
    binary = checker_command(binary)
    pairs=json.loads((directory/"private-other-pairs.json").read_text())
    require(len(pairs) <= 4096, "pair audit exceeds 4096 candidates")
    counts={"contact_confirmed_both":0,"no_surface_contact_both":0,
            "contact_F64_only":0,"contact_F32_only":0}
    details=[]
    paths={}
    for a,b in pairs:
        require(valid_pair(a, b), "invalid staged optical pair labels")
        statuses=[]
        for bits in (64,32):
            shell=directory/f"{a}.world{bits}"
            subject=directory/f"{b}.world{bits}"
            for path in (shell,subject):
                if path not in paths:
                    paths[path]=digest(path)
            result=subprocess.run([binary,f"--pair-f{bits}",shell,subject],capture_output=True,check=True,text=True,timeout=45)
            pair,precision,n,m,visits,tested,hit=result.stdout.splitlines()[0].split("\t")
            require(pair == "pair" and precision == f"f{bits}", "unexpected contact checker result")
            statuses.append({"precision":precision,"indices_found":hit!="None",
                "visits":int(visits),"candidate_pairs_tested":int(tested),"witness":hit,"shell_sha256":paths[shell],"subject_sha256":paths[subject]})
        found=tuple(s["indices_found"] for s in statuses)
        key={(False,False):"no_surface_contact_both",(True,True):"contact_confirmed_both",
             (True,False):"contact_F64_only",(False,True):"contact_F32_only"}[found]
        counts[key]+=1
        details.append({"private_labels":[a,b],"classification":key,"diagnostics":statuses})
    require(all(value == digest(path) for path, value in paths.items()), "pair input changed during audit")
    return {"scope":"surface contacts only; no opaque closure or containment certification",
            "tested":len(pairs),**counts},details

if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("binary")
    for n in ("directory","private_receipt"):p.add_argument(n,type=Path)
    a=p.parse_args()
    summary,details=compare(a.binary,a.directory)
    with a.private_receipt.open("x") as f:json.dump(details,f,indent=2)
    print(json.dumps(summary,indent=2))
