import math
import unittest

from run_native_owned_grid import fresnel_exit


class InsideGlassDirectionTests(unittest.TestCase):
    def test_total_internal_reflection_never_leaves_the_medium(self):
        for state in range(32):
            _,v,medium,gain=fresnel_exit((math.sqrt(.75),0.,.5),(0.,0.,1.),state)
            self.assertEqual((medium,gain),(1.,1.))
            self.assertAlmostEqual(v[2],-.5)
            self.assertAlmostEqual(sum(x*x for x in v),1.)

    def test_normal_incidence_preserves_the_two_branches_and_energy(self):
        cases={}
        for rng in range(512):
            _,v,medium,gain=fresnel_exit((0.,0.,1.),(0.,0.,1.),rng)
            cases[medium]=(v[2],gain)
        self.assertEqual(cases[1.],(-1.,1.))
        self.assertEqual(cases[0.][0],1.)
        self.assertAlmostEqual(cases[0.][1],1.52**2,places=6)

    def test_authored_ior_changes_the_critical_angle(self):
        transverse=.653
        incoming=(transverse,0.,math.sqrt(1.-transverse**2))
        baseline=[fresnel_exit(incoming,(0.,0.,1.),n,1.52)[2] for n in range(512)]
        authored=[fresnel_exit(incoming,(0.,0.,1.),n,1.54)[2] for n in range(512)]
        self.assertIn(0.,baseline)
        self.assertEqual(set(authored),{1.})
