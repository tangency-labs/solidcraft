"""Independent complex Fresnel and single-scatter GGX for the curved support."""

import cmath
from math import cos, pi, sin, sqrt
from random import Random
import unittest


def dot(x, y):
    return sum(a * b for a, b in zip(x, y))


def normalize(x):
    length = sqrt(dot(x, x))
    return tuple(c / length for c in x)


def fresnel(cos_i, incident_index, absolute_n, absolute_k):
    m = complex(absolute_n, absolute_k) / incident_index
    cos_t = cmath.sqrt(1 - (1 - cos_i * cos_i) / (m * m))
    s = (cos_i - m * cos_t) / (cos_i + m * cos_t)
    p = (m * cos_i - cos_t) / (m * cos_i + cos_t)
    return (abs(s)**2 + abs(p)**2) / 2


def g1(c, alpha):
    return 2 * c / (c + sqrt(alpha**2 + (1 - alpha**2) * c**2))


def direct(v, l, alpha, indices):
    """Reference BRDF times cosine and reflected visible-normal solid angle PDF."""
    if v[2] <= 0 or l[2] <= 0:
        return 0.0, 0.0
    h = normalize(tuple(a + b for a, b in zip(v, l)))
    vh = dot(v, h)
    d = alpha**2 / (pi * (1 + (alpha**2 - 1) * h[2]**2)**2)
    visible_normal_pdf = d * g1(v[2], alpha) * vh / v[2]
    pdf = visible_normal_pdf / (4 * vh)
    fc = fresnel(vh, *indices) * d * g1(v[2], alpha) * g1(l[2], alpha) / (4 * v[2])
    return fc, pdf


def draw(v, alpha, uv):
    """Spherical-cap GGX visible normal sampler in local coordinates."""
    stretched = normalize((alpha * v[0], alpha * v[1], v[2]))
    z = 1 - uv[0] * (1 + stretched[2])
    r = sqrt(max(0, 1 - z*z))
    phi = 2*pi*uv[1]
    h = normalize((alpha*(r*cos(phi)+stretched[0]),
                   alpha*(r*sin(phi)+stretched[1]), z+stretched[2]))
    vh = dot(v, h)
    return tuple(2*vh*nh-x for nh, x in zip(h, v)), vh


class CurvedConductorReference(unittest.TestCase):
    # Synthetic test constants, not an assignment or a measurement.
    indices = ((1.0, 2.4, 3.2), (1.54, 2.4, 3.2))
    alpha = .53**2

    def test_medium_changes_reference_without_affecting_grazing_limit(self):
        for ni, n, k in self.indices:
            self.assertAlmostEqual(fresnel(1.0, ni, n, k),
                                   ((n-ni)**2 + k*k) / ((n+ni)**2 + k*k))
            self.assertAlmostEqual(fresnel(0.0, ni, n, k), 1.0)
        self.assertNotAlmostEqual(*(fresnel(1, *i) for i in self.indices), places=3)

    def test_sample_weight_agrees_with_direct_and_reciprocity(self):
        rng = Random(5413)
        seen = {"accepted": 0, "below_horizon": 0}
        for indices in self.indices:
            for c in (.05, .25, .6, 1):
                v = (sqrt(1-c*c), 0, c)
                for _ in range(512):
                    l, vh = draw(v, self.alpha, (rng.random(), rng.random()))
                    fc, p = direct(v, l, self.alpha, indices)
                    if l[2] <= 0:
                        seen["below_horizon"] += 1
                        self.assertEqual((fc,p), (0,0))
                        continue
                    seen["accepted"] += 1
                    target = fresnel(vh, *indices) * g1(l[2], self.alpha)
                    self.assertAlmostEqual(fc / p, target, places=12)
                    self.assertLessEqual(target, 1)
                    reverse_fc, _ = direct(l, v, self.alpha, indices)
                    self.assertAlmostEqual(fc*l[2]**-1, reverse_fc*v[2]**-1, places=12)
        self.assertGreater(min(seen.values()), 0)

    def test_hemispherical_energy_matches_unconditional_sample_average(self):
        n_mu, n_phi = 96, 180
        area = 2*pi/(n_mu*n_phi)
        for indices in self.indices:
            for c in (.25, .8):
                v = (sqrt(1-c*c), 0, c)
                integrated = 0.0
                for i in range(n_mu):
                    nl = (i+.5)/n_mu
                    r = sqrt(1-nl*nl)
                    for j in range(n_phi):
                        phi = 2*pi*(j+.5)/n_phi
                        integrated += area*direct(v, (r*cos(phi),r*sin(phi),nl),
                                                   self.alpha, indices)[0]
                rng = Random(61803)
                total, sample_count = 0.0, 32768
                for _ in range(sample_count):
                    l, vh = draw(v, self.alpha, (rng.random(), rng.random()))
                    if l[2] > 0:
                        total += fresnel(vh, *indices)*g1(l[2], self.alpha)
                self.assertLessEqual(integrated, 1.0)
                self.assertAlmostEqual(integrated, total/sample_count, delta=.01)
