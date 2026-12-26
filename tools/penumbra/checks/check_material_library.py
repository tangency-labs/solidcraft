"""Verify the single-scene Penumbra material-library rendering."""
from pathlib import Path
import argparse
import json
import numpy as np
import OpenEXR

def read(p):
    data=OpenEXR.File(str(p),separate_channels=True).channels()
    if set(data)!=set("RGBA"):raise ValueError("unexpected EXR channels")
    a=np.stack([data[k].pixels for k in "RGBA"],axis=2).astype(float)
    if not np.isfinite(a).all():raise ValueError("invalid EXR scalars")
    return a

def directional(a,step):
    y,x=a.shape
    z=(a-a.mean())*np.hanning(y)[:,None]*np.hanning(x)[None,:]
    energy=abs(np.fft.fft2(z))**2
    fy=np.fft.fftfreq(y)[:,None];fx=np.fft.fftfreq(x)[None,:]
    energy[np.hypot(fx,fy)<2/x]=0
    mx=np.sum(energy*fx*fx);my=np.sum(energy*fy*fy)
    if mx+my<=1e-10:raise ValueError("missing directional finish")
    yi,xi=np.unravel_index(energy.argmax(),energy.shape)
    return float(mx/(mx+my)),float(step/np.hypot(fx[0,xi],fy[yi,0]))

def check(p):
    for suffix in ["png","exr"]:
        if (p/f"all-finishes.{suffix}").read_bytes()!=(p/f"reopened.{suffix}").read_bytes():
            raise ValueError(f"{suffix} changed after reopening")
    def front(k):
        a=read(p/f"{k}.exr")
        if a.shape!=(192,192,4):raise ValueError("unexpected macro dimensions")
        a=a[32:160,32:160,:]
        if (a[:,:,3]!=1).any():raise ValueError("unexpected transparent crop")
        return a[:,:,:3]
    tint=np.array([.2126,.7152,.0722])
    wood_x=directional(front("wood-x")@tint,8.8/192)
    wood_y=directional(front("wood-y")@tint,8.8/192)
    if wood_x[0]<.90 or wood_y[0]>.10 or abs(wood_x[1]/wood_y[1]-1)>.01:
        raise ValueError(f"lost orthogonal wood grain or world scale: {wood_x}, {wood_y}")
    pla=front("pla"); flat=front("pla-control")
    relief=directional((pla-flat)@tint,6.4/192)
    if abs(relief[1]/.2-1)>.08 or relief[0]<.90:raise ValueError(f"lost PLA pitch or direction: {relief}")
    return dict(png_exr_reopen_exact=True,wood_x_gradient_energy=wood_x[0],
       wood_y_gradient_energy=wood_y[0],wood_dominant_pitch_mm=[wood_x[1],wood_y[1]],
       fdm_x_gradient_energy=relief[0],fdm_pitch_mm=relief[1],
       fdm_relative_residual=float(np.linalg.norm(pla-flat)/np.linalg.norm(flat)))
if __name__=="__main__":
    cli=argparse.ArgumentParser(description=__doc__)
    cli.add_argument("backend",type=Path,nargs="+")
    a=cli.parse_args()
    print(json.dumps({x.name:check(x) for x in a.backend},indent=2))
