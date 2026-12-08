"""Evaluate measured angular responses from the native SolidCraft resin/paint coupons."""
from pathlib import Path
import argparse
import json
import numpy as np
import OpenEXR

ANGLES=np.arange(-32.,32.1,.5)
KEYS=("matte","satin","rubber","smooth_reference","paint_base","paint_clear","diffuse")
ROUGHNESS=(.55,.28,.64,.29,.53,.53)
IOR=(1.46,1.46,1.49,1.49,1.50,1.50)
COAT=(.55,.19,1.48)

def read(directory):
    curves={n:[] for n in KEYS}
    first=None
    for i,_ in enumerate(ANGLES):
        p=directory/f"angle-{i:03}.exr"
        f=OpenEXR.File(str(p),separate_channels=True)
        im=f.channels()
        if set(im)!=set("RGBA"):raise ValueError("expected RGBA")
        a=np.stack([im[k].pixels for k in "RGBA"],axis=2).astype(float)
        if a.shape!=(48,336,4) or not np.isfinite(a).all():raise ValueError("invalid native frame")
        if first is None:first=a[:,:,3]
        if not np.array_equal(a[:,:,3],first):raise ValueError("capture changed coverage")
        for j,k in enumerate(KEYS):
            x=24+48*j
            roi=a[20:28,x-4:x+4,:]
            if not np.array_equal(roi[:,:,3],np.ones(roi.shape[:2])):raise ValueError("non-opaque coupon")
            curves[k].append(float(roi[:,:,:3].mean()))
    for suffix in ("exr","png"):
        if (directory/f"pigment-finished.{suffix}").read_bytes()!=(directory/f"pigment-reopened.{suffix}").read_bytes():
            raise ValueError("save/reopen changed native material")
    return {k:np.asarray(v) for k,v in curves.items()}

def width(curves,key):
    a=curves[key]-curves["diffuse"]
    mx=float(a.max())
    if not mx>1e-6 or abs(ANGLES[np.argmax(a)])>.5:
        raise ValueError(f"{key} has no centered specular lobe")
    hits=np.flatnonzero(a>=mx*.5)
    i,j=int(hits[0]),int(hits[-1])
    if not 0<i<=j<len(a)-1 or j==len(a)-1 or j-i+1!=len(hits):
        raise ValueError("unresolved FWHM")
    left=float(np.interp(mx*.5,a[i-1:i+1],ANGLES[i-1:i+1]))
    right=float(np.interp(mx*.5,a[j:j+2][::-1],ANGLES[j:j+2][::-1]))
    return right-left,mx

def independent_curve(rough,ior):
    h=np.deg2rad(ANGLES)
    a=rough**2; a2=a*a
    nh=np.cos(h); nl=np.cos(2*h)
    f=((ior-1)/(ior+1))**2
    fresnel=f+(1-f)*(1-nh)**5
    D=a2/(np.pi*((1-nh*nh)+a2*nh*nh)**2)
    return fresnel*D*nl/(2*(nl+np.sqrt(a2+(1-a2)*nl*nl)))

def evaluate(curves,oracle=True):
    if np.max(abs(curves["diffuse"]))>1e-8:raise ValueError("black diffuse control was not black")
    matte,_=width(curves,"matte"); satin,_=width(curves,"satin")
    if matte<1.7*satin or satin<2.:raise ValueError("molded plastic finish was lost")
    rubber,rp=width(curves,"rubber"); smooth,sp=width(curves,"smooth_reference")
    if rubber<2*smooth or rp>=.55*sp:raise ValueError("matte rubber contrast was lost")
    shoulder=(abs(ANGLES)>=8)&(abs(ANGLES)<=12)
    base=curves["paint_base"]; top=curves["paint_clear"]
    bp=float(base[shoulder].mean()); tp=float(top[shoulder].mean())
    boost=float((top[64]/tp)/(base[64]/bp))
    if boost<1.6 or not .75<tp/bp<1.25:raise ValueError("independent clearcoat lobe was lost")
    out=dict(molded_fwhm_deg=[matte,satin],rubber_fwhm_deg=[rubber,smooth],
        rubber_to_smooth_peak=rp/sp,paint_center_to_shoulder_boost=boost,
        paint_shoulder_ratio=tp/bp,all_coverage_identical=True,reopen_png_exr_identical=True)
    if oracle:
        errors={}
        for k,r,i in zip(KEYS,ROUGHNESS,IOR):
            if k=="paint_clear":break
            expected=independent_curve(r,i)
            rel=float(np.linalg.norm(expected-curves[k])/np.linalg.norm(expected))
            if rel>.00025:raise ValueError(f"{k} differs from scalar GGX oracle: {rel}")
            errors[k]=rel
        out["native_vs_independent_l2"]=errors
    return out

def reject(curves):
    wrong=[("matched_plastic",{"matte":curves["satin"]}),
           ("smooth_rubber",{"rubber":curves["smooth_reference"]}),
           ("brightness_only_paint",{"paint_clear":1.15*curves["paint_base"]})]
    result={}
    for name,p in wrong:
        try:evaluate(curves|p,False)
        except ValueError as ex:result[name]=str(ex)
        else:raise AssertionError(f"false acceptance of {name}")
    return result

if __name__=="__main__":
    cli=argparse.ArgumentParser(description=__doc__)
    cli.add_argument("backend",type=Path,nargs="+")
    a=cli.parse_args()
    result={}
    for folder in a.backend:
        c=read(folder)
        result[folder.name]=evaluate(c)|{"negative_controls":reject(c)}
    print(json.dumps(result,indent=2))
