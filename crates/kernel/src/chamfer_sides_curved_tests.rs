//! Two-distance and distance-angle chamfers of curved edges: a circular rim between a planar
//! face and a cylinder or cone, convex (a cylinder's top) and concave (a boss's foot), and a
//! hole's rim. Each chamfer's cross-section is a triangle revolved about the axis, so its volume
//! is the triangle's area times the path of its centroid (Pappus).

use solidcraft_math::det::DetMath;
use std::f64::consts::PI;

use solidcraft_geom::Seg2Geom;
use solidcraft_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};

use crate::build::{box_solid, extrude};
use crate::extrude_tapered;
use crate::{Body, BoolOp, ChamferSide, boolean, chamfer, chamfer_sides};

const TOL: f64 = 1e-3;

fn volume(b: &Body) -> f64 {
    b.volume_at(TOL).unwrap()
}

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(1e-12)
}

/// A cylinder of radius 10 and height 20 standing on XY, its seam at `seam`.
fn cylinder(seam: f64) -> Body {
    let region = Region2 { outer: Loop2::circle_from(Vec2::ZERO, 10.0, seam), holes: vec![] };
    extrude(&Plane::XY, &[region], 0.0, 20.0).unwrap().pop().unwrap()
}

/// The volume of the ring swept by the triangle `(r, z)` corners about the Z axis.
fn ring(t: [(f64, f64); 3]) -> f64 {
    let [(r0, z0), (r1, z1), (r2, z2)] = t;
    let area = 0.5 * ((r1 - r0) * (z2 - z0) - (r2 - r0) * (z1 - z0)).abs();
    2.0 * PI * (r0 + r1 + r2) / 3.0 * area
}

fn sound(b: &Body) {
    assert!(b.validity().is_empty(), "{:?}", b.validity());
    assert_eq!(b.lumps().unwrap().len(), 1);
}

const RIM: Vec3 = Vec3 { x: 10.0, y: 0.0, z: 20.0 };

#[test]
fn cylinder_rim_by_two_distances() {
    for seam in [0.0, crate::build::SEAM_ANGLE] {
        let c = cylinder(seam);
        let base = volume(&c);
        // 2 across the top (the face facing up), 3 down the wall.
        let out = chamfer_sides(&c, &[RIM], 2.0, ChamferSide::Distance(3.0), false).unwrap();
        sound(&out);
        let removed = ring([(10.0, 20.0), (8.0, 20.0), (10.0, 17.0)]);
        assert!((removed - 56.0 * PI).abs() < 1e-9);
        assert!(rel(volume(&out), base - removed) < 1e-5, "seam {seam}: {} vs {}", volume(&out), base - removed);
        // Cone faces in place of the rim, as the equal chamfer's.
        assert_eq!(out.face_count(), chamfer(&c, &[RIM], 2.0).unwrap().face_count());
    }
}

#[test]
fn cylinder_rim_by_distance_and_angle() {
    let c = cylinder(0.0);
    let base = volume(&c);
    // 2 across the top at 30° from it: down the wall 2·tan 30° (the faces are square).
    let out = chamfer_sides(&c, &[RIM], 2.0, ChamferSide::Angle(30f64.to_radians()), false).unwrap();
    sound(&out);
    let d2 = 2.0 * 30f64.to_radians().det_tan();
    let expected = base - ring([(10.0, 20.0), (8.0, 20.0), (10.0, 20.0 - d2)]);
    assert!(rel(volume(&out), expected) < 1e-5, "{} vs {expected}", volume(&out));
}

#[test]
fn cylinder_rim_flipped() {
    let c = cylinder(0.0);
    let base = volume(&c);
    // Flipped: the wall is the first face, 2 down it and 3 across the top.
    let out = chamfer_sides(&c, &[RIM], 2.0, ChamferSide::Distance(3.0), true).unwrap();
    sound(&out);
    let expected = base - ring([(10.0, 20.0), (7.0, 20.0), (10.0, 18.0)]);
    assert!((base - expected - 54.0 * PI).abs() < 1e-9);
    assert!(rel(volume(&out), expected) < 1e-5, "{} vs {expected}", volume(&out));
    // At 60° from the wall: across the top 2·tan 60°.
    let out = chamfer_sides(&c, &[RIM], 2.0, ChamferSide::Angle(60f64.to_radians()), true).unwrap();
    let d2 = 2.0 * 60f64.to_radians().det_tan();
    let expected = base - ring([(10.0, 20.0), (10.0 - d2, 20.0), (10.0, 18.0)]);
    assert!(rel(volume(&out), expected) < 1e-5, "{} vs {expected}", volume(&out));
}

/// The bottom rim, as a box's bottom edge: the bottom faces down, so the wall is the first face.
#[test]
fn cylinder_bottom_rim_takes_the_wall_first() {
    let c = cylinder(0.0);
    let base = volume(&c);
    let out = chamfer_sides(&c, &[Vec3::new(10.0, 0.0, 0.0)], 2.0, ChamferSide::Distance(3.0), false).unwrap();
    sound(&out);
    let expected = base - ring([(10.0, 0.0), (7.0, 0.0), (10.0, 2.0)]);
    assert!(rel(volume(&out), expected) < 1e-5, "{} vs {expected}", volume(&out));
}

#[test]
fn equal_distances_are_unchanged() {
    let c = cylinder(0.0);
    let base = volume(&c);
    let equal = chamfer(&c, &[RIM], 2.0).unwrap();
    let expected = base - ring([(10.0, 20.0), (8.0, 20.0), (10.0, 18.0)]);
    assert!(rel(volume(&equal), expected) < 1e-5, "{} vs {expected}", volume(&equal));
    // Two equal distances, and 45° on square faces, are the same chamfer.
    for side in [ChamferSide::Distance(2.0), ChamferSide::Angle(PI / 4.0)] {
        let out = chamfer_sides(&c, &[RIM], 2.0, side, false).unwrap();
        assert!(rel(volume(&out), volume(&equal)) < 1e-7, "{side:?}: {} vs {}", volume(&out), volume(&equal));
        assert_eq!(out.face_count(), equal.face_count());
    }
}

/// A 40 × 40 × 10 plate with a hole of radius 5 through it at (20, 20).
fn holed_plate() -> Body {
    let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 40.0, 10.0)).unwrap();
    let hole = crate::build::cylinder(Vec3::new(20.0, 20.0, -5.0), Vec3::Z, 5.0, 20.0).unwrap();
    boolean(&plate, &hole, BoolOp::Cut).unwrap().unwrap()
}

/// What a chamfer `d` takes off the rim of a ball's pocket of radius `r` centred in a plate's
/// top, `gap` from the plate's side. At the depth `z` the chamfer's cone has the radius `r + d`
/// on the top falling to `r cos(t)` at `r sin(t)`, `d` from the rim round the ball's meridian
/// (`t = d / r`), and the ball `sqrt(r² − z²)`: their discs, both cut off at the side, summed
/// over the depth by Simpson's rule.
/// Test change (decision 99, scx PF5783): the foot on the ball is `d` along its meridian,
/// the section square to the rim, not the chord `d` (`t = 2 asin(d / 2r)`, the pin's law); the
/// foot on the plate's top is `d` from the rim in either law. Ball 5, 4 from the side: chamfer
/// 2.3 takes off 62.876847 mm³ (63.293350 with the chord), 3.1 109.668750 (110.738169).
fn open_pocket_chamfer(r: f64, gap: f64, d: f64) -> f64 {
    let disc = |rho: f64| {
        let past = if rho > gap { rho * rho * (gap / rho).det_acos() - gap * (rho * rho - gap * gap).sqrt() } else { 0.0 };
        std::f64::consts::PI * rho * rho - past
    };
    let (sin, cos) = (d / r).det_sin_cos();
    let n = 20_000;
    let step = r * sin / f64::from(n);
    (0..=n)
        .map(|i| {
            let weight = if i == 0 || i == n {
                1.0
            } else if i % 2 == 1 {
                4.0
            } else {
                2.0
            };
            let z = step * f64::from(i);
            let cone = r + d + (r * cos - r - d) * z / (r * sin);
            weight * step / 3.0 * (disc(cone) - disc((r * r - z * z).sqrt()))
        })
        .sum()
}

/// A plate 60 × 40 × 20 with a ball's pocket in its top, `gap` from each side of it in turn,
/// the rim chamfered at each of `sizes`: every one is a valid solid with as many faces as a
/// chamfer of 1, and takes off the closed form ([`open_pocket_chamfer`]).
fn chamfers_of_an_open_pocket(r: f64, gap: f64, sizes: &[f64]) {
    let plate = box_solid(Vec3::new(-30.0, -20.0, 0.0), Vec3::new(30.0, 20.0, 20.0)).unwrap();
    for (x, y) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
        let c = Vec3::new(x * (30.0 - gap), y * (20.0 - gap), 20.0);
        let pocketed = boolean(&plate, &crate::build::sphere(c, r).unwrap(), BoolOp::Cut).unwrap().unwrap();
        // a pick every 20 degrees takes each of the arcs the rim is split into
        let rim: Vec<Vec3> = (0..18)
            .map(|i| {
                let (sin, cos) = (f64::from(i) * 20.0 + 7.0).to_radians().det_sin_cos();
                c + Vec3::new(r * cos, r * sin, 0.0)
            })
            .filter(|p| p.x.abs() < 30.0 && p.y.abs() < 20.0)
            .collect();
        let faces = crate::chamfer(&pocketed, &rim, 1.0).unwrap().face_count();
        let before = crate::measure(&pocketed).unwrap().volume;
        for &d in sizes {
            let case = format!("ball {r}, {gap} from the side at ({x}, {y}), chamfer {d}");
            let b = crate::chamfer(&pocketed, &rim, d).unwrap_or_else(|e| panic!("{case}: {e}"));
            assert!(b.validity().is_empty(), "{case}: {:?}", b.validity());
            let (v, want) = (crate::measure(&b).unwrap().volume, before - open_pocket_chamfer(r, gap, d));
            assert!((v - want).abs() < 1e-5, "{case}: {v} vs {want}");
            assert_eq!(b.face_count(), faces, "{case}");
        }
    }
}

/// #32021: the rim of a ball's pocket that opens through a plate's side, chamfered at sizes
/// whose edge on the ball still ends on the side. Sizes scattered between ones that build were
/// refused as "not a closed solid".
/// Test change (decision 99, scx PF5783): each foot on the ball is `d` along its meridian,
/// not the chord `d` ([`open_pocket_chamfer`]).
#[test]
fn a_chamfer_of_a_ball_pocket_open_at_a_plate_s_side_builds_at_every_size() {
    chamfers_of_an_open_pocket(5.0, 4.0, &[2.3, 2.5, 2.75]);
    chamfers_of_an_open_pocket(7.5, 6.5, &[1.9, 2.2, 2.3, 2.5, 2.6, 2.8, 2.9, 3.0]);
    chamfers_of_an_open_pocket(8.0, 7.0, &[2.0, 3.0]);
    chamfers_of_an_open_pocket(10.0, 8.0, &[3.6, 4.0, 4.1, 4.2, 4.5, 4.6, 4.7, 4.9, 5.0, 5.1, 5.3, 5.5]);
}

#[test]
fn hole_rim() {
    let p = holed_plate();
    let base = volume(&p);
    let rim = Vec3::new(25.0, 20.0, 10.0);
    // 2 across the top, away from the hole, and 3 down its wall: a countersink.
    let out = chamfer_sides(&p, &[rim], 2.0, ChamferSide::Distance(3.0), false).unwrap();
    sound(&out);
    let removed = ring([(5.0, 10.0), (7.0, 10.0), (5.0, 7.0)]);
    assert!((removed - 34.0 * PI).abs() < 1e-9);
    assert!(rel(volume(&out), base - removed) < 1e-5, "{} vs {}", volume(&out), base - removed);
    // Flipped, at 30° from the hole's wall.
    let out = chamfer_sides(&p, &[rim], 2.0, ChamferSide::Angle(30f64.to_radians()), true).unwrap();
    sound(&out);
    let d2 = 2.0 * 30f64.to_radians().det_tan();
    let expected = base - ring([(5.0, 10.0), (5.0 + d2, 10.0), (5.0, 8.0)]);
    assert!(rel(volume(&out), expected) < 1e-5, "{} vs {expected}", volume(&out));
}

/// A concave rim: the foot of a boss of radius 5 standing 10 high on a 40 × 40 × 5 plate.
#[test]
fn boss_foot_fills() {
    let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 40.0, 5.0)).unwrap();
    let boss = crate::build::cylinder(Vec3::new(20.0, 20.0, 5.0), Vec3::Z, 5.0, 10.0).unwrap();
    let b = boolean(&plate, &boss, BoolOp::Union).unwrap().unwrap();
    let base = volume(&b);
    let foot = Vec3::new(25.0, 20.0, 5.0);
    // The equal chamfer fills a ring.
    let equal = chamfer(&b, &[foot], 2.0).unwrap();
    let filled = ring([(5.0, 5.0), (7.0, 5.0), (5.0, 7.0)]);
    assert!(rel(volume(&equal), base + filled) < 1e-5, "{} vs {}", volume(&equal), base + filled);
    // 2 across the plate (facing up), 3 up the boss.
    let out = chamfer_sides(&b, &[foot], 2.0, ChamferSide::Distance(3.0), false).unwrap();
    sound(&out);
    let filled = ring([(5.0, 5.0), (7.0, 5.0), (5.0, 8.0)]);
    assert!(rel(volume(&out), base + filled) < 1e-5, "{} vs {}", volume(&out), base + filled);
    // 2 up the boss at 30° from it.
    let out = chamfer_sides(&b, &[foot], 2.0, ChamferSide::Angle(30f64.to_radians()), true).unwrap();
    sound(&out);
    let d2 = 2.0 * 30f64.to_radians().det_tan();
    let filled = ring([(5.0, 5.0), (5.0 + d2, 5.0), (5.0, 7.0)]);
    assert!(rel(volume(&out), base + filled) < 1e-5, "{} vs {}", volume(&out), base + filled);
}

/// A frustum's top rim, between the top and a cone: the faces meet at 90° + the taper.
#[test]
fn cone_rim() {
    let taper = 10f64.to_radians();
    let region = Region2 { outer: Loop2::circle_from(Vec2::ZERO, 10.0, 0.0), holes: vec![] };
    let f = extrude_tapered(&Plane::XY, &region, 20.0, 1.0, -taper, crate::DraftCorner::default()).unwrap();
    let base = volume(&f);
    let top = 10.0 - 20.0 * taper.det_tan();
    let rim = Vec3::new(top, 0.0, 20.0);
    // Down the cone's slant, away from the top: (sin, −cos) of the taper.
    let down = |d: f64| (top + d * taper.det_sin(), 20.0 - d * taper.det_cos());
    // The cone is meshed less closely than the cylinder: compare what the chamfer takes away
    // (within the mesh's error, about 1e-3 of it at this tolerance).
    let out = chamfer_sides(&f, &[rim], 2.0, ChamferSide::Distance(3.0), false).unwrap();
    sound(&out);
    let removed = ring([(top, 20.0), (top - 2.0, 20.0), down(3.0)]);
    assert!(rel(base - volume(&out), removed) < 3e-3, "{} vs {removed}", base - volume(&out));
    // By an angle: the triangle edge–A–B has φ = 90° + taper at the edge and 40° at A.
    let a = 40f64.to_radians();
    let phi = PI / 2.0 + taper;
    let d2 = 2.0 * a.det_sin() / (phi + a).det_sin();
    let out = chamfer_sides(&f, &[rim], 2.0, ChamferSide::Angle(a), false).unwrap();
    sound(&out);
    let removed = ring([(top, 20.0), (top - 2.0, 20.0), down(d2)]);
    assert!(rel(base - volume(&out), removed) < 3e-3, "{} vs {removed}", base - volume(&out));
    // The equal chamfer, as before.
    let out = chamfer(&f, &[rim], 2.0).unwrap();
    let removed = ring([(top, 20.0), (top - 2.0, 20.0), down(2.0)]);
    assert!(rel(base - volume(&out), removed) < 3e-3, "{} vs {removed}", base - volume(&out));
}

/// A frustum of radius 6 falling to 3 over 4 up, standing on XY. Its top rim's faces meet at
/// `w` with `cos w = -0.6`, `sin w = 0.8`, so a chamfer 1 along one face at `a` from it is
/// `t = sin a / sin(w + a) = sin a / (0.8 cos a - 0.6 sin a)` along the other.
fn steep_frustum() -> Body {
    let region = Region2 { outer: Loop2::circle_from(Vec2::ZERO, 6.0, 0.0), holes: vec![] };
    extrude_tapered(&Plane::XY, &region, 4.0, 1.0, (-0.75f64).det_atan(), crate::DraftCorner::default()).unwrap()
}

/// The second setback of a chamfer 1 along one face of a wedge `w` (above) at `a` from it.
fn other_setback(a: f64) -> f64 {
    a.det_sin() / (0.8 * a.det_cos() - 0.6 * a.det_sin())
}

/// A cone's rim chamfered by an angle so small that the other setback is under a thousand edge
/// tolerances (0.0022 and 0.011), and just over (0.022): each is the angle asked. The section is
/// a triangle turned about the axis, down the cone along `(0.6, -0.8)`.
#[test]
fn a_cone_rim_keeps_a_small_angle() {
    let f = steep_frustum();
    let base = volume(&f);
    let rim = Vec3::new(3.0, 0.0, 4.0);
    for degrees in [0.1f64, 0.5, 1.0] {
        let a = degrees.to_radians();
        let t = other_setback(a);
        for (flip, triangle) in [(false, [(3.0, 4.0), (2.0, 4.0), (3.0 + 0.6 * t, 4.0 - 0.8 * t)]), (true, [(3.0, 4.0), (3.6, 3.2), (3.0 - t, 4.0)])]
        {
            let out = chamfer_sides(&f, &[rim], 1.0, ChamferSide::Angle(a), flip).unwrap();
            sound(&out);
            let (got, want) = (base - volume(&out), ring(triangle));
            assert!((got - want).abs() < 1e-5, "{degrees} {flip}: {got} vs {want}");
        }
    }
}

/// The same cone standing on a plate: the concave rim at its foot, of the same wedge, fills the
/// ring between the plate, 1 out from the rim, and the cone.
#[test]
fn a_cone_s_foot_keeps_a_small_angle() {
    let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 40.0, 5.0)).unwrap();
    let region = Region2 { outer: Loop2::circle_from(Vec2::new(20.0, 20.0), 6.0, 0.0), holes: vec![] };
    let up = Plane { origin: Vec3::new(0.0, 0.0, 5.0), ..Plane::XY };
    let boss = extrude_tapered(&up, &region, 4.0, 1.0, (-0.75f64).det_atan(), crate::DraftCorner::default()).unwrap();
    let b = boolean(&plate, &boss, BoolOp::Union).unwrap().unwrap();
    let base = volume(&b);
    let a = 0.1f64.to_radians();
    let t = other_setback(a);
    let out = chamfer_sides(&b, &[Vec3::new(26.0, 20.0, 5.0)], 1.0, ChamferSide::Angle(a), false).unwrap();
    sound(&out);
    let (got, want) = (volume(&out) - base, ring([(6.0, 5.0), (7.0, 5.0), (6.0 - 0.6 * t, 5.0 + 0.8 * t)]));
    assert!((got - want).abs() < 1e-5, "{got} vs {want}");
}

/// A cone with its tip at the centre of a ball of radius 5, inside it: they meet on the circle of
/// radius 3 at height 4. Chamfered 2 down the cone, to `(1.8, 2.4)`, 3 along it from the tip, at
/// `a` from it: the chamfer's line meets the ball `l` on, `9 + 6 l cos a + l^2 = 25`. What is
/// left is the cone below the foot, the frustum up to the ball at `(rho, z)` and the ball's cap
/// above it, of height `h = 5 - z`; the whole was `50 pi / 3`.
#[test]
fn a_cone_in_a_ball_keeps_a_small_angle() {
    let ball = crate::build::sphere(Vec3::ZERO, 5.0).unwrap();
    let cone = crate::build::revolve_about_axis(Vec3::ZERO, -Vec3::Z, &[[0.0, 0.0], [6.0, 8.0], [0.0, 8.0]]).pop().unwrap();
    let b = boolean(&ball, &cone, BoolOp::Intersect).unwrap().unwrap();
    let base = volume(&b);
    for degrees in [0.114591f64, 0.229183, 0.343773, 0.429715, 0.859407] {
        let a = degrees.to_radians();
        let (sin, cos) = (a.det_sin(), a.det_cos());
        let l = -3.0 * cos + (9.0 * cos * cos + 16.0).sqrt();
        let (rho, z) = (1.8 + l * (0.6 * cos - 0.8 * sin), 2.4 + l * (0.8 * cos + 0.6 * sin));
        let h = 5.0 - z;
        let left = PI / 3.0 * (1.8 * 1.8 * 2.4 + (z - 2.4) * (1.8 * 1.8 + 1.8 * rho + rho * rho) + h * h * (15.0 - h));
        let out = chamfer_sides(&b, &[Vec3::new(3.0, 0.0, 4.0)], 2.0, ChamferSide::Angle(a), true).unwrap();
        sound(&out);
        let (got, want) = (base - volume(&out), 50.0 * PI / 3.0 - left);
        assert!((got - want).abs() < 1e-5, "{degrees}: {got} vs {want}");
    }
}

/// A cylinder of radius `r` and height `1.2 r` under a cone falling from `r` to `r / 2` over
/// `0.8 r`. Their seams differ, so the rim where they meet is two arcs, whose measured wedges
/// need not agree to the last bits: both are chamfered at the one wedge they have.
///
/// Up the cone the faces run along `(-2.5, 4) / L`, `L = sqrt(22.25)`, and down the cylinder
/// along `(0, -1)`, in radius and height. The chamfer `c` up the cone and `y` down the cylinder
/// takes the triangle `(r, z)`, `(r, z - y)`, `(r - 2.5 c / L, z + 4 c / L)` turned about the
/// axis: of area `1.25 c y / L`, its centre at the radius `r - 2.5 c / (3 L)`.
#[test]
fn a_rim_of_two_arcs_between_a_cylinder_and_a_cone_keeps_a_short_setback() {
    let l = 22.25f64.sqrt();
    for r in [5.0, 10.0] {
        let z = 1.2 * r;
        let cylinder = crate::build::cylinder(Vec3::ZERO, Vec3::Z, r, z).unwrap();
        let section = [[0.0, 0.0], [r, 0.0], [r / 2.0, 0.8 * r], [0.0, 0.8 * r]];
        let cone = crate::build::revolve_about_axis(Vec3::new(0.0, 0.0, z), -Vec3::Z, &section).pop().unwrap();
        let b = boolean(&cylinder, &cone, BoolOp::Union).unwrap().unwrap();
        let base = volume(&b);
        let pick = Vec3::new(r * 0.5f64.det_cos(), r * 0.5f64.det_sin(), z);
        // 0.25 up the cone (the face facing up), and flipped, 0.25 down the cylinder
        for (flip, c, y) in [(false, 0.25, 0.00125), (true, 0.00125, 0.25)] {
            let out = chamfer_sides(&b, &[pick], 0.25, ChamferSide::Distance(0.00125), flip).unwrap();
            sound(&out);
            let want = ring([(r, z), (r, z - y), (r - 2.5 * c / l, z + 4.0 * c / l)]);
            let got = base - volume(&out);
            assert!((got - want).abs() < 1e-5, "{r} {flip}: {got} vs {want}");
        }
    }
}

/// A cylinder's seam is smooth: no edge there to chamfer. (The rim chamfers too large for the
/// faces, past the bottom, past the wall and of an elliptical rim are the rig's
/// fillets/2893-chamfer-* cases; the seam's place is the kernel's, so it stays here.)
#[test]
fn too_large_or_unsupported_is_refused() {
    let c = cylinder(0.0);
    assert!(chamfer_sides(&c, &[Vec3::new(10.0, 0.0, 10.0)], 2.0, ChamferSide::Distance(3.0), false).is_err());
}

/// The top loop of a plate with rounded corners: lines and quarter circles, planar and
/// cylindrical walls, chamfered all round (every edge of the loop picked).
#[test]
fn rounded_plate_top_loop() {
    let b = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
    let corners = [Vec3::new(0.0, 0.0, 5.0), Vec3::new(40.0, 0.0, 5.0), Vec3::new(40.0, 30.0, 5.0), Vec3::new(0.0, 30.0, 5.0)];
    let b = crate::fillet(&b, &corners, 5.0).unwrap();
    let base = volume(&b);
    let k = 5.0 * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
    let picks = [
        Vec3::new(20.0, 0.0, 10.0),
        Vec3::new(40.0, 15.0, 10.0),
        Vec3::new(20.0, 30.0, 10.0),
        Vec3::new(0.0, 15.0, 10.0),
        Vec3::new(k, k, 10.0),
        Vec3::new(40.0 - k, k, 10.0),
        Vec3::new(40.0 - k, 30.0 - k, 10.0),
        Vec3::new(k, 30.0 - k, 10.0),
    ];
    // Every pick is taken on the plate as given: cutting the lines first used to leave the arcs'
    // picks nearest to the new chamfer faces' edges, which were cut instead (corner wedges).
    let out = chamfer_sides(&b, &picks, 2.0, ChamferSide::Distance(3.0), false).unwrap();
    sound(&out);
    // 100 of straight sides with the triangle (2 × 3) and four quarter rings about the corners.
    let removed = 100.0 * 3.0 + ring([(5.0, 10.0), (3.0, 10.0), (5.0, 7.0)]);
    assert!(rel(base - volume(&out), removed) < 2e-3, "{} vs {removed}", base - volume(&out));
    // Flipped: 2 down the walls, 3 across the top.
    let out = chamfer_sides(&b, &picks, 2.0, ChamferSide::Distance(3.0), true).unwrap();
    sound(&out);
    let removed = 100.0 * 3.0 + ring([(5.0, 10.0), (2.0, 10.0), (5.0, 8.0)]);
    assert!(rel(base - volume(&out), removed) < 2e-3, "{} vs {removed}", base - volume(&out));
    // Equal distances: as the equal chamfer.
    let equal = chamfer(&b, &picks, 2.0).unwrap();
    let out = chamfer_sides(&b, &picks, 2.0, ChamferSide::Distance(2.0), false).unwrap();
    assert!(rel(volume(&out), volume(&equal)) < 1e-9);
}

/// A smooth oval of four cubic Béziers (no lines or arcs) round the origin, 40 × 28, extruded 10.
fn bezier_oval() -> (Body, f64) {
    let (a, b, k) = (20.0, 14.0, 0.5523);
    let q = |x: f64, y: f64| Vec2::new(x, y);
    let segs = vec![
        Seg2::Cubic { p0: q(a, 0.0), p1: q(a, b * k), p2: q(a * k, b), p3: q(0.0, b) },
        Seg2::Cubic { p0: q(0.0, b), p1: q(-a * k, b), p2: q(-a, b * k), p3: q(-a, 0.0) },
        Seg2::Cubic { p0: q(-a, 0.0), p1: q(-a, -b * k), p2: q(-a * k, -b), p3: q(0.0, -b) },
        Seg2::Cubic { p0: q(0.0, -b), p1: q(a * k, -b), p2: q(a, -b * k), p3: q(a, 0.0) },
    ];
    let perimeter = segs.iter().map(Seg2::length).sum();
    let region = Region2 { outer: Loop2 { segs }, holes: vec![] };
    (extrude(&Plane::XY, &[region], 0.0, 10.0).unwrap().pop().unwrap(), perimeter)
}

/// The volume a chamfer `across` the top and `down` the wall takes off a convex outline of length
/// `perimeter` extruded square: at depth h the wall moves in by w = across·(1 − h/down), and the
/// strip between a convex loop and its offset by w has area perimeter·w − π w².
fn rim_volume(perimeter: f64, across: f64, down: f64) -> f64 {
    perimeter * across * down / 2.0 - PI * across * across * down / 3.0
}

#[test]
fn spline_outline_rim_by_two_distances() {
    let (oval, perimeter) = bezier_oval();
    let base = volume(&oval);
    // The whole rim, as a pick takes it: the four Béziers' tangent chain.
    let rim = crate::tangent_chain(&oval, &[Vec3::new(14.6, 10.2, 10.0)]).unwrap();
    assert_eq!(rim.len(), 4);
    // 1 across the top, 7 down the wall; flipped, 1 down the wall and 7 across the top.
    for (flip, across, down) in [(false, 1.0, 7.0), (true, 7.0, 1.0)] {
        let out = chamfer_sides(&oval, &rim, 1.0, ChamferSide::Distance(7.0), flip).unwrap();
        sound(&out);
        let expected = base - rim_volume(perimeter, across, down);
        assert!(rel(volume(&out), expected) < 1e-4, "flip {flip}: {} vs {expected}", volume(&out));
    }
    // By an angle: 2 across the top at 60° from it, 2·tan 60° down the square wall.
    let out = chamfer_sides(&oval, &rim, 2.0, ChamferSide::Angle(60f64.to_radians()), false).unwrap();
    sound(&out);
    let expected = base - rim_volume(perimeter, 2.0, 2.0 * 60f64.to_radians().det_tan());
    assert!(rel(volume(&out), expected) < 1e-4, "{} vs {expected}", volume(&out));
}

/// scx's sphere-ended pin (scx-blend `sc_curved_chamfers::sphere_ended_pin`), standing on Z: a
/// cylinder of radius 2 from z = -6 to z = 2 + √5, where it meets the sphere of radius 3 about
/// (0, 0, 2), which caps it at z = 5.
fn sphere_ended_pin() -> Body {
    let p = Vec2::new;
    let end = 2.0 + 5f64.sqrt();
    let start = 5f64.sqrt().det_atan2(2.0);
    let segs = vec![
        Seg2::Line { a: p(0.0, -6.0), b: p(2.0, -6.0) },
        Seg2::Line { a: p(2.0, -6.0), b: p(2.0, end) },
        Seg2::Arc { center: p(0.0, 2.0), radius: 3.0, start, sweep: PI / 2.0 - start },
        Seg2::Line { a: p(0.0, 5.0), b: p(0.0, -6.0) },
    ];
    let region = Region2 { outer: Loop2 { segs }, holes: vec![] };
    // The right plane: sketch x is +Y, sketch y is +Z, so the cap faces up.
    crate::revolve(&Plane::YZ, &[region], Vec2::ZERO, Vec2::Y, 2.0 * PI).unwrap().pop().unwrap()
}

/// The volume a chamfer `d` round the sphere at the angle `a` to it takes off the sphere-ended pin,
/// where its line starts into the material and leaves through the cylinder: the ball's slice down to
/// the chamfer's end on it, and the cylinder from there, less the cone the chamfer leaves.
fn taken_at_the_sizes_asked(d: f64, a: f64) -> f64 {
    let up = 5f64.sqrt();
    // From the axis, about the sphere's middle: the rim, and the chamfer's end on the sphere.
    let foot = 2f64.det_atan2(up) - d / 3.0;
    let (rho, z) = (3.0 * foot.det_sin(), 3.0 * foot.det_cos());
    // The line runs down from the sphere's tangent there, which falls at `foot`, by `a` more.
    let low = z - (2.0 - rho) * (foot + a).det_tan();
    assert!(low < up, "the line leaves through the cylinder");
    let ball = PI * (9.0 * (z - up) - (z.det_powi(3) - up.det_powi(3)) / 3.0);
    ball + PI * 4.0 * (up - low) - PI * (z - low) / 3.0 * (rho * rho + 2.0 * rho + 4.0)
}

/// A shallow distance-and-angle chamfer of the sphere-ended pin's rim (scx CHS1, PF4823): no
/// chamfer of the asked sizes fits the sphere's curve, so scx makes the pin's chamfer measured on
/// the straight section. It is refused with both sizes, the one it would come out at being that of
/// scx's closed form, and with the rim as its place.
/// Test change (decision 99, scx PF5783): the built distance is measured as every
/// chamfer distance on a curved face now is, along the face's section from the edge: on the
/// sphere the arc `3 (atan2(2, √5) − phi)` from the rim to the foot, where it was the chord. The
/// chamfer built is the same; only its distance as named moves: 0.3 at 5° is built at
/// 0.321032 mm (the chord 0.320879), 1 at 5° at 1.333378 (1.322430), 1 at 15° at 1.706963
/// (1.684030); the angles built (10.369169° at 0.3 at 5°) are the same in either law.
/// Test change (r46): scx now builds the sizes asked wherever they fit, and says nothing. From its
/// end `d` round the sphere the chord back to the rim is `d / 6` off the tangent, so a steeper line
/// goes into the pin and out through the cylinder: 5° against 2.9° at 0.3, 15° against 9.5° at 1.
/// Those two take off [`taken_at_the_sizes_asked`]. At 1 and 5° the line passes outside the rim and no
/// such chamfer exists.
/// Test change (decision 225): that one is refused; it was built at another size with a warning.
#[test]
fn a_chamfer_built_on_its_straight_section_is_refused_with_the_sizes_built_and_asked() {
    let pin = sphere_ended_pin();
    let end = 2.0 + 5f64.sqrt();
    let (s1, c1) = (1f64.det_sin(), 1f64.det_cos());
    let rim = Vec3::new(2.0 * c1, 2.0 * s1, end);
    // The sphere is the rim's face facing up most, so it is the first face (`flip` false): the
    // distance and the angle are measured on it, as scx's test asks them.
    for (d, degrees) in [(0.3, 5.0_f64), (1.0, 5.0), (1.0, 15.0)] {
        let what = format!("{d} at {degrees} degrees");
        let a = degrees.to_radians();
        let _ = crate::take_feature_notices();
        let made = chamfer_sides(&pin, &[rim], d, ChamferSide::Angle(a), false);
        let notices = crate::take_feature_notices();
        if a > d / 6.0 {
            let out = made.unwrap();
            sound(&out);
            assert!(notices.is_empty(), "{what}: built as asked: {notices:?}");
            let volume = |b: &Body| crate::measure(b).unwrap().volume;
            let (took, want) = (volume(&pin) - volume(&out), taken_at_the_sizes_asked(d, a));
            assert!((took - want).abs() < 5e-6, "{what}: took {took} of {want}");
            continue;
        }
        // The built sizes in closed form (scx-blend `a_shallow_angle_on_the_sphere_that_folds_on_
        // its_curve_keeps_the_straight_section`), in the section's (axial, radial) plane: the
        // point standing off the cylinder and the sphere by the chamfer's feet, the sphere's foot
        // `on_sphere`, the cylinder's `(x, 2)`; built: the arc of the sphere's section from the
        // rim (end, 2) to the sphere's foot, 3 times the turn between them about (2, 0), and the
        // chamfer line's angle to the sphere's tangent there.
        let wedge = (-2.0f64 / 3.0).det_acos();
        let (s, c) = (wedge.det_sin(), wedge.det_cos());
        let on_cylinder = d * a.det_sin() / (wedge + a).det_sin();
        let (r_s, r_c) = ((on_cylinder - d * c) / s, (d - on_cylinder * c) / s);
        let height = 2.0 - r_c;
        let x = 2.0 + ((3.0 - r_s) * (3.0 - r_s) - height * height).sqrt();
        let out_to = 3.0 / (3.0 - r_s);
        let on_sphere = [2.0 + (x - 2.0) * out_to, height * out_to];
        let phi = on_sphere[1].det_atan2(on_sphere[0] - 2.0);
        let built_d = 3.0 * (2.0f64.det_atan2(end - 2.0) - phi);
        let (sp, cp) = (phi.det_sin(), phi.det_cos());
        let line = [x - on_sphere[0], 2.0 - on_sphere[1]];
        let built_a = (-(line[0] * cp + line[1] * sp)).det_atan2(-line[0] * sp + line[1] * cp).to_degrees();
        assert!(notices.is_empty(), "{what}: refused, with no warning beside it: {notices:?}");
        let refused = made.map(|_| ()).unwrap_err();
        assert!(matches!(refused.peeled(), crate::KernelError::TooLarge(_)), "{what}: {refused}");
        let place = refused.location().unwrap_or_else(|| panic!("{what}: no place: {refused}"));
        let point = place.point.unwrap_or_else(|| panic!("{what}: no point: {place:?}"));
        assert!((point[0].det_hypot(point[1]) - 2.0).abs() < 1e-6 && (point[2] - end).abs() < 1e-6, "{what}: on the rim: {point:?}");
        assert!(place.edge.as_ref().is_some_and(|e| e.index.is_some()), "{what}: the rim is marked: {place:?}");
        // "... allow, at the edge at (x, y, z): it would come out at <d> mm, <a>° instead of <d> mm, <a>°"
        let sizes = |text: &str| -> (f64, f64) {
            let (mm, deg) = text.split_once(" mm, ").unwrap_or_else(|| panic!("{what}: {text}"));
            (mm.parse().unwrap(), deg.trim_end_matches('°').parse().unwrap())
        };
        let words = refused.to_string();
        let (_, rest) =
            words.split_once("larger than the faces beside its edges allow, at the edge at (").unwrap_or_else(|| panic!("{what}: {words}"));
        let (_, rest) = rest.split_once("): it would come out at ").unwrap_or_else(|| panic!("{what}: {words}"));
        let (built, asked) = rest.split_once(" instead of ").unwrap();
        // Shown to 6 decimals: within half a unit of the last.
        let ((bd, ba), (ad, aa)) = (sizes(built), sizes(asked));
        assert!((ad - d).abs() <= 5e-7 && (aa - degrees).abs() <= 5e-7, "{what}: asked {asked}");
        assert!((bd - built_d).abs() <= 5e-7 && (ba - built_a).abs() <= 5e-7, "{what}: built {built}, wants {built_d} mm, {built_a}°");
        assert!((bd - d).abs() > 1e-3 || (ba - degrees).abs() > 1e-3, "{what}: built at another size than asked");
    }
}
