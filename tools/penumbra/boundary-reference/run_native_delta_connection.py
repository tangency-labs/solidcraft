"""Compare actual production WGSL against the independent CPU solver."""
import argparse
import collections
import json
import os
from pathlib import Path
import struct
import subprocess
import sys
import numpy as np

from certified_bvh import CertifiedBvh
from check_retained_delta_connection import find
from optical_delta_connection import Connection,UnresolvedConnection,connect
from optical_delta_search import OpticalFacetIndex,discover
from run_retained_absorber import read_mesh,snapshot

def face(z,slope=(0.,0.),reverse=False):
    a,b,c=tuple((x,y,z+slope[0]*x+slope[1]*y)
                for x,y in ((-10.,-9.),(10.,-9.),(0.,11.)))
    return (a,c,b) if reverse else (a,b,c)

def packet(candidate):
    receiver,source,entry,exit,ior=candidate
    a=np.asarray(receiver,dtype=float)
    def local(p):
        return tuple(np.asarray(np.asarray(p,dtype=float)-a,dtype=np.float32).astype(float))
    eta=struct.unpack("<f",struct.pack("<f",ior))[0]
    source=local(source)
    entry,exit=tuple(map(local,entry)),tuple(map(local,exit))
    rows=[(0.,0.,0.,eta),(*source,0.),*((*v,0.) for v in entry+exit)]
    built=b"".join(struct.pack("<4f",*r) for r in rows)
    try:
        expected=connect((0.,0.,0.),source,entry,exit,eta)
    except UnresolvedConnection:
        expected=None
    return built,expected

def validate(case,reply):
    want=case[2]
    values=struct.unpack("<16f",reply)
    if want is None:
        if values!=(0.,)*16:
            raise ValueError(f"{case[0]}: invalid geometry admitted")
        return (0.,0.,0.,0.,0.)
    if values[-1]!=1. or not np.isfinite(values).all():
        raise ValueError(f"{case[0]}: valid finite CPU connection refused")
    p=max(np.linalg.norm(np.asarray(values[:3])-want.entry),np.linalg.norm(np.asarray(values[4:7])-want.exit))
    d=max(np.linalg.norm(np.asarray(values[8:11])-want.to_entry),np.linalg.norm(np.asarray(values[12:15])-want.to_source))
    j=abs(values[3]/want.solid_angle_per_mm2-1.)
    tau=abs(values[11]-want.transmission)
    chord=abs(values[7]-want.chord_mm)
    if p>2e-3 or d>4e-6 or j>2e-4 or tau>1e-5 or chord>2e-3:
        raise ValueError(f"{case[0]}: native result disagrees with f64 CPU: {p,d,j,tau,chord}")
    return tuple(map(float,(p,d,j,tau,chord)))

def synthetic_cases():
    rng=np.random.default_rng(6768)
    for i in range(96):
        a,b=((float(v) for v in rng.uniform((-.6,-.6,-10.),(.6,.6,-5.))),
             (float(v) for v in rng.uniform((-2.,-2.,7.),(2.,2.,13.))))
        slope=(0.,0.) if i%2==0 else tuple(rng.uniform(-.24,.24,2))
        yield f"{'slab' if i%2==0 else 'wedge'}-{i}",(tuple(a),tuple(b),face(-2.,reverse=True),
                    face(2.,slope),[1.,1.33,1.54,1.82][i%4])
    f,g=face(-2.,reverse=True),face(2.)
    a,b=(0,0,-8),(0,0,9)
    yield "wrong-side",(a,b,g,f,1.54)
    yield "wrong-facet",(a,b,f,tuple((x+40,y,z) for x,y,z in g),1.54)
    yield "zero-span",(a,b,(f[0],)*3,g,1.54)
    yield "invalid-index",(a,b,f,g,0.5)
    yield "edge-tie",((0,-9,-8),(0,-9,9),f,g,1.54)

def retained_cases(paths):
    glass,support=map(read_mesh,paths[:2])
    shot=json.loads(paths[2].read_bytes())
    lights=shot["setup"]["job"]["options"]["lighting"]["punctual_lights"]
    panel=glass[np.linspace(0,len(glass)-1,num=min(len(glass),240),dtype=int)].mean(axis=1,dtype=float)
    for reverse in [False,True]:
        layout=CertifiedBvh(*snapshot(glass,support,reverse,ior=1.54,sigma=(.012,.009,.006)))
        index=OpticalFacetIndex(layout,1)
        for i,light in enumerate(lights):
            if light.get("cone"):
                continue
            got=find(layout,panel,light,1.54,with_candidate=True)
            if got is None:
                raise ValueError("the retained point source did not find its previous receiver probe")
            receiver,source,_,_,ior=got[1]
            # In contrast to the forward probe selecting only a receiver,
            # discovery sees no nominated facet IDs or path directions.
            selected=discover(layout,index,receiver,source,ior,directions=96,max_pairs=320)
            if not selected.connections:
                selected=discover(layout,index,receiver,source,ior,directions=256,max_pairs=896)
            if not selected.connections:
                selected=discover(layout,index,receiver,source,ior,directions=96,max_pairs=384,
                                  scouts=min(len(index.faces),8192))
            if not selected.connections:
                raise ValueError(f"automatic discovery left the actual point unresolved: source {i}, {selected}")
            path=selected.connections[0]
            print(f"RETAINED_SEARCH order={int(reverse)} light={i} seeds={selected.seeds} attempts={selected.attempts}",
                  file=sys.stderr)
            yield f"retained-point-{int(reverse)}-{i}",(receiver,source,path.entry.vertices,path.exit.vertices,ior)

def main():
    arg=argparse.ArgumentParser(description=__doc__)
    arg.add_argument("executable",type=Path)
    arg.add_argument("retained",type=Path,nargs="*")
    arg.add_argument("--also-software-icd",type=Path,
                     help="verify the same discovered packets on a software ICD without repeating search")
    a=arg.parse_args()
    if len(a.retained) not in (0,3):
        arg.error("retained glass, support and saved shot must be supplied together")
    rows=list(synthetic_cases())
    if a.retained:
        rows.extend(retained_cases(a.retained))
    cases=[(name,*packet(candidate)) for name,candidate in rows]
    if any((name.startswith(("slab","wedge","retained")) != isinstance(want,Connection)) for name,_,want in cases):
        raise ValueError("the test vector did not exercise the expected CPU branch")
    raw=b"".join(row for _,row,_ in cases)
    coverage=collections.Counter(("real" if n.startswith("retained") else
                                   "bounded" if w is not None else "refused") for n,_,w in cases)
    def run(env):
        result=subprocess.run([a.executable],input=raw,stdout=subprocess.PIPE,timeout=35,
                              check=True,env=env)
        if len(result.stdout)!=len(cases)*64:
            raise ValueError("invalid native result length")
        errors=[validate(case,result.stdout[i*64:(i+1)*64]) for i,case in enumerate(cases)]
        print(json.dumps({"coverage":coverage,"max_errors":list(map(max,zip(*errors)))},sort_keys=True),flush=True)
    run(os.environ.copy())
    if a.also_software_icd:
        env=os.environ.copy()
        env.pop("DRI_PRIME",None)
        env.update(VK_DRIVER_FILES=str(a.also_software_icd),PEN_TEST_REQUIRE_SOFTWARE="1",LP_NUM_THREADS="3")
        run(env)

if __name__=="__main__":
    main()
