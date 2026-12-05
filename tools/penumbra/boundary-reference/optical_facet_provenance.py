"""CPU verification of a stable facet mapping at the binary32 packing boundary.

The caller supplies immutable source identity and a mapping from independently
retained packed records. This does not certify bonds or scene admission.
"""
from fractions import Fraction as Q
import struct

from boundary import Triangle, Unresolved, cross, dot, sub


def _positive(bits):
    return Q(struct.unpack("<f", struct.pack("<I", bits))[0])


def exact_f32(value):
    """Round one rational to nearest-even binary32 without double-rounding."""
    value = Q(value)
    magnitude = abs(value)
    if magnitude > _positive(0x7f7fffff):
        raise Unresolved("coordinate exceeds finite binary32 reference domain")
    guess = struct.unpack("<I", struct.pack("<f", float(magnitude)))[0]
    # The binary64 shortcut only chooses the search neighborhood. Compare
    # distances in Q, including the half-ULP ties and the subnormal boundary.
    nearby = range(max(0, guess - 1), min(0x7f7fffff, guess + 1) + 1)
    bits = min(nearby, key=lambda n: (abs(_positive(n) - magnitude), n % 2))
    return _positive(bits) * (-1 if value < 0 else 1)


def _records(items):
    result = {}
    for value in items:
        if type(value) is not Triangle or type(value.primitive) is not int or value.primitive < 0:
            raise Unresolved("invalid facet identity")
        key = (value.owner, value.primitive)
        if key in result:
            raise Unresolved("duplicate facet identity")
        result[key] = value
    return result


def _normal(vertices):
    a, b, c = vertices
    return cross(sub(b, a), sub(c, a))


def verify_facets(source, retained):
    """Return exact-preserved facet keys after checking complete mapped capture.

    Retained records use the authenticated source owner/primitive key, not
    their array index. Cyclic vertex rotations preserve winding. A known
    quantized facet that moved is not an exact authored-face witness.
    """
    source, retained = _records(source), _records(retained)
    if not source or source.keys() != retained.keys():
        raise Unresolved("source/packed facet keys do not match")
    by_packed_vertex = {}
    unchanged = set()
    for key, a in source.items():
        b = retained[key]
        if (a.material, a.bonded_support) != (b.material, b.bonded_support):
            raise Unresolved("facet material or support identity changed")
        expected = tuple(tuple(map(exact_f32, p)) for p in a.vertices)
        if dot(_normal(a.vertices), _normal(expected)) <= 0:
            raise Unresolved("packing collapses or reverses facet")
        for raw, packed in zip(a.vertices, expected):
            if by_packed_vertex.setdefault(packed, raw) != raw:
                raise Unresolved("packing aliases distinct authored vertices")
        if not any(expected == b.vertices[i:] + b.vertices[:i] for i in range(3)):
            raise Unresolved("packed vertices or winding mismatch")
        if expected == a.vertices:
            unchanged.add(key)
    return frozenset(unchanged)
