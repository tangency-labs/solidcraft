"""Fit one portable wood import to a smaller explicit texture footprint."""
import argparse
import hashlib
from io import BytesIO
import json
import os
import stat
from pathlib import Path
import numpy as np
from PIL import Image

ROLES=("base_color_srgb","normal_opengl","roughness_linear")
MAX_REQUEST_BYTES = 1 << 20
MAX_TEXTURE_BYTES = 128 << 20


def snapshot(path, max_bytes, label):
    with os.fdopen(os.open(path, os.O_RDONLY | os.O_NONBLOCK), "rb") as source:
        before = os.fstat(source.fileno())
        if not stat.S_ISREG(before.st_mode):
            raise ValueError(f"{label}: requires a regular file")
        if before.st_size > max_bytes:
            raise ValueError(f"{label}: source byte budget exceeded")
        data = source.read(before.st_size + 1)
        after = os.fstat(source.fileno())
        if (len(data), after.st_size, after.st_mtime_ns, after.st_ctime_ns) != (
                before.st_size, before.st_size, before.st_mtime_ns, before.st_ctime_ns):
            raise ValueError(f"{label}: source changed while reading")
        return data


def fit(request_path, output, size):
    if not 64<=size<=1024:raise ValueError("use a 64..1024 texel target")
    p=json.loads(snapshot(request_path, MAX_REQUEST_BYTES, "wood import"))
    if set(p["maps"])!=set(ROLES):raise ValueError("require the explicit wood color, normal and roughness roles")
    prepared=[]
    for role in ROLES:
        original=p["maps"][role]; path=Path(original["path"])
        try:
            encoded = snapshot(path, MAX_TEXTURE_BYTES, role)
        except FileNotFoundError as exc:
            raise ValueError(f"{role}: source bytes differ from the import") from exc
        if hashlib.sha256(encoded).hexdigest() != original["expected_sha256"]:
            raise ValueError(f"{role}: source bytes differ from the import")
        # Decode the exact verified byte snapshot, not another open of the path.
        with Image.open(BytesIO(encoded)) as im:
            if min(im.size)<size:raise ValueError("atlas fitting must not increase texture resolution")
            rgb = np.asarray(im.convert("RGB"))
            # The CPU and GPU material samplers both read the red channel
            # as linear roughness; Pillow RGB -> L instead computes luma.
            source = rgb[..., 0] if role == "roughness_linear" else rgb
            a = source.astype("float32") / 255
        if role=="base_color_srgb":a=np.where(a<=.04045,a/12.92,((a+.055)/1.055)**2.4)
        if role=="normal_opengl":a=a*2-1
        def resize(x):return np.asarray(Image.fromarray(x).resize((size,size),Image.Resampling.BOX))
        if a.ndim==3:a=np.stack([resize(a[...,i]) for i in range(3)],axis=2)
        else:a=resize(a)
        if role=="base_color_srgb":a=np.where(a<=.0031308,12.92*a,1.055*np.maximum(a,0)**(1/2.4)-.055)
        if role == "normal_opengl":
            length = np.linalg.norm(a, axis=2, keepdims=True)
            # Errors up to 1/255 per component arise from input quantization.
            # Below that vector error bound there is no reliable direction.
            # Use canonical flat OpenGL tangent-space normal, not random slope
            # or encoded zero ([128,128,128]).
            reliable = length > np.sqrt(3) / 255
            normal = np.empty_like(a)
            normal[...] = (0, 0, 1)
            np.divide(a, length, out=normal, where=reliable)
            a = (normal + 1) / 2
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
