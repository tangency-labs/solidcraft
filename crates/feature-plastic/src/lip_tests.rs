//! The raised-band tests that came with `lip` from the kernel adapter's tests, with the helpers they use.

use cad_geom::det::DetMath;
use std::f64::consts::PI;

use cad_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::*;
use solidcraft_math::prelude::*;

use crate::lip::{raise_band, rim_band, rim_band_solid};

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(1e-12)
}

/// A lip on a rounded, shelled rim (#29): the band along the rim's inner (or outer) edge raised,
/// its walls continuing the walls below. Exactly the band's area times its height is added.
#[test]
fn raise_band_on_a_rounded_rim() {
    let b = box_solid(Vec3::new(-40.0, -30.0, 0.0), Vec3::new(40.0, 30.0, 30.0)).unwrap();
    let f =
        fillet(&b, &[Vec3::new(40.0, 30.0, 15.0), Vec3::new(-40.0, 30.0, 15.0), Vec3::new(-40.0, -30.0, 15.0), Vec3::new(40.0, -30.0, 15.0)], 6.0)
            .unwrap();
    let sh = shell(&f, &[Vec3::new(0.0, 0.0, 30.0)], 2.0).unwrap();
    let v0 = measure(&sh).unwrap().volume;
    // A rounded rectangle's area.
    let ar = |w: f64, h: f64, r: f64| w * h - (4.0 - PI) * r * r;
    for outside in [false, true] {
        let lip = crate::lip::raise_band(&sh, Vec3::new(0.0, 29.0, 30.0), 1.0, 1.5, outside).unwrap();
        assert!(lip.validity().is_empty(), "{:?}", lip.validity());
        let band = if outside { ar(80.0, 60.0, 6.0) - ar(78.0, 58.0, 5.0) } else { ar(78.0, 58.0, 5.0) - ar(76.0, 56.0, 4.0) };
        let v = measure(&lip).unwrap().volume;
        assert!((v - (v0 + band * 1.5)).abs() < 1e-5 * v, "outside {outside}: {v} vs {}", v0 + band * 1.5);
    }
}

/// An outside lip on a shelled cylinder (#20625): the band's outer wall rises from the rim's kept
/// circle, whose interval is on its NURBS form (arc length), not its angle. Taken as an angle,
/// the wall's form came out half a turn from its edges for radii 35, 40 and 45: its pcurves ran
/// past its domain, SMLib's check refused it ("Edge endpoints within face domain") and the next
/// join failed. Every pcurve ends inside its face's domain (SMLib's tests 70 to 72), and a box
/// joined under the floor adds its 20 × 10 × 1 to the band's area times its height.
#[test]
fn raise_band_outside_a_round_rim_keeps_its_wall_form_under_its_edges() {
    use solidcraft_kernel::api::record::brep::{Curve2, Loop};
    for r in [20.0, 30.0, 35.0, 40.0, 45.0, 50.0] {
        let b = extrude(&Plane::XY, &[Region2 { outer: Loop2::circle(Vec2::ZERO, r), holes: vec![] }], 0.0, 20.0).unwrap().pop().unwrap();
        let sh = shell(&b, &[Vec3::new(0.0, 0.0, 20.0)], 4.0).unwrap();
        let v0 = measure(&sh).unwrap().volume;
        let lip = crate::lip::raise_band(&sh, Vec3::new(r - 2.0, 0.0, 20.0), 2.0, 4.0, true).unwrap();
        let rec = solidcraft_kernel::native::brep_record(&lip).unwrap();
        for (fi, f) in rec.faces.iter().enumerate() {
            for l in &f.loops {
                let Loop::Edges { edges } = l else { continue };
                for u in edges {
                    let pts: Vec<[f64; 2]> = match &*u.pcurve {
                        Curve2::Spline { points, .. } => points.clone(),
                        Curve2::RationalSpline { homogeneous, .. } => homogeneous.iter().map(|h| [h[0] / h[2], h[1] / h[2]]).collect(),
                    };
                    for p in [pts.first(), pts.last()].into_iter().flatten() {
                        for d in 0..2 {
                            let [lo, hi] = f.domain[d];
                            assert!(
                                p[d] >= lo - 1e-4 && p[d] <= hi + 1e-4,
                                "r {r}: face {fi} edge {}: pcurve end {p:?} off domain {:?}",
                                u.edge,
                                f.domain
                            );
                        }
                    }
                }
            }
        }
        let tab = box_solid(Vec3::new(-10.0, -5.0, -1.0), Vec3::new(10.0, 5.0, 0.0)).unwrap();
        let joined = boolean(&lip, &tab, BoolOp::Union).unwrap().unwrap();
        let band = PI * (r * r - (r - 2.0) * (r - 2.0));
        let want = v0 + band * 4.0 + 200.0;
        let v = measure(&joined).unwrap().volume;
        assert!(rel(v, want) < 1e-5, "r {r}: {v} vs {want}");
    }
}

/// A lip wider than its rim (#16742): the band reaches past the rim's outer wall, so what is left of
/// the face is the underside of the overhang. It faces down, away from the rim's top, and the
/// ring's two edges round with a small fillet. Volume added is the band's area times its height.
#[test]
fn raise_band_wider_than_its_rim_leaves_a_downward_underside() {
    let cup = extrude(&Plane::XY, &[Region2 { outer: Loop2::circle(Vec2::ZERO, 20.0), holes: vec![] }], 0.0, 15.0).unwrap().pop().unwrap();
    let sh = shell(&cup, &[Vec3::new(0.0, 0.0, 15.0)], 1.0).unwrap();
    let v0 = measure(&sh).unwrap().volume;
    // The rim is 1 wide (r 19 to 20); the band is 3 wide, to r 22.
    let lip = raise_band(&sh, Vec3::new(19.5, 0.0, 15.0), 3.0, 2.0, false).unwrap();
    assert!(lip.validity().is_empty(), "{:?}", lip.validity());
    let band = PI * (22.0 * 22.0 - 19.0 * 19.0) * 2.0;
    let v = measure(&lip).unwrap().volume;
    assert!(rel(v, v0 + band) < 1e-5, "{v} vs {}", v0 + band);
    // The ring r 20 to 22 at z 15 faces down.
    let mesh = lip.mesh(&MeshTolerance::chord(0.05)).unwrap();
    let mut seen = 0;
    for t in &mesh.triangles {
        let Some([a, b, c]) = mesh.tri(t) else { continue };
        let (m, n) = ((a + b + c) * (1.0 / 3.0), (b - a).cross(c - a));
        let r = (m.x * m.x + m.y * m.y).sqrt();
        if (m.z - 15.0).abs() < 1e-9 && r > 20.1 && r < 21.9 {
            assert!(n.z < 0.0, "the underside faces up at r {r}: {n:?}");
            seen += 1;
        }
    }
    assert!(seen > 0, "no underside triangles");
    // Both edges of the ring round at 0.1.
    for at in [Vec3::new(20.0, 0.0, 15.0), Vec3::new(22.0, 0.0, 15.0)] {
        let f = fillet(&lip, &[at], 0.1).unwrap();
        assert!(f.validity().is_empty(), "{at:?}: {:?}", f.validity());
    }
    let both = fillet(&lip, &[Vec3::new(20.0, 0.0, 15.0), Vec3::new(22.0, 0.0, 15.0)], 0.1).unwrap();
    assert!(both.validity().is_empty(), "{:?}", both.validity());
}

/// A band exactly as wide as the rim leaves no face beside it, and one whose far edge crosses the
/// rim's other edge in places only leaves a face with no single side: both are refused by name.
#[test]
fn raise_band_refuses_a_band_as_wide_as_the_rim_and_one_that_crosses_it_in_part() {
    let cup = extrude(&Plane::XY, &[Region2 { outer: Loop2::circle(Vec2::ZERO, 20.0), holes: vec![] }], 0.0, 15.0).unwrap().pop().unwrap();
    let sh = shell(&cup, &[Vec3::new(0.0, 0.0, 15.0)], 1.0).unwrap();
    let r = raise_band(&sh, Vec3::new(19.5, 0.0, 15.0), 1.0, 2.0, false);
    assert_eq!(r.err(), Some(KernelError::Lip(LipRefusal::BandFillsRim)));
    // A tube with its bore off the axis: the wall is 5 wide at +x only.
    let tube = Region2 { outer: Loop2::circle(Vec2::ZERO, 20.0), holes: vec![Loop2::circle(Vec2::new(10.0, 0.0), 5.0)] };
    let tube = extrude(&Plane::XY, &[tube], 0.0, 15.0).unwrap().pop().unwrap();
    let r = raise_band(&tube, Vec3::new(-10.0, 0.0, 15.0), 6.0, 2.0, false);
    assert_eq!(r.err(), Some(KernelError::Lip(LipRefusal::BandCrossesRim)));
    // Narrower than the narrowest part of the wall it still builds.
    assert!(raise_band(&tube, Vec3::new(-10.0, 0.0, 15.0), 4.0, 2.0, false).is_ok());
}

/// #11436: a tilted cut leaves a rim of ellipses, which a band cannot follow; the flat rim still takes it.
#[test]
fn raise_band_on_a_sloped_rim_of_ellipses_is_refused_as_not_supported_yet() {
    let ring = Region2 { outer: Loop2::circle(Vec2::ZERO, 30.0), holes: vec![Loop2::circle(Vec2::ZERO, 22.0)] };
    let ring = extrude(&Plane::XY, &[ring], 0.0, 20.0).unwrap().pop().unwrap();
    let tilt = 20f64.to_radians();
    let cut = Plane { origin: Vec3::new(0.0, 0.0, 10.0), x: Vec3::new(tilt.det_cos(), 0.0, -tilt.det_sin()), y: Vec3::Y };
    let sloped = half_space(&ring, &cut, false).unwrap().0.unwrap();
    let at = Vec3::new(-26.0, 0.0, 10.0 + 26.0 * tilt.det_tan());
    let text = raise_band(&sloped, at, 1.5, 3.0, false).unwrap_err().to_string();
    assert!(text.contains("not supported yet") && text.contains("ellipse"), "{text}");
    assert!(raise_band(&ring, Vec3::new(-26.0, 0.0, 20.0), 1.5, 3.0, false).is_ok());
}

/// The length of the ellipse with half axes `a` and `b`: the trapezoidal rule, which on a whole
/// turn converges faster than any power of its step.
fn ellipse_length(a: f64, b: f64) -> f64 {
    let n = 2000;
    let speed = |i: i32| (2.0 * PI * f64::from(i) / f64::from(n)).det_sin_cos();
    let sum: f64 = (0..n).map(speed).map(|(s, c)| ((a * s).det_powi(2) + (b * c).det_powi(2)).sqrt()).sum();
    sum * 2.0 * PI / f64::from(n)
}

/// #11436: the band along a rim of ellipses, as a tube of radii 25 and 30 cut at a slope has. In the
/// plane of the cut the tube's circle of radius r is an ellipse with half axes r / cos and r, and
/// the band beside it, `w` wide, is as large as its length times w and π·w² more outside it, less
/// inside it (Steiner's formula). Raised square to the rim and joined it adds that times its
/// height, in one body.
#[test]
fn a_band_on_a_sloped_rim_of_ellipses_is_raised_and_joined() {
    let ring = Region2 { outer: Loop2::circle(Vec2::ZERO, 30.0), holes: vec![Loop2::circle(Vec2::ZERO, 25.0)] };
    let ring = extrude(&Plane::XY, &[ring], 0.0, 80.0).unwrap().pop().unwrap();
    for degrees in [5.0f64, 20.0, 45.0] {
        let tilt = degrees.to_radians();
        let cut = Plane { origin: Vec3::new(0.0, 0.0, 40.0), x: Vec3::new(tilt.det_cos(), 0.0, -tilt.det_sin()), y: Vec3::Y };
        let sloped = half_space(&ring, &cut, false).unwrap().0.unwrap();
        let v0 = measure(&sloped).unwrap().volume;
        let at = Vec3::new(-27.0, 0.0, 40.0 + 27.0 * tilt.det_tan());
        for (outside, radius, more) in [(false, 25.0, PI), (true, 30.0, -PI)] {
            for (w, h) in [(1.5, 3.0), (2.0, 2.0)] {
                let case = format!("{degrees}° outside {outside} {w} × {h}");
                let band = rim_band_solid(&sloped, at, w, h, outside).unwrap_or_else(|e| panic!("{case}: {e}"));
                assert_eq!(band.len(), 1, "{case}");
                let want = (ellipse_length(radius / tilt.det_cos(), radius) * w + more * w * w) * h;
                let v = measure(&band[0]).unwrap().volume;
                assert!(rel(v, want) < 2e-6, "{case}: the band {v} vs {want}");
                let lip = union_all(&[&sloped, &band[0]]).unwrap_or_else(|e| panic!("{case}: {e}"));
                let v = measure(&lip).unwrap().volume;
                assert!((v - v0 - want).abs() < 2e-6 * want, "{case}: {v} vs {}", v0 + want);
                assert!(lip.validity().is_empty(), "{case}: {:?}", lip.validity());
                assert_eq!((lip.shell_count(), lip.material_region_count()), (1, 1), "{case}");
            }
        }
    }
}

/// Down into the body, as a groove is cut, beside an ellipse that a straight wall stands on: the
/// band's area times its depth comes off. A rim of lines and arcs takes its profile extruded.
#[test]
fn a_band_reaches_down_along_an_ellipse_and_along_arcs() {
    let quarter = |a: Vec2, apex: Vec2, b: Vec2| Seg2::Conic { a, apex, b, w: std::f64::consts::FRAC_1_SQRT_2 };
    let ellipse = |x: f64, y: f64| {
        let (e, n) = (Vec2::new(x, 0.0), Vec2::new(0.0, y));
        Loop2 { segs: vec![quarter(e, e + n, n), quarter(n, n - e, -e), quarter(-e, -e - n, -n), quarter(-n, e - n, e)] }
    };
    let oval = Region2 { outer: ellipse(30.0, 20.0), holes: vec![ellipse(24.0, 14.0)] };
    let round = Region2 { outer: Loop2::circle(Vec2::ZERO, 30.0), holes: vec![Loop2::circle(Vec2::ZERO, 24.0)] };
    for (region, lengths) in
        [(oval, [ellipse_length(24.0, 14.0), ellipse_length(30.0, 20.0)]), (round, [ellipse_length(24.0, 24.0), ellipse_length(30.0, 30.0)])]
    {
        let tube = extrude(&Plane::XY, &[region], 0.0, 20.0).unwrap().pop().unwrap();
        let v0 = measure(&tube).unwrap().volume;
        for (outside, length, more) in [(false, lengths[0], PI), (true, lengths[1], -PI)] {
            let band = rim_band_solid(&tube, Vec3::new(27.0, 0.0, 20.0), 2.0, -3.0, outside).unwrap();
            let want = (length * 2.0 + more * 4.0) * 3.0;
            let cut = boolean(&tube, &band[0], BoolOp::Cut).unwrap().unwrap();
            let v = measure(&cut).unwrap().volume;
            assert!((v0 - v - want).abs() < 2e-6 * want, "outside {outside}: {} vs {want}", v0 - v);
            assert!(cut.validity().is_empty(), "outside {outside}: {:?}", cut.validity());
        }
    }
}

/// #21608: a shelled D, three sides of a 60 × 40 rectangle closed by an arc that meets them at
/// sharp corners, bulging out (s = 1) or biting in (s = −1). The band's far edge moves the lines
/// by the width and the arc's radius by it, so it closes where they cross. Both bands, inside and
/// outside, add their area times the height and keep the counts of the lip's faces.
#[test]
fn raise_band_where_an_arc_meets_lines_at_sharp_corners() {
    let (w, h, t) = (1.5, 2.0, 3.0);
    let half = (20.0f64 / 30.0).det_atan();
    let big = (30.0f64 * 30.0 + 20.0 * 20.0).sqrt();
    for s in [1.0, -1.0] {
        let cx = 30.0 * s;
        let d_shape = Loop2 {
            segs: vec![
                Seg2::Line { a: Vec2::ZERO, b: Vec2::new(60.0, 0.0) },
                Seg2::Line { a: Vec2::new(60.0, 0.0), b: Vec2::new(60.0, 40.0) },
                Seg2::Line { a: Vec2::new(60.0, 40.0), b: Vec2::new(0.0, 40.0) },
                Seg2::Arc { center: Vec2::new(cx, 20.0), radius: big, start: 20f64.det_atan2(-cx), sweep: 2.0 * s * half },
            ],
        };
        let b = extrude(&Plane::XY, &[Region2 { outer: d_shape, holes: vec![] }], 0.0, 15.0).unwrap().pop().unwrap();
        let sh = shell(&b, &[Vec3::new(30.0, 20.0, 15.0)], t).unwrap();
        let v0 = measure(&sh).unwrap().volume;
        // The D moved in by d: lines y = d, x = 60 − d, y = 40 − d, and the circle of radius
        // big − s·d meeting y = d at x₁; a rectangle from x₁, with the circle's segment beyond
        // the chord x = x₁ added (bulging out) or taken away (biting in).
        let area = |d: f64| {
            let rho = big - s * d;
            let x1 = cx - s * (rho * rho - (20.0 - d) * (20.0 - d)).sqrt();
            let theta = 2.0 * ((20.0 - d) / rho).det_asin();
            (60.0 - d - x1) * (40.0 - 2.0 * d) + s * rho * rho / 2.0 * (theta - theta.det_sin())
        };
        for outside in [false, true] {
            let lip = raise_band(&sh, Vec3::new(30.0, 1.5, 15.0), w, h, outside).unwrap();
            assert!(lip.validity().is_empty(), "s {s}, outside {outside}: {:?}", lip.validity());
            let band = if outside { area(0.0) - area(w) } else { area(t - w) - area(t) };
            let v = measure(&lip).unwrap().volume;
            assert!(rel(v, v0 + band * h) < 1e-6, "s {s}, outside {outside}: {v} vs {}", v0 + band * h);
            // The shell's 11 faces less the rim, the rim's rest, 4 walls on each side and the top;
            // 4 new edges round the band's edge, 4 up from it and from the loop, 8 on the top.
            assert_eq!((lip.face_count(), lip.edge_count(), lip.vertex_count()), (20, 44, 28), "s {s}, outside {outside}");
            // A groove's profile is the same band: its area, as a slab 1 thick.
            let (plane, region) = rim_band(&sh, Vec3::new(30.0, 1.5, 15.0), w, 0.0, outside).unwrap();
            let slab = extrude(&plane, &[region], 0.0, 1.0).unwrap().pop().unwrap();
            let want = if outside { area(0.0) - area(w) } else { area(t - w) - area(t) };
            let got = measure(&slab).unwrap().volume;
            assert!(rel(got, want) < 1e-6, "groove s {s}, outside {outside}: {got} vs {want}");
        }
    }
}

/// #21608: a shelled lens, two arcs of radius 25 about (±15, 0) meeting at sharp corners (0, ±20):
/// the band's far edge closes where the two moved circles cross. Moved in by d, the lens is two
/// segments of radius 25 − d on the chord x = 0. A band wider than 25 − 15 parts the circles
/// at the corners, and is refused.
#[test]
fn raise_band_where_two_arcs_meet_at_sharp_corners() {
    let (big, c, t, w, h) = (25.0f64, 15.0f64, 3.0, 1.5, 2.0);
    let half = (20.0f64 / c).det_atan();
    let lens = Loop2 {
        segs: vec![
            Seg2::Arc { center: Vec2::new(-c, 0.0), radius: big, start: -half, sweep: 2.0 * half },
            Seg2::Arc { center: Vec2::new(c, 0.0), radius: big, start: PI - half, sweep: 2.0 * half },
        ],
    };
    let b = extrude(&Plane::XY, &[Region2 { outer: lens, holes: vec![] }], 0.0, 15.0).unwrap().pop().unwrap();
    let sh = shell(&b, &[Vec3::new(0.0, 0.0, 15.0)], t).unwrap();
    let v0 = measure(&sh).unwrap().volume;
    let area = |d: f64| {
        let rho = big - d;
        let theta = 2.0 * ((rho * rho - c * c).sqrt() / rho).det_asin();
        rho * rho * (theta - theta.det_sin())
    };
    let at = Vec3::new(10.0 - 1.5, 0.0, 15.0);
    for outside in [false, true] {
        let lip = raise_band(&sh, at, w, h, outside).unwrap();
        assert!(lip.validity().is_empty(), "outside {outside}: {:?}", lip.validity());
        let band = if outside { area(0.0) - area(w) } else { area(t - w) - area(t) };
        let v = measure(&lip).unwrap().volume;
        assert!(rel(v, v0 + band * h) < 1e-6, "outside {outside}: {v} vs {}", v0 + band * h);
        // The shell's 7 faces less the rim, the rim's rest, 2 walls on each side and the top.
        assert_eq!((lip.face_count(), lip.edge_count(), lip.vertex_count()), (12, 22, 14), "outside {outside}");
    }
    let text = raise_band(&sh, at, 11.0, h, true).unwrap_err().to_string();
    assert!(text.contains("can't go round"), "{text}");
}

/// A plate shaped as two 20 × 20 squares joined by a neck 10 long and 4 wide, with a hole in one
/// square. A band 1.5 wide along the outer loop still fits through the neck: it adds its area
/// (840 − 591) times its height and 25 faces, 60 edges and 36 vertices. A band 3 wide moves the
/// neck's two sides past each other, so its far edge crosses itself: refused.
#[test]
fn raise_band_refuses_a_band_whose_far_edge_crosses_itself_at_a_neck() {
    let dumbbell = Loop2::polygon(&[
        Vec2::new(0.0, -10.0),
        Vec2::new(20.0, -10.0),
        Vec2::new(20.0, -2.0),
        Vec2::new(30.0, -2.0),
        Vec2::new(30.0, -10.0),
        Vec2::new(50.0, -10.0),
        Vec2::new(50.0, 10.0),
        Vec2::new(30.0, 10.0),
        Vec2::new(30.0, 2.0),
        Vec2::new(20.0, 2.0),
        Vec2::new(20.0, 10.0),
        Vec2::new(0.0, 10.0),
    ]);
    let plate = Region2 { outer: dumbbell, holes: vec![Loop2::circle(Vec2::new(10.0, 0.0), 3.0)] };
    let plate = extrude(&Plane::XY, &[plate], 0.0, 5.0).unwrap().pop().unwrap();
    let v0 = measure(&plate).unwrap().volume;
    let at = Vec3::new(45.0, 0.0, 5.0);
    let lip = raise_band(&plate, at, 1.5, 2.0, true).unwrap();
    assert!(lip.validity().is_empty(), "{:?}", lip.validity());
    let v = measure(&lip).unwrap().volume;
    assert!(rel(v, v0 + 249.0 * 2.0) < 1e-6, "{v} vs {}", v0 + 249.0 * 2.0);
    let counts = |b: &Body| (b.face_count(), b.edge_count(), b.vertex_count());
    let (f, e, n) = counts(&plate);
    assert_eq!(counts(&lip), (f + 25, e + 60, n + 36));
    let text = raise_band(&plate, at, 3.0, 2.0, true).unwrap_err().to_string();
    assert!(text.contains("crosses itself"), "{text}");
}

/// A lip on a body a kernel holds that raises bands itself (a kernel with no solidcore form of
/// the body, not the loopback) is that kernel's band, asked with the lip's numbers and adopted,
/// and no record of the body is made. A kernel that does not raise bands, or fails, has the band
/// built from solidcore's form of the body: solidcore's lip, record for record.
#[test]
fn a_kernel_holding_the_body_raises_its_band_itself() {
    use solidcraft_kernel::api::{BackendError, BackendId, Exported, HeldBody, HeldKernel, HeldMesh};
    use std::sync::{Arc, Mutex};
    #[derive(Debug)]
    struct Held(Body);
    impl HeldBody for Held {
        fn backend(&self) -> BackendId {
            BackendId("bands")
        }
        fn export(&self) -> std::result::Result<Exported, BackendError> {
            Ok(Exported { record: self.0.record().clone(), history: None })
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn counts(&self) -> Option<(usize, usize)> {
            Some((self.0.face_count(), self.0.edge_count()))
        }
        // Drawn as solidcore draws the same body: what picking its face asks when solidcore
        // builds the band instead.
        fn tessellate(&self, chord: f64, angle: Option<f64>) -> Option<std::result::Result<HeldMesh, BackendError>> {
            let m = match self.0.mesh(&MeshTolerance { chord, angle }) {
                Ok(m) => m,
                Err(e) => return Some(Err(BackendError::Invalid(e.to_string()))),
            };
            let p = |v: Vec3| [v.x, v.y, v.z];
            Some(Ok(HeldMesh {
                positions: m.positions.iter().copied().map(p).collect(),
                normals: m.normals.iter().copied().map(p).collect(),
                triangles: m.triangles.clone(),
                tri_face: m.tri_face.iter().copied().map(u64::from).collect(),
                edges: m.edges.iter().map(|e| e.iter().copied().map(p).collect()).collect(),
                edge_faces: m.edge_faces.iter().map(|fs| fs.iter().copied().map(u64::from).collect()).collect(),
                edge_ids: Vec::new(),
                seams: m.seams.clone(),
                smooth: m.smooth_edges.clone(),
                sharp: m.sharp_edges.clone(),
            }))
        }
    }
    #[derive(Debug)]
    enum Answer {
        Band(Box<Body>),
        Open(Box<Body>),
        Declines,
        Fails,
    }
    #[derive(Debug)]
    struct Bands {
        answer: Answer,
        asked: Mutex<Vec<(Vec3, f64, f64, bool)>>,
    }
    impl HeldKernel for Bands {
        fn backend(&self) -> BackendId {
            BackendId("bands")
        }
        fn raise_band(
            &self,
            body: &dyn HeldBody,
            at: Vec3,
            width: f64,
            height: f64,
            outside: bool,
        ) -> Option<std::result::Result<Arc<dyn HeldBody>, BackendError>> {
            assert_eq!(body.backend(), BackendId("bands"), "asked of its own body");
            self.asked.lock().unwrap().push((at, width, height, outside));
            match &self.answer {
                Answer::Band(made) | Answer::Open(made) => Some(Ok(Arc::new(Held((**made).clone())))),
                Answer::Declines => None,
                Answer::Fails => Some(Err(BackendError::Invalid("no band".into()))),
            }
        }
    }
    let b = box_solid(Vec3::new(-40.0, -30.0, 0.0), Vec3::new(40.0, 30.0, 30.0)).unwrap();
    let sh = shell(&b, &[Vec3::new(0.0, 0.0, 30.0)], 2.0).unwrap();
    let at = Vec3::new(0.0, 29.0, 30.0);
    let want = raise_band(&sh, at, 1.0, 1.5, false).unwrap();
    for answer in [Answer::Band(Box::new(want.clone())), Answer::Declines, Answer::Fails] {
        let raises = matches!(answer, Answer::Band(_));
        let kernel = Arc::new(Bands { answer, asked: Mutex::new(Vec::new()) });
        let held = Body::held(Arc::new(Held(sh.clone())));
        let lip = api::asked::with(kernel.clone(), || raise_band(&held, at, 1.0, 1.5, false)).unwrap();
        assert_eq!(*kernel.asked.lock().unwrap(), [(at, 1.0, 1.5, false)], "raises: {raises}");
        assert_eq!(lip.held_body().map(|h| h.backend()), raises.then_some(BackendId("bands")), "the kernel's band, held by it");
        assert_eq!(held.held_record_reads().is_some_and(|(made, _)| made), !raises, "the body taken apart only when solidcore builds the band");
        assert_eq!(lip.record(), want.record(), "raises: {raises}");
    }
    // A band that is not a closed solid (its bottom face taken away) is refused as solidcore
    // refuses its own, never taken as the lip.
    let (_, open) = unstitch(&want, &[Vec3::new(0.0, 0.0, 0.0)]).unwrap();
    let open = open.expect("the faces left");
    assert!(!open.validity().is_empty(), "an open band");
    let kernel = Arc::new(Bands { answer: Answer::Open(Box::new(open)), asked: Mutex::new(Vec::new()) });
    let held = Body::held(Arc::new(Held(sh.clone())));
    let refused = api::asked::with(kernel, || raise_band(&held, at, 1.0, 1.5, false)).expect_err("an open band is refused");
    assert!(refused.to_string().contains("raising a band: shell 0 is open"), "{refused}");
}

/// The circular rim extends beyond the display mesh's straight boundary chords.
#[test]
fn raise_band_on_exact_rim_beyond_display_chord() {
    let ring = Region2 { outer: Loop2::circle(Vec2::ZERO, 20.0), holes: vec![Loop2::circle(Vec2::ZERO, 18.0)] };
    let body = extrude(&Plane::XY, &[ring], 0.0, 10.0).unwrap().pop().unwrap();
    // Use the old picker's chord tolerance to locate a gap between its polygon and the circle.
    let mesh = body.mesh(&MeshTolerance::chord((body.size() * 1e-3).max(1e-3))).unwrap();
    let midpoint = mesh
        .triangles
        .iter()
        .filter_map(|t| mesh.tri(t))
        .flat_map(|[a, b, c]| [(a, b), (b, c), (c, a)])
        .filter(|(a, b)| [a, b].iter().all(|p| (p.z - 10.0).abs() < 1e-8 && (p.x * p.x + p.y * p.y - 400.0).abs() < 1e-6))
        .map(|(a, b)| (a + b) * 0.5)
        .min_by(|a, b| (a.x * a.x + a.y * a.y).total_cmp(&(b.x * b.x + b.y * b.y)))
        .unwrap();
    let radius = (midpoint.x * midpoint.x + midpoint.y * midpoint.y).sqrt();
    assert!(radius < 19.999, "the display chord must leave a gap");
    let pick_radius = (20.0 + radius) * 0.5;
    let at = Vec3::new(midpoint.x * pick_radius / radius, midpoint.y * pick_radius / radius, 10.0);
    let lip = raise_band(&body, at, 0.5, 2.0, true).unwrap();
    assert!(lip.validity().is_empty(), "{:?}", lip.validity());
    // Base: pi*(20²-18²)*10 = 760*pi. Outside band:
    // pi*(20²-19.5²)*2 = 39.5*pi. Total = 799.5*pi.
    let want = 799.5 * PI;
    let volume = measure(&lip).unwrap().volume;
    assert!(rel(volume, want) < 1e-5, "{volume} vs {want}");
}

/// Rounded picks and picks in an inner display chord gap retain the old reach.
#[test]
fn raise_band_within_legacy_rim_reach() {
    let ring = Region2 { outer: Loop2::circle(Vec2::ZERO, 20.0), holes: vec![Loop2::circle(Vec2::ZERO, 18.0)] };
    let body = extrude(&Plane::XY, &[ring], 0.0, 10.0).unwrap().pop().unwrap();
    let reach = (body.size() * 1e-3).max(1e-3);
    let mesh = body.mesh(&MeshTolerance::chord(reach)).unwrap();
    let midpoint = mesh
        .triangles
        .iter()
        .filter_map(|t| mesh.tri(t))
        .flat_map(|[a, b, c]| [(a, b), (b, c), (c, a)])
        .filter(|(a, b)| [a, b].iter().all(|p| (p.z - 10.0).abs() < 1e-8 && (p.x * p.x + p.y * p.y - 324.0).abs() < 1e-6))
        .map(|(a, b)| (a + b) * 0.5)
        .min_by(|a, b| (a.x * a.x + a.y * a.y).total_cmp(&(b.x * b.x + b.y * b.y)))
        .unwrap();
    let radius = (midpoint.x * midpoint.x + midpoint.y * midpoint.y).sqrt();
    assert!(radius < 17.999, "the inner display chord must leave a gap");
    let pick_radius = (18.0 + radius) * 0.5;
    assert!(18.0 - pick_radius < reach, "the chord gap must be within the old reach");
    let hole_gap = Vec3::new(midpoint.x * pick_radius / radius, midpoint.y * pick_radius / radius, 10.0);
    for at in [Vec3::new(19.0, 0.0, 10.0 + 0.5 * reach), hole_gap] {
        let lip = raise_band(&body, at, 0.5, 2.0, true).unwrap();
        assert!(lip.validity().is_empty(), "{:?}", lip.validity());
        // Base: pi*(20²-18²)*10 = 760*pi. Outside band:
        // pi*(20²-19.5²)*2 = 39.5*pi. Total = 799.5*pi.
        let want = 799.5 * PI;
        let volume = measure(&lip).unwrap().volume;
        assert!(rel(volume, want) < 1e-5, "pick {at:?}: {volume} vs {want}");
    }
}
