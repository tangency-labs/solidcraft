"""Independently verify expected scene-linear native PNG/EXR outputs."""
import hashlib
import json
from pathlib import Path
import numpy as np
from PIL import Image
import OpenEXR
import sys

def read(path):
    with OpenEXR.File(str(path),separate_channels=True) as f:
        c=f.channels()
        assert all(k in c for k in "RGBA")
        assert all(c[k].pixels.dtype == np.float32 for k in "RGBA")
        x=np.stack([c[k].pixels for k in "RGBA"],axis=-1).astype(float)
        assert x.shape==(208,208,4) and np.isfinite(x).all()
        return x

def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()

def check_status(root, key):
    info=json.loads((root/(key+".json")).read_text())
    assert info["error"] is None and info["progress"]["phase"] == "completed"
    frame=info["frame"]
    assert frame["executor"] == "wavefront-v2-experimental" and frame["alpha"] == "straight"
    assert frame["png_sha256"] == digest(root/(key+".png"))
    assert frame["png_bytes"] == (root/(key+".png")).stat().st_size
    master=info["linear_master"]
    assert master["alpha"] == "coverage_premultiplied"
    assert master["encoding"] == "scene_linear_srgb_d65"
    assert master["sha256"] == digest(root/(key+".exr"))
    assert master["bytes"] == (root/(key+".exr")).stat().st_size

out=Path(sys.argv[1])
for k in ("control","caustic"):
    check_status(out, k)
a=read(out/"control.exr")
b=read(out/"caustic.exr")
assert np.array_equal(a[:,:,3],b[:,:,3])
assert np.any(a[:,:,3]==0) and np.any(a[:,:,3]==1)
active=b[:,:,:3]-a[:,:,:3]
assert active.min()>-1e-6 and active.max()>5
assert np.any(b[:,:,:3]>1.)
assert (active[a[:,:,3]==0]==0).all()
# The source is neutral, and both geometry and optics are centred in world units.
x=np.arange(208)
p=active[:,:,0]
centroid=np.array([(p*x[None,:]).sum(),(p*x[:,None]).sum()])/p.sum()
assert np.max(abs(centroid-103.5))<1.0, centroid
pngs=[np.asarray(Image.open(out/(k+".png")).convert("RGBA")) for k in ("control","caustic")]
assert pngs[0].shape==pngs[1].shape==(208,208,4) and not np.array_equal(pngs[0],pngs[1])
assert np.array_equal(pngs[0][:,:,3],pngs[1][:,:,3])
assert np.max(np.abs(pngs[0][:,:,3].astype(float)/255.-a[:,:,3])) <= 0.5/255. + 1e-6
repeat=len(sys.argv)>2
if repeat:
    alternate=Path(sys.argv[2])
    for k in ("control","caustic"):
        check_status(alternate, k)
    for f in ("receiver.solidcraft","control.png","control.exr","caustic.png","caustic.exr"):
        assert digest(out/f) == digest(alternate/f), f
print(json.dumps(dict(bitwise_repeat_verified=repeat,output_size=[208,208], identical_exr_and_png_masks=True,
    max_caustic_increment=float(active.max()),linear_hdr=float(b[:,:,:3].max()),
    spot_centroid_pixels=list(centroid)),indent=2))
