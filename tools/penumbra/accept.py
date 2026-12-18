"""Accept a sealed SolidCraft Opus frame plan and an exported delivery directory."""
import argparse
import hashlib
import json
from pathlib import Path

import numpy as np
import OpenEXR
from PIL import Image


def require(condition, message):
    if not condition:
        raise ValueError(message)


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def raw_pixels(path, width, height):
    image = OpenEXR.File(str(path), separate_channels=True)
    require(len(image.parts) == 1, "multipart EXR")
    header = image.header()
    require(header.get("comments", "").startswith("Raw scene-linear sRGB/D65;"), "linear provenance")
    require(header.get("software") == "SolidCraft native GPU path", "EXR producer")
    require(np.allclose(header["chromaticities"], [.64,.33,.30,.60,.15,.06,.3127,.3290], atol=1e-5), "primaries")
    for key in ("displayWindow", "dataWindow"):
        require(np.array_equal(header[key], [[0,0],[width-1,height-1]]), key)
    channels = image.channels()
    require(set(channels) == set("RGBA"), "EXR channels")
    hashes = hashlib.sha256()
    for name in "RGBA":
        channel = channels[name]
        values = channel.pixels
        require(channel.xSampling == channel.ySampling == 1 and values.shape == (height,width), "channel geometry")
        require(values.dtype in (np.float16,np.float32) and np.isfinite(values).all(), "invalid radiance")
        if name == "A":
            require(((values >= 0) & (values <= 1)).all(), "invalid coverage")
        if name != "A":
            canonical = values.astype("<f4",copy=True)
            canonical[canonical == 0] = 0
            hashes.update(canonical.tobytes())
    return hashes.hexdigest()


def verify(plan_path, root):
    plan = json.loads(plan_path.read_text())
    delivery = json.loads((root/"manifest.json").read_text())
    require(plan["version"] == delivery["version"] == 1, "schema version")
    require(delivery["plan_sha256"] == digest(plan_path), "wrong plan")
    frames = plan["frames"]
    require(frames and len(frames) == len(delivery["frames"]), "frame count")
    size = plan["size"]
    require(len(size) == 2 and all(type(x) is int and x > 0 for x in size), "size")
    seen = {}
    ids = set()
    for index,(expected,record) in enumerate(zip(frames, delivery["frames"])):
        prefix = f"{index:06d}"
        raw = f"linear/{prefix}.exr"
        preview = f"preview/{prefix}.png"
        ident = expected["id"]
        require(isinstance(ident,str) and ident and ident not in ids, "duplicate frame id")
        ids.add(ident)
        require(record == dict(index=index,id=ident,linear=raw,preview=preview), "frame identity/order/path")
        for rel in (raw,preview):
            path = root/rel
            require(path.resolve() == root.resolve()/rel and path.is_file(), f"missing or aliased {rel}")
        require(digest(root/raw) == expected["linear_sha256"], f"substituted EXR {index}")
        pixels = raw_pixels(root/raw,*size)
        original = seen.setdefault(pixels,index)
        require(expected.get("repeat_of",index) == original, f"frozen or invalid repeat {index}")
        require(digest(root/preview) == expected["preview_sha256"], f"substituted preview {index}")
        with Image.open(root/preview) as img:
            require(img.format == "PNG" and img.mode in ("RGB","RGBA") and img.size == tuple(size), "preview layout")
            img.load()
    for folder,ext in (("linear","exr"),("preview","png")):
        require({p.name for p in (root/folder).iterdir()} == {f"{i:06d}.{ext}" for i in range(len(frames))}, "unexpected files")
    return dict(accepted=True, frames=len(frames), unique_rgb=len(seen))


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("sealed_plan",type=Path)
    cli.add_argument("delivery",type=Path)
    args = cli.parse_args()
    try:
        print(json.dumps(verify(args.sealed_plan,args.delivery)))
    except Exception as error:
        print(json.dumps(dict(accepted=False,error=str(error))))
        raise SystemExit(1)
