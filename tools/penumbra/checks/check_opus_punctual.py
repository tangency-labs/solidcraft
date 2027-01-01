"""Verify native millimeter-based point/spot and the authored Opus light rig."""
import argparse
from pathlib import Path
import numpy as np
import OpenEXR
import json

def read(p):
    q=OpenEXR.File(str(p),separate_channels=True).channels()
    a=np.stack([q[k].pixels for k in "RGBA"],axis=2).astype(float)
    if a.shape!=(96,96,4) or not np.isfinite(a).all() or not (a[:,:,3]==1).all():
        raise ValueError(f"{p.name}: invalid, cropped, or non-opaque radiometer")
    return a[:,:,:3]

def evaluate(folder):
    a,b,c,z=[read(folder/(k+".exr")) for k in ("point-20","point-40","spot","near-cutoff")]
    channel=[1,.5,.25]
    center=np.s_[44:52,44:52,:]
    reference=np.array(channel)/np.pi
    measured=a[center].mean(axis=(0,1))
    e=np.max(abs(measured/reference-1))
    ratio=float(a[center].mean()/b[center].mean())
    if not e<.02 or not 3.94<ratio<4.02:raise ValueError(f"incorrect punctual radiometry: {e}, {ratio}")
    y,x=np.indices((96,96));rr=((x-47.5)**2+(y-47.5)**2)**.5*(32.4/96)
    u=rr<2.8
    v=rr>12.
    if not np.allclose(a[u],c[u],rtol=0.0002,atol=2e-6) or np.any(c[v]) or np.any(z[rr<16.8]) or z[rr>18.1].max()<.03:
        raise ValueError("spot core, outside cone or below minimum distance drift")
    inner_cos=np.cos(.18);outer_cos=np.cos(.5)
    cosine=20./np.sqrt(20.**2+rr**2)
    feather=np.clip((cosine-outer_cos)/(inner_cos-outer_cos),0,1)
    oracle=feather**2*(3-2*feather)
    filt=(rr>4.5)&(rr<9.5)
    spot_err=float(np.max(abs(c[filt,0]/a[filt,0]-oracle[filt])))
    if spot_err>.06:raise ValueError(f"spot feather differs from cosine smoothstep ({spot_err})")
    combo,area,point=[read(folder/(k+".exr")) for k in ("opus-rig-combined","opus-rig-only-area","opus-rig-only-punctual")]
    ref=area+point
    l1=float(np.abs(combo-ref).sum()/np.abs(ref).sum())
    energy=float(combo.sum()/ref.sum())
    if not (l1<.21 and abs(energy-1)<.045 and point.max()>0.05 and area.max()>0.05):
        raise ValueError(f"Opus mixed rig identity differs ({l1}, {energy})")
    return dict(center_oracle_max_relative=e,inverse_square_ratio=ratio,spot_feather_max_error=spot_err,
         near_exclusion_exact_black=True,outside_cone_exact_black=True,authored_lights=11,
         mixed_split_relative_l1=l1,mixed_split_total_ratio=energy,
         full_opus_geometry_rendered=False)

if __name__=="__main__":
    cli=argparse.ArgumentParser(description=__doc__)
    cli.add_argument("backend",type=Path,nargs="+")
    a=cli.parse_args()
    print(json.dumps({x.name:evaluate(x) for x in a.backend},indent=2))
