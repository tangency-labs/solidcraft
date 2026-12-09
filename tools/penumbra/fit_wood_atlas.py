"""Fit one portable wood import to a smaller explicit texture footprint."""
import argparse
import hashlib
import json
from pathlib import Path
import numpy as np
from PIL import Image

ROLES=("base_color_srgb","normal_opengl","roughness_linear")

def fit(request_path, output, size):
    if not 64<=size<=1024:raise ValueError("use a 64..1024 texel target")
    p=json.loads(request_path.read_bytes())
    if set(p["maps"])!=set(ROLES):raise ValueError("require the explicit wood color, normal and roughness roles")
    prepared=[]
    for role in ROLES:
        original=p["maps"][role]; path=Path(original["path"])
        if not path.is_file() or hashlib.sha256(path.read_bytes()).hexdigest()!=original["expected_sha256"]:
            raise ValueError(f"{role}: source bytes differ from the import")
        with Image.open(path) as im:
            if min(im.size)<size:raise ValueError("atlas fitting must not increase texture resolution")
            mode="L" if role=="roughness_linear" else "RGB"
            a=np.asarray(im.convert(mode)).astype("float32")/255
        if role=="base_color_srgb":a=np.where(a<=.04045,a/12.92,((a+.055)/1.055)**2.4)
        if role=="normal_opengl":a=a*2-1
        def resize(x):return np.asarray(Image.fromarray(x).resize((size,size),Image.Resampling.BOX))
        if a.ndim==3:a=np.stack([resize(a[...,i]) for i in range(3)],axis=2)
        else:a=resize(a)
        if role=="base_color_srgb":a=np.where(a<=.0031308,12.92*a,1.055*np.maximum(a,0)**(1/2.4)-.055)
        if role=="normal_opengl":a=(a/np.maximum(np.linalg.norm(a,axis=2,keepdims=True),1e-8)+1)/2
        prepared.append((role,np.uint8(np.rint(np.clip(a,0,1)*255))))
    output=output.resolve()
    output.mkdir()
    for role,buf in prepared:
        target=output/f"{role}.png"
        Image.fromarray(buf).save(target)
        p["maps"][role]={"path":str(target),"expected_sha256":hashlib.sha256(target.read_bytes()).hexdigest()}
    (output/"import.json").write_text(json.dumps(p,indent=2)+"\n")

if __name__=="__main__":
    cli=argparse.ArgumentParser(description=__doc__)
    cli.add_argument("input_import",type=Path)
    cli.add_argument("new_output",type=Path)
    cli.add_argument("--size",type=int,default=480)
    a=cli.parse_args()
    fit(a.input_import,a.new_output,a.size)
