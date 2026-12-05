"""Run: python3 optical_receiver_mis_tests.py."""
from dataclasses import replace
from math import sqrt
import unittest

from optical_receiver_mis import Fixture,cone_grid,one_sample_mis


def fixture():
    return Fixture(2.,.7,-8.,(.35,-.2,0),1.,1.61,.07,4.,(.52,-.30),.35)


class ReceiverTests(unittest.TestCase):
    def test_mask_is_not_part_of_the_source_pdf_or_earlier_energy(self):
        f=fixture()
        cleared=replace(f,aperture_radius=1000.)
        stopped=replace(f,aperture_radius=0.)
        missed=replace(f,aperture_xy=(500.,500.))
        results=[one_sample_mis(g,4096,316,.5) for g in (f,cleared,stopped,missed)]
        hit,clear,stop,miss=results
        def common(p):
            return p.intercepted,p.reflected,p.absorbed,p.internal,p.escaped
        self.assertTrue(all(common(p)==common(hit) for p in results))
        self.assertGreater(hit.received,0.)
        self.assertGreater(hit.blocked,0.)
        self.assertEqual(clear.blocked,0.)
        self.assertEqual((stop.received,miss.received),(0.,0.))
        self.assertAlmostEqual(hit.received+hit.blocked,clear.received,places=14)
        self.assertAlmostEqual(stop.blocked,clear.received,places=14)
        for q in results:
            self.assertAlmostEqual(sum((q.reflected,q.absorbed,q.internal,q.blocked,q.received,q.escaped)),q.intercepted,places=14)

    def test_mixture_preserves_target_power_and_reduces_small_sphere_variance(self):
        f=fixture()
        oracle=cone_grid(f,4,48).received
        values=[]
        for probability in (0.,.5,1.):
            values.append([one_sample_mis(f,4096,140+13*i,probability).received for i in range(12)])
        rms=lambda seq:sqrt(sum((x-oracle)**2 for x in seq)/len(seq))
        mean=lambda seq:sum(seq)/len(seq)
        for v,tol in zip(values,(1.4e-4,3e-5,3e-5)):
            self.assertLess(abs(mean(v)-oracle),tol)
        self.assertLess(rms(values[1]),rms(values[0])*.5)
        self.assertLess(rms(values[2]),rms(values[0])*.5)
        print(f"receiver reference={oracle:.9f}; means={[round(mean(x),9) for x in values]}; "
              f"RMS={[round(rms(x),9) for x in values]}")

    def test_refuse_invalid_aperture_pose_and_probability(self):
        f=fixture()
        for unsafe in (dict(aperture_radius=-1.),dict(z_receiver=.99),dict(z_source=-.5)):
            with self.assertRaises(ValueError):
                replace(f,**unsafe)
        with self.assertRaises(ValueError):
            one_sample_mis(f,2048,16,1.01)


if __name__=="__main__":
    unittest.main()
