#!/usr/bin/env python3
"""Read-only delivery audit for an RGB JPEG, not a render-quality score."""
import argparse
import hashlib
import io
import json
import os
from pathlib import Path
import re
import stat

from PIL import Image, ImageCms

MAX_BYTES = 64 * 1024**2
MAX_PIXELS = 7680 * 4320
SHA256 = re.compile(r"[a-f0-9]{64}")


def verify_pin(actual, expected, label):
    if expected is not None and (not SHA256.fullmatch(expected) or actual != expected):
        raise ValueError(f"{label} does not match trusted SHA-256")


def inspect(path, expected_size, sha256=None, icc_sha256=None):
    width, height = expected_size
    if width < 1 or height < 1 or width * height > MAX_PIXELS:
        raise ValueError("invalid expected dimensions")
    with os.fdopen(os.open(path, os.O_RDONLY | getattr(os, "O_NONBLOCK", 0)), "rb") as f:
        before = os.fstat(f.fileno())
        if not stat.S_ISREG(before.st_mode) or not 0 < before.st_size <= MAX_BYTES:
            raise ValueError("expected a bounded regular JPEG")
        blob = f.read(before.st_size + 1)
        after = os.fstat(f.fileno())
    if (len(blob), after.st_size, after.st_mtime_ns, after.st_ctime_ns) != (
            before.st_size, before.st_size, before.st_mtime_ns, before.st_ctime_ns):
        raise ValueError("JPEG changed during capture")
    jpeg_hash = hashlib.sha256(blob).hexdigest()
    verify_pin(jpeg_hash, sha256, "JPEG")
    if not blob.endswith(b"\xff\xd9"):
        raise ValueError("missing final JPEG end-of-image marker")

    with Image.open(io.BytesIO(blob), formats=["JPEG"]) as image:
        if image.size != expected_size:
            raise ValueError(f"JPEG dimensions differ: {image.size} versus {expected_size}")
        if image.mode != "RGB":
            raise ValueError("expected RGB JPEG, not grayscale or CMYK")
        if image.getexif().get(274, 1) != 1:
            raise ValueError("JPEG carries a non-identity EXIF orientation")
        profile = image.info.get("icc_profile")
        if not profile:
            raise ValueError("JPEG has no embedded ICC profile")
        profile_hash = hashlib.sha256(profile).hexdigest()
        verify_pin(profile_hash, icc_sha256, "ICC")
        icc = ImageCms.getOpenProfile(io.BytesIO(profile))
        if icc.profile.xcolor_space.strip() != "RGB":
            raise ValueError("ICC input color space is not RGB")
        image.load()

    return {
        "delivery_checks_passed": True,
        "size": list(expected_size),
        "bytes": len(blob),
        "jpeg_sha256": jpeg_hash,
        "icc_sha256": profile_hash,
        "icc_name": ImageCms.getProfileName(icc).strip(),
        "qualification": "delivery only; not a tone-map, reference fidelity or temporal proof",
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jpeg", type=Path)
    parser.add_argument("width", type=int)
    parser.add_argument("height", type=int)
    parser.add_argument("--sha256")
    parser.add_argument("--icc-sha256")
    args = parser.parse_args()
    try:
        report = inspect(args.jpeg, (args.width, args.height), args.sha256, args.icc_sha256)
    except (OSError, ValueError, ImageCms.PyCMSError, Image.DecompressionBombError) as error:
        print(json.dumps({"delivery_checks_passed": False, "error": str(error)}))
        return 2
    print(json.dumps(report, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
