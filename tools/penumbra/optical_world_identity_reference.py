"""Private reference for binding archive staging to native solved world facets.

The expected digest must come from the same immutable native capture; a hash
computed from the archive itself cannot attest to the native placement.
"""
import hashlib
from hmac import compare_digest
import struct

import numpy as np


_MAGIC = b"Penumbra/ordered-world-facets/f64le/v1\0"


def world_facets_digest(vertices, facets):
    """Hash ordered, oriented triangles, normalizing signed zero only."""
    vertices = np.asarray(vertices, dtype="<f8")
    facets = np.asarray(facets)
    if (vertices.ndim != 2 or vertices.shape[1] != 3 or facets.ndim != 2
            or facets.shape[1] != 3 or facets.dtype.kind not in "ui"
            or not len(facets) or len(facets) > 2_000_000 or len(vertices) > 6_000_000
            or np.any(facets < 0) or np.any(facets >= len(vertices))):
        raise ValueError("invalid native world vertex/triangle data")
    h = hashlib.sha256(_MAGIC + struct.pack("<Q",len(facets)))
    for offset in range(0,len(facets),4096):
        xyz = vertices[facets[offset:offset+4096]]
        if not np.isfinite(xyz).all():
            raise ValueError("nonfinite native world facet")
        xyz[xyz == 0] = 0.
        h.update(xyz.tobytes(order="C"))
    return h.hexdigest()


def matches_native_world(vertices, facets, trusted_native_digest):
    if (type(trusted_native_digest) is not str or len(trusted_native_digest) != 64
            or any(c not in "0123456789abcdef" for c in trusted_native_digest)):
        raise ValueError("missing independent native world facet digest")
    if not compare_digest(world_facets_digest(vertices,facets),trusted_native_digest):
        raise ValueError("native world facets differ from staged archive geometry")
    return True
