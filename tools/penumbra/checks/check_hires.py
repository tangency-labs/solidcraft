#!/usr/bin/env python3
"""Independent scanline-layout and 2x reconstruction check for Penumbra native evidence."""
import argparse
import hashlib
import json
from pathlib import Path
import struct
import numpy as np


class Master:
    def __init__(self, path):
        self.path = path
        self.f = path.open("rb")
        assert self.f.read(8) == bytes.fromhex("762f310102000000")
        attributes = {}
        def zstr():
            parts = bytearray()
            while (c := self.f.read(1)) != b"\0":
                if not c or len(parts) == 128:
                    raise ValueError("invalid EXR attribute string")
                parts += c
            return bytes(parts)
        while name := zstr():
            kind = zstr()
            n, = struct.unpack("<I", self.f.read(4))
            assert n <= 2048 and name not in attributes
            attributes[name] = self.f.read(n)
        assert attributes[b"compression"] == b"\0"
        assert attributes[b"channels"] == b"".join(bytes([c,0]) + struct.pack("<IIII",2,0,1,1) for c in b"ABGR") + b"\0"
        assert attributes[b"dataWindow"] == attributes[b"displayWindow"]
        x, y, w, h = struct.unpack("<iiii", attributes[b"dataWindow"])
        assert (x, y) == (0, 0)
        self.w, self.h = w + 1, h + 1
        self.offsets = struct.unpack("<" + "Q" * self.h, self.f.read(8 * self.h))
        first = self.f.tell()
        assert self.offsets == tuple(first + y*(8 + self.w*16) for y in range(self.h))
        assert path.stat().st_size == first + self.h * (8 + 16 * self.w)

    def rows(self):
        for y, start in enumerate(self.offsets):
            assert self.f.tell() == start
            assert struct.unpack("<ii", self.f.read(8)) == (y, self.w*16)
            row = np.frombuffer(self.f.read(self.w*16), dtype="<f4").reshape((4,self.w))[::-1].T
            assert np.isfinite(row).all() and (row >= 0).all() and (row[:, 3] <= 1).all()
            yield row

    def close(self):
        self.f.close()


def small(directory):
    reference, result = [Master(directory / k) for k in ("mono-sampled-grid.exr", "tiled-2x.exr")]
    assert (reference.w, reference.h) == (result.w*2, result.h*2)
    src = iter(reference.rows())
    partial = 0
    for actual in result.rows():
        top, bottom = next(src).astype(np.float64), next(src).astype(np.float64)
        expected = ((top[::2]+top[1::2]+bottom[::2]+bottom[1::2]) * 0.25).astype(np.float32)
        assert np.array_equal(expected.view(np.uint32), actual.view(np.uint32))
        partial += int(((actual[:,3]>0) & (actual[:,3]<1)).sum())
    assert next(src,None) is None and partial > 0
    reference.close()
    result.close()
    return {"pixels_checked":result.w*result.h,"fractional_coverage_pixels":partial,
            "monolithic_1x_equals_tiled":(directory/"mono-1x.exr").read_bytes()==(directory/"tiled-1x.exr").read_bytes(),
            "monolithic_sampled_grid_equals_tiled":(directory/"mono-sampled-grid.exr").read_bytes()==(directory/"tiled-sampled-grid.exr").read_bytes()}


def large(path, size):
    m = Master(path)
    assert (m.w,m.h) == size
    clear = full = partial = 0
    for row in m.rows():
        a = row[:,3]
        blank = a == 0
        assert np.all(row[blank,:3] == 0)
        assert np.all(a*4 == np.floor(a*4))
        clear += int(blank.sum())
        full += int((a == 1).sum())
        partial += int(((a > 0)&(a < 1)).sum())
    assert all(v > 0 for v in (clear,full,partial))
    m.close()
    with path.open("rb") as f:
        digest = hashlib.file_digest(f,"sha256").hexdigest()
    return {"output":size,"sampled_grid":[n*2 for n in size],"pixels_checked":m.w*m.h,
            "clear":clear,"full":full,"fractional_coverage":partial,"bytes":path.stat().st_size,"sha256":digest}


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("path",type=Path)
    p.add_argument("--large",choices=["4k","8k"])
    a = p.parse_args()
    print(json.dumps(large(a.path,{"4k":(3840,2160),"8k":(7680,4320)}[a.large]) if a.large else small(a.path),indent=2))
