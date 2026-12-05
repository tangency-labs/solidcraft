"""Host vectors for the isolated WGSL gate; CPU specification only."""
from dataclasses import dataclass, replace
from fractions import Fraction
import struct
import unittest


@dataclass(frozen=True)
class Pending:
    key: tuple = (1, 7, 11, 99)
    source: tuple = (3, 10, 1, 3)
    targets: tuple = (3, 12, 4, 20)
    intervals: tuple = (200, 201, 400, 401)


@dataclass(frozen=True)
class Receipt:
    key: tuple = Pending.key
    source: tuple = Pending.source
    event: tuple = (1, 4, 20, 1)


def outward_ticks(lower, upper, ticks_per_parameter):
    """Host translation of exact brackets. Never narrow values by rounding."""
    if type(ticks_per_parameter) is not int or ticks_per_parameter <= 0:
        raise ValueError("invalid tick scale")
    lo, hi = Fraction(lower)*ticks_per_parameter, Fraction(upper)*ticks_per_parameter
    low = lo.numerator // lo.denominator
    high = -((-hi.numerator) // hi.denominator)
    if lo > hi or not (0 < low <= high < 2**32):
        raise ValueError("exact bracket exceeds positive tick space")
    return low, high


def expected_claim(p, r):
    empty = (0, 0, 0, 0)
    owner, previous, side, medium = p.source
    glass, exit_facet, opaque, entry_facet = p.targets
    if not all(p.key) or p.key != r.key or r.source != p.source:
        return empty
    if not (glass == owner == medium and opaque and owner and opaque != owner and side == 1
            and all((previous, exit_facet, entry_facet))
            and len({previous, exit_facet, entry_facet}) == 3):
        return empty
    olo, ohi, glo, ghi = p.intervals
    if not (0 < olo <= ohi and 0 < glo <= ghi):
        return empty
    if ohi < glo and r.event == (1, opaque, entry_facet, 1):
        return (1, medium, opaque, entry_facet)
    if ghi < olo and r.event == (2, glass, exit_facet, 2):
        return (2, 0, glass, exit_facet)
    return empty


def vectors():
    p, r = Pending(), Receipt()
    glass_first = replace(p, intervals=(400, 401, 200, 201))
    yield p, r, (1, 3, 4, 20)
    yield glass_first, replace(r, event=(2, 3, 12, 2)), (2, 0, 3, 12)
    yield glass_first, r, (0, 0, 0, 0)
    for intervals in ((1, 5, 5, 6), (0, 1, 2, 3), (2, 1, 4, 5), (1, 7, 5, 6)):
        yield replace(p, intervals=intervals), r, (0, 0, 0, 0)
    for k in range(4):
        key = tuple(v + int(i == k) for i, v in enumerate(r.key))
        source = tuple(v + int(i == k) for i, v in enumerate(r.source))
        event = tuple(v + int(i == k) for i, v in enumerate(r.event))
        yield p, replace(r, key=key), (0, 0, 0, 0)
        yield p, replace(r, source=source), (0, 0, 0, 0)
        yield p, replace(r, event=event), (0, 0, 0, 0)
    for source in ((4,10,1,3),(3,10,0,3),(3,0,1,3),(3,10,1,0)):
        yield replace(p, source=source), replace(r, source=source), (0, 0, 0, 0)
    for targets in ((3,10,4,20),(3,12,3,20),(3,12,4,12)):
        yield replace(p, targets=targets), r, (0, 0, 0, 0)


def fixture_buffers():
    """Bytes for the three standalone bindings (pending, receipts, expected)."""
    items = tuple(vectors())
    return (
        b"".join(struct.pack("<16I", *p.key, *p.source, *p.targets, *p.intervals)
                 for p, _, _ in items),
        b"".join(struct.pack("<12I", *r.key, *r.source, *r.event)
                 for _, r, _ in items),
        b"".join(struct.pack("<4I", *expected) for _, _, expected in items),
    )


class TransverseGateTests(unittest.TestCase):
    def test_explicit_positive_and_fail_closed_host_vectors(self):
        for i, (p, r, want) in enumerate(vectors()):
            with self.subTest(case=i):
                self.assertEqual(expected_claim(p, r), want)

    def test_outward_tick_conversion_never_invents_narrow_order(self):
        scale = 2**20
        near = outward_ticks(4-Fraction(1,2**70), 4-Fraction(1,2**70), scale)
        exit_ = outward_ticks(4,4,scale)
        self.assertEqual(near, (4*scale-1,4*scale))
        self.assertEqual(expected_claim(replace(Pending(), intervals=near+exit_),Receipt()),
                         (0,0,0,0))
        near = outward_ticks(4-Fraction(1,2**18),4-Fraction(1,2**18),scale)
        self.assertEqual(expected_claim(replace(Pending(), intervals=near+exit_),Receipt()),
                         (1,3,4,20))
        for lo,hi in ((0,1),(2,1),(4095,4096)):
            with self.assertRaises(ValueError):
                outward_ticks(lo,hi,scale)

    def test_buffer_shape_matches_storage_vec4_layout(self):
        pending, receipts, claims = fixture_buffers()
        self.assertEqual((len(pending)//64, len(receipts)//48, len(claims)//16), (26,)*3)
