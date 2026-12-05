"""Run: python3 optical_finite_curved_tests.py."""
from math import exp, sqrt
import unittest

from optical_finite_curved import finite_rectangle,through


class FiniteCurvedTests(unittest.TestCase):
    def test_normal_polarized_fresnel_and_beer(self):
        ni=1.55
        absorber=.14
        r=((ni-1)/(ni+1))**2
        t=1-r
        beer=exp(-2*absorber)
        power,p=through((0,0,-10),(0,0,1),(0.,0.,0.),1.,ni,absorber,3.)
        for actual, expected in zip(power,(r,t*(1-beer),t*r*beer,t*t*beer)):
            self.assertAlmostEqual(actual,expected,places=14)
        self.assertEqual(p,(0.,0.,3.))

    def test_paraxial_ball_lens_back_focus(self):
        n=1.5168
        expected=n/(2*(n-1))
        # The small-height, collimated ray's crossing estimates an
        # independent paraxial analytic focus measured from sphere center.
        height=1e-4
        _,p=through((height,0,-5),(0,0,1),(0,0,0),1.,n,0.,4.)
        _,q=through((height,0,-5),(0,0,1),(0,0,0),1.,n,0.,5.)
        focus=4-p[0]/(q[0]-p[0])
        self.assertAlmostEqual(focus,expected,places=7)

    def test_finite_rect_cone_and_complete_power_bookkeeping(self):
        setup=(2.,.7,-8.,(.35,-.2,0),1.,1.61,.07,4.)
        receipt=finite_rectangle(*setup,source_steps=4,angular_steps=24)
        self.assertAlmostEqual(receipt.incoming,receipt.incident_reference,places=14)
        branches=(receipt.reflected_entry,receipt.glass_heat,receipt.internal_reflection,
                  receipt.receiver,receipt.past_receiver_or_escaped)
        self.assertAlmostEqual(sum(branches),receipt.incoming,places=14)
        self.assertGreater(receipt.internal_reflection,0.)
        self.assertGreater(receipt.receiver,0.)
        repeat=finite_rectangle(*setup,source_steps=4,angular_steps=48)
        self.assertLess(abs(repeat.receiver-receipt.receiver)/repeat.incoming,0.008)
        print(f"curved finite closure: input={receipt.incoming:.10f}, landed={receipt.receiver:.10f}, "
              f"first internal branch={receipt.internal_reflection:.10f}; refinement Δ={abs(repeat.receiver-receipt.receiver):.3g}")

    def test_total_throughput_against_closed_impact_disk_integral(self):
        # Area of the squared impact parameter is uniform for projected
        # solid angle after azimuth integration, and the sphere's chord is
        # analytic. This oracle needs no ray intersection, vector Snell
        # transport, receiver plane or search over directions.
        n=1.61
        radius=1.
        absorber=.07
        steps=32768
        total=0.
        for j in range(steps):
            impact2=(j+.5)/steps
            ca=sqrt(1-impact2)
            cg=sqrt(1-impact2/n**2)
            ts=4*n*ca*cg/(ca+n*cg)**2
            tp=4*n*ca*cg/(n*ca+cg)**2
            total+=(ts*ts+tp*tp)*.5*exp(-2*absorber*radius*cg)
        p=finite_rectangle(2.,.7,-8.,(.35,-.2,0),radius,n,absorber,4.,
                           source_steps=4,angular_steps=64)
        estimated=(p.receiver+p.past_receiver_or_escaped)/p.incident_reference
        self.assertAlmostEqual(estimated,total/steps,delta=8e-4)
        print(f"curved independent throughput: ray={estimated:.9f}, analytic={total/steps:.9f}")

    def test_centered_symmetry_and_opposite_lens_poses(self):
        def read(x):
            return finite_rectangle(1.7,.9,-6,(x,0,0),1.,1.5,.04,4.,source_steps=3,angular_steps=24)
        mid,right,left=(read(x) for x in (0,.4,-.4))
        self.assertAlmostEqual(mid.receiver_centroid[0],0.,places=12)
        self.assertAlmostEqual(mid.receiver_centroid[1],0.,places=12)
        self.assertAlmostEqual(right.receiver,left.receiver,places=12)
        self.assertAlmostEqual(right.receiver_centroid[0],-left.receiver_centroid[0],places=12)
        self.assertGreater(abs(right.receiver_centroid[0]),.15)

    def test_refuse_grazing_and_interpenetrating_source_plane(self):
        with self.assertRaises(ValueError):
            through((1,0,-5),(0,0,1),(0,0,0),1.,1.4,0.,5.)
        with self.assertRaises(ValueError):
            finite_rectangle(1,1,-1,(0,0,0),1,1.4,0,5.)


if __name__=="__main__":
    unittest.main()
