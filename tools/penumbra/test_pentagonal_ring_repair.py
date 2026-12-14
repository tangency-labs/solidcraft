#!/usr/bin/env python3
"""Propose two copy-only repairs for an exact, duplicated rim with reversed axial order.

This is a diagnostic for a narrow, verified mesh pattern, never a renderer
fallback or an edit to a CAD asset. Both generated shell files stay private.
"""
import argparse
import hashlib
import json
from pathlib import Path
import numpy as np


def data(path):
    body = path.read_bytes()
    assert body[:8] == b"PENWIT01" and len(body)==8+50*72
    raw=np.frombuffer(body[8:],dtype="<f8").reshape(50,3,3)
    assert np.isfinite(raw).all()
    return raw,body


def analyze(raw, axis):
    vertex = np.unique(raw.reshape(-1,3),axis=0)
    levels,counts=np.unique(vertex[:,axis],return_counts=True)
    assert counts.tolist()==[5,6,5,5,5,1], "not the five-sided duplicate-end-rim pattern"
    plane=[i for i in range(3) if i!=axis]
    end=vertex[vertex[:,axis]==levels[0]][:,plane]
    end_center=end.mean(axis=0)
    step=vertex[vertex[:,axis]==levels[1]][:,plane]
    rim_match=np.array([any(np.array_equal(q,p) for p in end) for q in step])
    assert np.count_nonzero(rim_match)==5 and np.array_equal(step[rim_match],end)
    assert np.linalg.norm(step[~rim_match][0]-end_center)<1e-8
    # Require the precise source topology: the cap is at the second lowest
    # plane and the rim doubles back to the lowest plane before rising.
    profile=np.sort(raw[:,:,axis],axis=1)
    lo,mid,high=levels[:3]
    assert np.count_nonzero((profile==[mid,mid,mid]).all(axis=1))==5
    assert np.count_nonzero((profile==[lo,lo,mid]).all(axis=1))==5
    assert np.count_nonzero((profile==[lo,mid,mid]).all(axis=1))==5
    assert np.count_nonzero((profile==[lo,lo,high]).all(axis=1))==5
    assert np.count_nonzero((profile==[lo,high,high]).all(axis=1))==5
    return lo,mid,float(mid-lo),plane,end_center


def volume(t):
    centered=t-t[0,0]
    return float(np.einsum("ij,ij->i",centered[:,0],np.cross(centered[:,1],centered[:,2])).sum()/6)


def make(raw, axis, flat):
    lo,mid,step,plane,center=analyze(raw,axis)
    on_low=raw[:,:,axis]==lo
    on_mid=raw[:,:,axis]==mid
    middle_center=np.linalg.norm(raw[:,:,plane]-center,axis=2)<1e-8
    assert np.count_nonzero(on_mid & middle_center)==5
    fixed=raw.copy()
    fixed[:,:,axis][on_low]=mid
    fixed[:,:,axis][on_mid & (~middle_center | flat)]=lo
    assert (fixed.min(axis=(0,1))==raw.min(axis=(0,1))).all()
    assert (fixed.max(axis=(0,1))==raw.max(axis=(0,1))).all()
    old={tuple(v) for v in raw.reshape(-1,3)}
    new={tuple(v) for v in fixed.reshape(-1,3)}
    assert len(old-new)==len(new-old)==int(flat)
    return fixed,step,int(flat)


def stage(source,out,axis):
    raw,original=data(source)
    out.mkdir()
    d={"original_triangles":len(raw),"original_vertices":len(np.unique(raw.reshape(-1,3),axis=0)),
       "original_signed_volume_not_a_valid_solid_mm3":volume(raw),"copies":{}}
    for flat,label in [(False,"rewired_original_vertices"),(True,"rewired_flat_cap")]:
        fixed,step,moved=make(raw,axis,flat)
        (out/f"{label}.tri64").write_bytes(b"PENWIT01"+fixed.astype("<f8").tobytes())
        center=(fixed.max(axis=(0,1))+fixed.min(axis=(0,1)))*0.5
        (out/f"{label}.tri").write_bytes(b"PENCERT1"+(fixed-center).astype("<f4").tobytes())
        d["copies"][label]={"triangles":len(fixed),"retained_rim_coordinates":True,"world_bounds_unchanged":True,
                              "reversed_rim_gap_mm":step,"changed_vertex_positions":moved,"signed_volume_mm3":volume(fixed)}
    assert hashlib.sha256(original).digest()==hashlib.sha256(source.read_bytes()).digest()
    d["original_unchanged"]=True
    print(json.dumps(d,indent=2))


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("small_original_shell",type=Path)
    p.add_argument("new_private_output_directory",type=Path)
    p.add_argument("--axis",type=int,choices=(0,1,2),required=True)
    a=p.parse_args()
    stage(a.small_original_shell,a.new_private_output_directory,a.axis)
