"""Measure the softbox highlight from two Native CAD metal finishes."""
import hashlib
import json
from pathlib import Path
import numpy as np
import OpenEXR
import sys

def frames(root):
    def read(name):
        exr=root/(name+".exr"); png=root/(name+".png")
        j=json.loads((root/(name+".json")).read_text())
        assert j["error"] is None and j["progress"]["phase"]=="completed"
        assert j["frame"]["executor"]=="wavefront-v2-experimental" and j["options"]["samples"]==256
        assert j["frame"]["png_sha256"]==hashlib.sha256(png.read_bytes()).hexdigest()
        assert j["linear_master"]["sha256"]==hashlib.sha256(exr.read_bytes()).hexdigest()
        with OpenEXR.File(str(exr),separate_channels=True) as f:
            a=np.stack([f.channels()[k].pixels for k in "RGBA"],axis=-1).astype(float)
        assert a.shape==(208,208,4) and np.isfinite(a).all()
        return a
    return {f"{m}-{l}": read(f"{m}-{l}") for m in ("polished","satin") for l in ("light","dark")}

def test(root):
    d=frames(root); alpha=d["polished-light"][:,:,3]
    assert (alpha==0).any() and (alpha==1).any() and all(np.array_equal(a[:,:,3],alpha) for a in d.values())
    results={}
    for m in ("polished","satin"):
        delta=d[f"{m}-light"][:,:,:3]-d[f"{m}-dark"][:,:,:3]
        assert (delta[alpha==0]==0).all()
        crop=slice(93,115); valid=(alpha[crop,:]==1).all(axis=0)
        assert valid.sum()>=60
        profile=delta[crop,:,:].mean(axis=(0,2))[valid]
        positive=np.maximum(profile,0.); mass=positive.sum()
        assert mass>0.1,m
        x=np.flatnonzero(valid)
        cdf=np.r_[0.,np.cumsum(positive)/mass]
        lo,median,hi=np.interp([0.1,0.5,0.9],cdf,np.arange(x[0]-0.5,x[-1]+1.5))
        results[m]={"peak":float(positive.max()),"lobe_width_80pct_px":float(hi-lo),
            "median_x_px":float(median),"positive_integral":float(mass),
            "negative_noise_integral":float(np.maximum(-profile,0).sum())}
    a,b=results["polished"],results["satin"]
    results["expected_lobe_trend"]=(a["peak"]>b["peak"] and b["lobe_width_80pct_px"]>a["lobe_width_80pct_px"]
                                    and max(abs(r["median_x_px"]-103.5) for r in (a,b))<3.)
    return results

if __name__=="__main__":
    print(json.dumps(test(Path(sys.argv[1])),indent=2))
