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

    def test_controlled_rough_closure_can_null_and_cannot_create_energy(self):
        from run_native_owned_grid import controlled_rough_draw
        survived = nulls = 0
        for state in range(512):
            next_state, direction, weight = controlled_rough_draw(
                (.8,0.,-.6),(0.,0.,1.),state,1.54,.53**2)
            self.assertEqual(next_state,
                ((state*747796405+2891336453)*747796405+2891336453)&0xffffffff)
            if direction is None:
                self.assertEqual(weight,(0.,0.,0.))
                nulls += 1
            else:
                self.assertAlmostEqual(sum(x*x for x in direction),1.)
                self.assertGreater(direction[2],0.)
                self.assertTrue(all(0. <= w <= 1. for w in weight))
                survived += 1
        self.assertGreater(nulls,0)
        self.assertGreater(survived,0)
