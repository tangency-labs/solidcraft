#!/usr/bin/env python3
"""Display-only panorama prototype: premultiplied native EXR + synthetic RGBE."""
import argparse
import hashlib
import io
import json
import math
import os
import stat
from pathlib import Path
import tempfile
import unittest

import numpy as np
from PIL import Image
from check_hires import Master
from material_hdr_acceptance import synthetic_hdr

MAX_PIXELS = 4_194_304
MAX_HDR_BYTES = MAX_PIXELS * 5 + 4096


def read_hdr(path):
    with os.fdopen(os.open(path, os.O_RDONLY | os.O_NONBLOCK), "rb") as source:
        before = os.fstat(source.fileno())
        if not stat.S_ISREG(before.st_mode):
            raise ValueError("HDR must be a regular file")
        if before.st_size > MAX_HDR_BYTES:
            raise ValueError("HDR byte budget exceeded")
        data = source.read(MAX_HDR_BYTES + 1)
        after = os.fstat(source.fileno())
        if len(data) > MAX_HDR_BYTES:
            raise ValueError("HDR byte budget exceeded")
        if (len(data), after.st_mtime_ns, after.st_ctime_ns) != (
                before.st_size, before.st_mtime_ns, before.st_ctime_ns):
            raise ValueError("HDR source changed during inspection")
    f = io.BytesIO(data)
    # Deliberately strict subset: validated linear sRGB and modern RGBE scans.
    required = (b"#?RADIANCE\n", b"FORMAT=32-bit_rle_rgbe\n",
                b"PRIMARIES=0.64 0.33 0.30 0.60 0.15 0.06 0.3127 0.3290\n", b"\n")
    if any(f.readline() != line for line in required):
        raise ValueError("unsupported RGBE header or primaries")
    dims = f.readline(128).split()
    if len(dims) != 4 or dims[0] != b"-Y" or dims[2] != b"+X":
        raise ValueError("only top-down equirectangular RGBE is supported")
    h, w = int(dims[1]), int(dims[3])
    if not 8 <= w <= 32767 or not 1 <= h or w*h > MAX_PIXELS:
        raise ValueError("HDR pixel budget exceeded")
    array = np.empty((h,w,4), np.uint8)
    def take(n):
        b = f.read(n)
        if len(b) != n:
            raise ValueError("truncated RGBE scan")
        return b
    for y in range(h):
        if take(4) != bytes((2,2,w>>8,w&255)):
            raise ValueError("invalid RGBE scan prefix")
        for c in range(4):
            i = 0
            while i < w:
                code = take(1)[0]
                n = code-128 if code > 128 else code
                if not n or i+n > w:
                    raise ValueError("invalid RGBE run")
                values = take(1 if code > 128 else n)
                array[y,i:i+n,c] = np.frombuffer(values, dtype=np.uint8)
                i += n
    if f.read(1):
        raise ValueError("trailing RGBE bytes")
    e = array[:,:,3]
    scale = np.where(e>0, np.exp2(e.astype(float)-136), 0.0)
    return array[:,:,:3] * scale[:,:,None]


def backdrop(hdr, shape, azimuth=0., elevation=0., fov=55., rotation=0., gain=1.):
    if not all(map(math.isfinite, (azimuth,elevation,fov,rotation,gain))) or not (
            -90 <= elevation <= 90 and 1 <= fov <= 179 and 0 <= gain <= 64
    ):
        raise ValueError("invalid camera or independent backplate gain")
    h,w = shape
    if h < 1 or w < 1 or w*h > MAX_PIXELS:
        raise ValueError("film pixel budget exceeded")
    # Normalize in degrees before converting. Subtracting a huge unwrapped
    # angle from each pixel longitude erases local directions before modulo.
    a = math.radians(math.remainder(azimuth, 360.))
    b = math.radians(elevation)
    r = math.radians(math.remainder(rotation, 360.))
    forward = (math.cos(b)*math.cos(a),math.cos(b)*math.sin(a),math.sin(b))
    right = (-math.sin(a),math.cos(a),0.)
    up = np.cross(forward, right)
    scale = math.tan(math.radians(fov)/2)
    result = np.empty((h,w,3), np.float64)
    x = ((np.arange(w,dtype=float)+.5)*2/w-1)*scale*w/h
    for first in range(0,h,64):
        end = min(first+64,h)
        y = (1-(np.arange(first,end,dtype=float)+.5)*2/h)*scale
        direc = np.asarray(forward) + x[None,:,None]*np.asarray(right) + y[:,None,None]*up
        norm = np.linalg.norm(direc,axis=2)
        u = ((np.arctan2(direc[:,:,1],direc[:,:,0])-r)/math.tau%1)*hdr.shape[1]-.5
        v = (np.arccos(np.clip(direc[:,:,2]/norm,-1,1))/math.pi*hdr.shape[0]-.5).clip(0,hdr.shape[0]-1)
        ix,iy = np.floor(u).astype(int),np.floor(v).astype(int)
        fx,fy = (u-ix)[:,:,None],(v-iy)[:,:,None]
        lo,hi = ix%hdr.shape[1],(ix+1)%hdr.shape[1]
        upper = np.minimum(iy+1,hdr.shape[0]-1)
        result[first:end] = gain*((1-fy)*((1-fx)*hdr[iy,lo]+fx*hdr[iy,hi]) +
                                   fy*((1-fx)*hdr[upper,lo]+fx*hdr[upper,hi]))
    return result


def composite(film, plate):
    if film.ndim != 3 or film.shape[2] != 4 or plate.shape != film.shape[:2]+(3,):
        raise ValueError("expected matching RGBA film and RGB panorama")
    if not np.isfinite(film).all() or not np.isfinite(plate).all() or (film<0).any() or (plate<0).any() or (film[:,:,3]>1).any():
        raise ValueError("invalid scene-linear film or panorama")
    return film[:,:,:3]+(1-film[:,:,3:])*plate


def srgb(rgb):
    # Explicit preview transform, intentionally not native AgX/tone mapper.
    v = rgb/(1+rgb)
    return np.rint(255*np.where(v<=.0031308,12.92*v,1.055*np.power(v,1/2.4)-.055)).astype(np.uint8)


def bounded_film(path):
    # Read dimensions, scanlines and hash on one descriptor. The common
    # native EXR decoder checks window, tags, offsets, pixels and byte length.
    with Master(path, max_pixels=MAX_PIXELS, max_side=8192) as source:
        source.require_linear_srgb()
        image = np.stack(list(source.rows()))
        if np.any(image[image[...,3] == 0, :3] != 0):
            raise ValueError("RGB leaks into uncovered EXR pixels")
        digest = digest_exact(source.f, source.info.st_size)
        source.assert_unchanged()
    return image, digest


def digest_exact(file, length):
    """Hash a bounded, already-open file from its beginning."""
    file.seek(0)
    digest = hashlib.sha256()
    remaining = length
    while remaining:
        block = file.read(min(remaining, 1 << 20))
        if not block:
            raise ValueError("file changed while hashing")
        digest.update(block)
        remaining -= len(block)
    if file.read(1):
        raise ValueError("file grew while hashing")
    return digest.hexdigest()


def film_sha(path):
    # Re-open through the bounded nonblocking decoder, not a generic hash:
    # between composition and publication, the name can have been replaced.
    with Master(path, max_pixels=MAX_PIXELS, max_side=8192) as source:
        source.require_linear_srgb()
        digest = digest_exact(source.f, source.info.st_size)
        source.assert_unchanged()
        return digest


class Test(unittest.TestCase):
    def test_composite_keeps_foreground_and_uses_coverage_exactly(self):
        f=np.array([[[0.,0.,0.,0.],[.2,.3,.4,.5],[.4,.3,.7,1.]]])
        old=f.copy()
        p=np.array([[[.4,.4,.4],[.4,.4,.4],[1.,1.,1.]]])
        np.testing.assert_allclose(composite(f,p),[[[.4,.4,.4],[.4,.5,.6],[.4,.3,.7]]])
        self.assertTrue(np.array_equal(f,old))

    def test_hdr_seam_and_rotation(self):
        with tempfile.TemporaryDirectory() as d:
            p=Path(d)/"p.hdr"
            p.write_bytes(synthetic_hdr())
            h=read_hdr(p)
            a=backdrop(h,(1,1),azimuth=1e-8)
            b=backdrop(h,(1,1),azimuth=360-1e-8)
            np.testing.assert_allclose(a,b,atol=1e-7)
            c=backdrop(h,(1,1),rotation=90.)
            self.assertGreater(float(a[0,0,0]-c[0,0,0]),.3)
            np.testing.assert_allclose(backdrop(h,(1,1),gain=2),2*a,atol=1e-7)
            p.write_bytes(synthetic_hdr()[:-1])
            with self.assertRaisesRegex(ValueError,"truncated"):
                read_hdr(p)

    def test_periodic_angles_preserve_asymmetric_panorama(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d) / "p.hdr"
            p.write_bytes(synthetic_hdr())
            h = read_hdr(p)
            expected = backdrop(h, (16, 24), azimuth=35., rotation=90.)
            offset = 360. * 2**42
            actual = backdrop(h, (16, 24), azimuth=35. + offset, rotation=90. - offset)
            self.assertGreater(float(np.ptp(expected[..., 0])), .01)
            np.testing.assert_array_equal(actual, expected)

    def test_rejects_oversized_exr_dimensions_before_native_reader(self):
        with tempfile.TemporaryDirectory() as d:
            p=Path(d)/"p.exr"
            # Reuse the canonical fixture writer. Oversized windows must
            # fail before trying the intentionally short offset table.
            from test_hires import fixture
            fixture(p, w=8192, h=8192)
            with self.assertRaisesRegex(ValueError,"film pixel budget"):
                bounded_film(p)

    def test_reads_film_and_digest_with_one_decoder(self):
        from test_hires import fixture
        with tempfile.TemporaryDirectory() as d:
            p = fixture(Path(d)/"p.exr", color=True)
            film, digest = bounded_film(p)
            self.assertEqual(film.shape, (2,2,4))
            self.assertEqual(digest, film_sha(p))
            with p.open("ab") as f:
                f.write(b"x")
            with self.assertRaisesRegex(ValueError, "incorrect EXR file length"):
                bounded_film(p)

    def test_backdrop_requires_declared_linear_srgb_without_alpha_leak(self):
        from test_hires import fixture
        with tempfile.TemporaryDirectory() as d:
            p = fixture(Path(d)/"p.exr")
            with self.assertRaisesRegex(ValueError, "declared linear sRGB"):
                bounded_film(p)
            fixture(p, color=True, blue=[.1,.1])
            with self.assertRaisesRegex(ValueError, "uncovered"):
                bounded_film(p)

    def test_rgbe_input_must_be_regular(self):
        with tempfile.TemporaryDirectory() as d:
            fifo = Path(d)/"blocked.hdr"
            os.mkfifo(fifo)
            with self.assertRaisesRegex(ValueError, "regular file"):
                read_hdr(fifo)

    def test_film_recheck_refuses_nonregular_or_extended_replacement(self):
        from test_hires import fixture
        with tempfile.TemporaryDirectory() as d:
            p = fixture(Path(d)/"input.exr", color=True)
            _, original = bounded_film(p)
            fixture(p, color=True, blue=[0.,.125])
            self.assertNotEqual(film_sha(p), original)
            p.unlink()
            os.mkfifo(p)
            with self.assertRaisesRegex(ValueError, "EXR must be a regular file"):
                film_sha(p)

    def test_digest_refuses_truncation_or_growth(self):
        with self.assertRaisesRegex(ValueError, "changed while hashing"):
            digest_exact(io.BytesIO(b"short"),10)
        with self.assertRaisesRegex(ValueError, "grew while hashing"):
            digest_exact(io.BytesIO(b"extra"),2)

    def test_rejects_bad_exposure_or_coverage(self):
        with self.assertRaisesRegex(ValueError,"independent backplate gain"):
            backdrop(np.ones((8,8,3)),(1,1),gain=float("nan"))
        with self.assertRaisesRegex(ValueError,"invalid scene-linear"):
            composite(np.array([[[.3,.3,.3,1.1]]]),np.zeros((1,1,3)))


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--self-test",action="store_true")
    p.add_argument("film",nargs="?",type=Path)
    p.add_argument("hdr",nargs="?",type=Path)
    p.add_argument("output",nargs="?",type=Path)
    for k,val in (("azimuth",0.),("elevation",0.),("fov",55.),("rotation",0.),("gain",1.)):
        p.add_argument("--"+k,default=val,type=float)
    a=p.parse_args()
    if a.self_test:
        return 0 if unittest.TextTestRunner(verbosity=2).run(unittest.defaultTestLoader.loadTestsFromTestCase(Test)).wasSuccessful() else 1
    if a.film is None or a.hdr is None or a.output is None or a.output.suffix.lower()!=".png":
        p.error("provide film EXR, source HDR and a new preview PNG")
    f, before = bounded_film(a.film)
    p=backdrop(read_hdr(a.hdr),f.shape[:2],a.azimuth,a.elevation,a.fov,a.rotation,a.gain)
    linear=composite(f,p)
    opaque=f[:,:,3]==1
    if not np.array_equal(linear[opaque],f[opaque,:3]):
        raise ValueError("opaque foreground changed")
    if before != film_sha(a.film):
        raise ValueError("input EXR changed")
    with a.output.open("x+b") as file:
        Image.fromarray(srgb(linear)).save(file,format="PNG")
        size = file.tell()
        digest = digest_exact(file, size)
    print(json.dumps({"input_exr_sha256":before,"output_png_sha256":digest,
                      "opaque_pixels_unchanged":int(opaque.sum()),"raw_exr_untouched":True}))
    return 0


if __name__=="__main__":
    raise SystemExit(main())
