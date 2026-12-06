"""Exact packed-input controls for a split-origin rectangular light hit.

This arithmetic reference does not exercise a GPU. The separate renderer
smoke exercises the WGSL shader on native and software Vulkan.
"""

from fractions import Fraction
from struct import pack, unpack
from unittest import TestCase, main


def f32(value):
    return unpack("<f", pack("<f", value))[0]


def f32_exact(value):
    return Fraction(f32(value))


class SplitAnalyticRectTests(TestCase):
    # Centre at z=4096, normal +Z, orthogonal 1 mm half-axes. Ray is -Z,
    # so the aperture coordinate is independent of ray travel. All input
    # numbers are interpreted as their exact packed F32 values.
    centre = Fraction(4096)
    high_z = f32_exact(4096.00048828125)
    blocker = f32_exact(0.0006)

    def test_outside_aperture_and_before_blocker_are_independent(self):
        for label, x, low_x, low_z, expect_aperture, expect_visible in (
            ("behind blocker", 4096, 0.0001, 0.0002, True, False),
            ("outside edge", 4097, 0.0001, -0.0002, False, False),
            ("inside edge", 4097, -0.0001, -0.0002, True, True),
            ("in front of blocker", 4096, 0.0001, -0.0002, True, True),
        ):
            with self.subTest(label=label):
                travel = self.high_z - self.centre + f32_exact(low_z)
                u = f32_exact(x) - self.centre + f32_exact(low_x)
                aperture = abs(u) <= 1
                self.assertEqual(aperture, expect_aperture)
                self.assertEqual(aperture and travel < self.blocker, expect_visible)
                # For this axis-aligned witness legacy rounds to an aperture
                # hit and reports all four panels in front of the blocker.
                self.assertLess(self.high_z - self.centre, self.blocker)
                self.assertLessEqual(abs(f32_exact(x) - self.centre), 1)
                self.assertEqual(
                    f32(travel),
                    {0.0002: 0.0006882812594994903, -0.0002: 0.00028828124050050974}[low_z],
                )

    def test_zero_low_preserves_parametric_legacy_distance(self):
        self.assertEqual(self.high_z - self.centre, Fraction(1, 2048))
        self.assertEqual(f32_exact(4097) - self.centre, 1)


if __name__ == "__main__":
    main()
