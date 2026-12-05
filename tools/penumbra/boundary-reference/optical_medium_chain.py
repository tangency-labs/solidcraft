"""Strict host bridge between certified ownership and homogeneous attenuation.

Caller binds inputs to one immutable trace submission and exact occupied ray
intervals. This module packs a qualification fixture; it does not authorize
ordinary renderer admission, infer signed travel, or read private CAD files.
"""
import math
import struct

PENDING = struct.Struct("<16I")
CLAIM = struct.Struct("<4I")
LEG = struct.Struct("<16I")
RECEIPT = struct.Struct("<12I")
MAX_ROWS = 1024


def chain(pending, expected, actual, distances, sigma):
    n, tail = divmod(len(pending), PENDING.size)
    if (tail or not 1 <= n <= MAX_ROWS or len(expected) != n * CLAIM.size
            or expected != actual or len(distances) != n):
        raise ValueError("unmatched or unbounded optical chain")
    if len(sigma) != 3 or not all(math.isfinite(x) and 0 <= x <= 80 for x in sigma):
        raise ValueError("invalid extinction")
    coeff = struct.unpack("<3I", struct.pack("<3f", *sigma))
    seen = set()
    prepared, receipts = bytearray(), bytearray()
    for words, hit, distance in zip(PENDING.iter_unpack(pending), CLAIM.iter_unpack(actual),
                                  distances, strict=True):
        key = words[:4]
        if not all(key) or key in seen:
            raise ValueError("duplicate or invalid pending ray identity")
        seen.add(key)
        distance_key, travel = distance
        if tuple(distance_key) != key:
            raise ValueError("signed distance is for a different ray")
        glass, previous, inward, medium, exit_owner, exit_face, opaque, opaque_face = words[4:12]
        mode, next_medium, owner, facet = hit
        if hit == (0, 0, 0, 0):
            if travel is not None:
                raise ValueError("refused route cannot consume distance")
            continue
        if (inward != 1 or not glass or glass != medium or glass != exit_owner
                or not opaque or opaque == glass
                or len({previous, exit_face, opaque_face, 0}) != 4):
            raise ValueError("invalid retained owner or facets")
        selected = ((1, glass, opaque, opaque_face) if mode == 1
                    else (2, 0, glass, exit_face) if mode == 2 else None)
        if hit != selected:
            raise ValueError("claim changes the retained medium or facet")
        if travel is None:
            continue  # certified distance could not be represented; no reply
        if (len(travel) != 3 or any(type(word) is not int for word in travel)
                or not 0 < travel[0] <= travel[2] <= travel[1] < 0x7f800000):
            raise ValueError("invalid signed-forward distance enclosure")
        face = (glass, previous, owner, facet)
        prepared.extend(LEG.pack(*key, *face, *travel, mode, *coeff, medium))
        receipts.extend(RECEIPT.pack(*key, *face, travel[2], mode, glass, next_medium))
    return bytes(prepared), bytes(receipts)
