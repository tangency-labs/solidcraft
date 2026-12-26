"""Audit published JPEG cards and verify that the English gallery cites them all."""
from pathlib import Path
import argparse
import hashlib
import json
import re
from PIL import Image

def audit(root):
    gallery = root / "GALLERY.md"
    refs = re.findall(r"!\[[^\]\n]+\]\(gallery/([a-z0-9-]+\.jpg)\)", gallery.read_text())
    cards = {p.name: p for p in (root / "gallery").iterdir()}
    if not refs or len(refs) != len(set(refs)) or set(refs) != set(cards):
        raise ValueError("Gallery contains a missing, repeated, or unlisted card")
    seen=set()
    out=[]
    for name in refs:
        file=cards[name]
        if file.is_symlink() or not file.is_file() or file.stat().st_size>500_000:
            raise ValueError(f"{name}: not a small regular gallery file")
        with Image.open(file) as im:
            if im.format != "JPEG" or max(im.size)>1400 or min(im.size)<150 or len(im.getexif()) or im.info.get("comment"):
                raise ValueError(f"{name}: unexpected image type, dimension, or retained metadata")
            dims=list(im.size)
            im.verify()
        checksum=hashlib.sha256(file.read_bytes()).hexdigest()
        if checksum in seen:
            raise ValueError(f"{name}: aliases another card")
        seen.add(checksum)
        out.append(dict(file=name,dimensions=dims,sha256=checksum))
    return dict(cards=len(out),items=out)

if __name__=="__main__":
    cli=argparse.ArgumentParser(description=__doc__)
    cli.add_argument("documentation",type=Path)
    args=cli.parse_args()
    print(json.dumps(audit(args.documentation),indent=2))
