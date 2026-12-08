#!/usr/bin/env python3
"""Independent finite-source single-transmission slab reference; not the Opus renderer."""
import argparse
import hashlib
import json
import math
from pathlib import Path
import struct
import unittest


def f32(x):
    return struct.unpack("<f", struct.pack("<f", x))[0]


def sha(p):
    with p.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def inspect_rig(shot, retained):
    """Match packed emitter bounds rejection; report aggregates, not positions."""
    before = sha(shot)
    setup = json.loads(shot.read_text())["setup"]
    rig = setup["job"]["options"]["lighting"]
    target = setup["camera"]["target"]
    shapes = json.loads((retained / "private-manifest.json").read_text())
    optics = setup["optics"]
    if len(shapes) != len(optics) or any(m["stable_target"] != o["target"] for m, o in zip(shapes, optics)):
        raise ValueError("private staged and authored optical targets differ")
    shadow_requested = sum(x["optics"]["shadow_transmission"] for x in optics)
    rows = []
    for r in rig["area_lights"]:
        c = [f32(x-y) for x,y in zip(r["center"], target)]
        e = [f32(abs(f32(x))+abs(f32(y))) for x,y in zip(r["u"],r["v"])]
        rows.append(("rectangle",[f32(x-y) for x,y in zip(c,e)],[f32(x+y) for x,y in zip(c,e)]))
    for p in rig["punctual_lights"]:
        c = [f32(x-y) for x,y in zip(p["position_mm"], target)]
        rows.append(("spot" if p.get("cone") is not None else "point",c,c))
        if p.get("cone") is not None:
            cone = p["cone"]
            if f32(math.cos(cone["inner_half_angle_radians"])) - f32(math.cos(cone["outer_half_angle_radians"])) < 1/1024:
                raise ValueError("authored spot feather does not meet the GPU cosine envelope")
    counts = {name: {"emitters":0,"glass_bound_pairs":0,"emitters_with_glass_bound_overlap":0}
              for name in ("rectangle","point","spot")}
    limits = []
    for i, shape in enumerate(shapes):
        path = retained / f"shell-{i:02}.world32"
        b = path.read_bytes()
        if b[:8] != b"PENCERT1" or len(b) != 8 + shape["triangles"]*36:
            raise ValueError("invalid private retained mesh")
        xyz = list(struct.iter_unpack("<fff",b[8:]))
        limits.append(([min(a) for a in zip(*xyz)],[max(a) for a in zip(*xyz)]))
    for name,a,b in rows:
        count = sum(not any(b[k]<lo[k] or hi[k]<a[k] for k in range(3)) for lo,hi in limits)
        counts[name]["emitters"] += 1
        counts[name]["glass_bound_pairs"] += count
        counts[name]["emitters_with_glass_bound_overlap"] += count>0
    if sha(shot)!=before:
        raise ValueError("authored setup changed during read")
    return {"lights":counts,"glass_bodies":len(optics),"glass_bodies_requesting_straight_shadows":shadow_requested,
            "mixed_finite_rig_refused_by_straight_shadow_compatibility":bool(rows and shadow_requested),
            "bounds_are_conservative_not_surface_contact_certificates":True}


def slab_path(rho,z,thickness,eta,sigma):
    """Air/slab/air: return exterior cosine, Jacobian dΩ/dA at a parallel
    endpoint plane, and transmittance of the single transmitted path (no
    internal reflected paths). Distances in mm and extinction per mm."""
    if not (rho>=0 and z>thickness>=0 and eta>=1 and sigma>=0
            and all(map(math.isfinite,(rho,z,thickness,eta,sigma)))):
        raise ValueError("invalid slab/reference geometry")
    air=z-thickness
    if rho==0:
        s=0.
    else:
        lo,hi=0.,1.
        for _ in range(52):
            s=(lo+hi)*.5
            sg=s/eta
            dx=air*s/math.sqrt((1-s)*(1+s))+thickness*sg/math.sqrt((1-sg)*(1+sg))
            if dx<rho:
                lo=s
            else:
                hi=s
        s=(lo+hi)*.5
    c=math.sqrt((1-s)*(1+s))
    cg=math.sqrt(1-(s/eta)**2)
    drho_ds=air/c**3+thickness/(eta*cg**3)
    jac=s/(rho*c*drho_ds) if rho else 1/drho_ds**2
    return c,jac,transmittance(c,cg,thickness,eta,sigma)


def transmittance(c,cg,thickness,eta,sigma):
    # Multiply the power transmission of the two reciprocal interfaces
    # per polarization before averaging; initial illumination unpolarized.
    rs=((c-eta*cg)/(c+eta*cg))**2
    rp=((eta*c-cg)/(eta*c+cg))**2
    return .5*((1-rs)**2+(1-rp)**2)*math.exp(-sigma*thickness/cg) if thickness else 1.


def rectangle_irradiance(width,height,z,t,eta,sigma,n):
    """Uniform-radiance rectangular emitter centered above the receiver."""
    power=0.
    for i in range(n):
        x=width*((i+.5)/n-.5)
        for j in range(n):
            y=height*((j+.5)/n-.5)
            c,jac,tr=slab_path(math.hypot(x,y),z,t,eta,sigma)
            power+=c*jac*tr
    return power*width*height/n**2


def rectangle_angular(width,height,z,t,eta,sigma):
    """Independent projected solid-angle integral. Exchange Cartesian
    endpoint area for direction (azimuth, sine of the exterior angle)."""
    roots=(.1834346424956498,.5255324099163290,.7966664774136267,.9602898564975363)
    weights=(.3626837833783620,.3137066458778873,.2223810344533745,.1012285362903763)
    def integral(f,a,b):
        mid=(a+b)*.5
        scale=(b-a)*.5
        return scale*sum(w*(f(mid-scale*x)+f(mid+scale*x)) for x,w in zip(roots,weights))
    def ring(phi):
        r=min(width/(2*math.cos(phi)),height/(2*math.sin(phi)))
        c,_,_=slab_path(r,z,t,eta,sigma)
        def radial(s):
            return s*transmittance(math.sqrt(1-s*s),math.sqrt(1-(s/eta)**2),t,eta,sigma)
        return integral(radial,0,math.sqrt(1-c*c))
    divide=math.atan2(height,width)
    return 4*(integral(ring,0,divide)+integral(ring,divide,math.pi/2))


def point_irradiance(rho,z,t,eta,sigma,cos_inner=None,cos_outer=None):
    """Unit radiant intensity, isotropic or a single smooth angular cone.

    Point-to-parallel-receiver Jacobian already includes the projected area.
    Unlike the rectangular radiance integral, do not multiply cosine again.
    """
    c,jac,tr=slab_path(rho,z,t,eta,sigma)
    profile=1.
    if cos_inner is not None:
        if cos_outer is None or not 1>=cos_inner>cos_outer>=0:
            raise ValueError("invalid spot profile")
        v=min(1.,max(0.,(c-cos_outer)/(cos_inner-cos_outer)))
        profile=v*v*(3-2*v)
    return jac*tr*profile


def witness():
    eta,t,sigma,z=1.5,12.,.025,70.
    slab=rectangle_irradiance(36.,24.,z,t,eta,sigma,192)
    approx=rectangle_irradiance(36.,24.,z,t,eta,sigma,96)
    angular=rectangle_angular(36.,24.,z,t,eta,sigma)
    richardson=(4*slab-approx)/3
    air=rectangle_angular(36.,24.,z,0.,eta,sigma)
    if abs(slab-approx)>1e-6 or abs(angular-richardson)>1e-8:
        raise ValueError("rectangle quadrature did not converge")
    return {"partition":"single transmitted path, no reflected series, blockers, MIS, or authored scene geometry",
            "rectangle":{"air":air,"slab":angular,"midpoint_delta_96_192":abs(slab-approx),
                         "independent_richardson_delta":abs(angular-richardson)},
            "point":{"air":point_irradiance(22.,z,0.,eta,sigma),"slab":point_irradiance(22.,z,t,eta,sigma)},
            "spot":{"air":point_irradiance(22.,z,0.,eta,sigma,.99,.90),
                    "slab":point_irradiance(22.,z,t,eta,sigma,.99,.90),
                    "off_cone_slab":point_irradiance(70.,z,t,eta,sigma,.99,.90)}}


class Controls(unittest.TestCase):
    def test_free_air_jacobian(self):
        for rho in [0.,1.,25.,100.]:
            c,j,t=slab_path(rho,70.,0.,1.5,.025)
            r=math.hypot(rho,70)
            self.assertAlmostEqual(c,70/r,14)
            self.assertAlmostEqual(j,70/r**3,14)
            self.assertEqual(t,1.)

    def test_normal_analytic(self):
        c,j,t=slab_path(0.,70.,12.,1.5,.025)
        self.assertEqual(c,1.)
        self.assertAlmostEqual(j,1/(58+12/1.5)**2,15)
        self.assertAlmostEqual(t,(1-.04)**2*math.exp(-.3),14)

    def test_matched_index_beer(self):
        c,j,t=slab_path(24.,70.,12.,1.,.04)
        self.assertAlmostEqual(j,70/math.hypot(24,70)**3,14)
        self.assertAlmostEqual(t,math.exp(-.48/c),14)

    def test_jacobian_finite_difference(self):
        for r in [5,20,60]:
            c,j,_=slab_path(r,70,12,1.5,.025)
            z0=slab_path(r-.001,70,12,1.5,.025)[0]
            z1=slab_path(r+.001,70,12,1.5,.025)[0]
            self.assertAlmostEqual(j,-(z1-z0)/(.002*r),11)
            self.assertGreater(c,0)

    def test_spot_and_nonfinite_limit(self):
        self.assertEqual(point_irradiance(70,70,12,1.5,.025,.99,.90),0.)
        with self.assertRaises(ValueError):
            slab_path(math.inf,70,12,1.5,.025)

    def test_rectangle_converges(self):
        ref=witness()["rectangle"]
        self.assertLess(ref["midpoint_delta_96_192"],1e-6)
        self.assertLess(ref["independent_richardson_delta"],1e-8)


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--self-test",action="store_true")
    parser.add_argument("--authored-shot",type=Path)
    parser.add_argument("--private-retained",type=Path)
    args=parser.parse_args()
    if args.self_test:
        suite=unittest.defaultTestLoader.loadTestsFromTestCase(Controls)
        if not unittest.TextTestRunner(verbosity=2).run(suite).wasSuccessful():
            raise SystemExit(1)
    if bool(args.authored_shot)!=bool(args.private_retained):
        parser.error("--authored-shot and --private-retained must be supplied together")
    output={"single_pass_reference":witness(),"native_executor_changed":False}
    if args.authored_shot:
        output["original_opus_aggregate"]=inspect_rig(args.authored_shot,args.private_retained)
    print(json.dumps(output,indent=2))


if __name__=="__main__":
    main()
