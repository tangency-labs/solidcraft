"""CPU qualification of the finite-light and rough-contact reference slices."""
from math import cos, exp, hypot, pi, sin, sqrt
import unittest

from optical_finite_slab import irradiance_density,rect,rect_via_directions,solve_sine
from optical_rough_conductor import evaluate,sample


class FiniteSlabTests(unittest.TestCase):
    def test_equal_ior_recovers_free_space_finite_light_density(self):
        for rho in (0, 1, 200, 3000):
            d=60.
            expected=d*d/(rho*rho+d*d)**2
            self.assertAlmostEqual(irradiance_density(rho,40,20,1,0)/expected,1,places=11)

    def test_area_and_solid_angle_integrals_agree(self):
        for width,height,air,thickness,ior,sigma in (
            (12, 4, 25, 30, 1.65, .021), (140, 35, 23, 12, 1.55, .004),
            (30,55,78,26,2.4,.046),
        ):
            a=rect(width,height,air,thickness,ior,sigma,steps=96)
            b=rect_via_directions(width,height,air,thickness,ior,sigma)
            self.assertLess(abs(a-b)/b,3e-4,(a,b))
        print("finite slab: 3 area-measure / solid-angle matches, relative tolerance 0.0003")

    def test_distance_jacobian_and_attenuation(self):
        rho=40; air=100; t=16; n=1.6
        s=solve_sine(rho,air,t,n)
        t_air=s/sqrt(1-s*s)
        t_glass=(s/n)/sqrt(1-(s/n)**2)
        self.assertAlmostEqual(air*t_air+t*t_glass,rho)
        a=irradiance_density(rho,air,t,n,.07)
        b=irradiance_density(rho,air,t,n,0)
        self.assertAlmostEqual(a/b,exp(-.07*t*hypot(1,t_glass)))
        self.assertGreater(b,a)
        self.assertAlmostEqual(
            irradiance_density(0,air,0,n,0), 1/air**2)

    def test_invalid_finite_connections_refuse(self):
        for args in ((0,1,1.5,0), (1,1,-1,0), (1,2,1.6,-1)):
            with self.assertRaises(ValueError):
                irradiance_density(1,*args)
        with self.assertRaises(ValueError):
            solve_sine(1e6,1e-8,20,1.5)


class RoughConductorTests(unittest.TestCase):
    def test_rough_furnace_and_sampling_against_hemisphere(self):
        materials=((1.5,.4,4.2), (1.7,1.1,2.1))
        for mu,alpha,indices in ((.9,.45,materials[0]), (.3,.69,materials[1])):
            v=sqrt(1-mu**2),0,mu
            integration=0.0
            samples=0.0
            nulls=0
            count=96
            for i in range(count):
                u=(i+.5)/count
                s=sqrt(1-u*u)
                for j in range(count):
                    w=(j+.5)/count
                    l=s*cos(2*pi*w),s*sin(2*pi*w),u
                    f,_=evaluate(v,l,alpha,*indices)
                    integration+=f*u*2*pi
                    draw=sample(v,alpha,*indices,u,w)
                    if draw is None:
                        nulls+=1
                        continue
                    lo,pdf,weight=draw
                    fs,ps=evaluate(v,lo,alpha,*indices)
                    self.assertAlmostEqual(ps,pdf)
                    self.assertAlmostEqual(fs*lo[2]/ps,weight)
                    samples+=weight
            integration/=count**2
            samples/=count**2
            self.assertGreater(nulls,0)
            self.assertLessEqual(integration,1)
            self.assertAlmostEqual(integration,samples,delta=.003)
            print(f"rough furnace: analytic hemisphere {integration:.8f}; importance {samples:.8f}; {nulls} nulls")

    def test_reciprocity_and_material_guards(self):
        v=.6,0,.8
        l=0,.8,.6
        args=.45,1.5,.42,4.1
        self.assertAlmostEqual(evaluate(v,l,*args)[0],evaluate(l,v,*args)[0])
        with self.assertRaises(ValueError):
            evaluate(v,(0,0,-1),*args)
        with self.assertRaises(ValueError):
            sample(v,.45,1.5,.42,0,.999,.0)


if __name__=="__main__":
    unittest.main()
