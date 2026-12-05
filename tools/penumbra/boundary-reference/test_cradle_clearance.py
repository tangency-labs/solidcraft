import unittest
from cradle_clearance import pocket, section
from fractions import Fraction as Q


class CradleTests(unittest.TestCase):
    def setUp(self):
        self.bounds = ((0.,0.,0.),(10.,10.,10.))
        self.cross = [[(4.,4.,8.),(6.,4.,11.),(5.,6.,11.)]]

    def test_exact_slice_envelope_and_kept_winding(self):
        cap = list(section(self.cross,10.))
        self.assertIn((Q(16,3),Q(4),Q(10)),cap)
        positions, indices, data = pocket(self.cross,self.bounds)
        self.assertEqual(len(indices),92)
        self.assertEqual(tuple(map(min,zip(*positions))),(0.,0.,0.))
        self.assertEqual(tuple(map(max,zip(*positions))),(10.,10.,10.))
        self.assertGreater(data["removed_fraction"],0.)
        self.assertLess(data["removed_fraction"],.05)

    def test_refuses_boundary_spill_and_deep_cut(self):
        for faces in [[[(0.,4.,8.),(6.,4.,11.),(5.,6.,11.)]],
                      [[(4.,4.,0.01),(6.,4.,11.),(5.,6.,11.)]],
                      [[(4.,4.,10.5),(6.,4.,11.),(5.,6.,11.)]]]:
            with self.assertRaises(ValueError):
                pocket(faces,self.bounds)
