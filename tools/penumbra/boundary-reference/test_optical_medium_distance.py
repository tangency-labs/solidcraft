from fractions import Fraction as Q
import math
import struct
import unittest

from boundary import Ray, Unresolved
from optical_medium_distance import distance_words


def value(word):
    return Q(struct.unpack("<f",struct.pack("<I",word))[0])


class MediumDistanceTests(unittest.TestCase):
    def test_distance_is_not_parameter_for_nonunit_ray(self):
        ray = Ray((1,2,3),(3,4,0))
        lo,hi,best = distance_words(ray,2,2)
        self.assertEqual(tuple(map(value,(lo,hi,best))), (10,10,10))
        self.assertAlmostEqual(math.exp(-float(value(best))*0.012), .8869204367)

    def test_irrational_distance_enclosure(self):
        lo,hi,c = distance_words(Ray((0,0,0),(1,1,1)),2,2)
        self.assertLessEqual(value(lo)**2,12)
        self.assertGreaterEqual(value(hi)**2,12)
        self.assertIn(c,(lo,hi))

    def test_bracket_that_changes_rounding_fail_closed(self):
        ray = Ray((0,0,0),(1,0,0))
        with self.assertRaisesRegex(Unresolved,"round uniformly|rounded uniquely"):
            distance_words(ray,1,1+Q(1,2**23))
        lo,hi,c = distance_words(ray,1,1+Q(1,2**60))
        self.assertLessEqual(value(lo),1)
        self.assertGreaterEqual(value(hi),1+Q(1,2**60))
        self.assertEqual(value(c),1)

    def test_signed_nonforward_and_outside_numeric_lane_refuse(self):
        for span in ((-1,2),(0,1),(2,1),(Q(1,2**151),Q(1,2**151)),(2**128,2**128)):
            with self.subTest(span=span), self.assertRaises(Unresolved):
                distance_words(Ray((0,0,0),(-1,0,0)),*span)

    def test_direction_reparameterization_and_sign_invariant(self):
        first = Ray((0,0,0),(3,-1,2))
        second = Ray((0,0,0),(-6,2,-4))
        self.assertEqual(distance_words(first,2,2),distance_words(second,1,1))


def medium_fixture_buffers():
    """Binding byte vectors and expected modes; RGB oracle is calculated below."""
    raw, claims, modes = [], [], []
    sigma = tuple(struct.unpack("<3I",struct.pack("<3f",.012,.009,.006)))
    travel = distance_words(Ray((0,0,0),(3,4,0)),2,2)
    for i, bad in enumerate((None,None,"distance","facet","medium","stale")):
        mode = 2 if i == 1 else 1
        key = (1,7,i+1,11)
        face = (3,10,3 if mode == 2 else 4,12)
        medium = 0 if mode == 2 else 3
        physical = (travel[2],mode,3,medium)
        raw.append(struct.pack("<16I",*key,*face,*travel,mode,*sigma,3))
        if bad == "distance":
            physical = (travel[2]+1,mode,3,medium)
        elif bad == "facet":
            face = (3,11,face[2],12)
        elif bad == "medium":
            physical = (travel[2],mode,8,medium)
        elif bad == "stale":
            key = (1,8,i+1,11)
        claims.append(struct.pack("<12I",*key,*face,*physical))
        modes.append(0 if bad else mode)
    gold = tuple(math.exp(-float(value(s))*float(value(travel[2]))) for s in sigma)
    return b"".join(raw),b"".join(claims),tuple(modes),gold


class MediumFixtureTests(unittest.TestCase):
    def test_buffers_encode_exact_distance_and_independent_rgb_oracle(self):
        raw, claims, modes, gold = medium_fixture_buffers()
        self.assertEqual((len(raw),len(claims),modes),(6*64,6*48,(1,2,0,0,0,0)))
        self.assertEqual(struct.unpack_from("<3I",raw,32),
                         (0x41200000,)*3)
        self.assertGreater(gold[2],gold[1])
        self.assertGreater(gold[1],gold[0])
        self.assertAlmostEqual(gold[0],.8869204367)
