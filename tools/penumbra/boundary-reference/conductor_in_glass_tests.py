"""Run directly: python3 conductor_in_glass_tests.py."""
import math
import os
import struct
import subprocess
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

    @unittest.skipUnless(os.getenv("PEN_TEST_CONDUCTOR_PROBE"), "optional WGPU qualification")
    def test_wgsl_retained_float32_inputs_against_cpu(self):
        rep = struct.Struct("<8f")
        rng = random.Random(420216)
        valid = [(1.5, .42, 4.1, c, .02, l, 0, 0)
                 for c in (0, 1, .2, 1e-8) for l in (0, 1e-8, .03, 30, 1e5)]
        for _ in range(4096):
            valid.append((rng.uniform(1, 8), 10 ** rng.uniform(-4.99, 2.99),
                          10 ** rng.uniform(-4.99, 2.99),
                          rng.choice((rng.random(), 10 ** rng.uniform(-10, -1), 0, 1)),
                          10 ** rng.uniform(-6, 3), 10 ** rng.uniform(-6, 3), 0, 0))
        template = (1.5, .42, 4.1, .7, .02, 10.1, 0, 0)
        invalid = []
        for field in range(6):
            for bad in (-1, float("nan"), float("inf"), -float("inf")):
                row = list(template)
                row[field] = bad
                invalid.append(row)
        for field, bad in ((0,.99),(1,0),(2,0),(3,1.001),(4,1e7),(5,1e7)):
            row = list(template)
            row[field] = bad
            invalid.append(row)
        resident = b"".join(rep.pack(*row) for row in valid+invalid)
        proc = subprocess.run([os.environ["PEN_TEST_CONDUCTOR_PROBE"]], input=resident, capture_output=True, timeout=15)
        self.assertEqual(proc.returncode,0,proc.stderr.decode())
        actual = list(rep.iter_unpack(proc.stdout))
        self.assertEqual(len(actual),len(valid+invalid))
        maximum = 0.0
        closure = 0.0
        for row, got in zip(rep.iter_unpack(resident),actual[:len(valid)]):
            ni,n,k,c,sigma,d,*_ = row
            p = interface(ni,n,k,c)
            s = segment(p,sigma,d)
            expected = (p.s.reflected,p.s.absorbed_in_metal,p.p.reflected,p.p.absorbed_in_metal,
                        s.reflected_in_same_medium,s.absorbed_in_metal,s.absorbed_in_dielectric,1)
            self.assertEqual(got[-1],1,(row,got))
            maximum = max(maximum,*(abs(x-y) for x,y in zip(expected,got)))
            closure = max(closure,abs(sum(got[4:7])-1))
        self.assertLess(maximum,1e-5)
        self.assertLess(closure,1e-5)
        self.assertEqual(actual[len(valid):],[(0,)*8]*len(invalid))
        print(f"WGSL: {len(valid)} valid, {len(invalid)} refused, max power error {maximum:.9g}, max closure error {closure:.9g}")
        print(proc.stderr.decode().strip())

if __name__ == "__main__":
    unittest.main()
