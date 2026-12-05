from fractions import Fraction as Q
import unittest

from boundary import Ray, Triangle, Unresolved
from transport_history import Step, replay


def plane(x, slot, owner, *, material="dielectric", exit=False):
    a, b, c = ((x, 0, 0), (x, 0, 2), (x, 2, 0))
    return Triangle(slot, owner, material, (a, c, b) if exit else (a, b, c))


class HistoryTests(unittest.TestCase):
    def setUp(self):
        tiny = Q(1, 2**40)
        self.ray = Ray((-5, Q(1,4), Q(1,4)), (1,0,0))
        self.entry = plane(0, 1, 9)
        self.exit = plane(tiny, 2, 9, exit=True)
        self.receiver = plane(tiny*2, 3, 10, material="opaque")
        self.chain = [Step((1,), "transmit", (1,0,0)), Step((2,), "transmit", (1,0,0)), Step((3,))]
        self.inventory = self.entry, self.exit, self.receiver

    def test_exact_origins_keep_both_short_positive_segments(self):
        result = replay(self.ray, self.chain, reversed(self.inventory), "scene")
        self.assertIsNone(result.failure_step)
        self.assertEqual([e.kind for e in result.events], ["glass-entry","glass-exit","opaque-reflection"])
        self.assertEqual(result.events[1].hits[0].t, Q(1, 2**40))
        self.assertEqual(result.events[2].hits[0].t, Q(1, 2**40))

    def test_do_not_certify_an_earlier_positive_competitor(self):
        earlier = plane(-Q(1,2), 4, 17, material="opaque")
        result = replay(self.ray, self.chain, (*self.inventory, earlier), "scene")
        self.assertEqual(result.failure_step, 0)
        self.assertIn("not the first", result.reason)

    def test_zero_on_other_owner_is_not_consumed_with_source(self):
        other = plane(0, 7, 17, material="opaque", exit=True)
        result = replay(self.ray, self.chain, (*self.inventory, other), "scene")
        self.assertEqual(result.failure_step, 0)
        self.assertIn("coincident owners", result.reason)

    def test_reflection_cannot_use_an_inward_glass_direction(self):
        result = replay(self.ray, [Step((1,), "reflect", (1,0,0)), Step((3,))], self.inventory, "scene")
        self.assertEqual(result.failure_step, 0)
        self.assertIn("certified boundary side", result.reason)

    def test_duplicate_identity_is_not_an_inventory(self):
        with self.assertRaises(Unresolved):
            replay(self.ray, self.chain, (*self.inventory, self.entry), "scene")


if __name__=="__main__":
    unittest.main()
