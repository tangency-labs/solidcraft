"""Offline acceptance of linear reflectance scans and orthographic coupon crops.
python3 materials.py selftest | archive | spec | accept probes.npz
All NPZ arrays are linear luminance: angular scans (129,), square crops (128,128).
Angles are normal half-vector offsets (degrees); fix illumination, exposure,
base pigment, camera and geometry across each comparison. Angular rows contain
diffuse + specular; capture a matched diffuse-only control per physical rig.
"""
import argparse
import hashlib
import json
from pathlib import Path

import numpy as np

ANGLE = np.linspace(-32,32,129)
GRID = 128
MM_PER_PIXEL = .025
SPEC = dict(angles_deg=ANGLE.tolist(),grid=[GRID,GRID],mm_per_pixel=MM_PER_PIXEL,
    plastic=["matte","satin"],rubber=["rubber","smooth_reference"],
    wood=["grain_x","grain_y","wood_bare","wood_finish"],
    paint=["paint_base","paint_clear"],pla=["pla_x","pla_y","pla_double"],
    diffuse="diffuse",pla_pitch_mm=[.2,.2,.4],
    spatial_rig="Front orthographic crop; image x/y correspond to local coupon x/y. Oblique white light; same base color. PLA axis is build direction. Wood axis is grain tangent.",
    angular_rig="Sample linear luminance of the same patch under a fixed white collimated source, sweeping signed half-vector offset in the incidence plane. Same angular sampling for all curves. Subtract matched neutral diffuse pedestal; normalize incident radiance to 1.")

def check(ok,msg):
    if not ok:
        raise ValueError(msg)

def curve(data,key):
    x = np.asarray(data[key],dtype=float)
    check(x.shape == ANGLE.shape and np.isfinite(x).all(),key+" invalid curve")
    return x

def width(data,key):
    x = curve(data,key)-curve(data,"diffuse")
    peak = x.max()
    check(peak > 1e-6 and abs(ANGLE[np.argmax(x)]) <= 1,key+" missing central lobe")
    mask = x >= peak*.5
    ix = np.flatnonzero(mask)
    check(np.all(np.diff(ix)==1) and ix[0]>0 and ix[-1]<128,key+" unresolved half maximum")
    return float(ANGLE[ix[-1]]-ANGLE[ix[0]]),float(peak)

def spatial(data,key):
    x = np.asarray(data[key],dtype=float)
    check(x.shape==(GRID,GRID) and np.isfinite(x).all(),key+" invalid crop")
    x = x-x.mean()
    energy = abs(np.fft.rfft2(x*np.outer(np.hanning(GRID),np.hanning(GRID))))**2
    fy = np.fft.fftfreq(GRID)[:,None]
    fx = np.fft.rfftfreq(GRID)[None,:]
    energy[np.hypot(fx,fy)<2/GRID]=0
    check(energy.sum()>1e-9,key+" flat")
    # Real FFT omits the conjugate half plane.
    energy[:,1:-1] *= 2
    y,i = np.unravel_index(energy.argmax(),energy.shape)
    ex = (energy*fx**2).sum()
    ey = (energy*fy**2).sum()
    return float(ex/(ex+ey)),float(MM_PER_PIXEL/np.hypot(fx[0,i],fy[y,0]))

def accept(data):
    out = {}
    matte,_ = width(data,"matte")
    satin,_ = width(data,"satin")
    check(matte >= 1.7*satin and satin>=2,"plastic roughness")
    out["plastic_fwhm_deg"] = [matte,satin]
    rubber,rp = width(data,"rubber")
    smooth,sp = width(data,"smooth_reference")
    check(rubber>=2*smooth and rp<.55*sp,"rubber matte response")
    out["rubber_widths_peak_ratio"] = [rubber,smooth,rp/sp]
    pla = [spatial(data,k) for k in SPEC["pla"]]
    for (axis,pitch),wanted,along_x in zip(pla,SPEC["pla_pitch_mm"],[True,False,True]):
        check((axis>.85 if along_x else axis<.15) and abs(pitch/wanted-1)<.1,"PLA build axis or pitch")
    out["pla_x_energy_and_pitch_mm"] = pla
    gx,_ = spatial(data,"grain_x")
    gy,_ = spatial(data,"grain_y")
    check(gx<.2 and gy>.8,"wood pore direction")
    bare,_ = width(data,"wood_bare")
    finish,_ = width(data,"wood_finish")
    check(bare>=1.5*finish,"wood finish lobe")
    out["wood_x_energy_and_widths"] = [gx,gy,bare,finish]
    # A global brightness gain cannot change this center/shoulder ratio.
    base = curve(data,"paint_base")-curve(data,"diffuse")
    coat = curve(data,"paint_clear")-curve(data,"diffuse")
    shoulder = (abs(ANGLE)>=8)&(abs(ANGLE)<=12)
    b,c = base[shoulder].mean(),coat[shoulder].mean()
    check(min(b,c,base[64])>1e-6,"paint unresolved shoulder")
    boost = float((coat[64]/c)/(base[64]/b))
    check(boost>=1.6 and .75<c/b<1.25,"paint varnish")
    out["paint_center_shoulder_gain"] = boost
    return out

def synthetic():
    # Analytic test signals exercise the detectors; no renderer is invoked.
    def lobe(width,peak):
        return peak*np.exp(-4*np.log(2)*(ANGLE/width)**2)
    y,x=np.indices((GRID,GRID))
    layer=lambda q,p:.4+.025*np.cos(2*np.pi*q*MM_PER_PIXEL/p)
    rng=np.random.default_rng(37)
    grain=.4+.02*np.tile(rng.normal(size=GRID)[:,None],(1,GRID))+.001*rng.normal(size=(GRID,GRID))
    data=dict(diffuse=np.full_like(ANGLE,.2),grain_x=grain,grain_y=grain.T,
        pla_x=layer(x,.2),pla_y=layer(y,.2),pla_double=layer(x,.4))
    for key,w,p in [("matte",18,.1),("satin",6,.3),("rubber",24,.04),
                    ("smooth_reference",7,.25),("wood_bare",18,.1),("wood_finish",8,.25),
                    ("paint_base",20,.12)]:
        data[key]=data["diffuse"]+lobe(w,p)
    data["paint_clear"]=data["paint_base"]+lobe(4,.22)
    return data

def selftest():
    data=synthetic()
    metrics=accept(data)
    rejected={}
    for key,wrong in [("matte",data["satin"]),("rubber",data["smooth_reference"]),
        ("pla_y",data["pla_x"]),("pla_double",data["pla_x"]),("grain_y",data["grain_x"]),
        ("wood_finish",data["wood_bare"]),("paint_clear",.2+1.15*(data["paint_base"]-.2))]:
        try:
            accept({**data,key:wrong})
        except ValueError as e:
            rejected[key]=str(e)
        else:
            raise AssertionError(key)
    return dict(evidence="analytic CPU detector tests",metrics=metrics,rejected=rejected)

def archive():
    import OpenEXR
    root=Path("/dev/shm")
    cases=[
        ("walnut_clearcoat","penumbra-layer-radeon.unulDWZC/walnut","coat-original-walnut","coat-zero"),
        ("abs_clearcoat","penumbra-conductor-coat-radeon.tXERmKRb/pair","abs-coat-original","abs-uncoated")]
    out={}
    for label,folder,a,b in cases:
        images=[]
        hashes=[]
        for stem in (a,b):
            p=root/folder/(stem+".exr")
            h=hashlib.sha256(p.read_bytes()).hexdigest()
            receipt=json.loads(p.with_suffix(".json").read_text())
            check(h==receipt["linear_master"]["sha256"],"archived hash "+stem)
            f=OpenEXR.File(str(p),separate_channels=True)
            images.append(np.stack([f.channels()[k].pixels for k in "RGBA"],axis=-1).astype(float))
            hashes.append(h)
        u,v=images
        check(np.array_equal(u[:,:,3],v[:,:,3]),"coverage changed")
        mask=u[:,:,3]>.99
        u=u[mask,:3]; v=v[mask,:3]
        # Residual after fitting a per-channel gain eliminates mere recoloring.
        gain=(u*v).sum(axis=0)/(v*v).sum(axis=0)
        rel=float(np.linalg.norm(u-v*gain)/np.linalg.norm(u))
        check(np.isfinite(rel) and rel>.001,label+" lost spatial response")
        out[label]=dict(source=str(root/folder),pair=[a,b],sha256=hashes,opaque_pixels=len(u),relative_residual=rel)
    return out

if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode",choices=["accept","spec","selftest","archive"])
    parser.add_argument("npz",nargs="?")
    args=parser.parse_args()
    try:
        if args.mode=="accept":
            with np.load(args.npz,allow_pickle=False) as data:
                result=accept(data)
        else:
            result={"spec":lambda:SPEC,"selftest":selftest,"archive":archive}[args.mode]()
        print(json.dumps(result,indent=2,allow_nan=False))
    except (ValueError,KeyError,OSError,TypeError) as e:
        print(json.dumps({"error":str(e)}))
        raise SystemExit(1)
