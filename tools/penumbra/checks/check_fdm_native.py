"""Validate actual Penumbra EXRs from the three saved FDM sidewall coupons."""
from pathlib import Path
import argparse
import json
import sys
import shutil
import tempfile
import OpenEXR
import numpy as np
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from materials import spatial

def read(path):
    f=OpenEXR.File(str(path),separate_channels=True)
    im=f.channels()
    if set(im)!=set("RGBA"):
        raise ValueError(f"{path.name}: expected RGBA")
    a=np.stack([im[k].pixels for k in "RGBA"],axis=2)
    if a.shape!=(256,256,4) or not np.isfinite(a).all():
        raise ValueError(f"{path.name}: expected finite 256 squared pixels")
    return a

def check(folder):
    scores={}
    rgbs=[]
    coverage=[]
    crop=np.s_[64:192,64:192]
    for name,pitch,xaxis in (("pla_x",.2,True),("pla_y",.2,False),("pla_double",.4,True)):
        a=read(folder/f"{name}.exr")
        b=read(folder/f"{name}-without-map.exr")
        if not np.array_equal(a[:,:,3],b[:,:,3]) or (a[crop][:,:,3]<.999).any():
            raise ValueError(f"{name}: coverage changed")
        rgbs.append(b)
        coverage.append(a[:,:,3])
        v=a[crop][:,:,:3].astype(float)
        w=b[crop][:,:,:3].astype(float)
        delta=v-w
        strength=float(np.linalg.norm(delta)/np.linalg.norm(w))
        if strength<.005:
            raise ValueError(f"{name}: normal-map contribution too small")
        luma=(delta*[.2126,.7152,.0722]).sum(axis=2)
        energy,observed=spatial({name:luma},name)
        if abs(observed/pitch-1)>.07 or not (energy>=.85 if xaxis else energy<=.15):
            raise ValueError(f"{name}: native pitch or build orientation lost ({observed} mm, {energy})")
        scores[name]=dict(x_gradient_energy=energy,pitch_mm=observed,relative_relief_residual=strength)
    if not all(np.array_equal(v,rgbs[0]) for v in rgbs[1:]) or not all(np.array_equal(v,coverage[0]) for v in coverage[1:]):
        raise ValueError("Unmapped controls or coverage are not identical between coupons")
    return dict(cases=scores,identical_unmapped_controls=True,unchanged_alpha=True)

def reject_controls(folder):
    results={}
    cases=[("pla_x","pla_y","lost_rotation","pitch or build orientation lost"),
           ("pla_x","pla_double","lost_pitch","pitch or build orientation lost"),
           ("pla_x-without-map","pla_x","no_normal_map","contribution too small")]
    for source,victim,name,error in cases:
        with tempfile.TemporaryDirectory() as d:
            staging=Path(d)/"outputs"
            shutil.copytree(folder,staging)
            shutil.copyfile(staging/f"{source}.exr",staging/f"{victim}.exr")
            try:
                check(staging)
            except ValueError as ex:
                if error not in str(ex):
                    raise
                results[name]=str(ex)
            else:
                raise AssertionError(f"{name}: accepted a wrong result")
    return results

if __name__=="__main__":
    cli=argparse.ArgumentParser(description=__doc__)
    cli.add_argument("backend",type=Path,nargs="+")
    cli.add_argument("--reject-controls",action="store_true")
    a=cli.parse_args()
    result={x.name:check(x) for x in a.backend}
    if a.reject_controls:
        for path in a.backend:
            result[path.name]["negative_controls"]=reject_controls(path)
    print(json.dumps(result,indent=2))
