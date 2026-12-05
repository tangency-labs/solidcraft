"""Run: python3 optical_curved_path_occlusion_tests.py."""
from math import exp
import unittest

from optical_curved_path_occlusion import Box,construct,intersection_distance,visible
from optical_finite_curved import add,scale,through
from optical_receiver_mis import Fixture,_cone,_cone_direction,cone_grid


class CurvedVisibilityTests(unittest.TestCase):
    def centered(self):
        return construct((0,0,-6),(0,0,1),(0.,0.,0.),1.,1.52,.11,4.)

    def test_correct_power_at_first_blocked_stage_and_order(self):
        p=self.centered()
        before=Box((-.2,-.2,-4.),(.2,.2,-3.))
        inside=Box((-.2,-.2,-.25),(.2,.2,.1))
        after=Box((-.2,-.2,2.),(.2,.2,2.2))
        front,body,back,clear=[visible(p,x) for x in ((before,),(inside,),(after,),())]
        self.assertEqual((front.stop_stage,body.stop_stage,back.stop_stage,clear.stop_stage),(0,1,2,None))
        self.assertEqual(visible(p,(after,inside,before)),front)
        self.assertEqual(visible(p,(after,inside)),body)
        self.assertEqual(front.blocker,1.)
        self.assertEqual(front.reflection,0.)
        remaining=(1-p.reflect)*exp(-.11*.75)
        self.assertAlmostEqual(body.blocker,remaining,places=14)
        self.assertAlmostEqual(body.glass_heat,1-p.reflect-remaining,places=14)
        self.assertEqual(body.internal,0.)
        self.assertEqual(back.blocker,clear.detector)
        self.assertEqual(back.reflection,clear.reflection)
        self.assertEqual(back.glass_heat,clear.glass_heat)
        self.assertEqual(back.internal,clear.internal)
        for q in (front,body,back,clear):
            self.assertAlmostEqual(q.accounted,1.,places=14)

    def test_refracted_path_and_straight_chord_disagree_both_ways(self):
        p=construct((.6,0,-6),(0,0,1),(0.,0.,0.),1.,1.52,.11,4.)
        mid=scale(add(p.enter,p.exit),.5)
        curved_only=Box((mid[0]-.025,-.025,mid[2]-.025),(mid[0]+.025,.025,mid[2]+.025))
        z=mid[2]
        x=p.source[0]+(p.receiver[0]-p.source[0])*(z-p.source[2])/(p.receiver[2]-p.source[2])
        straight_only=Box((x-.025,-.025,z-.025),(x+.025,.025,z+.025))
        self.assertIsNone(intersection_distance(p.source,p.receiver,curved_only))
        self.assertIsNotNone(intersection_distance(p.source,p.receiver,straight_only))
        self.assertEqual(visible(p,(curved_only,)).stop_stage,1)
        self.assertEqual(visible(p,(curved_only,)).detector,0.)
        self.assertIsNone(visible(p,(straight_only,)).stop_stage)
        self.assertEqual(visible(p,(straight_only,)).detector,p.transmitted)

    def test_finite_source_control_property(self):
        clear=blocked=detected=0.
        blocker=Box((.24,-.08,-.14),(.42,.08,.23))
        for i in range(19):
            for j in range(13):
                x=.15+.5*i/19
                y=-.2+.4*j/13
                p=construct((x,y,-6),(0,0,1),(0.,0.,0.),1.,1.52,.11,4.)
                cand=visible(p,(blocker,))
                clear+=p.transmitted
                blocked+=cand.blocker
                detected+=cand.detector
                self.assertAlmostEqual(cand.accounted,1.,places=14)
                self.assertLessEqual(cand.detector,p.transmitted)
        self.assertGreater(blocked,0.)
        self.assertLess(detected,clear)
        print(f"finite source-point control detector {detected/247:.9f} vs clear {clear/247:.9f}; "
              f"blocker term {blocked/247:.9f}")

    def test_finite_rect_same_proposal_with_bent_path_blocker(self):
        f=Fixture(2.,.7,-8.,(.35,-.2,0),1.,1.61,.07,4.,(0.,0.),100.)
        screen=Box((.10,-.27,1.65),(.55,.02,2.1))
        source_steps=3
        angular_steps=12
        scale=2/(source_steps**2*angular_steps**2)
        clear=blocked=detected=intercepted=0.
        for i in range(source_steps):
            for j in range(source_steps):
                source=f.source((i+.5)/source_steps,(j+.5)/source_steps)
                cone=_cone(f,source)
                for u in range(angular_steps):
                    for v in range(angular_steps):
                        ray=_cone_direction(cone,(u+.5)/angular_steps,(v+.5)/angular_steps)
                        weight=scale*cone[1]*ray[2]
                        unmasked,hit=through(source,ray,f.center,f.radius,f.ior,f.absorption,f.z_receiver)
                        intercepted+=weight
                        if hit is None:
                            continue  # after-lens blocker is downstream only for receiver paths
                        p=construct(source,ray,f.center,f.radius,f.ior,f.absorption,f.z_receiver)
                        checked=visible(p,(screen,))
                        self.assertIn(checked.stop_stage,(2,None))
                        self.assertAlmostEqual(checked.accounted,1.,places=14)
                        clear+=weight*unmasked[-1]
                        blocked+=weight*checked.blocker
                        detected+=weight*checked.detector
        oracle=cone_grid(f,source_steps,angular_steps)
        self.assertAlmostEqual(intercepted,oracle.intercepted,places=14)
        self.assertAlmostEqual(clear,oracle.received,places=14)
        self.assertAlmostEqual(blocked+detected,clear,places=14)
        self.assertGreater(blocked,0.)
        print(f"finite rectangle through receiver {detected:.9f} + blocker {blocked:.9f} = clear {clear:.9f} W/W")

    def test_exact_tangent_has_no_positive_length(self):
        b=Box((0.,-1.,-1.),(1.,1.,1.))
        self.assertIsNone(intersection_distance((0,0,-2),(0,0,2),b))
        self.assertIsNotNone(intersection_distance((.125,0,-2),(.125,0,2),b))
        self.assertIsNone(intersection_distance((-.125,0,-2),(-.125,0,2),b))


if __name__=="__main__":
    unittest.main()
