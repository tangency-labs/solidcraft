"""Private reference: keep authored-camera reuse distinct from scene admission."""
from dataclasses import dataclass
from hashlib import sha256
from hmac import compare_digest
import struct
import math

from optical_saved_camera_receipt import CheckedCapture


def _primary_inputs(capture):
    """Fields read by primary; lighting, optical volumes and guides excluded."""
    raw = capture.uniforms
    # Eye/right/up include projection, sampler and focus. back.w counts lights
    # and is not part of the ray. sun_rgb.w is the physical aperture radius.
    fw,fh,_,_,_,_,seed,_ = capture.window
    return raw[0:60] + raw[92:96] + struct.pack("<3I",fw,fh,seed)


@dataclass(frozen=True)
class Reuse:
    status: str
    primary_inputs_sha256: str
    authored_document_sha256: str
    probed_document_sha256: str


def rebase_frame(origin, generation):
    """Canonical little-endian v1 frame record for translation-only rebase."""
    if type(generation) is not int or not 0 <= generation < 2**64 or len(origin) != 3:
        raise ValueError("invalid rebase frame identity")
    if any(type(x) not in (int,float) or not math.isfinite(x) for x in origin):
        raise ValueError("invalid rebase translation")
    return struct.pack("<8s3dQ",b"OFREBAS1",*(x if x else 0. for x in origin),generation)


def _rebase(capture, frame):
    if (type(frame) is not bytes or len(frame) != 40 or not frame.startswith(b"OFREBAS1")
            or not compare_digest(sha256(frame).hexdigest(),capture.pins.frame)):
        raise ValueError("capture frame does not bind the supplied coordinate frame")
    origin = struct.unpack_from("<3d",frame,8)
    generation = struct.unpack_from("<Q",frame,32)[0]
    if rebase_frame(origin,generation) != frame:
        raise ValueError("noncanonical coordinate frame")
    return frame[:32]


def verify_projection_reuse(authored, probe, *, trusted_authored, authored_frame, probe_frame):
    """Check that the exact authored projection survived a potentially separate probe.

    Both private frame records are matched against their capture pins. The
    translation must agree, even when the generation differences allow a
    separate diagnostic scene. No admission or shading is certified.
    """
    if type(authored) is not CheckedCapture or type(probe) is not CheckedCapture:
        raise ValueError("two independently checked captures are required")
    if authored.pins != trusted_authored:
        raise ValueError("capture is not the independent authored-shot receipt")
    if not compare_digest(_rebase(authored,authored_frame),_rebase(probe,probe_frame)):
        raise ValueError("camera projection moved to a different coordinate frame")
    left,right = _primary_inputs(authored),_primary_inputs(probe)
    if not compare_digest(left,right):
        raise ValueError("probe substituted a field of the authored camera")
    geometry_same = (authored.pins.document, authored.pins.frame, authored.pins.triangles,
                     authored.pins.tree) == (probe.pins.document, probe.pins.frame,
                                             probe.pins.triangles, probe.pins.tree)
    status = ("authored-projection-same-capture-scope" if geometry_same
              else "authored-projection-on-separate-diagnostic-scene")
    return Reuse(status,sha256(left).hexdigest(),authored.pins.document,probe.pins.document)
