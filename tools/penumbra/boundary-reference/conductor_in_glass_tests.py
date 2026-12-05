"""Run directly: python3 conductor_in_glass_tests.py."""
import math
import random
import unittest

from conductor_in_glass import interface, segment


def independent(n0, n, k, cosine):
    # Instead of complex square roots or admittance amplitudes, derive the
    # real/imaginary normal components via a real quadratic and compare
    # reflected powers using standard angular Fresnel expressions.
    s2 = 1 - cosine*cosine
    u = n*n-k*k-n0*n0*s2
    v = 2*n*k
    h = math.hypot(u, v)
    if u >= 0:
        a = math.sqrt((h+u)/2)
        b = v/(2*a)
    else:
        b = math.sqrt((h-u)/2)
        a = v/(2*b)
    rs = ((n0*cosine-a)**2+b*b)/((n0*cosine+a)**2+b*b)
    x, y = (n*n-k*k)*cosine, 2*n*k*cosine
    rp = ((x-n0*a)**2+(y-n0*b)**2)/((x+n0*a)**2+(y+n0*b)**2)
    return rs, rp


class ConductorTests(unittest.TestCase):
    def test_normal_analytic_and_ambient(self):
        for ni in (1.0, 1.33, 1.5, 1.7, 2.4):
            expected = ((ni-0.8)**2+5**2)/((ni+0.8)**2+5**2)
            result = interface(ni, .8, 5, 1)
            self.assertAlmostEqual(result.s.reflected, expected, places=14)
            self.assertAlmostEqual(result.p.reflected, expected, places=14)

    def test_same_air_f0_does_not_determine_glass_response(self):
        # Both artificial conductors have R_air=1/2 by construction.
        n1, k1 = 1.0, 2.0
        n2, k2 = 2.0, math.sqrt(7)
        self.assertAlmostEqual(interface(1,n1,k1,1).reflected, .5)
        self.assertAlmostEqual(interface(1,n2,k2,1).reflected, .5)
        self.assertGreater(abs(interface(1.5,n1,k1,1).reflected
                               - interface(1.5,n2,k2,1).reflected), .035)

    def test_independent_angular_oracle_and_conservation(self):
        rng = random.Random(938421)
        for _ in range(3072):
            ni = rng.uniform(1, 3.5)
            n = 10 ** rng.uniform(-5, 2)
            k = 10 ** rng.uniform(-5, 2)
            cos = rng.choice((rng.random(), 10 ** rng.uniform(-10, -1), 1.0, 0.0))
            result = interface(ni,n,k,cos)
            rs, rp = independent(ni,n,k, cos)
            self.assertAlmostEqual(result.s.reflected, rs, places=12)
            self.assertAlmostEqual(result.p.reflected, rp, places=12)
            for polarization in (result.s, result.p):
                self.assertAlmostEqual(polarization.reflected+polarization.absorbed_in_metal, 1.0, places=14)

    def test_grazing_and_beer_energy(self):
        g = interface(1.5, .38, 4.1, 0)
        self.assertEqual((g.reflected,g.absorbed_in_metal),(1,0))
        p = interface(1.5, .38, 4.1, .41)
        for sigma, d in ((0, 9.2),(.031,9.2),(1e-9,1e-9),(100,100)):
            s = segment(p,sigma,d)
            self.assertAlmostEqual(s.reflected_in_same_medium+s.absorbed_in_metal+s.absorbed_in_dielectric,1)
            self.assertAlmostEqual(s.reflected_in_same_medium,p.reflected*math.exp(-sigma*d))
            if sigma and d:
                self.assertGreater(s.absorbed_in_dielectric,0)

    def test_fail_closed_missing_optics_and_backwards_event(self):
        for args in ((1.5,.8,0,.7), (1.5,.8,float('nan'),.7), (.75,.8,2,.7),
                     (1.5,0,2,.7), (1.5,.8,2,-1e-12), (1.5,.8,2,1.00001),
                     (1.5,.8,2,float('inf'))):
            with self.assertRaises(ValueError):
                interface(*args)
        with self.assertRaises(ValueError):
            segment(interface(1.5,.8,2,.7), .02, -1)

if __name__ == "__main__":
    unittest.main()
