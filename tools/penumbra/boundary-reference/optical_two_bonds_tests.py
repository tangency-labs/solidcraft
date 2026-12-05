"""Run: python3 optical_two_bonds_tests.py"""
from dataclasses import replace
from math import exp
from conductor_in_glass_tests import independent
import unittest

from optical_two_bonds import Bond,Event,Glass,Metal,trace


def fixture():
    glass=Glass(44,((550,1.52,.04),(650,1.48,.02)))
    a=Bond(9,44,5,240,600,((550,Metal(.42,3.8)),(650,Metal(.53,4.6))))
    b=Bond(72,44,6,340,700,((550,Metal(1.35,1.8)),(650,Metal(.94,2.4))))
    near=Event(17,9,240,600,True,True,1.,2.)
    far=Event(17,72,340,700,True,True,1.,8.)
    return glass,a,b,near,far


def normal(ior,n,k):
    return ((n-ior)**2+k*k)/((n+ior)**2+k*k)


class MultiBondTests(unittest.TestCase):
    def test_exact_f64_normal_oracle_with_two_materials_and_bands(self):
        glass,a,b,near,far=fixture()
        for band,ni,sigma in glass.bands:
            a_opt,b_opt=dict(a.bands)[band],dict(b.bands)[band]
            r1,r2=(normal(ni,m.n,m.k) for m in (a_opt,b_opt))
            steps=trace(17,glass,band,(b,a),(near,far))
            first=exp(-2*sigma)*r1
            final=exp(-10*sigma)*r1*r2
            self.assertAlmostEqual(steps[0].reflected,first,places=14)
            self.assertAlmostEqual(steps[-1].reflected,final,places=14)
            self.assertEqual([x.medium for x in steps],[44,44])
            self.assertEqual([x.interface for x in steps],[9,72])
            self.assertAlmostEqual(steps[-1].absorbed_glass,first*(1-exp(-8*sigma)),places=14)
            # A global slot and a duplicated chord would both yield visibly
            # wrong power despite possibly passing single-interface fixtures.
            self.assertGreater(abs(final-exp(-10*sigma)*r1*r1),.01)
            self.assertGreater(abs(final-exp(-20*sigma)*r1*r2),.01)

    def test_oblique_per_interface_energy_ledger(self):
        glass,a,b,near,far=fixture()
        for cosine in (.25,.51,.89):
            steps=trace(17,glass,550,(a,b),(replace(near,cosine=cosine),replace(far,cosine=cosine)))
            remaining=steps[-1].reflected
            deposit=sum(x.absorbed_glass+x.absorbed_metal for x in steps)
            self.assertAlmostEqual(remaining+deposit,1.,places=14)
            self.assertGreater(steps[-1].absorbed_metal,0.)
            self.assertLess(remaining,steps[0].reflected)
            s1,p1=independent(1.52,.42,3.8,cosine)
            s2,p2=independent(1.52,1.35,1.8,cosine)
            beer=exp(-.04*10.)
            self.assertAlmostEqual(steps[-1].reflected_s,.5*beer*s1*s2,places=14)
            self.assertAlmostEqual(steps[-1].reflected_p,.5*beer*p1*p2,places=14)
            reset=beer*((s1+p1)/2)*((s2+p2)/2)
            self.assertGreater(abs(remaining-reset),1e-4)

    def test_fail_closed_not_role_order_lookup(self):
        glass,a,b,near,far=fixture()
        for mutation in (dict(revision=18),dict(carrier_face=600),dict(interface=9),
                         dict(leaving_glass=False),dict(chord_mm=0.),dict(cosine=0.)):
            with self.assertRaises(ValueError):
                trace(17,glass,550,(a,b),(near,replace(far,**mutation)))
        for invalid in ((near,near),(near,replace(far,cosine=.8))):
            with self.assertRaisesRegex(ValueError,"parallel-wall"):
                trace(17,glass,550,(a,b),invalid)
        for invalid in ((a,a),(a,replace(b,carrier_face=600)),(a,replace(b,bands=b.bands[1:]))):
            with self.assertRaises(ValueError):
                trace(17,glass,550,invalid,(near,far))


if __name__=="__main__":
    unittest.main()
