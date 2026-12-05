import unittest

from optical_band_ownership import Window
from optical_chromatic_geometry import cauchy_table,render


class ChromaticGeometryTests(unittest.TestCase):
    def window(self):
        return Window(7680,4320,1536,256,19,3)

    def test_cauchy_anchor_and_ordered_focal_distances(self):
        nd,v=1.52,25
        indices=cauchy_table(nd,v)
        self.assertAlmostEqual(indices[1],nd,places=14)
        self.assertAlmostEqual(indices[2]-indices[0],(nd-1)/v,places=14)
        f=render(self.window(),82,indices,height=1e-4)
        analytic=tuple(n/(2*(n-1)) for n in indices)
        self.assertTrue(f.focus_measured[0]>f.focus_measured[1]>f.focus_measured[2])
        for expected,got in zip(analytic,f.focus_measured):
            self.assertAlmostEqual(got,expected,places=7)

    def test_wrong_band_makes_detector_metric_fail_even_if_total_is_preserved(self):
        indices=cauchy_table(1.52,20)
        p=1.52/(2*(1.52-1))
        correct=render(self.window(),82,indices,plane_z=p,aperture_radius=.0002)
        swapped=render(self.window(),82,indices,plane_z=p,aperture_radius=.0002,diagnostic_swap=True)
        self.assertEqual(swapped.received,correct.received[::-1])
        self.assertEqual(swapped.focus_measured,correct.focus_measured[::-1])
        self.assertAlmostEqual(sum(swapped.received),sum(correct.received))
        self.assertGreater(abs(swapped.received[0]-correct.received[0]),.02)
        self.assertGreater(swapped.focus_measured[2],swapped.focus_measured[0])
        print(f"categorical detector powers {correct.received}; swapped {swapped.received}")

    def test_perturbing_blue_ior_changes_only_blue_geometry(self):
        indices=cauchy_table(1.52,20)
        changed=indices[:2]+(indices[2]+.025,)
        a=render(self.window(),82,indices)
        b=render(self.window(),82,changed)
        self.assertEqual(a.focus_measured[:2],b.focus_measured[:2])
        self.assertEqual(a.received[:2],b.received[:2])
        self.assertNotEqual(a.focus_measured[2],b.focus_measured[2])

    def test_retile_keeps_same_geometry_band_and_detector_power(self):
        full=self.window()
        left=Window(full.film_width,full.film_height,full.x,full.y,7,3)
        right=Window(full.film_width,full.film_height,full.x+7,full.y,12,3)
        table=cauchy_table(1.52,20)
        options=dict(plane_z=1.52/(2*(1.52-1)),aperture_radius=.0002)
        a,b,c=(render(x,82,table,**options) for x in (full,left,right))
        for field in ("received","rejected","focus_measured"):
            for whole,partial_l,partial_r in zip(*(getattr(x,field) for x in (a,b,c))):
                self.assertAlmostEqual(whole,(7*partial_l+12*partial_r)/19,places=13)
        for whole,partial_l,partial_r in zip(*(x.beam_rms for x in (a,b,c))):
            self.assertAlmostEqual(whole**2,(7*partial_l**2+12*partial_r**2)/19,places=13)

    def test_invalid_synthetic_controls_refuse(self):
        for args in ((1.52,0),(.9,35),(1.6,float("nan"))):
            with self.assertRaises(ValueError):
                cauchy_table(*args)


if __name__=="__main__":
    unittest.main()
