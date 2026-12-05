"""Cross-check a captured native dispatch against a trusted saved-shot capture.

This consumes independently captured dispatch bytes. Reconstructing expected
bytes and supplying them back as the actual payload is not native evidence.
"""
from dataclasses import dataclass
from hashlib import sha256
from hmac import compare_digest

from optical_saved_camera_receipt import CheckedCapture, primary_probe_window


@dataclass(frozen=True)
class QualifiedDispatch:
    uniform_sha256: str
    native_sample_xy: tuple
    full_sampled_pixel: int
    sample_ordinal: int


def qualify_dispatch(saved, actual, *, sampled_window, output_xy, phase,
                     scale, sample_ordinal, actual_triangles_sha256, actual_tree_sha256,
                     actual_frame_sha256):
    if type(saved) is not CheckedCapture or type(actual) is not bytes:
        raise ValueError("missing independently captured dispatch")
    if (actual_triangles_sha256,actual_tree_sha256,actual_frame_sha256) != (
            saved.pins.triangles,saved.pins.tree,saved.pins.frame):
        raise ValueError("dispatch changed scene, tree or coordinate frame")
    if type(scale) is not int or scale not in (1,2):
        raise ValueError("unsupported diagnostic sampling scale")
    if any(type(p) not in (tuple,list) or len(p) != n or any(type(x) is not int for x in p)
           for p,n in ((sampled_window,4),(output_xy,2),(phase,2))):
        raise ValueError("malformed dispatch sample address")
    fw,fh,*_ = saved.window
    if fw % scale or fh % scale or any(not 0 <= f < scale for f in phase):
        raise ValueError("film is not on the declared supersampling grid")
    sx,sy = tuple(p*scale + f for p,f in zip(output_xy,phase))
    x,y,w,h = sampled_window
    if not (x <= sx < x+w and y <= sy < y+h):
        raise ValueError("sample is outside captured tile")
    expected = primary_probe_window(saved,x,y,w,h,sample_ordinal)
    if not compare_digest(actual,expected):
        raise ValueError("native dispatch modified saved camera fields or sample identity")
    return QualifiedDispatch(sha256(actual).hexdigest(),(sx,sy),sy*fw+sx,sample_ordinal)
