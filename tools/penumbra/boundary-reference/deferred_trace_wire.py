"""Host readback ABI for one exterior deferred ray (no producer authority).

The native submission must still prove that these bytes came from the
same dispatch. No medium or prior-face authority may be minted from this
packet; nonzero flags are refused until an authenticated carried source
is available. Integer slots are little endian, allowing paired WGSL u32.
"""
from dataclasses import dataclass
from fractions import Fraction as Q
import math
import struct

from boundary import Ray, Unresolved
from deferred_trace_queue import Address, DeferredQueue, SceneLease, Scope

MAGIC=b"PENDFR01"
# magic | session, serial, scene generation, tile epoch | address |
# geometry+camera SHA-256 | origin hi, lo, direction | end, flags, reserved
PACKET=struct.Struct("<8s4Q4I32s32s10f2I")


@dataclass(frozen=True)
class DecodedRay:
    address:Address
    ray:Ray
    end:Q|None


def decode(raw,lease):
    if not isinstance(lease,SceneLease):
        raise TypeError("expected trusted native scene lease")
    if type(raw) is not bytes or len(raw)!=PACKET.size:
        raise Unresolved("invalid deferred readback size")
    magic,session,serial,generation,epoch,x,y,sample,bounce,scene,camera,*tail=PACKET.unpack(raw)
    if magic!=MAGIC or Scope(session,serial,generation,epoch)!=lease.scope:
        raise Unresolved("stale or invalid deferred readback scope")
    if scene.hex()!=lease.bvh.revision or camera.hex()!=lease.camera_revision:
        raise Unresolved("readback geometry or camera changed")
    values,flags,reserved=tail[:-2],tail[-2],tail[-1]
    if flags or reserved:
        raise Unresolved("unsupported transport authority or reserved readback bits")
    if not all(math.isfinite(v) for v in values):
        raise Unresolved("nonfinite deferred readback value")
    hi,lo,d,end=tuple(values[:3]),tuple(values[3:6]),tuple(values[6:9]),values[9]
    if not any(d) or end<0:
        raise Unresolved("invalid deferred direction or endpoint")
    # Positive zero alone denotes an unbounded interval in this wire version.
    if end==0 and math.copysign(1.,end)<0:
        raise Unresolved("noncanonical unbounded endpoint")
    return DecodedRay(Address(x,y,sample,bounce),Ray.from_words(hi,lo,d),Q(end) if end else None)


def ingest(queue,raw,lease):
    if not isinstance(queue,DeferredQueue):
        raise TypeError("expected deferred host queue")
    r=decode(raw,lease)
    return queue.submit(r.address,r.ray,end=r.end,expected_lease=lease)
