"""Bind native camera uniforms to an independently pinned saved-shot capture.

This is byte identity, not proof of capture, native primary execution or image
production. The caller must trust the origin of the complete capture receipt.
"""
from dataclasses import dataclass
from hashlib import sha256
from hmac import compare_digest
import math
import re
import struct


UNIFORM_BYTES = 8016
DIMS = 112
FILM = 7344
PIN = re.compile(r"[0-9a-f]{64}")


@dataclass(frozen=True)
class CapturePins:
    document: str
    frame: str          # packed coordinate frame/anchor and scene generation
    triangles: str
    tree: str
    uniforms: str


@dataclass(frozen=True)
class CheckedCapture:
    pins: CapturePins
    uniforms: bytes
    sampler: str
    lens_radius: float
    window: tuple


def _match(data,pin):
    if (type(data) is not bytes or not data or type(pin) is not str
            or not PIN.fullmatch(pin) or not compare_digest(sha256(data).hexdigest(),pin)):
        raise ValueError("saved-camera capture pin mismatch")


def _layout(raw):
    tw,th,seed,ordinal = struct.unpack_from("<4I",raw,DIMS)
    fw,fh,x,y = struct.unpack_from("<4I",raw,FILM)
    if not (0 < fw <= 65536 and 0 < fh <= 65536 and fw*fh <= 0xffffffff
            and 0 < tw <= fw-x and 0 < th <= fh-y):
        raise ValueError("invalid native full-film domain")
    return fw,fh,x,y,tw,th,seed,ordinal


def check_capture(pins, *, document, frame, triangles, tree, uniforms):
    if type(pins) is not CapturePins:
        raise ValueError("missing independently trusted saved-shot receipt")
    _match(document,pins.document)
    _match(frame,pins.frame)
    _match(triangles,pins.triangles)
    _match(tree,pins.tree)
    _match(uniforms,pins.uniforms)
    if len(uniforms) != UNIFORM_BYTES or len(triangles)%144 or len(tree)%32:
        raise ValueError("unsupported native capture layout")
    projection, sampler, focus = (struct.unpack_from("<f",uniforms,p)[0] for p in (12,28,44))
    radius = struct.unpack_from("<f",uniforms,92)[0]
    if (projection not in (0.,1.) or sampler not in (0.,1.)
            or not math.isfinite(radius) or radius < 0
            or not math.isfinite(focus) or (radius > 0 and not (projection == 1 and focus > 0))):
        raise ValueError("invalid native camera projection or sample mode")
    return CheckedCapture(pins,uniforms,("pcg","sobol")[int(sampler)],radius,_layout(uniforms))


def primary_probe_window(capture, x, y, w, h, ordinal):
    """Derive a regional native probe, not an authored buffer or image receipt."""
    if type(capture) is not CheckedCapture or any(type(v) is not int for v in (x,y,w,h,ordinal)):
        raise ValueError("invalid saved-camera probe request")
    fw,fh,_,_,_,_,seed,_ = capture.window
    if not (0 <= x < fw and 0 <= y < fh and 0 < w <= fw-x and 0 < h <= fh-y
            and w*h <= 4096 and 0 <= ordinal <= 0xffffffff):
        raise ValueError("native camera probe window exceeds its bounds")
    data = bytearray(capture.uniforms)
    struct.pack_into("<4I",data,DIMS,w,h,seed,ordinal)
    struct.pack_into("<4I",data,FILM,fw,fh,x,y)
    return bytes(data)
