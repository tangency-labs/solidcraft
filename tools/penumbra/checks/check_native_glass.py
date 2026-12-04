from pathlib import Path
import hashlib,json,sys
import numpy as np
import OpenEXR
root=Path(sys.argv[1])

def read(name, shape):
    e=root/f"{name}.exr"; p=root/f"{name}.png"; j=json.loads((root/f"{name}.json").read_text())
    assert j["error"] is None and j["progress"]["phase"]=="completed" and j["frame"]["executor"]=="wavefront-v2-experimental"
    assert j["frame"]["png_sha256"]==hashlib.sha256(p.read_bytes()).hexdigest()
    assert j["linear_master"]["sha256"]==hashlib.sha256(e.read_bytes()).hexdigest()
    with OpenEXR.File(str(e),separate_channels=True) as f:
        assert all(f.channels()[k].pixels.dtype==np.float32 for k in "RGBA")
        a=np.stack([f.channels()[k].pixels for k in "RGBA"],axis=-1)
    assert a.shape==shape and np.isfinite(a).all() and (a>=0).all() and (a[:,:,3]==1).all()
    return a

c=read("matched-clear",(65,65,4))
t=read("matched-absorbing",(65,65,4))
assert max(abs(c[32,32,:3]-1.))<1e-4
expected=np.exp(-np.array([.03,.015,0.])*32.)
ratio=t[32,32,:3]/c[32,32,:3]
assert np.max(abs(ratio-expected))<.003,(ratio,expected)
a=read("glass-clear",(192,256,4)); b=read("glass-tinted",(192,256,4))
assert np.count_nonzero(np.max(abs(a[:,:,:3]-b[:,:,:3]),axis=2)>.02)>100
print(json.dumps({"beer_measured":ratio.tolist(),"beer_expected":expected.tolist(),
    "max_abs_error":float(max(abs(ratio-expected))),"native_clear_and_tinted_verified":True},indent=2))
