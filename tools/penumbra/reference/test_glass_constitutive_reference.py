import unittest

from glass_constitutive_reference import (
    BeerTable, HOLD, POLES, PUBLISHED, Sellmeier, TRAIN, calibrate,
    fit_sellmeier_fixed_poles,
)


class OpticalGlassModelTests(unittest.TestCase):
    def test_published_and_fitted_dispersion_predict_held_out_lines(self):
        self.assertFalse({x for x,_ in TRAIN} & {x for x,_ in HOLD})
        result = calibrate()
        self.assertLess(result["published_sellmeier_max_index_error"], 1e-5)
        self.assertLess(result["fixed_pole_fit_max_index_error"], 1.2e-5)
        self.assertLess(result["beer_10mm_holdout_max_fraction"], 5e-4)
        self.assertLess(result["published_ior"][0], result["published_ior"][1])
        self.assertLess(result["published_ior"][1], result["published_ior"][2])

    def test_generalizes_to_different_positive_oscillator_strengths(self):
        alternative = Sellmeier((.90,.32,.82),POLES,(360,1800))
        data = [(x,alternative.index(x)) for x in (360,430,480,590,700,1100,1800)]
        result = fit_sellmeier_fixed_poles(data,POLES)
        for w in (410,520,655,1050,1500):
            self.assertAlmostEqual(result.index(w), alternative.index(w), places=11)

    def test_bouguer_beer_fraction_multiplies_by_distance(self):
        beer = BeerTable.from_internal_transmission(((450,.7),(650,.9)),25)
        for w in (450,550,650):
            self.assertAlmostEqual(beer.internal_transmission(w,25),
                                   beer.internal_transmission(w,10)*beer.internal_transmission(w,15))
            self.assertEqual(beer.internal_transmission(w,0),1)

    def test_refuses_unphysical_and_underidentified_inputs(self):
        for w in (312,2500,float("nan")):
            with self.assertRaises(ValueError):
                PUBLISHED.index(w)
        with self.assertRaises(ValueError):
            Sellmeier((1.,),(0.5,),(500,1000))
        with self.assertRaises(ValueError):
            fit_sellmeier_fixed_poles(((450,1.5),(450,1.5),(600,1.49)),POLES)
        with self.assertRaises(ValueError):
            BeerTable((420,650),(-.1,0))
        with self.assertRaises(ValueError):
            BeerTable.from_internal_transmission(((420,1.01),(650,1)),25)


if __name__ == "__main__":
    unittest.main()
