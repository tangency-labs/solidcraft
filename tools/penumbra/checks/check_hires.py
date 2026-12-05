#!/usr/bin/env python3
"""Independent scanline-layout and 2x reconstruction check for Penumbra native evidence."""
import argparse
import filecmp
import hashlib
import json
import os
from pathlib import Path
import stat
import struct
import numpy as np


_MAGIC = bytes.fromhex("762f310102000000")
_CHANNELS = b"".join(bytes([c, 0]) + struct.pack("<IIII", 2, 0, 1, 1) for c in b"ABGR") + b"\0"
_REQUIRED = {b"compression": b"compression", b"channels": b"chlist",
             b"dataWindow": b"box2i", b"displayWindow": b"box2i"}


def require(condition, message):
    if not condition:
        raise ValueError(message)


class Master:
    """Bounded reader for Penumbra's simple uncompressed Float32 RGBA EXR."""
    def __init__(self, path, *, max_pixels=None, max_side=None, nofollow=False):
        require(max_pixels is None or type(max_pixels) is int and max_pixels > 0,
                "invalid EXR pixel limit")
        require(max_side is None or type(max_side) is int and max_side > 0,
                "invalid EXR side limit")
        self.max_pixels, self.max_side = max_pixels, max_side
        self.path = path
        flags = os.O_RDONLY | os.O_NONBLOCK
        if nofollow:
            flags |= os.O_NOFOLLOW
        self.f = os.fdopen(os.open(path, flags), "rb")
        try:
            self.info = os.fstat(self.f.fileno())
            require(stat.S_ISREG(self.info.st_mode), "EXR must be a regular file")
            self._read_header()
        except BaseException:
            self.close()
            raise

    def _read_exact(self, size):
        data = self.f.read(size)
        require(len(data) == size, "truncated EXR content")
        return data

    def _string(self):
        parts = bytearray()
        for _ in range(129):
            c = self._read_exact(1)
            if c == b"\0":
                return bytes(parts)
            parts += c
        raise ValueError("invalid EXR attribute string")

    def _read_header(self):
        require(self._read_exact(8) == _MAGIC, "not a supported EXR signature")
        attributes, types = {}, {}
        while name := self._string():
            kind = self._string()
            n, = struct.unpack("<I", self._read_exact(4))
            require(n <= 2048 and name not in attributes and len(attributes) < 64,
                    "invalid, repeated or excessive EXR attributes")
            if name in _REQUIRED:
                require(kind == _REQUIRED[name], "incorrect EXR attribute type")
            attributes[name] = self._read_exact(n)
            types[name] = kind
        self.attributes = {name: (types[name], value) for name, value in attributes.items()}
        require(attributes.get(b"compression") == b"\0", "EXR must be uncompressed")
        require(attributes.get(b"channels") == _CHANNELS, "EXR must use planar Float32 ABGR")
        window = attributes.get(b"dataWindow")
        require(window is not None and len(window) == 16 and window == attributes.get(b"displayWindow"),
                "EXR data and display windows must be equal")
        x, y, w, h = struct.unpack("<iiii", window)
        require((x, y) == (0, 0) and 0 <= w < 15360 and 0 <= h < 8640,
                "EXR window outside supported retained raster")
        self.w, self.h = w + 1, h + 1
        require((self.max_pixels is None or self.w * self.h <= self.max_pixels)
                and (self.max_side is None or max(self.w, self.h) <= self.max_side),
                "film pixel budget exceeded")
        self.offsets = struct.unpack(f"<{self.h}Q", self._read_exact(8 * self.h))
        first = self.f.tell()
        stride = 8 + self.w * 16
        require(all(offset == first + y * stride for y, offset in enumerate(self.offsets)),
                "noncontiguous or unordered EXR scanline offsets")
        require(self.info.st_size == first + self.h * stride, "incorrect EXR file length")

    def rows(self):
        for y, start in enumerate(self.offsets):
            require(self.f.tell() == start, "EXR read is not at the expected scanline")
            require(struct.unpack("<ii", self._read_exact(8)) == (y, self.w * 16),
                    "incorrect EXR scanline header")
            row = np.frombuffer(self._read_exact(self.w * 16), dtype="<f4").reshape((4, self.w))[::-1].T
            require(np.isfinite(row).all() and (row >= 0).all() and (row[:, 3] <= 1).all(),
                    "nonfinite RGB or invalid alpha in EXR scanline")
            yield row

    def require_linear_srgb(self):
        declarations = {
            b"lineOrder": (b"lineOrder", b"\0"),
            b"pixelAspectRatio": (b"float", struct.pack("<f", 1.)),
            b"chromaticities": (b"chromaticities", struct.pack(
                "<8f", .64, .33, .30, .60, .15, .06, .3127, .3290)),
        }
        require(all(self.attributes.get(k) == v for k, v in declarations.items()),
                "EXR requires increasing scanlines and declared linear sRGB with square pixels")

    def assert_unchanged(self):
        new = os.fstat(self.f.fileno())
        old = self.info
        require((new.st_size, new.st_mtime_ns, new.st_ctime_ns) == (old.st_size, old.st_mtime_ns, old.st_ctime_ns),
                "EXR changed during inspection")

    def close(self):
        self.f.close()

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.close()


def small(directory):
    with Master(directory / "mono-sampled-grid.exr") as reference, Master(directory / "tiled-2x.exr") as result:
        require((reference.w, reference.h) == (result.w * 2, result.h * 2), "2x grid dimensions differ")
        src = iter(reference.rows())
        partial = 0
        for actual in result.rows():
            top, bottom = next(src).astype(np.float64), next(src).astype(np.float64)
            expected = ((top[::2] + top[1::2] + bottom[::2] + bottom[1::2]) * 0.25).astype(np.float32)
            require(np.array_equal(expected.view(np.uint32), actual.view(np.uint32)),
                    "reconstructed samples differ from a bit-exact 2x box average")
            partial += int(((actual[:, 3] > 0) & (actual[:, 3] < 1)).sum())
        require(next(src, None) is None and partial > 0, "missing fractional-coverage control")
        reference.assert_unchanged()
        result.assert_unchanged()
        pixels = result.w * result.h
    one = filecmp.cmp(directory / "mono-1x.exr", directory / "tiled-1x.exr", shallow=False)
    grid = filecmp.cmp(directory / "mono-sampled-grid.exr", directory / "tiled-sampled-grid.exr", shallow=False)
    require(one and grid, "monolithic and tiled EXR evidence differs")
    return {"pixels_checked": pixels, "fractional_coverage_pixels": partial,
            "monolithic_1x_equals_tiled": one, "monolithic_sampled_grid_equals_tiled": grid}


def large(path, size):
    with Master(path) as m:
        require((m.w, m.h) == size, "EXR is not the requested size")
        clear = full = partial = 0
        for row in m.rows():
            a = row[:, 3]
            blank = a == 0
            require(np.all(row[blank, :3] == 0), "zero-coverage EXR pixels contain RGB")
            require(np.all(a * 4 == np.floor(a * 4)), "alpha is not a four-sample coverage average")
            clear += int(blank.sum())
            full += int((a == 1).sum())
            partial += int(((a > 0) & (a < 1)).sum())
        require(all(v > 0 for v in (clear, full, partial)), "missing coverage control")
        m.f.seek(0)
        digest = hashlib.file_digest(m.f, "sha256").hexdigest()
        m.assert_unchanged()
        return {"output": size, "sampled_grid": [n * 2 for n in size], "pixels_checked": m.w * m.h,
                "clear": clear, "full": full, "fractional_coverage": partial,
                "bytes": m.info.st_size, "sha256": digest}


def audit_master(path, size, trusted_sha256=None, *, nofollow=False):
    """Stream a native linear master without assuming a particular sample count."""
    if trusted_sha256 is not None:
        require(len(trusted_sha256) == 64 and
                all(x in "0123456789abcdef" for x in trusted_sha256),
                "invalid trusted EXR SHA-256")
    with Master(path, nofollow=nofollow) as master:
        require((master.w, master.h) == size, "EXR is not the requested size")
        master.require_linear_srgb()
        clear = full = partial = 0
        maximum = 0.
        for row in master.rows():
            alpha = row[:, 3]
            blank = alpha == 0
            require(np.all(row[blank, :3] == 0), "zero-coverage EXR pixels contain RGB")
            clear += int(blank.sum())
            full += int((alpha == 1).sum())
            partial += int(((alpha > 0) & (alpha < 1)).sum())
            maximum = max(maximum, float(row[:, :3].max()))
        master.f.seek(0)
        sha256 = hashlib.file_digest(master.f, "sha256").hexdigest()
        master.assert_unchanged()
        if trusted_sha256 is not None:
            require(sha256 == trusted_sha256, "EXR does not match the trusted SHA-256")
        return {"output": size, "pixels_checked": master.w * master.h,
                "clear": clear, "full": full, "fractional_coverage": partial,
                "max_rgb": maximum, "bytes": master.info.st_size, "sha256": sha256,
                "declared_color": "linear sRGB", "trusted_sha256_checked": trusted_sha256 is not None}


def fixed_origin(directory):
    """Compare two native camera poses, each with and without a frozen origin."""
    views = {}
    for key in ("a", "b"):
        with Master(directory / f"{key}-target.exr") as legacy, Master(directory / f"{key}-fixed.exr") as fixed:
            require((legacy.w, legacy.h) == (fixed.w, fixed.h), "anchor changed the output dimensions")
            maximum = 0.
            for old, new in zip(legacy.rows(), fixed.rows(), strict=True):
                require(np.array_equal(old[:,3], new[:,3]), "fixed origin changed camera coverage")
                maximum = max(maximum, float(np.max(np.abs(old[:,:3].astype(np.float64)-new[:,:3]))))
            require(maximum <= 2e-6, "fixed origin changed linear lighting")
            legacy.assert_unchanged()
            fixed.assert_unchanged()
        require(filecmp.cmp(directory / f"{key}-target.png", directory / f"{key}-fixed.png", shallow=False),
                "fixed origin changed the display image")
        views[key] = {"max_rgb_error": maximum, "alpha_and_png_exact": True}
    require(not filecmp.cmp(directory / "a-fixed.png", directory / "b-fixed.png", shallow=False),
            "fixed origin cancelled the camera movement")
    return {"two_view_checks": views, "camera_moved": True}


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("path", type=Path)
    mode = p.add_mutually_exclusive_group()
    mode.add_argument("--large", choices=["4k", "8k"])
    mode.add_argument("--fixed-origin", action="store_true")
    mode.add_argument("--audit-master", choices=["4k", "8k"],
                      help="stream a native raw master, regardless of its sample count")
    p.add_argument("--trusted-sha256", help="optional capture pin for --audit-master")
    a = p.parse_args()
    size = {"4k": (3840, 2160), "8k": (7680, 4320)}
    if a.trusted_sha256 is not None and not a.audit_master:
        p.error("--trusted-sha256 requires --audit-master")
    try:
        if a.audit_master:
            result = audit_master(a.path, size[a.audit_master], a.trusted_sha256)
        else:
            result = large(a.path, size[a.large]) if a.large else fixed_origin(a.path) if a.fixed_origin else small(a.path)
    except (OSError, ValueError) as error:
        p.exit(2, f"{error}\n")
    print(json.dumps(result, indent=2, allow_nan=False))
