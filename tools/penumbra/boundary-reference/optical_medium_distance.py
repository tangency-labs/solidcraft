"""Convert exact certified world ray travel into a physical binary32 enclosure."""
from fractions import Fraction as Q
from math import isqrt
import struct

from boundary import Unresolved, dot
from optical_facet_provenance import exact_f32


def _positive_bits(value):
    return struct.unpack("<I", struct.pack("<f", float(value)))[0]


def distance_words(ray, travel_lo, travel_hi, *, max_span_words=2):
    """Use exact squared distance and integer-root brackets, then quantize outward.

    Ray coordinates are millimeters. The incident parameter-times-direction
    multiplies the world-space direction norm; it need not be unit length.
    Result order: lower bits, upper bits, uniquely rounded canonical bits.
    """
    t0, t1 = Q(travel_lo), Q(travel_hi)
    if not 0 < t0 <= t1:
        raise Unresolved("expected strictly forward signed travel")
    if type(max_span_words) is not int or not 1 <= max_span_words <= 16:
        raise ValueError("invalid distance precision policy")
    sq = dot(ray.direction, ray.direction)
    if sq <= 0:
        raise Unresolved("empty direction")
    # Fixed high precision allows definitive rounding in ordinary world scale.
    # A hostile range can exhaust certification, but cannot invent an enclosure.
    grid = 2**200
    squared = sq*grid**2
    lower_root = isqrt(squared.numerator // squared.denominator)
    upper_root = lower_root + (lower_root**2 != squared)
    lower, upper = Q(lower_root, grid)*t0, Q(upper_root, grid)*t1
    rounded_lo, rounded_hi = exact_f32(lower), exact_f32(upper)
    if rounded_lo != rounded_hi or rounded_lo <= 0:
        raise Unresolved("distance cannot be rounded uniquely")
    center = _positive_bits(rounded_lo)
    lo = center - (rounded_lo > lower)
    hi = center + (rounded_hi < upper)
    if lo == 0 or hi >= 0x7f800000 or hi-lo > max_span_words:
        raise Unresolved("distance enclosure exceeds shader precision policy")
    return lo, hi, center
