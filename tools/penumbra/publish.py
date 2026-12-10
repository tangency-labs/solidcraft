"""Publish a verified local Opus deliverable without replacing an earlier one."""
import argparse
import ctypes
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import stat
import tempfile

from accept import verify, require

PLAN_LIMIT = 24 * 1024**2
FRAMES = 36_000
DIGEST = re.compile(r"[0-9a-f]{64}")
SAFE_ID = re.compile(r"[A-Za-z0-9][A-Za-z0-9_.-]{0,95}")
FILE_BOUND = {"exr": 384 * 1024**2, "png": 300 * 1024**2}

def sha(data):
    return hashlib.sha256(data).hexdigest()

def write(path, data):
    with path.open("xb") as f:
        f.write(data)
        f.flush()
        os.fsync(f.fileno())

def syncdir(path):
    fd = os.open(path, os.O_DIRECTORY | os.O_RDONLY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)

def capture(path, dest, expected):
    cap = FILE_BOUND[path.suffix[1:]]
    fd=os.open(path,os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    checksum=hashlib.sha256()
    with os.fdopen(fd,"rb") as f:
        st=os.fstat(f.fileno())
        require(stat.S_ISREG(st.st_mode) and 0 < st.st_size <= cap, f"invalid input {path.name}")
        size=0
        with dest.open("xb") as out:
            while chunk:=f.read(1024**2):
                size+=len(chunk)
                require(size<=cap, f"input exceeds bound {path.name}")
                checksum.update(chunk)
                out.write(chunk)
            require(size==st.st_size and checksum.hexdigest()==expected,f"capture digest mismatch: {path.name}")
            out.flush()
            os.fsync(out.fileno())

def publish(plan, expected_sha, source, out):
    require(bool(DIGEST.fullmatch(expected_sha)),"expected SHA-256 must come from the trusted plan")
    with plan.open("rb") as f:
        sealed=f.read(PLAN_LIMIT+1)
    require(len(sealed)<=PLAN_LIMIT and sha(sealed)==expected_sha,"plan digest does not match the pinned SHA-256")
    p=json.loads(sealed)
    require(p.get("version")==1,"unsupported plan version")
    require(isinstance(p["size"],list) and len(p["size"])==2 and all(type(x) is int and 0<x<=8192 for x in p["size"]) and p["size"][0]*p["size"][1]<=33_554_432,"out-of-bounds frame dimensions")
    require(isinstance(p["frames"],list) and 1<=len(p["frames"])<=FRAMES,"out-of-bounds frame count")
    ids=set()
    for i,rec in enumerate(p["frames"]):
        k=rec.get("id")
        require(isinstance(k,str) and SAFE_ID.fullmatch(k) and k not in ids, "invalid or repeated frame ID")
        ids.add(k)
        require(all(isinstance(rec.get(field),str) and DIGEST.fullmatch(rec[field]) for field in ("linear_sha256","preview_sha256")),"invalid frame fingerprint")
        if "repeat_of" in rec:
            require(type(rec["repeat_of"]) is int and 0<=rec["repeat_of"]<i,"invalid repeat index")
    require(source.is_dir(),"missing input capture directory")
    parent=out.parent.resolve(strict=True)
    require(out.name not in ("",".","..") and parent.is_dir(),"invalid destination")
    target=parent/out.name
    if os.path.lexists(target):
        raise FileExistsError(target)
    scratch=Path(tempfile.mkdtemp(prefix=".opus-verifying-",dir=parent))
    moved=False
    try:
        stageplan=scratch/"plan.json"
        write(stageplan,sealed)
        for folder in ("linear","preview"):
            (scratch/folder).mkdir()
        rows=[]
        for i,rec in enumerate(p["frames"]):
            k=rec["id"]
            exr=f"linear/{i:06d}.exr"; png=f"preview/{i:06d}.png"
            capture(source/f"{k}.exr",scratch/exr,rec["linear_sha256"])
            capture(source/f"{k}.png",scratch/png,rec["preview_sha256"])
            rows.append(dict(index=i,id=k,linear=exr,preview=png))
        def j(obj):return (json.dumps(obj,sort_keys=True,indent=2)+"\n").encode()
        write(scratch/"manifest.json",j(dict(version=1,plan_sha256=expected_sha,frames=rows)))
        checked=verify(stageplan,scratch)
        report=dict(checked,plan_sha256=expected_sha)
        write(scratch/"receipt.json",j(report))
        for d in (scratch/"linear",scratch/"preview",scratch):
            syncdir(d)
        # Linux target: if ambiguous or not supported, do not overwrite or use
        # an unsafe check-then-replace fallback. Both dirs share one parent.
        rename2=ctypes.CDLL(None,use_errno=True).renameat2
        rename2.argtypes=(ctypes.c_int,ctypes.c_char_p,ctypes.c_int,ctypes.c_char_p,ctypes.c_uint)
        rename2.restype=ctypes.c_int
        if rename2(-100,os.fsencode(scratch),-100,os.fsencode(target),1):
            e=ctypes.get_errno()
            raise OSError(e,os.strerror(e),str(target))
        moved=True
        syncdir(parent)
        return report
    finally:
        if not moved:
            shutil.rmtree(scratch)

if __name__=="__main__":
    cli=argparse.ArgumentParser(description=__doc__)
    cli.add_argument("plan",type=Path)
    cli.add_argument("pinned_sha256")
    cli.add_argument("capture_dir",type=Path)
    cli.add_argument("new_delivery_dir",type=Path)
    args=cli.parse_args()
    try:
        print(json.dumps(publish(args.plan,args.pinned_sha256,args.capture_dir,args.new_delivery_dir)))
    except Exception as error:
        print(json.dumps(dict(accepted=False,error=str(error))))
        raise SystemExit(1)
