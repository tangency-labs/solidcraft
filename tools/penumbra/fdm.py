"""Bake an editable, phase-stable FDM sidewall relief in physical millimetres."""
from dataclasses import dataclass
import argparse
import hashlib
import json
from pathlib import Path
import numpy as np
from PIL import Image

@dataclass(frozen=True)
class Layer:
    pitch_mm: float = .20
    relief_mm: float = .024

    def checked(self):
        if not (.06<=self.pitch_mm<=.80 and .001<=self.relief_mm<=.12 and
                self.relief_mm/self.pitch_mm<=.22):
            raise ValueError("use 0.06..0.80 mm pitch and bounded peak-to-valley relief (at most 22% of pitch)")
        return self

    def slope(self, coord, footprint_mm):
        self.checked()
        q=np.asarray(coord,dtype=float)
        f=np.asarray(footprint_mm,dtype=float)
        if not np.isfinite(q).all() or not np.isfinite(f).all() or (f<0).any():
            raise ValueError("nonfinite coordinate or invalid footprint")
        theta=2*np.pi*np.remainder(q,self.pitch_mm)/self.pitch_mm
        # Derivative of H*(0.5 cos(t)+0.125 cos(2t)); H is peak-to-valley.
        # Integrate each harmonic over a centered projected box footprint.
        return -(np.pi*self.relief_mm/self.pitch_mm)*(
           np.sin(theta)*np.sinc(f/self.pitch_mm)+.5*np.sin(2*theta)*np.sinc(2*f/self.pitch_mm))

    def tile(self,n=128,repeats=4):
        if type(n) is not int or n<16 or n>512 or n&(n-1):
            raise ValueError("tile size must be a power of two in 16..512")
        if type(repeats) is not int or repeats<1 or n%repeats or n//repeats<16:
            raise ValueError("integer tiling needs at least 16 samples per period")
        step=repeats*self.pitch_mm/n
        x=(np.arange(n)+.5)*step
        slope=self.slope(x,step)
        inv=1/np.sqrt(1+slope**2)
        rgb=np.stack([-slope*inv,np.zeros_like(inv),inv],axis=1)
        return np.tile(np.rint((rgb+1)*127.5).astype("uint8")[None,:,:],(n,1,1))

    def frame(self,anchor,build_axis,side_normal,repeats=4):
        self.checked()
        if repeats not in (1,2,4,8,16):
            raise ValueError("unsupported physical repeat count")
        origin=np.asarray(anchor,dtype=float)
        def unit(xs):
            x=np.asarray(xs,dtype=float)
            if x.shape!=(3,) or not np.isfinite(x).all():
                raise ValueError("expected finite 3D vector")
            n=np.linalg.norm(x)
            if not (1e-8<n<1e8):
                raise ValueError("degenerate frame axis")
            return x/n
        u=unit(build_axis);n=unit(side_normal)
        if origin.shape!=(3,) or not np.isfinite(origin).all() or (abs(origin)>1e8).any() or abs(np.dot(u,n))>1e-7:
            raise ValueError("build axis must lie in the authored sidewall plane")
        v=np.cross(n,u)
        return dict(origin=origin.tolist(),u=(u*self.pitch_mm*repeats).tolist(),v=(v*2.).tolist())

def authored(layer,anchor,axis,normal,body_index,body_name,name,dest):
    if type(body_index) is not int or body_index<0 or not body_name or not name:
        raise ValueError("explicit render ordinal, body label and setup required")
    frame=layer.frame(anchor,axis,normal)
    map_path=dest/"fdm-sidewall-normal.png"
    with map_path.open("xb") as f:
        Image.fromarray(layer.tile()).save(f,format="PNG")
    pin=hashlib.sha256(map_path.read_bytes()).hexdigest()
    cmd=dict(name=name,set=dict(width=512,height=512,job=dict(method="gpu_path",options={})),
             body_index=body_index,body_name=body_name,frame=frame,normal_strength=1.,
             maps=dict(normal_opengl=dict(path=str(map_path.resolve()),expected_sha256=pin)),
             provenance=dict(author="Penumbra",source="Parametric periodic FDM sidewall relief",license="CC0-1.0"))
    manifest=dict(version=1,pitch_mm=layer.pitch_mm,relief_mm=layer.relief_mm,tile_periods=4,normal_sha256=pin,
                  sidedness="Only an authored planar sidewall; no displacement or silhouette claim.",
                  cad_command="render.surface.import",cad_params=cmd)
    (dest/"fdm-material.json").write_text(json.dumps(manifest,indent=2))
    return manifest

if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("new_output",type=Path)
    p.add_argument("--pitch-mm",type=float,default=.20)
    p.add_argument("--relief-mm",type=float,default=.024)
    p.add_argument("--body-name",required=True)
    p.add_argument("--body-index",type=int,required=True)
    p.add_argument("--anchor",nargs=3,type=float,required=True)
    p.add_argument("--build-axis",nargs=3,type=float,required=True)
    p.add_argument("--side-normal",nargs=3,type=float,required=True)
    a=p.parse_args()
    layer=Layer(a.pitch_mm,a.relief_mm)
    layer.frame(a.anchor,a.build_axis,a.side_normal)
    a.new_output.mkdir()
    print(json.dumps(authored(layer,a.anchor,a.build_axis,a.side_normal,a.body_index,a.body_name,"Printed FDM sidewall",a.new_output)))
