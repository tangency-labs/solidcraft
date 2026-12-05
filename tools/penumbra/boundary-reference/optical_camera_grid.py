"""Bounded CPU camera ray packets in the production PCG primary coordinate model.

Synthetic cameras and digest-pinned archived uniform fields stay distinct.
Packets are not images, native primary receipts, or evidence of crop output.
"""
from dataclasses import dataclass
import hashlib
from hmac import compare_digest
import json
import math

from boundary import Ray, cross, f32
from fractions import Fraction
from optical_sobol_primary import sobol_primary


MASK = 0xffffffff


@dataclass(frozen=True)
class Camera:
    width: int
    height: int
    eye: tuple
    right: tuple
    up: tuple
    back: tuple
    perspective: bool
    seed: int
    sampler: str = "pcg"

    def __post_init__(self):
        if (type(self.width) is not int or type(self.height) is not int
                or not (0 < self.width <= 65536 and 0 < self.height <= 65536)
                or self.width * self.height > MASK or type(self.seed) is not int
                or not 0 <= self.seed <= MASK or type(self.perspective) is not bool
                or self.sampler not in ("pcg", "sobol")):
            raise ValueError("invalid film, seed or projection")
        for field in ("eye", "right", "up", "back"):
            v = getattr(self, field)
            if type(v) not in (tuple,list) or len(v) != 3 or any(
                type(x) not in (int,float) or not math.isfinite(x) or abs(x) > 2**40 for x in v
            ):
                raise ValueError("invalid camera vector")
            object.__setattr__(self, field, tuple(map(f32,v)))
        a,b,c = (tuple(map(Fraction,getattr(self,key))) for key in ("right","up","back"))
        if not sum(x*y for x,y in zip(c,cross(a,b))):
            raise ValueError("degenerate camera basis")


@dataclass(frozen=True)
class Source:
    camera: Camera
    origin: str
    archive_sha256: str | None = None


@dataclass(frozen=True)
class PixelRay:
    x: int
    y: int
    ordinal: int
    film_index: int
    post_primary_rng: int
    ray: Ray


@dataclass(frozen=True)
class Packet:
    origin: str
    archive_sha256: str | None
    samples: tuple


def synthetic(camera):
    return Source(camera, "synthetic-camera")


def archived(raw, expected_sha256):
    """The expected archive digest must be supplied by an independent receipt."""
    if type(raw) is not bytes or len(raw)>4096 or type(expected_sha256) is not str:
        raise ValueError("invalid camera archive")
    digest = hashlib.sha256(raw).hexdigest()
    if not compare_digest(digest, expected_sha256):
        raise ValueError("camera archive digest mismatch")
    def unique(pairs):
        items = dict(pairs)
        if len(items) != len(pairs):
            raise ValueError("duplicate camera archive keys")
        return items
    fields = json.loads(raw, object_pairs_hook=unique)
    if type(fields) is not dict or set(fields) != {
        "width","height","eye","right","up","back","perspective","seed","sample_model","lens_radius"
    }:
        raise ValueError("invalid camera archive schema")
    model, lens = fields.pop("sample_model"), fields.pop("lens_radius")
    if model not in ("pcg","sobol") or type(lens) not in (int,float) or lens != 0:
        raise ValueError("only pinhole/orthographic PCG or Sobol archived uniforms are supported")
    return Source(Camera(**fields,sampler=model), "digest-pinned-camera-archive", digest)


def _draw(state):
    state = (state*747796405+2891336453)&MASK
    word = ((((state >> ((state>>28)+4)) ^ state)*277803737)&MASK)
    return state, ((word^(word>>22))>>8) / 2**24


def _sample(camera,x,y,n):
    index = y*camera.width+x
    rng,jx = _draw(index ^ camera.seed ^ ((n*0x9e3779b9)&MASK))
    rng,jy = _draw(rng)
    if camera.sampler=="sobol":
        ref=sobol_primary(camera.seed,index,n)
        if ref.post_primary_rng!=rng:
            raise ValueError("Sobol unexpectedly changed the transport RNG")
        jx,jy=ref.offsets
    u = f32(f32(f32(f32(x+jx)/camera.width)*2)-1)
    v = f32(1-f32(f32(f32(y+jy)/camera.height)*2))
    offset = tuple(f32(f32(r*u)+f32(t*v)) for r,t in zip(camera.right,camera.up))
    if camera.perspective:
        origin = camera.eye
        pinhole = tuple(f32(q-r) for q,r in zip(offset,camera.back))
        # CPU scalar normalization is not a claim of exact native normalize bits.
        norm = math.hypot(*pinhole)
        if norm == 0:
            raise ValueError("degenerate pinhole direction")
        direction = tuple(f32(d/norm) for d in pinhole)
    else:
        origin = tuple(f32(p+q) for p,q in zip(camera.eye,offset))
        direction = tuple(-x for x in camera.back)
    return PixelRay(x,y,n,index,rng,Ray(origin,direction))


def packet(source, window, ordinals):
    if type(source) is not Source or type(source.camera) is not Camera:
        raise ValueError("missing camera source")
    if (source.origin, source.archive_sha256 is not None) not in {
        ("synthetic-camera", False), ("digest-pinned-camera-archive",True)
    }:
        raise ValueError("invalid camera source descriptor")
    if type(ordinals) not in (tuple,list) or not 0 < len(ordinals) <= 16 or any(
        type(n) is not int or not 0 <= n <= MASK for n in ordinals
    ) or len(set(ordinals)) != len(ordinals):
        raise ValueError("missing, duplicate or invalid sample ordinals")
    if type(window) not in (tuple,list) or len(window)!=4 or any(type(v) is not int for v in window):
        raise ValueError("expected integer full-film window")
    x,y,w,h = window
    cam = source.camera
    if not (x >= 0 and y >= 0 and w > 0 and h > 0 and x+w <= cam.width
            and y+h <= cam.height and w*h*len(ordinals) <= 4096):
        raise ValueError("film window or packet budget exceeded")
    return Packet(source.origin,source.archive_sha256,tuple(
        _sample(cam,sx,sy,n)
        for n in ordinals for sy in range(y,y+h) for sx in range(x,x+w)
    ))
