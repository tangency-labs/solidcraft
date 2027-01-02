use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use std::cell::Cell;
use std::f64::consts::PI;

use solidcore_record::brep::{self, Curve, Surface};
use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};

use crate::*;

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(1e-12)
}

fn rect(w: f64, h: f64) -> Region2 {
    Region2 { outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(w, 0.0), Vec2::new(w, h), Vec2::new(0.0, h)]), holes: vec![] }
}

#[test]
fn box_extrude_measures() {
    let b = extrude(&Plane::XY, &[rect(40.0, 30.0)], 0.0, 20.0).unwrap().pop().unwrap();
    let m = measure(&b).unwrap();
    assert!(rel(m.volume, 24000.0) < 1e-9, "{}", m.volume);
    assert!(rel(m.area, 5200.0) < 1e-9);
    assert_eq!((m.faces, m.edges, m.vertices), (6, 12, 8));
    assert_eq!((m.merged.faces, m.merged.edges, m.merged.vertices), (6, 12, 8));
    assert!(m.centroid.dist(Vec3::new(20.0, 15.0, 10.0)) < 1e-6);
}

#[test]
fn cylinder_measures_match_analytic() {
    let b = extrude(&Plane::XY, &[Region2 { outer: Loop2::circle(Vec2::ZERO, 15.0), holes: vec![] }], 0.0, 50.0).unwrap().pop().unwrap();
    let m = measure(&b).unwrap();
    let v = PI * 225.0 * 50.0;
    let a = 2.0 * PI * 225.0 + 2.0 * PI * 15.0 * 50.0;
    assert!(rel(m.volume, v) < 5e-4, "{} vs {v}", m.volume);
    assert!(rel(m.area, a) < 5e-4, "{} vs {a}", m.area);
    // Two closed circles and the side's seam (the ladder's count: each whole curve once, and each
    // cylinder's seam); a vertex on each circle.
    assert_eq!((m.merged.faces, m.merged.edges, m.merged.vertices), (3, 3, 2), "{:?}", m.merged);
    assert_eq!(m.merged.face_types.get("cylinder"), Some(&1));
}

#[test]
fn extrude_on_other_planes_and_offsets() {
    let b = extrude(&Plane::XZ, &[rect(10.0, 5.0)], -2.0, 3.0).unwrap().pop().unwrap();
    let m = measure(&b).unwrap();
    assert!(rel(m.volume, 250.0) < 1e-9);
    // XZ normal is +Y: the body spans y in [-2, 3].
    assert!((m.bbox.min.y + 2.0).abs() < 1e-6 && (m.bbox.max.y - 3.0).abs() < 1e-6, "{:?}", m.bbox);
}

/// A profile is refused as having no area only when it is no wider than the kernel's zone
/// tolerance: a square twice the tolerance across (a loft's small top, #32258) is a profile, one
/// the tolerance across is not.
#[test]
fn a_profile_twice_the_tolerance_across_has_area() {
    let tol = solidcore_ops::sweep::zone_tolerance().unwrap();
    assert!(crate::build::region_ok(&rect(2.0 * tol, 2.0 * tol)).is_ok());
    // Half the tolerance across, clear of the bound: no area.
    let half = crate::build::region_ok(&rect(0.5 * tol, 0.5 * tol));
    assert!(matches!(&half, Err(KernelError::Invalid(m)) if m == "profile has no area"), "{half:?}");
    // Exactly the tolerance across, with a corner at the origin: its area rounds to the
    // tolerance's square, which is refused (`<=`).
    let at = crate::build::region_ok(&rect(tol, tol));
    assert!(matches!(&at, Err(KernelError::Invalid(m)) if m == "profile has no area"), "{at:?}");
}

#[test]
fn region_with_hole() {
    let r = Region2 { outer: rect(40.0, 30.0).outer, holes: vec![Loop2::circle(Vec2::new(20.0, 15.0), 5.0).reversed()] };
    let b = extrude(&Plane::XY, &[r], 0.0, 10.0).unwrap().pop().unwrap();
    let m = measure(&b).unwrap();
    assert!(rel(m.volume, (1200.0 - PI * 25.0) * 10.0) < 5e-4, "{}", m.volume);
}

#[test]
fn through_cut_preserves_a_larger_blind_pocket() {
    let plate = box_solid(Vec3::new(-30.0, -28.0, 0.0), Vec3::new(60.0, 22.0, 8.0)).unwrap();
    let pocket = cylinder(Vec3::ZERO, Vec3::Z, 11.0, 6.0).unwrap();
    let through = cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 9.5, 10.0).unwrap();
    let expected = 90.0 * 50.0 * 8.0 - PI * 11.0_f64.det_powi(2) * 6.0 - PI * 9.5_f64.det_powi(2) * 2.0;
    for reverse in [false, true] {
        let (first, second) = if reverse { (&through, &pocket) } else { (&pocket, &through) };
        let cut = boolean(&plate, first, BoolOp::Cut).unwrap().unwrap();
        let result = boolean(&cut, second, BoolOp::Cut).unwrap().unwrap();
        let m = measure(&result).unwrap();
        assert!(rel(m.volume, expected) < 5e-4, "reverse={reverse}: {} vs {expected}", m.volume);
        assert_eq!(m.merged.faces, 9);
        assert!(!result.mesh(&crate::MeshTolerance::chord(0.01)).unwrap().contains(Vec3::new(10.0, 0.0, 3.0)));
    }
}

#[test]
fn join_a_cylinder_on_its_chamfered_top() {
    for seam in [0.0, crate::build::SEAM_ANGLE] {
        let region = Region2 { outer: Loop2::circle_from(Vec2::ZERO, 10.0, seam), holes: vec![] };
        let base = extrude(&Plane::XY, &[region], 0.0, 20.0).unwrap().pop().unwrap();
        let base = chamfer(&base, &[Vec3::new(10.0, 0.0, 20.0)], 2.0).unwrap();
        let region = Region2 { outer: Loop2::circle_from(Vec2::new(0.0, -3.774758283725534e-15), 8.0, seam), holes: vec![] };
        let plane = Plane { origin: Vec3::new(0.0, 0.0, 20.000000000000007), ..Plane::XY };
        let tool = extrude(&plane, &[region], 0.0, 5.0).unwrap().pop().unwrap();
        let expected = measure(&base).unwrap().volume + PI * 64.0 * 5.0;
        let joined = boolean(&base, &tool, BoolOp::Union).unwrap().unwrap();
        assert!(rel(measure(&joined).unwrap().volume, expected) < 5e-4);
        assert_eq!(joined.lumps().unwrap().len(), 1);
    }
}

/// A thin tube (walls 4 to 5) with a bar joined across its top: the bar rests on the rim.
fn tube_with_a_bar_on_top() -> Body {
    let outer = cylinder(Vec3::ZERO, Vec3::Z, 5.0, 10.0).unwrap();
    let bore = cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 4.0, 12.0).unwrap();
    let tube = boolean(&outer, &bore, BoolOp::Cut).unwrap().unwrap();
    let bar = box_solid(Vec3::new(-4.3, -2.4, 10.0), Vec3::new(4.3, -0.8, 14.0)).unwrap();
    boolean(&tube, &bar, BoolOp::Union).unwrap().unwrap()
}

/// T-5609: a chamfer of the tube's outer top rim narrower than the wall builds with the bar
/// joined on the rim kept; one as wide as the wall (or wider) leaves the bar touching the tube
/// along a line, and is refused naming why, never built with the bar taken away.
#[test]
fn chamfer_never_removes_a_joined_bar() {
    let body = tube_with_a_bar_on_top();
    let before = measure(&body).unwrap().volume;
    let rim = [Vec3::new(0.0, 5.0, 10.0)];
    for d in [0.5, 0.99] {
        let b = chamfer_carrying_face(&body, &rim, d).unwrap_or_else(|e| panic!("{d}: {e}"));
        let m = measure(&b).unwrap();
        assert!((m.bbox.max.z - 14.0).abs() < 1e-6, "{d}: the bar is gone: {:?}", m.bbox);
        assert!(b.contains(Vec3::new(0.0, -1.6, 12.0)), "{d}: the bar is gone");
        // what a chamfer of the whole rim takes at most: its triangle d²/2 round the rim
        let most = 0.5 * d * d * 2.0 * PI * 5.0;
        assert!(m.volume < before && m.volume > before - most, "{d}: {} of {before}", m.volume);
    }
    for d in [1.0, 1.2] {
        let e = chamfer_carrying_face(&body, &rim, d).map(|_| ()).unwrap_err().to_string();
        assert!(e.contains("would take off part of the body beyond its sheet"), "{d}: {e}");
    }
}

/// #32370: a round wider than a thin disc's side rolls past it onto the bottom face, taking off
/// the side face whole with its bottom edge. That edge lies outside the box of the round's own
/// edges once the disc is tilted off the world axes, yet the round cuts the side face: it is
/// the round's to take, not a part standing on it, and the round builds tilted as it does level.
#[test]
fn round_past_a_thin_tilted_disc_side_builds() {
    let (r, h, rf) = (23.0, 1.5, 2.0);
    // The round's centre lies rf in from the side and rf below the top, so rf - h = 0.5 below
    // the bottom face (u is the height above the centre: u = z + 0.5). Past the side's
    // inner radius a = r - rf the body keeps rho <= a + s(u), s = sqrt(rf² - u²), u in [0.5, 2]:
    // V = pi a² h + pi (2 a S1 + S2), S1 = int s du = [u s / 2 + rf² / 2 asin(u / rf)],
    // S2 = int s² du = [rf² u - u³ / 3].
    let a = r - rf;
    let (u0, u1) = (rf - h, rf);
    let s1 = |u: f64| 0.5 * u * (rf * rf - u * u).sqrt() + 0.5 * rf * rf * (u / rf).det_asin();
    let s2 = |u: f64| rf * rf * u - u * u * u / 3.0;
    let want = PI * a * a * h + PI * (2.0 * a * (s1(u1) - s1(u0)) + (s2(u1) - s2(u0)));
    let seam = crate::build::SEAM_ANGLE;
    // tilted about the line square to where the side's circles start (so a sample of the
    // bottom circle lands on its lowest point), and at the 44° of the design in the issue
    for (axis, angle) in [(Vec3::new(-seam.det_sin(), seam.det_cos(), 0.0), 0.5), (Vec3::Y, 44.0_f64.to_radians()), (Vec3::ZERO, 0.0)] {
        let disc = cylinder(Vec3::ZERO, Vec3::Z, r, h).unwrap();
        let disc = transform(&disc, Vec3::new(80.0, 0.0, -40.0), Vec3::ZERO, axis, angle).unwrap();
        // the top rim's point (r, 0, h), turned as `transform` turns it (Rodrigues)
        let (k, p) = (axis.normalized().unwrap_or(Vec3::Z), Vec3::new(r, 0.0, h));
        let turned = p * angle.det_cos() + k.cross(p) * angle.det_sin() + k * (k.dot(p) * (1.0 - angle.det_cos()));
        let rim = [Vec3::new(80.0, 0.0, -40.0) + turned];
        let f = fillet(&disc, &rim, rf).unwrap_or_else(|e| panic!("{axis:?} {angle}: {e}"));
        let m = measure(&f).unwrap();
        assert!(rel(m.volume, want) < 1e-6, "{axis:?} {angle}: {} vs {want}", m.volume);
        assert!(f.validity().is_empty(), "{axis:?} {angle}: {:?}", f.validity());
    }
}

/// #31988: a hole whose side runs along a pocket wall leaning 2e-6 into it over 4 mm, where the
/// wall runs into an exact R1 round (a cylinder, as an extruded sketch arc is), cuts to a valid
/// solid, as it does with the wall exactly parallel. The hole only shaves the 2e-6 lean off the
/// pocket's side, so the volume is the block's less the pocket's and the hole's within it.
#[test]
fn a_hole_along_a_pocket_wall_leaning_a_hair_into_it_at_an_exact_round_cuts() {
    let (r, block, height, inside) = (7.55, 30.0, 100.0, 21.5);
    for lean in [0.0, 2e-6] {
        let top = -r + lean;
        let pocket = Loop2 {
            segs: vec![
                Seg2::Line { a: Vec2::new(-r, -2.0), b: Vec2::new(top, 2.0) },
                Seg2::Arc { center: Vec2::new(top - 1.0, 2.0), radius: 1.0, start: 0.0, sweep: PI / 2.0 },
                Seg2::Line { a: Vec2::new(top - 1.0, 3.0), b: Vec2::new(-11.0, 3.0) },
                Seg2::Line { a: Vec2::new(-11.0, 3.0), b: Vec2::new(-11.0, -2.0) },
                Seg2::Line { a: Vec2::new(-11.0, -2.0), b: Vec2::new(-r, -2.0) },
            ],
        };
        let h = block / 2.0;
        let square = Loop2::polygon(&[Vec2::new(-h, -h), Vec2::new(h, -h), Vec2::new(h, h), Vec2::new(-h, h)]);
        let section = Region2 { outer: square, holes: vec![pocket.reversed()] };
        let body = extrude_planar_regions(&Plane::XY, &[section], -height / 2.0, height / 2.0).unwrap();
        let hole = cylinder(Vec3::new(0.0, 16.0, 25.0), -Vec3::Y, r, 22.5).unwrap();
        let cut = boolean(&body, &hole, BoolOp::Cut).unwrap_or_else(|e| panic!("lean {lean}: {e}")).unwrap();
        assert!(cut.validity().is_empty(), "lean {lean}: {:?}", cut.validity());
        let pocket_area = (11.0 - r) * 5.0 - (1.0 - PI / 4.0);
        let want = block * block * height - pocket_area * height - PI * r * r * inside;
        let m = measure(&cut).unwrap();
        assert!(rel(m.volume, want) < 1e-6, "lean {lean}: {} vs {want}", m.volume);
    }
}

#[test]
fn box_fillet_cut_volume() {
    let b = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0)).unwrap();
    let f = fillet(&b, &[Vec3::new(0.0, 0.0, 10.0)], 3.0).unwrap();
    let mf = measure(&f).unwrap();
    let expect_f = 24000.0 - (9.0 - PI * 9.0 / 4.0) * 20.0;
    assert!(rel(mf.volume, expect_f) < 1e-4, "{} vs {expect_f}", mf.volume);
    assert_eq!(mf.merged.faces, 7);
    let hole = cylinder(Vec3::new(20.0, 15.0, -5.0), Vec3::Z, 5.0, 30.0).unwrap();
    let cut = boolean(&f, &hole, BoolOp::Cut).unwrap().unwrap();
    let mc = measure(&cut).unwrap();
    let expect = expect_f - PI * 25.0 * 20.0;
    assert!(rel(mc.volume, expect) < 1e-3, "{} vs {expect}", mc.volume);
}

#[test]
fn union_and_intersect() {
    let a = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let b = box_solid(Vec3::new(5.0, 5.0, 5.0), Vec3::new(15.0, 15.0, 15.0)).unwrap();
    let u = boolean(&a, &b, BoolOp::Union).unwrap().unwrap();
    assert!(rel(measure(&u).unwrap().volume, 2000.0 - 125.0) < 1e-6);
    let i = boolean(&a, &b, BoolOp::Intersect).unwrap().unwrap();
    assert!(rel(measure(&i).unwrap().volume, 125.0) < 1e-6);
}

#[test]
fn revolve_washer_and_sphere() {
    let r =
        Region2 { outer: Loop2::polygon(&[Vec2::new(10.0, 0.0), Vec2::new(15.0, 0.0), Vec2::new(15.0, 5.0), Vec2::new(10.0, 5.0)]), holes: vec![] };
    let b = revolve(&Plane::XZ, std::slice::from_ref(&r), Vec2::ZERO, Vec2::Y, 2.0 * PI).unwrap().pop().unwrap();
    let m = measure(&b).unwrap();
    let v = PI * (225.0 - 100.0) * 5.0;
    assert!(rel(m.volume, v) < 5e-4, "{} vs {v}", m.volume);
    let half = revolve(&Plane::XZ, &[r], Vec2::ZERO, Vec2::Y, PI).unwrap().pop().unwrap();
    assert!(rel(measure(&half).unwrap().volume, v / 2.0) < 5e-4);
    let s = sphere(Vec3::new(1.0, 2.0, 3.0), 10.0).unwrap();
    let ms = measure(&s).unwrap();
    assert!(rel(ms.volume, 4.0 / 3.0 * PI * 1000.0) < 1e-3, "{}", ms.volume);
}

#[test]
fn revolve_adjacent_profiles_on_the_axis() {
    // Two rectangles on the axis, revolved together: their merged outline keeps a vertex
    // where the shared edge met the axis. The swept axis pieces used to be zero-area faces,
    // and cutting the body's flat end out of another failed.
    let r = Region2 {
        outer: Loop2::polygon(&[
            Vec2::new(0.0, 0.0),
            Vec2::new(30.0, 0.0),
            Vec2::new(60.0, 0.0),
            Vec2::new(60.0, 20.0),
            Vec2::new(30.0, 20.0),
            Vec2::new(0.0, 20.0),
        ]),
        holes: vec![],
    };
    let b = revolve(&Plane::XZ, &[r], Vec2::ZERO, Vec2::X, 2.0 * PI).unwrap().pop().unwrap();
    assert!(rel(measure(&b).unwrap().volume, PI * 400.0 * 60.0) < 5e-4);
    let faces = b.faces(1e-3).unwrap();
    assert!(faces.iter().all(|f| f.area > 1e-6), "{:?}", faces.iter().map(|f| f.area).collect::<Vec<_>>());
    let disc = cylinder(Vec3::new(-1.0, 0.0, 0.0), Vec3::X, 40.0, 3.0).unwrap();
    let cut = boolean(&disc, &b, BoolOp::Cut).unwrap().unwrap();
    let want = PI * 1600.0 * 3.0 - PI * 400.0 * 2.0;
    assert!(rel(measure(&cut).unwrap().volume, want) < 1e-3, "{} vs {want}", measure(&cut).unwrap().volume);
}

/// #17516: a plate with a spline dome drawn against the axis (a line up the axis, a short line
/// to the spline's end, the spline down to the rim), as the sketch solver leaves it: the
/// spline's end and the short line's top 3.8e-9 mm past the axis. That is on the axis, so the
/// whole turn builds, with the volume pi times the integral of x^2 dy round the profile. The
/// same profile with the spline's end 1 mm past the axis crosses it and is refused before the
/// kernel builds anything.
#[test]
fn revolve_a_spline_dome_ending_a_hair_past_the_axis() {
    let profile = |x: f64| Region2 {
        outer: Loop2 {
            segs: vec![
                Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(50.0, 0.0) },
                Seg2::Line { a: Vec2::new(50.0, 0.0), b: Vec2::new(50.0, 2.4) },
                Seg2::Cubic { p0: Vec2::new(50.0, 2.4), p1: Vec2::new(35.0, 2.4), p2: Vec2::new(16.0, 8.5), p3: Vec2::new(x, 8.5) },
                Seg2::Line { a: Vec2::new(x, 8.5), b: Vec2::new(0.0, 2.4) },
                Seg2::Line { a: Vec2::new(0.0, 2.4), b: Vec2::new(0.0, 0.0) },
            ],
        },
        holes: vec![],
    };
    let b = revolve(&Plane::XZ, &[profile(-3.8e-9)], Vec2::ZERO, Vec2::Y, 2.0 * PI).unwrap().pop().unwrap();
    let volume = measure(&b).unwrap().volume;
    assert!(rel(volume, 33608.582428514645) < 1e-7, "{volume}");
    let crossing = revolve(&Plane::XZ, &[profile(-1.0)], Vec2::ZERO, Vec2::Y, 2.0 * PI).unwrap_err().to_string();
    assert!(crossing.contains("the profile crosses the revolve axis"), "{crossing}");
}

#[test]
fn chamfer_and_step() {
    let b = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0)).unwrap();
    let c = chamfer(&b, &[Vec3::new(20.0, 10.0, 20.0)], 2.0).unwrap();
    assert!(rel(measure(&c).unwrap().volume, 8000.0 - 2.0 * 20.0) < 1e-4);
    let s = step_export(&[&c], "SolidCraft").unwrap();
    assert!(s.starts_with("ISO-10303-21;"));
    assert!(s.contains("MANIFOLD_SOLID_BREP") || s.contains("CLOSED_SHELL"));
}

/// A round of a cylinder's rim is the exact torus it lies on, and STEP says so: a
/// TOROIDAL_SURFACE, not a rational B-spline net, whose bounding box and volume other readers
/// get wrong. Pappus: the round takes off 2 pi (R - r (10 - 3 pi) / (3 (4 - pi))) (1 - pi / 4) r^2.
#[test]
fn a_cylinder_rim_round_goes_to_step_as_its_torus() {
    let (big, height, r) = (10.0, 8.0, 2.5);
    let puck = cylinder(Vec3::ZERO, Vec3::Z, big, height).unwrap();
    let round = fillet(&puck, &[Vec3::new(0.0, big, height)], r).unwrap();
    let text = step_export(&[&round], "puck").unwrap();
    assert_eq!(text.matches("TOROIDAL_SURFACE").count(), 1, "{text}");
    assert_eq!(text.matches("B_SPLINE_SURFACE").count(), 0, "{text}");
    let back = step_import(&text).unwrap().bodies.remove(0).body;
    let (a, b) = (measure(&round).unwrap().volume, measure(&back).unwrap().volume);
    let pappus = PI * big * big * height - 2.0 * PI * (big - r * (10.0 - 3.0 * PI) / (3.0 * (4.0 - PI))) * (1.0 - PI / 4.0) * r * r;
    assert!(rel(a, pappus) < 1e-7 && rel(b, pappus) < 1e-7, "{a} {b} {pappus}");
}
/// A spline turned a full turn about an axis it does not touch is one rational B-spline face,
/// closed around the axis and open along the profile (#34070). STEP says so: `u_closed .T.` (the
/// angle: the net's first and last rows are one row) and `v_closed .F.` (the profile's ends are
/// 20 apart), not `.U.`. No reader acts on the flags: the file reads back as the one with
/// `.U.,.U.,.U.` reads, to the sheet's area.
#[test]
fn a_full_turn_of_a_spline_goes_to_step_closed_around_its_axis() {
    let cubic = Seg2::Cubic { p0: Vec2::new(10.0, 0.0), p1: Vec2::new(16.0, 5.0), p2: Vec2::new(14.0, 12.0), p3: Vec2::new(12.0, 20.0) };
    let sheet = revolve_sheet(&Plane::XZ, &[vec![cubic]], Vec2::ZERO, Vec2::Y, 0.0, 2.0 * PI).unwrap();
    let text = step_export(&[&sheet], "turned").unwrap();
    let flags: Vec<&str> = text
        // (the B_SPLINE_SURFACE record of each complex entity, not RATIONAL_B_SPLINE_SURFACE)
        .match_indices("()B_SPLINE_SURFACE(")
        .map(|(i, _)| {
            let end = i + text[i..].find(")B_SPLINE_SURFACE_WITH_KNOTS").unwrap();
            &text[end - 11..end]
        })
        .collect();
    assert_eq!(flags, [".T.,.F.,.U."], "{text}");
    let area = |file: &str| measure(&step_import(file).unwrap().bodies.remove(0).body).unwrap().area;
    let (flagged, unflagged) = (area(&text), area(&text.replace(".T.,.F.,.U.)", ".U.,.U.,.U.)")));
    assert_eq!(flagged, unflagged);
    let made = measure(&sheet).unwrap().area;
    assert!(rel(flagged, made) < 1e-6, "{flagged} vs {made}");
}

/// A small round of a cylinder's rim builds whether the cylinder is the primitive (its seam at an
/// odd angle) or an extruded circle (#16748: the primitive's was refused as larger than its faces
/// allow, at any radius up to about a twentieth of the cylinder's). Pappus: the round takes off
/// 2 pi (R - r (10 - 3 pi) / (3 (4 - pi))) (1 - pi / 4) r^2.
#[test]
fn a_small_rim_round_builds_on_a_primitive_cylinder_as_on_an_extruded_one() {
    let (big, height) = (10.0, 20.0);
    let primitive = cylinder(Vec3::ZERO, Vec3::Z, big, height).unwrap();
    let circle = Region2 { outer: Loop2::circle(Vec2::ZERO, big), holes: vec![] };
    let extruded = extrude(&Plane::XY, &[circle], 0.0, height).unwrap().pop().unwrap();
    let rim = Vec3::new(7.0711, 7.0711, height);
    // Pappus' closed form, pi R^2 h - 2 pi (R - r (10 - 3 pi) / (3 (4 - pi))) (1 - pi / 4) r^2.
    for (r, want) in [(0.1, 6283.050770054479), (0.5, 6279.851997607429)] {
        for (name, body) in [("primitive", &primitive), ("extruded", &extruded)] {
            let round = fillet(body, &[rim], r).unwrap_or_else(|e| panic!("{name} cylinder, round {r}: {e}"));
            let volume = measure(&round).unwrap().volume;
            assert!(rel(volume, want) < 1e-7, "{name} cylinder, round {r}: {volume} vs {want}");
        }
    }
}

#[test]
fn hostile_inputs_are_errors() {
    assert!(extrude(&Plane::XY, &[rect(1.0, 1.0)], 0.0, 0.0).is_err());
    assert!(extrude(&Plane::XY, &[rect(1.0, 1.0)], 0.0, f64::NAN).is_err());
    // a distance within the tolerance leaves no walls: refused with a reason (#42645)
    for thin in [5e-7, 2.5e-6, 1e-5] {
        let why = extrude(&Plane::XY, &[rect(20.0, 9.0)], 0.0, thin).unwrap_err().to_string();
        assert!(why.contains("the extrusion is too thin"), "{thin}: {why}");
    }
    assert_eq!(extrude(&Plane::XY, &[rect(20.0, 9.0)], 0.0, 2e-5).unwrap()[0].face_count(), 6);
    assert!(extrude(&Plane::XY, &[], 0.0, 1.0).is_err());
    assert!(extrude(&Plane::XY, &[rect(0.0, 1.0)], 0.0, 1.0).is_err());
    assert!(box_solid(Vec3::ZERO, Vec3::new(1.0, 0.0, 1.0)).is_err());
    // two sides within the tolerance of each other are one; a box twice as thick is one
    for thin in [2e-6, 1e-5] {
        let why = box_solid(Vec3::ZERO, Vec3::new(39.0, thin, 25.0)).unwrap_err().to_string();
        assert!(why.contains("the box is too thin: each side must be longer than 0.00001 mm"), "{thin}: {why}");
    }
    assert_eq!(box_solid(Vec3::ZERO, Vec3::new(39.0, 2e-5, 25.0)).unwrap().face_count(), 6);
    assert!(cylinder(Vec3::ZERO, Vec3::ZERO, 1.0, 1.0).is_err());
    let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    assert!(fillet(&b, &[Vec3::new(0.0, 0.0, 5.0)], -1.0).is_err());
    assert!(fillet(&b, &[Vec3::new(500.0, 0.0, 5.0)], 1.0).is_err());
    assert!(fillet(&b, &[Vec3::new(0.0, 0.0, 5.0)], 100.0).is_err());
    let r = Region2 { outer: Loop2::polygon(&[Vec2::new(-1.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(1.0, 1.0)]), holes: vec![] };
    assert!(revolve(&Plane::XZ, &[r], Vec2::ZERO, Vec2::Y, 1.0).is_err(), "crosses axis");
    assert!(transform(&b, Vec3::new(f64::NAN, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0).is_err());
}

#[test]
fn fillets_on_several_edges_and_angles() {
    let b = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0)).unwrap();
    // Two opposite vertical edges, then a horizontal top edge between them is not touching either.
    let f = fillet(&b, &[Vec3::new(0.0, 0.0, 10.0), Vec3::new(40.0, 30.0, 10.0)], 4.0).unwrap();
    let corner = 16.0 - PI * 4.0;
    assert!(rel(measure(&f).unwrap().volume, 24000.0 - 2.0 * corner * 20.0) < 2e-4);
    let top = fillet(&b, &[Vec3::new(20.0, 0.0, 20.0)], 2.0).unwrap();
    assert!(rel(measure(&top).unwrap().volume, 24000.0 - (4.0 - PI) * 40.0) < 2e-4);
    // Triangular prism: 60° edges.
    let tri = Region2 { outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(30.0, 0.0), Vec2::new(15.0, 25.980762113533)]), holes: vec![] };
    let p = extrude(&Plane::XY, &[tri], 0.0, 10.0).unwrap().pop().unwrap();
    let r = 2.0;
    let fp = fillet(&p, &[Vec3::new(0.0, 0.0, 5.0)], r).unwrap();
    // Removed area for interior angle φ: r²(cot(φ/2)) − r²(π − φ)/2.
    let phi = PI / 3.0;
    let removed = r * r / (phi / 2.0).det_tan() - r * r * (PI - phi) / 2.0;
    let v0 = measure(&p).unwrap().volume;
    assert!(rel(measure(&fp).unwrap().volume, v0 - removed * 10.0) < 2e-4, "{} vs {}", measure(&fp).unwrap().volume, v0 - removed * 10.0);
    // Adjacent edges meeting at a corner: their blends meet in a mitre.
    let two = fillet(&b, &[Vec3::new(0.0, 0.0, 10.0), Vec3::new(0.0, 15.0, 20.0)], 2.0).unwrap();
    let cut = 24000.0 - measure(&two).unwrap().volume;
    let a = 4.0 * (1.0 - PI / 4.0);
    assert!(cut > a * (20.0 + 30.0 - 2.0) && cut < a * 50.0, "{cut}");
    // Concave edge where a post stands on the plate: the round adds material, its end caps
    // extending the post's end faces down onto the plate.
    let u = boolean(&b, &box_solid(Vec3::new(10.0, 10.0, 15.0), Vec3::new(20.0, 20.0, 30.0)).unwrap(), BoolOp::Union).unwrap().unwrap();
    let f = fillet(&u, &[Vec3::new(15.0, 10.0, 20.0)], 1.0).unwrap();
    let added = measure(&f).unwrap().volume - measure(&u).unwrap().volume;
    assert!(rel(added, (1.0 - PI / 4.0) * 10.0) < 1e-3, "{added}");
    assert!(f.validity().is_empty());
    assert_eq!(f.lumps().unwrap().len(), 1);
}

#[test]
fn fillet_ends_in_an_end_face_at_an_angle() {
    // #215: the round ends in the end face's plane along an ellipse (its section) when that face
    // is not square to the edge. A prism on a trapezoid (0,0) (40,0) (30,20) (0,20), 10 high: the
    // top edge along y = 0 ends at x = 0 (square) and in the face x = 40 - y/2 (at an angle).
    let r: f64 = 2.0;
    let (area, c) = ((1.0 - PI / 4.0) * r * r, r * (10.0 - 3.0 * PI) / (3.0 * (4.0 - PI)));
    let trapezoid = |far: f64| {
        let pts = [Vec2::new(0.0, 0.0), Vec2::new(40.0, 0.0), Vec2::new(far, 20.0), Vec2::new(0.0, 20.0)];
        extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&pts), holes: vec![] }], 0.0, 10.0).unwrap().pop().unwrap()
    };
    // The removed section's length at depth y into the top face is 40 + (far - 40) y / 20; its
    // mean over the section is taken at the section's centroid (c from the edge).
    for far in [30.0, 50.0] {
        let b = trapezoid(far);
        let v0 = measure(&b).unwrap().volume;
        let f = fillet(&b, &[Vec3::new(20.0, 0.0, 10.0)], r).unwrap();
        let want = v0 - area * (40.0 + (far - 40.0) * c / 20.0);
        let m = measure(&f).unwrap();
        assert!(rel(m.volume, want) < 2e-4, "far {far}: {} vs {want}", m.volume);
        assert_eq!(f.lumps().unwrap().len(), 1);
        assert!(f.validity().is_empty(), "far {far}: {:?}", f.validity());
    }
}

#[test]
fn fillet_ending_across_two_faces() {
    // #215: a plate's outline chamfered, then the mitre where two chamfers meet at a corner
    // rounded. The mitre runs from the top face (ending in it at an angle) down to the corner
    // where two side faces meet; the round ends across both, cutting back the vertical edge.
    let (r, k) = (2.0, 5.0);
    let b = box_solid(Vec3::ZERO, Vec3::new(100.0, 50.0, 20.0)).unwrap();
    let outline = [Vec3::new(50.0, 0.0, 20.0), Vec3::new(100.0, 25.0, 20.0), Vec3::new(50.0, 50.0, 20.0), Vec3::new(0.0, 25.0, 20.0)];
    let c = chamfer(&b, &outline, k).unwrap();
    let f = fillet(&c, &[Vec3::new(k / 2.0, k / 2.0, 20.0 - k / 2.0)], r).unwrap();
    assert!(f.validity().is_empty(), "{:?}", f.validity());
    assert_eq!(f.lumps().unwrap().len(), 1);
    // The removed material, by definition: inside the plate, between the two chamfers and the
    // round, i.e. outside the round's cylinder and on the corner's side of both lines where it
    // touches the chamfers (each at the setback s = r cot(φ/2) from the mitre, φ = 120° between
    // the chamfers). Sampled at pseudo-random points (a regular grid aliases with the region's
    // thin slivers along the chamfers): about 1.89 mm³, standard error about 0.02.
    let d = Vec3::new(1.0, 1.0, 1.0).normalized().unwrap();
    let (n1, n2) = (Vec3::new(0.0, -1.0, 1.0).normalized().unwrap(), Vec3::new(-1.0, 0.0, 1.0).normalized().unwrap());
    // In each chamfer, square to the mitre and away from the other chamfer.
    let into = |n: Vec3, other: Vec3| {
        let t = n.cross(d).normalized().unwrap();
        if t.dot(other) < 0.0 { t } else { -t }
    };
    let (t1, t2) = (into(n1, n2), into(n2, n1));
    let phi = (-n1.dot(n2)).det_acos();
    let s = r / (phi / 2.0).det_tan();
    let corner = Vec3::new(0.0, 0.0, 20.0 - k);
    let axis_at = corner + t1 * s - n1 * r;
    let removed_at = |q: Vec3| {
        let u = q - axis_at;
        q.z - q.x <= 15.0 && q.z - q.y <= 15.0 && (q - corner).dot(t1) < s && (q - corner).dot(t2) < s && (u - d * u.dot(d)).len() > r
    };
    let (lo, span) = (Vec3::new(0.0, 0.0, 20.0 - k - 2.0 * r), k + 2.0 * r);
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut unit = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 11) as f64 / (1u64 << 53) as f64
    };
    let samples = 4_000_000;
    let hits = (0..samples).filter(|_| removed_at(lo + Vec3::new(unit(), unit(), unit()) * span)).count();
    let removed = span.det_powi(3) * hits as f64 / samples as f64;
    let lost = measure(&c).unwrap().volume - measure(&f).unwrap().volume;
    assert!((lost - removed).abs() < 0.07, "{lost} vs {removed}");
}

#[test]
fn fillet_consuming_a_side_face_makes_a_full_round() {
    // 14 x 6 x 10: r = 3 on the four vertical edges uses up both 6 mm end faces (#199).
    let b = box_solid(Vec3::new(14.0, 0.0, 0.0), Vec3::new(28.0, 6.0, 10.0)).unwrap();
    let before = measure(&b).unwrap().volume;
    let mids = [Vec3::new(14.0, 0.0, 5.0), Vec3::new(28.0, 0.0, 5.0), Vec3::new(14.0, 6.0, 5.0), Vec3::new(28.0, 6.0, 5.0)];
    let full = 840.0 - (4.0 - PI) * 9.0 * 10.0;
    for order in [mids.to_vec(), mids.iter().rev().copied().collect()] {
        let f = fillet(&b, &order, 3.0).unwrap();
        let m = measure(&f).unwrap();
        assert!(rel(m.volume, full) < 2e-4, "{} vs {full}", m.volume);
        // Top, bottom, the two long sides and four quarter rounds; the end faces are gone.
        assert_eq!(m.faces, 8, "{m:?}");
        assert_eq!(f.lumps().unwrap().len(), 1);
        assert!(f.validity().is_empty(), "{:?}", f.validity());
    }
    // One end only: two rounds meeting on one end face.
    let f = fillet(&b, &mids[1..4].iter().step_by(2).copied().collect::<Vec<_>>(), 3.0).unwrap();
    assert!(rel(measure(&f).unwrap().volume, 840.0 - (4.0 - PI) * 9.0 * 5.0) < 2e-4);
    assert!(f.validity().is_empty());
    // A 6 x 6 post rounded on all four edges with r = 3 is a cylinder.
    let post = box_solid(Vec3::ZERO, Vec3::new(6.0, 6.0, 10.0)).unwrap();
    let corners = [Vec3::new(0.0, 0.0, 5.0), Vec3::new(6.0, 0.0, 5.0), Vec3::new(6.0, 6.0, 5.0), Vec3::new(0.0, 6.0, 5.0)];
    let c = fillet(&post, &corners, 3.0).unwrap();
    assert!(rel(measure(&c).unwrap().volume, PI * 9.0 * 10.0) < 2e-4, "{}", measure(&c).unwrap().volume);
    assert!(c.validity().is_empty());
    // Past the limit the two rounds on each 6 mm end would cross: still refused as too large
    // (SMLib's NO_ROOM), the body unchanged.
    for r in [3.0 + 1e-3, 3.5] {
        let e = fillet(&b, &mids, r).unwrap_err();
        assert!(matches!(e, KernelError::TooLarge(_)), "{r}: {e}");
    }
    assert_eq!(measure(&b).unwrap().volume, before);
}

#[test]
fn fillet_max_finds_the_largest_radius_that_works() {
    let too_large = |b: &Body, edges: &[Vec3], r: f64| matches!(fillet(b, edges, r), Err(KernelError::TooLarge(_)));
    // Two rounds on a 6 mm face: up to 3 (a full round), although after the first round at
    // 3.5 the next edge alone would take only 2.5.
    let b = box_solid(Vec3::new(14.0, 0.0, 0.0), Vec3::new(28.0, 6.0, 10.0)).unwrap();
    let mids = [Vec3::new(14.0, 0.0, 5.0), Vec3::new(28.0, 0.0, 5.0), Vec3::new(14.0, 6.0, 5.0), Vec3::new(28.0, 6.0, 5.0)];
    assert!(too_large(&b, &mids, 3.5));
    let (r, body) = fillet_max(&b, &mids, 3.5, FilletTurn::Mitre).unwrap().unwrap();
    assert_eq!(r, 3.0);
    assert!(rel(measure(&body).unwrap().volume, 840.0 - (4.0 - PI) * 90.0) < 2e-4);
    // No edge there: the fillet's own error, not a smaller radius (only a refusal as too large
    // narrows the search).
    let e = fillet(&b, &[Vec3::new(500.0, 0.0, 5.0)], 1.0).unwrap_err();
    assert!(!matches!(e, KernelError::TooLarge(_)), "{e}");
    assert_eq!(fillet_max(&b, &[Vec3::new(500.0, 0.0, 5.0)], 1.0, FilletTurn::Mitre).unwrap_err().to_string(), e.to_string());
}

/// Two upright edges of a 40 x 30 x 20 block that share no face (#33882). R25 rounds each on its
/// own: 24000 less (1 − π/4)·25² along 20, twice, 18634.95 mm³. R50 overflows both faces of each
/// edge. Their cylinders intersect inside the block, so a constant-radius fillet must refuse
/// them even though trimming the cylinders against each other would leave a solid lens.
#[test]
fn rounds_of_two_edges_that_would_turn_the_block_inside_out_are_refused() {
    let b = extrude(&Plane::XY, &[rect(40.0, 30.0)], 0.0, 20.0).unwrap().pop().unwrap();
    let edges = [Vec3::new(40.0, 0.0, 10.0), Vec3::new(0.0, 30.0, 10.0)];
    let (fits, gone) = fillet_removing(&b, &edges, 25.0, FilletTurn::Mitre).unwrap();
    assert!(gone.is_empty(), "{gone:?}");
    let want = 24000.0 - 2.0 * (1.0 - PI / 4.0) * 625.0 * 20.0;
    assert!((want - 18634.95).abs() < 0.005, "{want}");
    assert!(rel(measure(&fits).unwrap().volume, want) < 1e-6, "{}", measure(&fits).unwrap().volume);
    let e = fillet_removing(&b, &edges, 50.0, FilletTurn::Mitre).unwrap_err();
    assert!(matches!(e, KernelError::TooLarge(_)), "{e}");
    let e = crate::blend_smlib::fillet(&b, &edges, 50.0, FilletTurn::Mitre).unwrap_err();
    assert!(matches!(e, KernelError::TooLarge(_)), "{e}");
}

/// Two upright edges of a 40 x 30 x 20 block that share no face, their rounds each running past
/// both its faces. The round of (40, 0) touches the face y = 0 along x = 40 − R, and the round of
/// (0, 30), its axis at (R, 30 − R), removes that point once (2R − 40)² + (30 − R)² > R², that is
/// 4R² − 220R + 2500 > 0: R > (55 + √525) / 2 = 38.956. Past that the two cylinders cross inside
/// the block (and from R = 35 + √600 = 59.495 they leave nothing of it), which SMLib does not
/// build: at R58 and R100 it gave bodies of 1576.71 and 21600.45 mm³. Below it each round takes
/// 20 ∫₀³⁰ (R − √(R² − (R − y)²)) dy on its own.
#[test]
fn rounds_of_opposite_edges_that_run_into_each_other_are_refused_with_the_largest_that_fits() {
    let b = extrude(&Plane::XY, &[rect(40.0, 30.0)], 0.0, 20.0).unwrap().pop().unwrap();
    let edges = [Vec3::new(40.0, 0.0, 10.0), Vec3::new(0.0, 30.0, 10.0)];
    let limit = (55.0 + 525f64.sqrt()) / 2.0;
    for r in [39.0, 56.0, 58.0, 59.49, 60.0, 70.0, 100.0] {
        let e = fillet_removing(&b, &edges, r, FilletTurn::Mitre).unwrap_err();
        assert!(matches!(e, KernelError::TooLarge(_)), "R{r}: {e}");
        let e = fillet(&b, &edges, r).unwrap_err();
        assert!(matches!(e, KernelError::TooLarge(_)), "R{r}: {e}");
    }
    // R35 runs past the 30 mm faces and the rounds stay apart: the area each takes off the
    // corner is 30R − ∫ from R − 30 to R of √(R² − t²) dt.
    let under = |t: f64, r: f64| (t * (r * r - t * t).sqrt() + r * r * cad_geom::det::asin(t / r)) / 2.0;
    let want = |r: f64| 24000.0 - 2.0 * 20.0 * (30.0 * r - (under(r, r) - under(r - 30.0, r)));
    for r in [35.0, 38.9] {
        let (fits, gone) = fillet_removing(&b, &edges, r, FilletTurn::Mitre).unwrap();
        assert!(gone.is_empty(), "{gone:?}");
        assert!(rel(measure(&fits).unwrap().volume, want(r)) < 1e-6, "R{r}: {} vs {}", measure(&fits).unwrap().volume, want(r));
    }
    let (largest, _) = fillet_max(&b, &edges, 58.0, FilletTurn::Mitre).unwrap().unwrap();
    assert!(largest <= limit + 1e-3 && largest > limit - 0.01, "{largest} vs {limit}");
}

/// The two edges of [`rounds_of_opposite_edges_that_run_into_each_other_are_refused_with_the_largest_that_fits`],
/// with the two top edges at one of them picked too, on a block as high as the radius: those two
/// rounds use up the upright edge exactly, so the fillet is tried in two steps, the opposite
/// rounds one in each. From R = 38.956 they run into each other whatever step they are in.
#[test]
fn opposite_rounds_that_run_into_each_other_are_refused_beside_an_edge_used_up() {
    for r in [39.0, 45.0] {
        let b = extrude(&Plane::XY, &[rect(40.0, 30.0)], 0.0, r).unwrap().pop().unwrap();
        let edges = [Vec3::new(40.0, 0.0, r / 2.0), Vec3::new(0.0, 30.0, r / 2.0), Vec3::new(20.0, 0.0, r), Vec3::new(40.0, 15.0, r)];
        let whole = fillet_removing(&b, &edges, r, FilletTurn::Mitre);
        let each = crate::blend::fillet_each_removing(&b, &edges, &[r; 4], FilletTurn::Mitre);
        for (way, made) in [("one radius", whole), ("each its own", each)] {
            match made {
                Err(e) => assert!(e.to_string().contains("run into each other"), "R{r}, {way}: {e}"),
                Ok((made, _)) => panic!("R{r}, {way}: built with {}", measure(&made).unwrap().volume),
            }
        }
    }
}

/// [`rounds_of_opposite_edges_that_run_into_each_other_are_refused_with_the_largest_that_fits`]
/// on a 60 x 20 x 20 block, whose limit is where 4R² − 280R + 4000 = 0, R = 50: there the two
/// rounds just meet on the faces y = 0 and y = 20, and they still build. On a 30 x 30 block the
/// limit is R = 30, where the rounds leave the lens two quarter discs share, 30²(π/2 − 1) along
/// 20.
#[test]
fn rounds_of_opposite_edges_that_just_meet_are_built() {
    for (length, width, limit) in [(60.0, 20.0, 50.0), (30.0, 30.0, 30.0)] {
        let b = extrude(&Plane::XY, &[rect(length, width)], 0.0, 20.0).unwrap().pop().unwrap();
        let edges = [Vec3::new(length, 0.0, 10.0), Vec3::new(0.0, width, 10.0)];
        let (fits, _) = fillet_removing(&b, &edges, limit, FilletTurn::Mitre).unwrap();
        let area = length * width
            - 2.0 * {
                let under = |t: f64| (t * (limit * limit - t * t).sqrt() + limit * limit * cad_geom::det::asin(t / limit)) / 2.0;
                width * limit - (under(limit) - under(limit - width))
            };
        assert!(rel(measure(&fits).unwrap().volume, area * 20.0) < 1e-6, "{length} x {width}: {}", measure(&fits).unwrap().volume);
        for r in [limit + 0.1, limit * 1.4] {
            let e = fillet_removing(&b, &edges, r, FilletTurn::Mitre).unwrap_err();
            assert!(matches!(e, KernelError::TooLarge(_)), "{length} x {width} R{r}: {e}");
        }
    }
}

/// Whether a blend is turned inside out is decided by a cheap volume where that is clear, and by a
/// measure only where it isn't. #33882's block again: with R25 the cheap test passes, so the
/// result comes back unmeasured. Turning every face of that same fillet over negates the
/// signed volume, so it must fail the cheap test and be refused as inside out.
/// Nor does a box of 100 with walls of 0.1, 0.6 % of its box, though it does enclose volume: its
/// fillet is measured and accepted.
#[test]
fn only_a_blend_that_does_not_clearly_enclose_volume_is_measured() {
    let measured = |b: &Body| b.mass.lock().unwrap().values.is_some();
    let block = extrude(&Plane::XY, &[rect(40.0, 30.0)], 0.0, 20.0).unwrap().pop().unwrap();
    let edges = [Vec3::new(40.0, 0.0, 10.0), Vec3::new(0.0, 30.0, 10.0)];
    let fits = fillet(&block, &edges, 25.0).unwrap();
    assert!(crate::blend::clearly_encloses_volume(&fits));
    assert!(!measured(&fits));
    let flipped = (0..fits.face_count()).map(|f| (f, true)).collect::<Vec<_>>();
    let inverted = crate::surfaces::taken(&fits, fits.record(), &flipped).unwrap();
    assert!(!crate::blend::clearly_encloses_volume(&inverted));
    let e = crate::blend::closed(&block, inverted).unwrap_err();
    assert!(matches!(e, KernelError::TooLarge(ref why) if why.contains("turn it inside out")), "{e}");

    let outer = box_solid(Vec3::ZERO, Vec3::new(100.0, 100.0, 100.0)).unwrap();
    let inner = box_solid(Vec3::new(0.1, 0.1, 0.1), Vec3::new(99.9, 99.9, 99.9)).unwrap();
    let thin = boolean(&outer, &inner, BoolOp::Cut).unwrap().unwrap();
    let round = fillet(&thin, &[Vec3::new(100.0, 0.0, 50.0)], 0.05).unwrap();
    assert!(!crate::blend::clearly_encloses_volume(&round));
    assert!(measured(&round));
    let want = 1e6 - 99.8 * 99.8 * 99.8 - (1.0 - PI / 4.0) * 0.05 * 0.05 * 100.0;
    assert!(rel(measure(&round).unwrap().volume, want) < 1e-6, "{}", measure(&round).unwrap().volume);
}

/// T-5606: rounds of both bottom rims of a tube with 1 mm walls (radii 4 and 5) meet at the
/// wall's middle at 0.5, so R1 on both is refused naming 0.5, which builds. Searching from that
/// name the search builds it and refuses the next size up (0.501): two blends, where bisecting
/// from 0.5 down the grid refuses 0.75, 0.625, ... 0.501 one after another, each a whole blend.
#[test]
fn reduced_rounds_of_a_thin_tube_start_from_the_size_the_refusal_names() {
    let outer = cylinder(Vec3::ZERO, Vec3::Z, 5.0, 10.0).unwrap();
    let bore = cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 4.0, 12.0).unwrap();
    let tube = boolean(&outer, &bore, BoolOp::Cut).unwrap().unwrap();
    let edges = [Vec3::new(5.0, 0.0, 0.0), Vec3::new(4.0, 0.0, 0.0)];
    let Err(KernelError::TooLarge(why)) = fillet(&tube, &edges, 1.0) else { panic!("R1 on both rims of a 1 mm wall") };
    let hint = named_fit(&why);
    assert_eq!(hint, Some(0.5), "{why}");
    let search = fillet_max_why(&tube, &edges, 1.0, FilletTurn::Auto, hint).unwrap();
    assert_eq!(search.found.as_ref().map(|(r, _)| *r), Some(0.5));
    assert_eq!(search.tried, 2);
    let (radii, b) = fillet_max_each(&tube, &edges, 1.0, FilletTurn::Auto, hint).unwrap().unwrap();
    assert_eq!(radii, vec![0.5, 0.5]);
    assert!(b.validity().is_empty(), "{:?}", b.validity());
}

/// #38866: a radius far wider than a strip builds (the round cuts across the strip beside its far
/// corner and leaves a sliver), and a reduced fillet took it: 20.36 on a 32 x 7 x 5 strip, which
/// left 0.0002 of its 1120 mm³. It now takes the largest radius whose rounds stay on both faces
/// beside their edges, the size of the search's grid next under the narrower one (0.01 apart for
/// these radii), and each round takes its whole section, (1 − π/4) r², off along its edge. A radius
/// asked for itself is no reduced one, and is built as it was.
#[test]
fn a_reduced_round_stays_on_the_faces_beside_its_edge_where_the_widest_leaves_a_sliver() {
    // as a design's evaluation builds a reduced fillet
    let _overflow = fillet_overflow_scope(FilletOverflow::RollPast);
    let strip = |l: f64, w: f64, h: f64| box_solid(Vec3::ZERO, Vec3::new(l, w, h)).unwrap();
    let section = |r: f64| (1.0 - PI / 4.0) * r * r;
    let plain = strip(32.0, 7.0, 5.0);
    let edge = Vec3::new(8.0, 0.0, 5.0);
    let sliver = measure(&fillet(&plain, &[edge], 20.36).unwrap()).unwrap().volume;
    assert!(sliver > 0.0 && sliver < 1e-3, "asked for itself: {sliver}");

    // bored through its end, clear of the round: 6 - 0.8 from the front
    let bore = cylinder(Vec3::new(32.0, 6.0, -1.0), Vec3::Z, 0.8, 7.0).unwrap();
    let bored = boolean(&plain, &bore, BoolOp::Cut).unwrap().unwrap();
    // a wider block at its end, the fronts in one plane
    let wide = box_solid(Vec3::new(32.0, 0.0, 0.0), Vec3::new(37.0, 8.0, 3.5)).unwrap();
    let stepped = boolean(&strip(32.0, 4.0, 3.5), &wide, BoolOp::Union).unwrap().unwrap();
    // both edges of the top, 7 wide: a round has half of it
    let top = [edge, Vec3::new(8.0, 7.0, 5.0)];
    let standing = strip(32.0, 5.0, 7.0);
    let edge_standing = [Vec3::new(8.0, 0.0, 7.0)];
    let edge_stepped = [Vec3::new(8.0, 0.0, 3.5)];
    let edge_one = [edge];
    let cases: [(&str, &Body, &[Vec3], f64, f64, f64); 5] = [
        ("plain", &plain, &edge_one, 40.0, 4.99, 32.0),
        ("standing", &standing, &edge_standing, 40.0, 4.99, 32.0),
        ("bored", &bored, &edge_one, 40.0, 4.99, 32.0),
        ("stepped", &stepped, &edge_stepped, 30.0, 3.49, 37.0),
        ("both top edges", &plain, &top, 40.0, 3.49, 64.0),
    ];
    let workers = std::thread::available_parallelism().map_or(2, usize::from).min(cases.len()).max(1);
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                std::thread::Builder::new()
                    .stack_size(8 << 20)
                    .spawn_scoped(scope, || {
                        let _overflow = fillet_overflow_scope(FilletOverflow::RollPast);
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(&(name, body, edges, asked, largest, length)) = cases.get(idx) else { break };
                            let body_vol = measure(body).unwrap().volume;
                            let named = fillet(body, edges, asked).err().and_then(|e| named_fit(&e.to_string()));
                            for hint in [None, named] {
                                let (radii, rounded) = fillet_max_each(body, edges, asked, FilletTurn::Mitre, hint).unwrap().unwrap();
                                assert!(radii.iter().all(|r| (r - largest).abs() < 1e-9), "{name}, {hint:?}: {radii:?}");
                                assert!(rounded.validity().is_empty(), "{name}: {:?}", rounded.validity());
                                let want = body_vol - section(largest) * length;
                                let got = measure(&rounded).unwrap().volume;
                                assert!(rel(got, want) < 1e-9, "{name}, {hint:?}: {got} vs {want}");
                            }
                        }
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// A reduced round that runs off one face beside its edge and stays on the other, that is just as
/// wide as its faces, or that covers narrow facets on a thick body, leaves a part to use and keeps
/// its size (#38866).
#[test]
fn a_reduced_round_that_still_touches_a_face_keeps_its_size() {
    let _overflow = fillet_overflow_scope(FilletOverflow::RollPast);
    // The area under a circle of radius r between the heights a and b over its centre.
    let under = |r: f64, a: f64, b: f64| {
        let f = |u: f64| 0.5 * (u * (r * r - u * u).max(0.0).sqrt() + r * r * (u / r).det_asin());
        f(b) - f(a)
    };
    // A strip 4 wide and 3 high that ends in a taller block (5 x 4 x 7): the round of 4 runs past the
    // foot of the front, its centre 1 under it, and takes the top to its far edge.
    let strip = box_solid(Vec3::ZERO, Vec3::new(32.0, 4.0, 3.0)).unwrap();
    let block = box_solid(Vec3::new(32.0, 0.0, 0.0), Vec3::new(37.0, 4.0, 7.0)).unwrap();
    let stepped = boolean(&strip, &block, BoolOp::Union).unwrap().unwrap();
    // The four top edges of a square plate 20 wide and 5 high: the rounds of 10 meet in a point over
    // its middle, and at the height u over their centres leave a square 2 sqrt(100 - u²) wide.
    let plate = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 5.0)).unwrap();
    let rim = [Vec3::new(10.0, 0.0, 5.0), Vec3::new(10.0, 20.0, 5.0), Vec3::new(0.0, 10.0, 5.0), Vec3::new(20.0, 10.0, 5.0)];
    let dome = 4.0 * (100.0 * 5.0 - (1000.0 - 125.0) / 3.0);
    // A block 10 x 10 and 50 high whose upright corner is cut by two narrow facets that meet at
    // (9.7, 9.7), the cosine of the angle between their normals 0.42 / 0.58. The round of 82.3 runs
    // from corner to corner of the block, its centre on the diagonal, `c` beyond both sides.
    let corners = [(0.0, 0.0), (10.0, 0.0), (10.0, 9.0), (9.7, 9.7), (9.0, 10.0), (0.0, 10.0)];
    let outline = Region2 { outer: Loop2::polygon(&corners.map(|(x, y)| Vec2::new(x, y))), holes: vec![] };
    let faceted = extrude(&Plane::XY, &[outline], 0.0, 50.0).unwrap().pop().unwrap();
    let half_cos = (0.5_f64 * (1.0 + 0.42 / 0.58)).sqrt();
    let c = 82.3 / half_cos / 2f64.sqrt() - 9.7;
    let covered = 50.0 * (under(82.3, c, c + 10.0) - 10.0 * c);
    for (name, body, edges, asked, largest, want) in [
        ("facets", &faceted, &[Vec3::new(9.7, 9.7, 10.0)][..], 200.0, 82.3, covered),
        ("stepped", &stepped, &[Vec3::new(8.0, 0.0, 3.0)][..], 10.0, 4.0, 140.0 + 32.0 * under(4.0, 1.0, 4.0)),
        ("plate", &plate, &rim[..], 40.0, 10.0, dome),
    ] {
        let named = fillet(body, edges, asked).err().and_then(|e| named_fit(&e.to_string()));
        let (radii, rounded) = fillet_max_each(body, edges, asked, FilletTurn::Mitre, named).unwrap().unwrap();
        assert!(radii.iter().all(|r| (r - largest).abs() < 1e-9), "{name}: {radii:?}");
        let got = measure(&rounded).unwrap().volume;
        assert!(rel(got, want) < 1e-6, "{name}: {got} vs {want}");
    }
}

/// Edges that share no face get their own largest radius: a 2 mm fin's top edge takes at most
/// its thickness, while a corner of the block it stands on, far from it, keeps the 4 asked for.
/// Edges that limit each other (the post's four, sharing faces) still share one.
#[test]
fn fillet_max_each_reduces_only_where_the_radius_does_not_fit() {
    let (block, fin) = (40.0 * 30.0 * 20.0, 2.0 * 30.0 * 10.0);
    let body = boolean(
        &box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0)).unwrap(),
        &box_solid(Vec3::new(19.0, 0.0, 20.0), Vec3::new(21.0, 30.0, 30.0)).unwrap(),
        BoolOp::Union,
    )
    .unwrap()
    .unwrap();
    let edges = [Vec3::new(21.0, 15.0, 30.0), Vec3::new(40.0, 0.0, 10.0)];
    // R4 on the fin's top edge runs over the fin's 2 mm top, past its far edge (a cliff): it is
    // cut as if the top went on, so both edges take 4. The fin's section loses the 4 x 4 square
    // at its edge less the quarter disc about (17, 26), inside the fin (x >= 19): 2 x 4 less the
    // disc's part, in closed form; the corner's round (1 − π/4)·16 along 20.
    let both = fillet(&body, &edges, 4.0).unwrap();
    let (radii, b) = fillet_max_each(&body, &edges, 4.0, FilletTurn::Mitre, None).unwrap().unwrap();
    assert_eq!(radii, vec![4.0, 4.0], "{radii:?}");
    assert!(b.validity().is_empty(), "{:?}", b.validity());
    let disc = |a: f64| 0.5 * (a * (16.0 - a * a).max(0.0).sqrt() + 16.0 * (a / 4.0).det_asin());
    let fin_section = 2.0 * 4.0 - (disc(4.0) - disc(2.0));
    let removed = fin_section * 30.0 + (1.0 - PI / 4.0) * 16.0 * 20.0;
    assert!(rel(measure(&both).unwrap().volume, block + fin - removed) < 1e-6, "{}", measure(&both).unwrap().volume);
    assert!(rel(measure(&b).unwrap().volume, block + fin - removed) < 1e-6);
    // The post's four edges limit each other: one radius, as `fillet_max`.
    let post = box_solid(Vec3::new(14.0, 0.0, 0.0), Vec3::new(28.0, 6.0, 10.0)).unwrap();
    let mids = [Vec3::new(14.0, 0.0, 5.0), Vec3::new(28.0, 0.0, 5.0), Vec3::new(14.0, 6.0, 5.0), Vec3::new(28.0, 6.0, 5.0)];
    assert_eq!(fillet_max_each(&post, &mids, 3.5, FilletTurn::Mitre, None).unwrap().map(|x| x.0), Some(vec![3.0; 4]));
}

/// [`fillet_max_each_by`] with solidcore's own rounds, counted, and refusals that name no size. The
/// two upright edges of an end 15 wide, asked 10, take 7.5, the full round, as in solidcore's search,
/// within the rounds allowed. With two rounds allowed one builds a candidate, half of 10. A cancel
/// after two rounds is the search's error, and no third is built. A post's four edges 6 apart, asked 3.5, take 3
/// while a corner of the block it stands on keeps 3.5, in the body solidcore's search gives; the
/// same edges take 3 all where the kernel rounds no edges at radii of their own.
#[test]
fn a_reduced_fillet_with_another_kernels_rounds_keeps_to_its_tries_and_its_cancel() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct After(usize, Arc<AtomicUsize>);
    impl crate::watch::Watch for After {
        fn cancelled(&self) -> bool {
            self.1.load(Ordering::Relaxed) >= self.0
        }
        fn progress(&self, _: &'static str, _: usize, _: usize) {}
    }
    let built = Arc::new(AtomicUsize::new(0));
    let unnamed = |e: KernelError| if matches!(e, KernelError::TooLarge(_)) { KernelError::TooLarge("too wide".into()) } else { e };
    let search = |body: &Body, edges: &[Vec3], radius: f64, most: usize, each_too: bool| {
        built.store(0, Ordering::Relaxed);
        let at = |picks: &[Vec3], r: f64| {
            built.fetch_add(1, Ordering::Relaxed);
            fillet_removing(body, picks, r, FilletTurn::Mitre).map_err(unnamed)
        };
        let each = |radii: &[f64]| {
            built.fetch_add(1, Ordering::Relaxed);
            if !each_too {
                return Err(KernelError::Refused { op: "fillet".into(), kernel: "another".into(), why: "does not take it".into() });
            }
            fillet_each(body, edges, radii, FilletTurn::Mitre).map(|b| (b, None))
        };
        let found = fillet_max_each_by(body, edges, radius, None, most, &at, &each);
        (found, built.load(Ordering::Relaxed))
    };
    let radii = |found: Result<Option<(Vec<f64>, Body, Vec<Vec3>)>>| found.unwrap().map(|(radii, ..)| radii);

    let end = box_solid(Vec3::ZERO, Vec3::new(80.0, 15.0, 20.0)).unwrap();
    let uprights = [Vec3::new(80.0, 0.0, 10.0), Vec3::new(80.0, 15.0, 10.0)];
    let (found, rounds) = search(&end, &uprights, 10.0, 44, true);
    assert_eq!(radii(found), Some(vec![7.5; 2]));
    assert!((2..=44).contains(&rounds), "{rounds}");
    let (found, rounds) = search(&end, &uprights, 10.0, 2, true);
    assert_eq!((radii(found), rounds), (Some(vec![5.0; 2]), 1));
    let (found, rounds) = crate::watch::watching(Arc::new(After(2, built.clone())), || search(&end, &uprights, 10.0, 44, true));
    assert!(matches!(&found, Err(e) if e.to_string().contains("cancelled")), "a cancelled search ends in its stop");
    assert_eq!(rounds, 2);

    let block = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0)).unwrap();
    let post = box_solid(Vec3::new(2.0, 2.0, 20.0), Vec3::new(16.0, 8.0, 30.0)).unwrap();
    let body = boolean(&block, &post, BoolOp::Union).unwrap().unwrap();
    let edges = [[2.0, 2.0, 25.0], [16.0, 2.0, 25.0], [2.0, 8.0, 25.0], [16.0, 8.0, 25.0], [40.0, 0.0, 10.0]].map(Vec3::from);
    let (found, rounds) = search(&body, &edges, 3.5, 44, true);
    let (used, made, gone) = found.unwrap().unwrap();
    assert_eq!((used, gone), (vec![3.0, 3.0, 3.0, 3.0, 3.5], vec![]));
    assert!(rounds <= 44, "{rounds}");
    let own = fillet_max_each(&body, &edges, 3.5, FilletTurn::Mitre, None).unwrap().unwrap().1;
    assert!(rel(measure(&made).unwrap().volume, measure(&own).unwrap().volume) < 1e-9);
    // Stopped while the last round of all is refused, with no try left after it and with one.
    for left in [1, 2] {
        let stop = Arc::new(After(rounds, built.clone()));
        let (found, stopped_at) = crate::watch::watching(stop, || search(&body, &edges, 3.5, rounds + left, false));
        assert!(matches!(&found, Err(e) if e.to_string().contains("cancelled")), "a stop, not a radius that isn't there");
        assert_eq!(stopped_at, rounds);
    }
    // The same while the first group's own round is refused, the last one allowed (one more is kept
    // for the round of all) and not the last.
    for most in [2, 3] {
        let (found, stopped_at) = crate::watch::watching(Arc::new(After(1, built.clone())), || search(&body, &edges, 3.5, most, true));
        assert!(matches!(&found, Err(e) if e.to_string().contains("cancelled")), "a stop, with {most} allowed");
        assert_eq!(stopped_at, 1);
    }
    let (found, rounds) = search(&body, &edges, 3.5, 44, false);
    assert_eq!(radii(found), Some(vec![3.0; 5]));
    assert!(rounds <= 44, "{rounds}");
}

/// A stepped ring, 22 high with a top 4 wide, turned 200 degrees. A round wider than 4 on the top's
/// inner edge takes the ring's whole top off, and the edge at its end with it: a reduced fillet gives
/// that pick back, where one edge alone is reduced (the slanted edge at the far end, asked 6) and
/// where all take one radius (with the lowest upright there, asked 9). The body is the same as
/// without the end edge picked. The end edge and the slanted one, asked 6, are reduced too, but no
/// round of theirs takes an edge away at any size that builds: none is given back, whether the search
/// starts from a size the refusal named or not.
#[test]
fn a_reduced_fillet_gives_back_the_edge_its_larger_round_removes() {
    let section = [(4.0, 0.0), (18.0, 0.0), (18.0, -6.0), (9.0, -14.0), (8.0, -22.0), (4.0, -22.0)];
    let outer = Loop2::polygon(&section.map(|(x, y)| Vec2::new(x, y)));
    let turn = 200f64.to_radians();
    let ring = revolve(&Plane::XZ, &[Region2 { outer, holes: vec![] }], Vec2::ZERO, Vec2::new(0.0, -1.0), turn).unwrap().pop().unwrap();
    let at = |angle: f64, r: f64, z: f64| Vec3::new(r * angle.det_cos(), r * angle.det_sin(), z);
    let (top, end) = (at(turn / 2.0, 4.0, 22.0), at(0.0, 6.0, 22.0));
    let (slanted, upright) = (at(turn, 13.5, 10.0), at(turn, 18.0, 3.0));
    let led = |picks: &[Vec3], radius: f64, hint: Option<f64>| {
        let made = fillet_max_each_removing(&ring, picks, radius, FilletTurn::Mitre, hint).unwrap();
        let (radii, b, gone) = made.unwrap_or_else(|| panic!("{picks:?} at {radius}: nothing builds"));
        (radii, measure(&b).unwrap().volume, gone)
    };
    let reduced = |picks: &[Vec3], radius: f64| led(picks, radius, None);
    for (far, radius, one_for_all) in [(slanted, 6.0, false), (upright, 9.0, true)] {
        let (without_radii, without, gone) = reduced(&[top, far], radius);
        assert_eq!(gone, vec![], "{without_radii:?}");
        for picks in [[top, end, far], [far, end, top]] {
            let (radii, v, gone) = reduced(&picks, radius);
            assert_eq!(gone, vec![end], "{radii:?}");
            assert!(radii.iter().any(|r| *r < radius) && radii.iter().all(|r| *r > 4.0), "{radii:?}");
            assert_eq!(radii.iter().all(|r| *r == radii[0]), one_for_all, "{radii:?}");
            assert!(rel(v, without) < 1e-9, "{v}, without the end edge {without}");
        }
    }
    for hint in [None, Some(1.368)] {
        let (radii, _, gone) = led(&[end, slanted], 6.0, hint);
        assert!(radii.iter().any(|r| *r < 6.0) && gone.is_empty(), "{hint:?}: {radii:?}, {gone:?}");
    }
}

/// R21 on an edge of a 20 mm cube overflows on its tangent sides, which a round may, taking all
/// of both faces beside the edge: its circle about (y, z) = (21, 21) meets them only at 21, past
/// the cube. What is left is the square [0, 20]² inside that circle, with u = 21 − y,
/// ∫₁^√440 (√(441 − u²) − 1) du, along 20: 6107.529370.
fn round_wider_than_its_faces() -> f64 {
    let f = |u: f64| 0.5 * (u * (441.0 - u * u).sqrt() + 441.0 * (u / 21.0).det_asin());
    let w = 440f64.sqrt();
    20.0 * (f(w) - f(1.0) - (w - 1.0))
}

#[test]
fn a_round_wider_than_its_faces_overflows_onto_its_tangent_sides() {
    let want = round_wider_than_its_faces();
    assert!((want - 6107.529370).abs() < 1e-6, "{want}");
    let b = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0)).unwrap();
    let out = fillet(&b, &[Vec3::new(10.0, 0.0, 0.0)], 21.0).unwrap();
    assert!(out.validity().is_empty(), "{:?}", out.validity());
    assert!(rel(measure(&out).unwrap().volume, want) < 1e-9, "{} vs {want}", measure(&out).unwrap().volume);
}

/// A corner's rounds with a radius per edge, one wider than its faces: R21 with R5 on the other
/// two edges at the corner. The R21 overflows, so it goes first; it takes both faces beside its
/// edge, and with them the R5 edges, which lie on them. Their own rounds still take off material
/// the R21 leaves, and are built too (tangency-labs/solidcraft#33887): the body is R21's alone
/// ([`a_round_wider_than_its_faces_overflows_onto_its_tangent_sides`]) less, for each, the integral
/// over 0 < y < 5 of c (20 - z), c = 5 - √(25 - (5 - y)²) and z = 21 - √(441 - (y - 21)²), which is
/// 27.203329 (the two don't meet: z(5) = 7.4 > 5). (The same corner at one
/// radius as wide as the faces, and its fit, are the rig's
/// fillets/477-fillet-cube-corner-rounds-as-wide-as-faces-* cases; no command takes a radius per
/// edge.)
#[test]
fn a_corner_round_wider_than_its_faces_overflows_beside_the_corners_other_rounds() {
    let b = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0)).unwrap();
    let corner = [Vec3::new(10.0, 0.0, 0.0), Vec3::new(0.0, 10.0, 0.0), Vec3::new(0.0, 0.0, 10.0)];
    let sel: Vec<(Vec3, f64)> = corner.iter().copied().zip([21.0, 5.0, 5.0]).collect();
    let out = crate::blend_corner::fillet_radii(&b, &sel).unwrap();
    assert!(out.validity().is_empty(), "{:?}", out.validity());
    let want = round_wider_than_its_faces() - 2.0 * 27.203_328_908;
    assert!(rel(measure(&out).unwrap().volume, want) < 1e-7, "{} vs {want}", measure(&out).unwrap().volume);
}

#[test]
fn tapered_extrudes() {
    // 40 x 40 square, 30 up, 10° outward: a frustum.
    let sq = Region2 {
        outer: Loop2::polygon(&[Vec2::new(-20.0, -20.0), Vec2::new(20.0, -20.0), Vec2::new(20.0, 20.0), Vec2::new(-20.0, 20.0)]),
        holes: vec![],
    };
    let b = extrude_tapered(&Plane::XY, &sq, 30.0, 1.0, 10f64.to_radians(), crate::DraftCorner::default()).unwrap();
    let top = 40.0 + 2.0 * 30.0 * 10f64.to_radians().det_tan();
    let v = 30.0 / 3.0 * (1600.0 + top * top + 40.0 * top);
    let m = measure(&b).unwrap();
    assert!(rel(m.volume, v) < 1e-6, "{} vs {v}", m.volume);
    assert_eq!(m.merged.faces, 6);
    // Inward taper on a circle (a cone frustum), downward.
    let c = Region2 { outer: Loop2::circle(Vec2::ZERO, 10.0), holes: vec![] };
    let b = extrude_tapered(&Plane::XY, &c, 10.0, -1.0, -20f64.to_radians(), crate::DraftCorner::default()).unwrap();
    let r2 = 10.0 - 10.0 * 20f64.to_radians().det_tan();
    let v = PI * 10.0 / 3.0 * (100.0 + r2 * r2 + 10.0 * r2);
    let m = measure(&b).unwrap();
    assert!(rel(m.volume, v) < 5e-4, "{} vs {v}", m.volume);
    assert!(m.bbox.max.z < 1e-6 && m.bbox.min.z > -10.0 - 1e-6, "{:?}", m.bbox);
    // Inward 60° over 10: the circle closes to its centre at 10 / tan 60° (5.77), before the top,
    // so the solid is the cone to that apex, π r² h / 3 (#22149).
    let b = extrude_tapered(&Plane::XY, &c, 10.0, 1.0, -60f64.to_radians(), crate::DraftCorner::default()).unwrap();
    let h = 10.0 / 60f64.to_radians().det_tan();
    let v = PI * 100.0 * h / 3.0;
    let m = measure(&b).unwrap();
    assert!(rel(m.volume, v) < 5e-4, "{} vs {v}", m.volume);
    assert!(m.bbox.min.z > -1e-6 && (m.bbox.max.z - h).abs() < 1e-6, "{:?}", m.bbox);
    // The square with a 10 × 10 square hole, 30 up, 5° inward: every wall leans in toward the
    // material's outside, so the outer frustum narrows and the hole's widens; the solid is the
    // one frustum less the other, with each wall a face of its own (four out, four in, two caps).
    let t = 5f64.to_radians().det_tan();
    let hole = Loop2::polygon(&[Vec2::new(-5.0, -5.0), Vec2::new(-5.0, 5.0), Vec2::new(5.0, 5.0), Vec2::new(5.0, -5.0)]);
    let ring = Region2 { outer: sq.outer.clone(), holes: vec![hole] };
    let b = extrude_tapered(&Plane::XY, &ring, 30.0, 1.0, -5f64.to_radians(), crate::DraftCorner::default()).unwrap();
    let frustum = |a0: f64, a1: f64| 30.0 / 3.0 * (a0 * a0 + a1 * a1 + a0 * a1);
    let v = frustum(40.0, 40.0 - 60.0 * t) - frustum(10.0, 10.0 + 60.0 * t);
    let m = measure(&b).unwrap();
    assert!(rel(m.volume, v) < 1e-6, "{} vs {v}", m.volume);
    assert_eq!(m.merged.faces, 10);
    // At 30° the hole's side passes the outer side at d = 7.5. The section up to there is
    // the outer square less the hole, and nothing above: area (40 − 2tz)² − (10 + 2tz)²
    // = 1500 − 200 t z, t = tan 30°, integrated to z = 7.5/t, which is 5625/t.
    let b = extrude_tapered(&Plane::XY, &ring, 30.0, 1.0, -30f64.to_radians(), crate::DraftCorner::default()).unwrap();
    assert!(b.validity().is_empty(), "{:?}", b.validity());
    let v = 5625.0 / 30f64.to_radians().det_tan();
    let m = measure(&b).unwrap();
    assert!(rel(m.volume, v) < 1e-9, "{} vs {v}", m.volume);
}

/// #32256: tapers that leave a top about as narrow as the tolerance (0.00001). A 30.00002 square
/// leaning in by 0.75 per unit of height keeps its top 0.00002 across. On outlines of general
/// angles whose top is narrower still, matching the walls' edges within twice the tolerance
/// closes the top to an edge, which matching them within the tolerance itself cannot: those
/// solids are built the first way. Each passes the check of the body the document keeps, and
/// has its closed form's volume; the square with "Certify geometry" on too (closing the others'
/// tops leaves gaps past the tolerance, which only the certified check refuses).
#[test]
fn tapered_extrudes_to_a_top_as_narrow_as_the_tolerance() {
    let square: &[(f64, f64)] = &[(0.0, 0.0), (30.00002, 0.0), (30.00002, 30.00002), (0.0, 30.00002)];
    let five: &[(f64, f64)] = &[(18.5606, 0.0), (7.59116, 14.18025), (-20.75719, 7.47851), (-21.41966, -11.10091), (7.16943, -17.39444)];
    let four: &[(f64, f64)] = &[(7.04428, 30.1587), (-25.86076, 10.39724), (-34.68866, -10.29224), (33.57132, -14.03161)];
    // (outline, height, angle in degrees, volume, (faces, edges, vertices), certified too)
    let parts = [
        (square, 20.0, 0.75f64.det_atan().to_degrees(), 6000.012000008, (6, 12, 8), true),
        (five, 6.56, 64.7693379451078, 2103.334469870, (6, 12, 8), false),
        (four, 12.657563350286646, 54.67888620961474, 7517.057705910639, (5, 9, 6), false),
    ];
    for (points, h, angle, want, counts, certified) in parts {
        let points: Vec<Vec2> = points.iter().map(|&(x, y)| Vec2::new(x, y)).collect();
        let region = Region2 { outer: Loop2::polygon(&points), holes: vec![] };
        for corner in [crate::DraftCorner::default(), crate::DraftCorner::Tangent] {
            for certify in [false, true].into_iter().filter(|&on| certified || !on) {
                let what = format!("{} sides, {corner:?}, certify {certify}", points.len());
                let made = solidcore_ops::session::certifying(certify, || {
                    let b = extrude_tapered(&Plane::XY, &region, h, 1.0, -angle.to_radians(), corner)?;
                    check_kept(&b).map(|()| b)
                });
                let b = made.unwrap_or_else(|e| panic!("{what}: {e}"));
                assert!(b.validity().is_empty(), "{what}: {:?}", b.validity());
                let m = measure(&b).unwrap();
                assert_eq!((m.faces, m.edges, m.vertices), counts, "{what}");
                assert!(rel(m.volume, want) < 1e-9, "{what}: {} vs {want}", m.volume);
            }
        }
    }
}

/// #32256: a square top whose corners all lie within twice the tolerance of each other is one
/// point to what matches points, the display included. A taper to one is refused, or built closed
/// to that point; it never gives a solid with a face that has no triangles. Turned out of the
/// sketch plane and "Certify geometry" on, one 0.000011 across was built with such a face.
#[test]
fn a_tapered_extrude_never_leaves_a_top_that_is_a_point() {
    let turned = Plane { origin: Vec3::ZERO, x: Vec3::new(2.0 / 3.0, 2.0 / 3.0, 1.0 / 3.0), y: Vec3::new(-2.0 / 3.0, 1.0 / 3.0, 2.0 / 3.0) };
    for (top, wide) in [(1.1e-5, false), (1.41e-5, false), (1.5e-5, true)] {
        let a = 30.0 + top;
        for plane in [Plane::XY, turned] {
            for certify in [false, true] {
                let what = format!("top {top:e}, {:?}, certify {certify}", plane.x);
                let made = solidcore_ops::session::certifying(certify, || {
                    let b = extrude_tapered(&plane, &rect(a, a), 20.0, 1.0, -0.75f64.det_atan(), crate::DraftCorner::Tangent)?;
                    check_kept(&b).map(|()| b)
                });
                let b = match made {
                    Ok(b) => b,
                    Err(e) => {
                        assert!(!wide, "{what}: {e}");
                        continue;
                    }
                };
                assert!(b.validity().is_empty(), "{what}: {:?}", b.validity());
                let back = decode_native_body(&encode_native_body(&b).unwrap()).unwrap();
                check_kept(&back).unwrap();
                assert!(back.validity().is_empty(), "{what}, read back: {:?}", back.validity());
                let want = 20.0 / 3.0 * (a * a + a * top + top * top);
                assert!(rel(measure(&back).unwrap().volume, want) < 1e-9, "{what}");
            }
        }
    }
}

/// A slot (two lines and two half-circles, tangent) tapered inward: every edge moves in by
/// d = z · tan 8°, so A(d) = A₀ − P·d + π·d² (#546). A quarter disc, its arc meeting the lines at
/// corners, tapered outward: each wall continues as itself, so the section at d is the disc of
/// radius r + d over x ≥ −d, y ≥ −d.
#[test]
fn tapered_extrude_of_lines_and_arcs() {
    let (r, l, h, a) = (5.0, 20.0, 12.0, 8f64.to_radians());
    let slot = Loop2 {
        segs: vec![
            Seg2::Line { a: Vec2::new(0.0, -r), b: Vec2::new(l, -r) },
            Seg2::Arc { center: Vec2::new(l, 0.0), radius: r, start: -PI / 2.0, sweep: PI },
            Seg2::Line { a: Vec2::new(l, r), b: Vec2::new(0.0, r) },
            Seg2::Arc { center: Vec2::ZERO, radius: r, start: PI / 2.0, sweep: PI },
        ],
    };
    let b = extrude_tapered(&Plane::XY, &Region2 { outer: slot, holes: vec![] }, h, 1.0, -a, crate::DraftCorner::default()).unwrap();
    let (a0, p, t) = (2.0 * r * l + PI * r * r, 2.0 * l + 2.0 * PI * r, a.det_tan());
    let v = a0 * h - p * t * h * h / 2.0 + PI * t * t * h.det_powi(3) / 3.0;
    let m = measure(&b).unwrap();
    assert!(rel(m.volume, v) < 5e-4, "{} vs {v}", m.volume);
    assert_eq!(m.merged.faces, 6);
    // A quarter disc: the arc meets both lines at right angles.
    let quarter = Loop2 {
        segs: vec![
            Seg2::Line { a: Vec2::ZERO, b: Vec2::new(r, 0.0) },
            Seg2::Arc { center: Vec2::ZERO, radius: r, start: 0.0, sweep: PI / 2.0 },
            Seg2::Line { a: Vec2::new(0.0, r), b: Vec2::ZERO },
        ],
    };
    let b = extrude_tapered(&Plane::XY, &Region2 { outer: quarter, holes: vec![] }, h, 1.0, a, crate::DraftCorner::default()).unwrap();
    // The section's area: under the circle of radius R = r + d down to y = −d from x = −d to
    // x₁, where the circle meets y = −d, then the whole circle's width out to x = R;
    // F(x) = ∫ √(R² − x²) dx.
    let section = |d: f64| {
        let big = r + d;
        let f = |x: f64| 0.5 * (x * (big * big - x * x).max(0.0).sqrt() + big * big * (x / big).clamp(-1.0, 1.0).det_asin());
        let x1 = (big * big - d * d).sqrt();
        f(x1) - f(-d) + d * (x1 + d) + 2.0 * (f(big) - f(x1))
    };
    // Gauss–Legendre on 8 nodes over each of 16 pieces of the height: the area is smooth in d.
    let (nodes, weights) = (
        [0.183_434_642_495_649_8, 0.525_532_409_916_329, 0.796_666_477_413_626_7, 0.960_289_856_497_536_3],
        [0.362_683_783_378_362, 0.313_706_645_877_887_3, 0.222_381_034_453_374_5, 0.101_228_536_290_376_3],
    );
    let pieces = 16;
    let v: f64 = (0..pieces)
        .map(|k| {
            let (z0, dz) = (k as f64 * h / pieces as f64, h / pieces as f64);
            let mid = z0 + 0.5 * dz;
            nodes.iter().zip(weights).map(|(x, w)| w * (section((mid - 0.5 * dz * x) * t) + section((mid + 0.5 * dz * x) * t))).sum::<f64>()
                * 0.5
                * dz
        })
        .sum();
    let m = measure(&b).unwrap();
    assert!(rel(m.volume, v) < 1e-6, "quarter disc: {} vs {v}", m.volume);
    assert_eq!(m.merged.faces, 5, "quarter disc: bottom, top, two flat walls and the cone");
}

/// #23836: a slot whose round end is two quarter circles that miss each other by a hair, as the
/// sketch takes them for one corner, extruded straight and tapered, as the outline and as a hole
/// in a plate: the solid of the slot without the gap. The taper was refused from a gap of 1e-6 mm
/// ("invalid argument for SMLib"), the straight extrusion from 1e-5 mm ("not a closed solid").
#[test]
fn extrudes_of_arcs_that_miss_each_other_by_a_hair() {
    let (r, l, h) = (5.0, 20.0, 3.0);
    // The second quarter starts `gap` from the first one's end; the line after it meets its end.
    let slot = |gap: f64| {
        let c = Vec2::new(l, 0.0) + Vec2::new(0.6, 0.8) * gap;
        Loop2 {
            segs: vec![
                Seg2::Line { a: Vec2::new(0.0, -r), b: Vec2::new(l, -r) },
                Seg2::Arc { center: Vec2::new(l, 0.0), radius: r, start: -PI / 2.0, sweep: PI / 2.0 },
                Seg2::Arc { center: c, radius: r, start: 0.0, sweep: PI / 2.0 },
                Seg2::Line { a: c + Vec2::new(0.0, r), b: Vec2::new(0.0, r) },
                Seg2::Line { a: Vec2::new(0.0, r), b: Vec2::new(0.0, -r) },
            ],
        }
    };
    let plate = Loop2::polygon(&[Vec2::new(-10.0, -15.0), Vec2::new(35.0, -15.0), Vec2::new(35.0, 15.0), Vec2::new(-10.0, 15.0)]);
    let volume = |region: &Region2, taper: f64| {
        let made = if taper == 0.0 {
            extrude(&Plane::XY, std::slice::from_ref(region), 0.0, h).map(|v| v.into_iter().next().unwrap())
        } else {
            extrude_tapered(&Plane::XY, region, h, 1.0, taper, crate::DraftCorner::default())
        };
        made.map(|b| measure(&b).unwrap().volume).unwrap_or_else(|e| panic!("taper {taper}: {e}"))
    };
    for taper in [0.0, -0.1, 0.1] {
        for hole in [false, true] {
            let region = |gap: f64| {
                if hole { Region2 { outer: plate.clone(), holes: vec![slot(gap).reversed()] } } else { Region2 { outer: slot(gap), holes: vec![] } }
            };
            let exact = volume(&region(0.0), taper);
            for gap in [5e-7, 2.5e-6, 1.1e-5, 9e-5, 2.4e-4] {
                let v = volume(&region(gap), taper);
                assert!((v - exact).abs() < 40.0 * h * gap, "taper {taper}, hole {hole}, gap {gap}: {v} vs {exact}");
            }
        }
    }
}

/// A circle with a lobe on each side (four arcs of three circles, meeting at corners: the outline of
/// a scale pocket with finger notches) tapered inward: every circle shrinks by d = z · tan 45°,
/// and the corners go to where the shrunk circles cross, so each section is the union of the
/// shrunk circles. Before, the arcs kept their end angles and the sides missed the corners (#2810).
#[test]
fn tapered_extrude_of_arcs_meeting_at_corners() {
    let (r0, w0, c, h, a) = (49.2, 16.2, 41.0, 2.5, 45f64.to_radians());
    let corner = |r: f64, w: f64| {
        let x = (r * r - w * w + c * c) / (2.0 * c);
        (x, (r * r - x * x).sqrt())
    };
    let (x, y) = corner(r0, w0);
    let at = |cx: f64, px: f64, py: f64| (py).det_atan2(px - cx);
    let lobed = Loop2 {
        segs: vec![
            Seg2::Arc { center: Vec2::ZERO, radius: r0, start: at(0.0, x, y), sweep: at(0.0, -x, y) - at(0.0, x, y) },
            Seg2::Arc { center: Vec2::new(-c, 0.0), radius: w0, start: at(-c, -x, y), sweep: 2.0 * PI - 2.0 * at(-c, -x, y) },
            Seg2::Arc { center: Vec2::ZERO, radius: r0, start: at(0.0, -x, -y), sweep: at(0.0, x, -y) - at(0.0, -x, -y) },
            Seg2::Arc { center: Vec2::new(c, 0.0), radius: w0, start: at(c, x, -y), sweep: 2.0 * at(c, x, y) },
        ],
    };
    let b = extrude_tapered(&Plane::XY, &Region2 { outer: lobed, holes: vec![] }, h, -1.0, -a, crate::DraftCorner::default()).unwrap();
    // Union of the circle and two lobes: the circle plus each lobe less its lens with the circle.
    let area = |d: f64| {
        let (r, w) = (r0 - d, w0 - d);
        let lens = r * r * ((c * c + r * r - w * w) / (2.0 * c * r)).det_acos() + w * w * ((c * c + w * w - r * r) / (2.0 * c * w)).det_acos()
            - 0.5 * ((-c + r + w) * (c + r - w) * (c - r + w) * (c + r + w)).sqrt();
        PI * r * r + 2.0 * (PI * w * w - lens)
    };
    let k = 200;
    let v: f64 = (0..k).map(|j| area((j as f64 + 0.5) * h / k as f64 * a.det_tan())).sum::<f64>() * h / k as f64;
    let m = measure(&b).unwrap();
    assert!(rel(m.volume, v) < 2e-4, "{} vs {v}", m.volume);
    assert_eq!(m.merged.faces, 6);
    assert!(m.bbox.max.z < 1e-6 && m.bbox.min.z > -h - 1e-6, "{:?}", m.bbox);
}

/// A circle drawn as four conics (the way free curves come, as in text) tapered inward: each
/// conic's control polygon moves in by d, which for a circle is the exact smaller circle, so
/// the solid is a cone frustum.
#[test]
fn tapered_extrude_of_conics() {
    let (r, h, a) = (10.0, 12.0, 8f64.to_radians());
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let p = |x: f64, y: f64| Vec2::new(x, y);
    let disc = Loop2 {
        segs: vec![
            Seg2::Conic { a: p(r, 0.0), apex: p(r, r), b: p(0.0, r), w },
            Seg2::Conic { a: p(0.0, r), apex: p(-r, r), b: p(-r, 0.0), w },
            Seg2::Conic { a: p(-r, 0.0), apex: p(-r, -r), b: p(0.0, -r), w },
            Seg2::Conic { a: p(0.0, -r), apex: p(r, -r), b: p(r, 0.0), w },
        ],
    };
    let b = extrude_tapered(&Plane::XY, &Region2 { outer: disc, holes: vec![] }, h, 1.0, -a, crate::DraftCorner::default()).unwrap();
    let r1 = r - h * a.det_tan();
    let v = PI * h / 3.0 * (r * r + r1 * r1 + r * r1);
    let m = measure(&b).unwrap();
    assert!(rel(m.volume, v) < 1e-3, "{} vs {v}", m.volume);
    assert!((m.bbox.max.x - r).abs() < 1e-6 && (m.bbox.max.z - h).abs() < 1e-6, "{:?}", m.bbox);
}

/// A circle drawn as four cubics (as splines and text come) tapered inward. A cubic's control
/// polygon moved in is only close to the cubic's true offset, so the solid is checked against
/// the offset's volume within a tolerance: the section at depth d of a convex smooth loop has
/// area A₀ − P·d + π·d² (Steiner), so the volume is A₀·h − P·t·h²/2 + π·t²·h³/3.
#[test]
fn tapered_extrude_of_cubics_is_close_to_the_true_offset() {
    let (r, h, a) = (10.0, 12.0, 8f64.to_radians());
    let k = r * 0.552_284_749_830_793_4;
    let p = |x: f64, y: f64| Vec2::new(x, y);
    let disc = Loop2 {
        segs: vec![
            Seg2::Cubic { p0: p(r, 0.0), p1: p(r, k), p2: p(k, r), p3: p(0.0, r) },
            Seg2::Cubic { p0: p(0.0, r), p1: p(-k, r), p2: p(-r, k), p3: p(-r, 0.0) },
            Seg2::Cubic { p0: p(-r, 0.0), p1: p(-r, -k), p2: p(-k, -r), p3: p(0.0, -r) },
            Seg2::Cubic { p0: p(0.0, -r), p1: p(k, -r), p2: p(r, -k), p3: p(r, 0.0) },
        ],
    };
    let (area, perimeter) = (disc.signed_area().abs(), disc.segs.iter().map(|s| s.length()).sum::<f64>());
    let b = extrude_tapered(&Plane::XY, &Region2 { outer: disc, holes: vec![] }, h, 1.0, -a, crate::DraftCorner::default()).unwrap();
    let t = a.det_tan();
    let v = area * h - perimeter * t * h * h / 2.0 + PI * t * t * h.det_powi(3) / 3.0;
    let m = measure(&b).unwrap();
    assert!(rel(m.volume, v) < 5e-4, "{} vs {v}", m.volume);
}

/// A wedge whose tip is a flat line far shorter than the taper moves its sides in: every wall,
/// the tip's too, leans by the taper, so the tip's wall is a triangle that closes where the two
/// long sides meet across it (z* ≈ 0.126 of h = 2), and above that the long sides meet each
/// other along a ridge. The section at height z is the profile's lines moved in by z·tan(a): a
/// quadrilateral below z*, a triangle above, each with an area quadratic in z, so the volume is
/// exact as Simpson's rule on each of the two pieces.
#[test]
fn tapered_extrude_swallows_a_short_tip() {
    let (h, a) = (2.0, 5f64.to_radians());
    let pts = [Vec2::new(0.0, -2.0), Vec2::new(20.0, -0.01), Vec2::new(20.0, 0.01), Vec2::new(0.0, 2.0)];
    let b = extrude_tapered(&Plane::XY, &Region2 { outer: Loop2::polygon(&pts), holes: vec![] }, h, 1.0, -a, crate::DraftCorner::default()).unwrap();
    // Side i (from pts[i] to the next) moved in by t (to its left, the loop running
    // counter-clockwise), as a point and its direction.
    let moved = |i: usize, t: f64| {
        let (p, q) = (pts[i], pts[(i + 1) % pts.len()]);
        let u = (q - p).normalized().unwrap();
        (p + u.perp() * t, u)
    };
    let meet = |(p0, t0): (Vec2, Vec2), (p1, t1): (Vec2, Vec2)| p0 + t0 * ((p1 - p0).cross(t1) / t0.cross(t1));
    // Where the long sides meet, measured off the moved tip line (into the solid positive): it
    // runs linearly with t, and its root is the offset at which the tip's wall closes.
    let past_tip = |t: f64| {
        let (q, u) = moved(1, t);
        (meet(moved(0, t), moved(2, t)) - q).cross(u)
    };
    let d = h * a.det_tan();
    let closes = d * past_tip(0.0) / (past_tip(0.0) - past_tip(d));
    let z_closes = closes / a.det_tan();
    assert!(z_closes > 0.0 && z_closes < h, "the tip's wall closes partway up, at {z_closes}");
    let section = |z: f64| -> Vec<Vec2> {
        let t = z * a.det_tan();
        if t <= closes {
            (0..4).map(|i| meet(moved((i + 3) % 4, t), moved(i, t))).collect()
        } else {
            let (low, high, left) = (moved(0, t), moved(2, t), moved(3, t));
            vec![meet(left, low), meet(low, high), meet(high, left)]
        }
    };
    let area = |z: f64| solidcraft_geom::Ring::from(section(z)).signed_area();
    let simpson = |z0: f64, z1: f64| (z1 - z0) / 6.0 * (area(z0) + 4.0 * area(0.5 * (z0 + z1)) + area(z1));
    let v = simpson(0.0, z_closes) + simpson(z_closes, h);
    let m = measure(&b).unwrap();
    assert!(rel(m.volume, v) < 1e-6, "{} vs {v}", m.volume);
    assert_eq!(m.merged.faces, 6, "bottom, top, three sides and the tip's triangle");
}

/// A taper from below the profile, with a foot: the sides stand straight for the foot's height,
/// then slope on to the top, and the section at the profile's plane is the profile.
#[test]
fn tapered_extrude_between_with_a_foot() {
    let a = 10f64.to_radians();
    let sq = Region2 {
        outer: Loop2::polygon(&[Vec2::new(-20.0, -20.0), Vec2::new(20.0, -20.0), Vec2::new(20.0, 20.0), Vec2::new(-20.0, 20.0)]),
        holes: vec![],
    };
    let (from, to, foot) = (-2.0, 10.0, 0.5);
    let b = extrude_tapered_between(&Plane::XY, &sq, from, to, foot, 1.0, a, crate::DraftCorner::default()).unwrap();
    let side = |z: f64| 40.0 + 2.0 * z * a.det_tan();
    let (s0, s1, rise) = (side(from), side(to), to - from - foot);
    let v = foot * s0 * s0 + rise / 3.0 * (s0 * s0 + s1 * s1 + s0 * s1);
    let m = measure(&b).unwrap();
    assert!(rel(m.volume, v) < 1e-6, "{} vs {v}", m.volume);
    assert!((m.bbox.min.z - from).abs() < 1e-6 && (m.bbox.max.z - to).abs() < 1e-6, "{:?}", m.bbox);
    assert_eq!(m.merged.faces, 10);
    assert!(
        extrude_tapered_between(&Plane::XY, &sq, from, to, 7.0, 1.0, a, crate::DraftCorner::default()).is_err(),
        "a foot taller than half the solid"
    );
}

/// A taper steeper than a profile's details: a slot narrower than the taper closes partway up
/// and the solid builds, the slot's walls meeting above where its end wall closes to a point. A
/// ring whose hole is smaller than the taper pinches that hole shut partway up and builds on
/// (#33460): below the pinch the section is the outer circle less the hole, and above it the
/// outer circle alone.
#[test]
fn tapered_extrude_closes_a_narrow_slot_and_refuses_a_closing_hole() {
    let slot = Loop2::polygon(&[
        Vec2::new(0.0, 0.0),
        Vec2::new(10.0, 0.0),
        Vec2::new(10.0, 10.0),
        Vec2::new(5.1, 10.0),
        Vec2::new(5.1, 2.0),
        Vec2::new(4.9, 2.0),
        Vec2::new(4.9, 10.0),
        Vec2::new(0.0, 10.0),
    ]);
    let a = 10f64.to_radians();
    let b = extrude_tapered(&Plane::XY, &Region2 { outer: slot, holes: vec![] }, 2.0, 1.0, a, crate::DraftCorner::default()).unwrap();
    assert!(b.validity().is_empty(), "{:?}", b.validity());
    // Every wall moves out of the material by z·t at height z (t = tan 10°): the 10 mm square
    // grows to 10 + 2zt, so the solid without the slot is ∫₀² (10 + 2zt)² dz
    // = ((10 + 4t)³ − 1000) / (6t). The slot narrows to 0.2 − 2zt, its length staying 8 (its end
    // wall and the square's side both move up by zt), and it closes at z = 0.1/t (0.567, below
    // the top): it takes ∫ 8 (0.2 − 2zt) dz over 0..0.1/t = 0.08/t.
    let t = a.det_tan();
    let v = ((10.0 + 4.0 * t).det_powi(3) - 1000.0) / (6.0 * t) - 0.08 / t;
    let m = measure(&b).unwrap();
    assert!(rel(m.volume, v) < 1e-6, "{} vs {v}", m.volume);
    let (outer_r, hole_r, height, angle) = (5.0, 0.3, 2.0, 10f64.to_radians());
    let ring = Region2 { outer: Loop2::circle(Vec2::ZERO, outer_r), holes: vec![Loop2::circle(Vec2::ZERO, hole_r).reversed()] };
    let body = extrude_tapered(&Plane::XY, &ring, height, 1.0, angle, crate::DraftCorner::default()).unwrap();
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    // R = outer + t z, r = hole − t z. R² − r² = (outer² − hole²) + 2 t (outer + hole) z.
    // The hole closes at z = hole/t. Above that only the outer circle remains.
    let t = angle.det_tan();
    let closes = hole_r / t;
    let below = (outer_r * outer_r - hole_r * hole_r) * closes + t * (outer_r + hole_r) * closes * closes;
    let (u0, u1) = (outer_r + t * closes, outer_r + t * height);
    let above = (u1.det_powi(3) - u0.det_powi(3)) / (3.0 * t);
    let v = PI * (below + above);
    let m = measure(&body).unwrap();
    assert!(rel(m.volume, v) < 1e-9, "{} vs {v}", m.volume);
    assert!(m.bbox.min.z.abs() < 1e-6 && (m.bbox.max.z - height).abs() < 1e-6, "{:?}", m.bbox);
}

/// A hole that the taper drives through the outer wall still builds (#33460). A 40 mm square
/// with a hole of radius 3 about (8, 20), 10 tall, drafted 30° inward: each wall moves
/// d = z / √3. The hole first meets the left wall at d = 2.5 (z = 2.5√3) and then breaks
/// through it. The section there is the inset square less the part of the grown circle that
/// is still inside that square.
#[test]
fn a_tapered_extrude_builds_when_a_hole_breaks_the_side() {
    let (side, height, angle) = (40.0, 10.0, 30f64.to_radians());
    let (centre, radius) = (Vec2::new(8.0, 20.0), 3.0);
    let region = Region2 {
        outer: Loop2::polygon(&[Vec2::ZERO, Vec2::new(side, 0.0), Vec2::new(side, side), Vec2::new(0.0, side)]),
        holes: vec![Loop2::circle(centre, radius).reversed()],
    };
    let body = extrude_tapered(&Plane::XY, &region, height, 1.0, -angle, crate::DraftCorner::default()).unwrap_or_else(|e| panic!("{e}"));
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    // Area of the disk of radius `big` on the inside of the left wall. `gap` is how far the
    // centre sits inside that wall (negative once the centre has crossed it).
    let inside_wall = |big: f64, gap: f64| {
        if gap >= big {
            return PI * big * big;
        }
        if gap <= -big {
            return 0.0;
        }
        let ratio = (-gap / big).clamp(-1.0, 1.0);
        big * big * ratio.det_acos() + gap * (big * big - gap * gap).max(0.0).sqrt()
    };
    let section = |z: f64| {
        let moved = z * angle.det_tan();
        let span = side - 2.0 * moved;
        span * span - inside_wall(radius + moved, centre.x - moved)
    };
    // Gauss–Legendre, 8 nodes, on 32 pieces. The area is smooth, including where the hole
    // first touches the wall (the cap outside starts with height zero).
    let (nodes, weights) = (
        [0.183_434_642_495_649_8, 0.525_532_409_916_329, 0.796_666_477_413_626_7, 0.960_289_856_497_536_3],
        [0.362_683_783_378_362, 0.313_706_645_877_887_3, 0.222_381_034_453_374_5, 0.101_228_536_290_376_3],
    );
    let pieces = 32;
    let want: f64 = (0..pieces)
        .map(|k| {
            let (z0, dz) = (k as f64 * height / pieces as f64, height / pieces as f64);
            let mid = z0 + 0.5 * dz;
            nodes.iter().zip(weights).map(|(x, w)| w * (section(mid - 0.5 * dz * x) + section(mid + 0.5 * dz * x))).sum::<f64>() * 0.5 * dz
        })
        .sum();
    let measured = measure(&body).unwrap();
    assert!(rel(measured.volume, want) < 1e-4, "{} vs {want}", measured.volume);
    assert!((measured.bbox.min.x).abs() < 1e-6 && (measured.bbox.max.x - side).abs() < 1e-6, "{:?}", measured.bbox);
    assert!(measured.bbox.min.z.abs() < 1e-6 && (measured.bbox.max.z - height).abs() < 1e-6, "{:?}", measured.bbox);
}

/// Two holes that the taper drives into each other still build (#33460). A 40 × 20 plate,
/// holes 6 × 6 whose inner sides are 4 apart, drafted 30° inward. Each wall moves
/// d = z · tan 30°. The holes meet at d = 2 and overlap until d = 3 (the top). They stay
/// clear of the outer wall: the side margins are 12 and 7, and a wall and a hole close
/// that gap only at d = 6 and d = 3.5. Until they touch, the section is the inset plate
/// less both grown squares. After that it is the inset plate less their union.
#[test]
fn a_tapered_extrude_builds_when_two_holes_grow_into_each_other() {
    let angle = 30f64.to_radians();
    let t = angle.det_tan();
    let height = 3.0 / t;
    let square =
        |x0: f64, y0: f64| Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x0, y0 + 6.0), Vec2::new(x0 + 6.0, y0 + 6.0), Vec2::new(x0 + 6.0, y0)]);
    let region = Region2 {
        outer: Loop2::polygon(&[Vec2::ZERO, Vec2::new(40.0, 0.0), Vec2::new(40.0, 20.0), Vec2::new(0.0, 20.0)]),
        holes: vec![square(12.0, 7.0), square(22.0, 7.0)],
    };
    let body = extrude_tapered(&Plane::XY, &region, height, 1.0, -angle, crate::DraftCorner::default()).unwrap_or_else(|e| panic!("{e}"));
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    // ∫ area dz = ∫ area(d) dd / t. Separate holes, d from 0 to 2:
    // (40−2d)(20−2d) − 2(6+2d)² = 728 − 168d − 4d².
    // Overlapping holes, d from 2 to 3. The overlap is (2d−4) by (6+2d), so the union is
    // 2(6+2d)² − (2d−4)(6+2d) = 96 + 44d + 4d², and the section is 704 − 164d.
    let separate = |d: f64| 728.0 * d - 84.0 * d * d - 4.0 / 3.0 * d * d * d;
    let overlap = |d: f64| 704.0 * d - 82.0 * d * d;
    let want = (separate(2.0) + overlap(3.0) - overlap(2.0)) / t;
    let measured = measure(&body).unwrap();
    assert!(rel(measured.volume, want) < 1e-9, "{} vs {want}", measured.volume);
    assert!((measured.bbox.min.x).abs() < 1e-6 && (measured.bbox.max.x - 40.0).abs() < 1e-6, "{:?}", measured.bbox);
    assert!((measured.bbox.min.y).abs() < 1e-6 && (measured.bbox.max.y - 20.0).abs() < 1e-6, "{:?}", measured.bbox);
    assert!(measured.bbox.min.z.abs() < 1e-6 && (measured.bbox.max.z - height).abs() < 1e-6, "{:?}", measured.bbox);
}

/// A regular tetrahedron (corners (3, 3, 3), (3, -3, -3), (-3, 3, -3), (-3, -3, 3), edge
/// e = 6 sqrt 2) grown by d = 1, rounded: every point within 1 of it. Steiner's formula gives
/// V = V0 + S d + (6 e th / 2) d^2 + 4 pi d^3 / 3 and A = S + 6 e th d + 4 pi d^2, with
/// V0 = e^3 / (6 sqrt 2) = 72, S = sqrt 3 e^2 = 72 sqrt 3 and th = pi - acos(1/3), the turn
/// across each edge. Each corner's ball is a spherical triangle whose sides span acos(-1/3),
/// 109.47 degrees, past a quarter turn: the middle of a side lies 125.26 degrees from the
/// opposite corner. The sphere revolved from a corner reached only 109.47 degrees, so each
/// ball missed the middle of the side opposite its pole. That side's trim was 0.27 off the
/// sphere, and the edge's tolerance grew to 1.1 mm to cover it (a body of tolerance 1e-7
/// that STEP read-back refuses for an edge tolerance over 1 mm).
#[test]
fn a_regular_tetrahedron_grown_keeps_tight_edges_at_its_corner_balls() {
    let corners = [[3.0, 3.0, 3.0], [3.0, -3.0, -3.0], [-3.0, 3.0, -3.0], [-3.0, -3.0, 3.0]];
    let s = 27f64.sqrt();
    let faces: Vec<HalfSpace> = corners.iter().map(|c| HalfSpace { n: Vec3::new(-c[0] / s, -c[1] / s, -c[2] / s), d: 3f64.sqrt() }).collect();
    let tet = convex_polyhedron(&faces).unwrap();
    let grown = offset_solid(&tet, 1.0, true).unwrap_or_else(|e| panic!("{e}"));
    let e = 6.0 * 2f64.sqrt();
    let th = PI - (1.0f64 / 3.0).det_acos();
    let (v0, s0) = (e * e * e / (6.0 * 2f64.sqrt()), 3f64.sqrt() * e * e);
    let want_v = v0 + s0 + 3.0 * e * th + 4.0 * PI / 3.0;
    let want_a = s0 + 6.0 * e * th + 4.0 * PI;
    let m = measure(&grown).unwrap();
    assert!(rel(m.volume, want_v) < 1e-9, "V {} vs {want_v}", m.volume);
    assert!(rel(m.area, want_a) < 1e-9, "A {} vs {want_a}", m.area);
    let record = grown.record();
    assert_eq!(record.faces.len(), 14);
    let worst = record.edges.iter().map(|edge| edge.tolerance).fold(0.0, f64::max);
    assert!(worst < 1e-6, "an edge's tolerance grew to {worst}");
    let worst = record.vertices.iter().map(|v| v.tolerance).fold(0.0, f64::max);
    assert!(worst < 1e-6, "a vertex's tolerance grew to {worst}");
}

/// #38842: triangular blocks grown by a hair with rounded edges, as Combine grows a cut's tool
/// (`offset_tool`, every face, the distance as the radius). The first is the issue's, 0.005; the
/// second a block of the issue's run grown by 0.0001. A corner ball was its largest arc turned
/// about the centre of another, the end arc of an edge's round a few 1e-12 off the corner, so it
/// was off every sphere and the check refused it (`SmSurfOfRevolution` test 3, 6.0e-12 against
/// 4.6e-12, and test 8, 7.2e-11 against 3.1e-11). The grown block is the prism's parallel body; Steiner's formula with
/// the triangle's area `A` and perimeter `P`, the height `h` and the distance `d` gives
/// `V = A h + (2 A + P h) d + (pi h + P pi / 2) d^2 + 4 pi d^3 / 3`: the side edges turn by
/// `pi` less the triangle's angles (`2 pi` in all) and the six cap edges by `pi / 2` each.
#[test]
fn a_triangular_block_grown_by_a_hair_passes_the_check_at_its_corner_balls() {
    let side = |a: Vec2, b: Vec2| ((b.x - a.x) * (b.x - a.x) + (b.y - a.y) * (b.y - a.y)).sqrt();
    for (b, c, h, d) in [
        (Vec2::new(6.781, 0.0), Vec2::new(-0.287_544_659_710_284_15, 2.824), 3.593, 0.005),
        (Vec2::new(6.028, 0.0), Vec2::new(0.927_506_481_283_082_4, 4.093), 2.066, 0.0001),
    ] {
        let region = Region2 { outer: Loop2::polygon(&[Vec2::ZERO, b, c]), holes: vec![] };
        let block = extrude(&Plane::XY, &[region], 0.0, h).unwrap().pop().unwrap();
        let grown = offset_tool(&block, None, d, Some(d)).unwrap_or_else(|e| panic!("{d}: {e}"));
        if let crate::validation::DecodedCheck::Refused(why) = crate::validation::check_decoded("SMLib offset", grown.record()).unwrap() {
            panic!("{d}: {why}");
        }
        let (area, perimeter) = ((b.x * c.y - b.y * c.x) / 2.0, side(Vec2::ZERO, b) + side(b, c) + side(c, Vec2::ZERO));
        let want = area * h + (2.0 * area + perimeter * h) * d + (PI * h + perimeter * PI / 2.0) * d * d + 4.0 * PI * d * d * d / 3.0;
        let m = measure(&grown).unwrap();
        assert!(rel(m.volume, want) < 1e-9, "{d}: V {} vs {want}", m.volume);
    }
}

/// #35613: a loft through three ellipses (30 x 20 at x = 0, 20 x 12 at x = 100, 11.18 x 6 about
/// (200, 0, 5) with its long axis leaning; one closed wall whose seam lies in no plane, and two
/// flat ends), grown by 3 with sharp edges as a cut's tool and cut from the report's block
/// x -20..220, y and z -60..60. The grown loft's wall leaves the offset as a net, and the seam of
/// the wall's offset is not that net's seam: the seam edge ended 2.4e-7 beside it, and SMLib's
/// check refused the tool (test #36, "Face Near missing Seam"). The tool and the cut block pass
/// the full check.
///
/// The volumes are computed without the kernel's offset: the wall's own net, as the loft's record
/// holds it, moved 3 along its exact normal and carried on past its ends by its last spans' own
/// polynomials, between the planes x = -3 and x = 203, the area inside each section x = const
/// summed by Gauss quadrature. That gives 247 004.70 for the grown loft (the same sum at distance
/// 0 gives the loft's own 170 463.316 to 1e-5), and 240 x 120 x 120 less it for the block (0.28
/// less with the kernel's extension of the base past the ends). The grown loft states its wall
/// within 3e-4 (a ten-thousandth of the distance) over a wall of 25 000: 7.5 at most.
#[test]
fn a_loft_through_three_ellipses_grown_sharp_cuts_a_block() {
    let record = serde_json::from_str(include_str!("../tests/fixtures/loft-through-three-ellipses.record.json")).unwrap();
    let loft = Body::from_record(record).unwrap();
    let tool = offset_tool(&loft, None, 3.0, None).unwrap_or_else(|e| panic!("the grown loft: {e}"));
    let chk = tool.smlib().unwrap().check(solidcraft_smlib::CheckLevel::All).unwrap();
    assert!(chk.is_valid(), "the grown loft: {}", chk.text);
    let grown = measure(&tool).unwrap().volume;
    assert!((grown - 247_004.70).abs() < 7.5, "{grown}");
    let block = box_solid(Vec3::new(-20.0, -60.0, -60.0), Vec3::new(220.0, 60.0, 60.0)).unwrap();
    let cut = boolean(&block, &tool, BoolOp::Cut).unwrap_or_else(|e| panic!("the cut: {e}")).unwrap();
    let chk = cut.smlib().unwrap().check(solidcraft_smlib::CheckLevel::All).unwrap();
    assert!(chk.is_valid(), "the cut block: {}", chk.text);
    let left = measure(&cut).unwrap().volume;
    assert!((left - 3_208_995.30).abs() < 7.5, "{left}");
}

/// A loft through four circles (radius 6.01926 at z = 0, 8.91362 about (2.45792, -1.74334) at
/// z = 13.33333, 6.94253 about (0.4572, 0.99964) at z = 26.66667, 7.90644 about (-1.26332,
/// -2.18484) at z = 40), grown by 0.6 with sharp edges as a cut's tool and cut from the block
/// x and y -30..30, z -15..60. The net the grown wall is written with turns along its seam by
/// 1.17 degrees at the loft's last section, so the wall keeps the seam edge it has: on the net's
/// seam the edge was a curve SMLib's check refuses (`SmBSplineCurve` test #8, "Kink at interior
/// knot"), and the tool with it.
///
/// 260 989.866 is what the cut block measured before the seam edge was put on the net (main at
/// 4b74f0ed1f, where this cut built): the body is to stay that one. The grown loft states its
/// wall within 6e-5 (a ten-thousandth of the distance) and has an area of 2 621.70 with its two
/// ends (the cut block's 27 821.70 less the block's own 25 200): 0.16 at most.
#[test]
fn a_loft_through_four_circles_grown_sharp_cuts_a_block() {
    let circle = |z: f64, x: f64, y: f64, r: f64| (Plane::XY.offset(z), Loop2::circle(Vec2::new(x, y), r));
    let loft = loft(&[
        circle(0.0, 0.0, 0.0, 6.01926),
        circle(13.33333, 2.45792, -1.74334, 8.91362),
        circle(26.66667, 0.4572, 0.99964, 6.94253),
        circle(40.0, -1.26332, -2.18484, 7.90644),
    ])
    .unwrap();
    let tool = offset_tool(&loft, None, 0.6, None).unwrap_or_else(|e| panic!("the grown loft: {e}"));
    let chk = tool.smlib().unwrap().check(solidcraft_smlib::CheckLevel::All).unwrap();
    assert!(chk.is_valid(), "the grown loft: {}", chk.text);
    let block = box_solid(Vec3::new(-30.0, -30.0, -15.0), Vec3::new(30.0, 30.0, 60.0)).unwrap();
    let cut = boolean(&block, &tool, BoolOp::Cut).unwrap_or_else(|e| panic!("the cut: {e}")).unwrap();
    let chk = cut.smlib().unwrap().check(solidcraft_smlib::CheckLevel::All).unwrap();
    assert!(chk.is_valid(), "the cut block: {}", chk.text);
    let left = measure(&cut).unwrap().volume;
    assert!((left - 260_989.866).abs() < 0.16, "{left}");
}

/// A loft through four circles (radius 52.5764 at z = 0, 41.03795 about (-10.50052, -20.71072) at
/// z = 400 / 3, 71.56533 about (-14.65442, 13.60982) at z = 800 / 3, 65.79964 about (20.19382,
/// 16.90538) at z = 400), grown by 22 with sharp edges as a cut's tool and cut from the block x and
/// y -600..600, z -400..800. The UV trim the grown wall's seam holds on its offset is one SMLib's
/// check refuses (`SmBSplineCurve` test #7, "Kink at interior knot"), so it is not kept on the
/// wall's net and the seam's curve there is not known beforehand. Left as it was for that, the
/// wall kept the refused trim; on its net the trim is made again, and the tool and the cut block
/// pass the full check.
#[test]
fn a_grown_loft_whose_seams_trim_is_refused_goes_on_its_net() {
    let circle = |z: f64, x: f64, y: f64, r: f64| (Plane::XY.offset(z), Loop2::circle(Vec2::new(x, y), r));
    let loft = loft(&[
        circle(0.0, 0.0, 0.0, 52.5764),
        circle(400.0 / 3.0, -10.50052, -20.71072, 41.03795),
        circle(800.0 / 3.0, -14.65442, 13.60982, 71.56533),
        circle(400.0, 20.19382, 16.90538, 65.79964),
    ])
    .unwrap();
    let tool = offset_tool(&loft, None, 22.0, None).unwrap_or_else(|e| panic!("the grown loft: {e}"));
    let chk = tool.smlib().unwrap().check(solidcraft_smlib::CheckLevel::All).unwrap();
    assert!(chk.is_valid(), "the grown loft: {}", chk.text);
    let block = box_solid(Vec3::new(-600.0, -600.0, -400.0), Vec3::new(600.0, 600.0, 800.0)).unwrap();
    let cut = boolean(&block, &tool, BoolOp::Cut).unwrap_or_else(|e| panic!("the cut: {e}")).unwrap();
    let chk = cut.smlib().unwrap().check(solidcraft_smlib::CheckLevel::All).unwrap();
    assert!(chk.is_valid(), "the cut block: {}", chk.text);
}

/// The regular tetrahedron of the test above filleted r = 1 on all six edges, the fillet's
/// rolling-ball corners at its four corners (the corner balls the change above builds, here
/// through the blend). Its inradius is sqrt 3, so every point of it more than 1 inside lies in
/// the tetrahedron of inradius sqrt 3 - 1 (edge e' = e (1 - 1 / sqrt 3)), and the filleted body
/// is that one grown by 1: Steiner's V = e'^3 / (6 sqrt 2) + sqrt 3 e'^2 + 3 e' th + 4 pi / 3 and
/// A = sqrt 3 e'^2 + 6 e' th + 4 pi, th = pi - acos(1/3), with every edge and vertex tight.
#[test]
fn a_regular_tetrahedron_filleted_on_every_edge_is_the_inner_one_grown() {
    let corners = [[3.0, 3.0, 3.0], [3.0, -3.0, -3.0], [-3.0, 3.0, -3.0], [-3.0, -3.0, 3.0]];
    let s = 27f64.sqrt();
    let faces: Vec<HalfSpace> = corners.iter().map(|c| HalfSpace { n: Vec3::new(-c[0] / s, -c[1] / s, -c[2] / s), d: 3f64.sqrt() }).collect();
    let tet = convex_polyhedron(&faces).unwrap();
    let mut mids = Vec::new();
    for (i, a) in corners.iter().enumerate() {
        for b in &corners[i + 1..] {
            mids.push(Vec3::new((a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0, (a[2] + b[2]) / 2.0));
        }
    }
    let round = fillet(&tet, &mids, 1.0).unwrap_or_else(|e| panic!("{e}"));
    let e = 6.0 * 2f64.sqrt() * (1.0 - 1.0 / 3f64.sqrt());
    let th = PI - (1.0f64 / 3.0).det_acos();
    let want_v = e * e * e / (6.0 * 2f64.sqrt()) + 3f64.sqrt() * e * e + 3.0 * e * th + 4.0 * PI / 3.0;
    let want_a = 3f64.sqrt() * e * e + 6.0 * e * th + 4.0 * PI;
    let m = measure(&round).unwrap();
    assert!(rel(m.volume, want_v) < 1e-9, "V {} vs {want_v}", m.volume);
    assert!(rel(m.area, want_a) < 1e-9, "A {} vs {want_a}", m.area);
    let record = round.record();
    let worst = record.edges.iter().map(|edge| edge.tolerance).fold(0.0, f64::max);
    assert!(worst < 1e-6, "an edge's tolerance grew to {worst}");
    let worst = record.vertices.iter().map(|v| v.tolerance).fold(0.0, f64::max);
    assert!(worst < 1e-6, "a vertex's tolerance grew to {worst}");
}

#[test]
fn polyhedra_shell_and_draft() {
    let b = box_solid(Vec3::ZERO, Vec3::new(50.0, 40.0, 30.0)).unwrap();
    let s = shell(&b, &[Vec3::new(25.0, 20.0, 30.0)], 2.0).unwrap();
    let m = measure(&s).unwrap();
    assert!(rel(m.volume, 60000.0 - 46.0 * 36.0 * 28.0) < 1e-6, "{}", m.volume);
    assert_eq!(m.merged.faces, 11);
    // Draft two side faces 5° in, about the bottom, pulling up.
    let d = draft(&b, &[Vec3::new(0.0, 20.0, 15.0), Vec3::new(50.0, 20.0, 15.0)], &Plane::XY, Vec3::Z, 5f64.to_radians()).unwrap();
    let t = 30.0 * 5f64.to_radians().det_tan();
    assert!(rel(measure(&d).unwrap().volume, 40.0 * 30.0 * (50.0 + 50.0 - 2.0 * t) / 2.0) < 1e-6, "{}", measure(&d).unwrap().volume);
    let tet = convex_polyhedron(&[
        HalfSpace { n: Vec3::new(0.0, 0.0, -1.0), d: 0.0 },
        HalfSpace { n: Vec3::new(-1.0, 0.0, 0.0), d: 0.0 },
        HalfSpace { n: Vec3::new(0.0, -1.0, 0.0), d: 0.0 },
        HalfSpace { n: Vec3::new(1.0, 1.0, 1.0).normalized().unwrap(), d: 6.0 / 3f64.sqrt() },
    ])
    .unwrap();
    assert!(rel(measure(&tet).unwrap().volume, 36.0) < 1e-9);
    let cyl = cylinder(Vec3::ZERO, Vec3::Z, 5.0, 5.0).unwrap();
    let cup = shell(&cyl, &[Vec3::new(0.0, 0.0, 5.0)], 1.0).unwrap();
    assert!(rel(measure(&cup).unwrap().volume, PI * (25.0 * 5.0 - 16.0 * 4.0)) < 1e-4, "cup");
}

#[test]
fn an_extruded_box_shelled_closed_keeps_a_cavity_two_tolerances_thick() {
    let b = box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 25.0)).unwrap();
    let shelled = shell(&b, &[], 12.49999).unwrap_or_else(|e| panic!("{e}"));
    let record = shelled.record();
    assert_eq!(record.shells.len(), 2);
    assert_eq!(record.faces.len(), 12);
    assert_eq!(record.edges.len(), 24);
    assert_eq!(record.vertices.len(), 16);
    assert!(record.faces.iter().all(|face| matches!(face.surface, solidcore_record::brep::Surface::Plane { .. })));
    for x in [12.49999, 47.50001] {
        for y in [12.49999, 27.50001] {
            for z in [12.49999, 12.50001] {
                let present =
                    record.vertices.iter().any(|vertex| vertex.point.into_iter().zip([x, y, z]).all(|(got, want)| (got - want).abs() < 1e-6));
                assert!(present, "missing inset corner [{x}, {y}, {z}]");
            }
        }
    }
    assert!(shelled.validity().is_empty(), "{:?}", shelled.validity());
    let volume = measure(&shelled).unwrap().volume;
    let expected = 60_000.0 - 35.00002 * 15.00002 * 0.00002;
    assert!((volume - expected).abs() < 1e-6, "{volume} vs {expected}");
}

/// #33152: a rounded offset rounds a corner where four edges meet (it was refused: "the body
/// built is not a manifold solid"). Everything within d = 1 of a convex polyhedron has the volume
/// V + S d + sum over edges of L (theta / 2) d^2 + (4 pi / 3) d^3, theta the angle between the
/// outward normals of the edge's two faces (Steiner's formula).
///
/// The square pyramid, base 8 x 8 in z = 0, apex (0, 0, 4): V = 8 * 8 * 4 / 3 = 256 / 3; four
/// sides of base 8 and slant height 4 sqrt 2, so S = 64 + 64 sqrt 2; four base edges of length 8
/// between the normals (0, 0, -1) and (1, 0, 1) / sqrt 2, theta = 3 pi / 4; four slant edges of
/// length 4 sqrt 3 between (1, 0, 1) / sqrt 2 and (0, 1, 1) / sqrt 2, theta = pi / 3: 296.241298.
///
/// The octahedron |x| + |y| + |z| <= 4: V = 4 * 4^3 / 3 = 256 / 3; eight equilateral triangles of
/// side 4 sqrt 2, S = 64 sqrt 3; twelve edges of length 4 sqrt 2 between normals whose dot
/// product is 1 / 3: 242.153523.
///
/// BRepBench's `swept/rounded-block-slid-aslant`: everything within 1 of the box from (1, 1, 1) to
/// (9, 5, 3), sides (a, b, c) = (8, 4, 2), slid along t = (8, 5, 3). What the box sweeps is convex,
/// between the box's six planes (the leading ones moved by t) and six planes along an edge
/// direction and t. Its volume is abc + 8 bc + 5 ca + 3 ab = 304,
/// its area 2 (ab + bc + ca) + 2 (a |e_x x t| + b |e_y x t| + c |e_z x t|), and its edges' term
/// pi (a + b + c + |t|) d^2 (the suite's closed form): 694.654453. It has 12 faces, 24 edges and
/// 14 vertices, at six of which four edges meet. It is held to the suite's bound, 1e-6 of the closed
/// form.
///
/// The grown body's faces: one plane a face, one cylinder an edge, one ball piece a vertex.
#[test]
fn a_rounded_offset_rounds_corners_where_four_edges_meet() {
    let n = |x: f64, y: f64, z: f64, d: f64| {
        let l = (x * x + y * y + z * z).sqrt();
        HalfSpace { n: Vec3::new(x / l, y / l, z / l), d: d / l }
    };
    let ball = 4.0 * PI / 3.0;
    let pyramid = [n(0.0, 0.0, -1.0, 0.0), n(1.0, 0.0, 1.0, 4.0), n(-1.0, 0.0, 1.0, 4.0), n(0.0, 1.0, 1.0, 4.0), n(0.0, -1.0, 1.0, 4.0)];
    let pyramid_volume =
        256.0 / 3.0 + (64.0 + 64.0 * 2f64.sqrt()) + 4.0 * 8.0 * (3.0 * PI / 4.0) / 2.0 + 4.0 * (4.0 * 3f64.sqrt()) * (PI / 3.0) / 2.0 + ball;
    assert!((pyramid_volume - 296.241298).abs() < 1e-6, "{pyramid_volume}");
    let mut octahedron = Vec::new();
    for sx in [-1.0, 1.0] {
        for sy in [-1.0, 1.0] {
            for sz in [-1.0, 1.0] {
                octahedron.push(n(sx, sy, sz, 4.0));
            }
        }
    }
    let octahedron_volume = 256.0 / 3.0 + 64.0 * 3f64.sqrt() + 12.0 * (4.0 * 2f64.sqrt()) * (1.0f64 / 3.0).det_acos() / 2.0 + ball;
    assert!((octahedron_volume - 242.153523).abs() < 1e-6, "{octahedron_volume}");
    // as the suite's runner builds it: the box, and its faces that lead the slide (x = 9, y = 5,
    // z = 3) swept along t, each on a plane whose normal is the face's outward one
    let t = [8.0, 5.0, 3.0];
    let slide = Vec3::new(t[0], t[1], t[2]);
    let mut slid = box_solid(Vec3::new(1.0, 1.0, 1.0), Vec3::new(9.0, 5.0, 3.0)).unwrap();
    for (origin, x, y, w, h) in [
        (Vec3::new(9.0, 1.0, 1.0), Vec3::Y, Vec3::Z, 4.0, 2.0),
        (Vec3::new(1.0, 5.0, 1.0), Vec3::Z, Vec3::X, 2.0, 8.0),
        (Vec3::new(1.0, 1.0, 3.0), Vec3::X, Vec3::Y, 8.0, 4.0),
    ] {
        let face = rect(w, h);
        let led = sweep(&Plane { origin, x, y }, &face, &[PathSeg::Line { a: origin, b: origin + slide }]).unwrap();
        slid = boolean(&slid, &led, BoolOp::Union).unwrap().unwrap();
    }
    let (a, b, c) = (8.0, 4.0, 2.0);
    let across = |p: f64, q: f64| (p * p + q * q).sqrt();
    let slid_area = 2.0 * (a * b + b * c + c * a) + 2.0 * (a * across(t[1], t[2]) + b * across(t[0], t[2]) + c * across(t[0], t[1]));
    let length = (t[0] * t[0] + t[1] * t[1] + t[2] * t[2]).sqrt();
    let slid_volume = (a * b * c + t[0] * b * c + t[1] * c * a + t[2] * a * b) + slid_area + PI * (a + b + c + length) + ball;
    assert!((slid_volume - 694.654453).abs() < 1e-6, "{slid_volume}");
    let cases = [
        ("pyramid", convex_polyhedron(&pyramid).unwrap(), pyramid_volume, 1e-9, [5, 8, 5]),
        ("octahedron", convex_polyhedron(&octahedron).unwrap(), octahedron_volume, 1e-9, [8, 12, 6]),
        ("slid box", slid, slid_volume, 1e-6, [12, 24, 14]),
    ];
    std::thread::scope(|scope| {
        let handles: Vec<_> = cases
            .into_iter()
            .map(|(name, body, volume, within, counts)| {
                std::thread::Builder::new()
                    .stack_size(8 << 20)
                    .spawn_scoped(scope, move || {
                        let grown = offset_solid(&body, 1.0, true).unwrap_or_else(|e| panic!("{name}: {e}"));
                        let m = measure(&grown).unwrap_or_else(|e| panic!("{name}: {e}"));
                        assert!(rel(m.volume, volume) < within, "{name}: {} vs {volume}", m.volume);
                        assert_eq!(m.merged.faces, counts.iter().sum::<usize>(), "{name}: {:?}", m.merged.face_types);
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// #27213: a 60 x 40 x 25 block shelled closed with a wall of 12.49 keeps a sealed cavity
/// 35.02 x 15.02 x 0.02 (it was refused as leaving no room): 60000 - 35.02 * 15.02 * 0.02 =
/// 59989.479992, the cavity a void shell of its own. A wall of 12.5, half the height, closes the
/// cavity: refused, saying how far in a point has to be shown to be (the wall and half the
/// body's zone tolerance, 12.500005 mm) and how far in the search found one (the middle, 12.5 mm).
#[test]
fn a_block_shelled_closed_keeps_a_cavity_of_two_hundredths() {
    let b = box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 25.0)).unwrap();
    let s = shell(&b, &[], 12.49).unwrap_or_else(|e| panic!("{e}"));
    let m = measure(&s).unwrap();
    assert!((m.volume - 59989.479992).abs() < 1e-6, "{}", m.volume);
    assert_eq!(s.record().shells.len(), 2);
    let e = shell(&b, &[], 12.5).unwrap_err().to_string();
    for words in [
        "shell: the wall may be too thick: no room for a cavity could be shown inside the body: ",
        "a wall of 12.5 mm needs a point more than 12.500005 mm in",
    ] {
        assert!(e.contains(words), "{e}");
    }
    let deepest = e.split("the deepest point the search found is ").nth(1).and_then(|r| r.split(" mm").next()).and_then(|d| d.parse::<f64>().ok());
    assert!(deepest.is_some_and(|d| d > 12.499 && d <= 12.5), "{e}");
    // the words for each kind of answer the room test gives: the kernel says which. None of them
    // proves there is no room, so all four share the one heading that says the wall may be too
    // thick, the sizes, and the remedy; only what the search found differs.
    let words = |deepest, unproved| {
        let e = solidcraft_smlib::Error::WallLeavesNoRoom { wall: 2.0, needs: 2.00005, deepest, unproved };
        crate::offset_backend::refused("shell", Some(2.0), e).to_string()
    };
    let full = |found: &str| {
        format!(
            "invalid input: shell: the wall may be too thick: no room for a cavity could be shown inside the body: a wall of 2 mm needs a point more than \
             2.00005 mm in from the faces the wall follows; {found}; try a thinner wall"
        )
    };
    assert_eq!(words(Some(1.5), false), full("the deepest point the search found is 1.5 mm in"));
    // found past what was needed but not proved, and found short of it but between `wall` and
    // `needs` (no longer worded by comparing the two here)
    assert_eq!(words(Some(2.5), true), full("a point 2.5 mm in was found, but its distance from the faces could not be proved"));
    assert_eq!(words(Some(2.00002), false), full("the deepest point the search found is 2.00002 mm in"));
    assert_eq!(words(None, false), full("the search reached no point inside the body"));
    // the bare refusals (no sizes) keep the same claim: "may", with the remedy
    let bare = |op: &str| crate::offset_backend::refused(op, None, solidcraft_smlib::Error::NoRoom).to_string();
    assert_eq!(
        bare("thicken"),
        "invalid input: thicken: the wall may be too thick: no room for a cavity could be shown inside the body; try a thinner wall"
    );
    assert_eq!(
        bare("offset faces"),
        "invalid input: offset faces: the face may move in too far: no room could be shown inside the body behind it; try a smaller distance"
    );
}

/// A block with a variable round along an edge, its middle radius slightly smaller than its ends
/// and set where the hollow's end wall lies, shelled closed (#41016). As a design is worked out,
/// without proofs first and with them where that is refused. The hollow is the block less the wall
/// on every side, less the round's section `(1 - pi/4)(r - wall)^2` along the edge: `r` runs
/// straight from the middle radius at the one end wall to the end's radius at the far side. (The
/// slope of `r`, under 0.4 %, turns the section by its square only.)
#[test]
fn a_block_shelled_closed_where_a_variable_round_turns_at_the_end_wall() {
    // block, the radius at both ends and in the middle, the middle's place along the edge, wall
    let parts = [
        ([24.0, 15.0, 18.0], 1.26, 1.21, 0.07933333333333333, 1.19),
        ([30.0, 80.0, 20.0], 1.5, 1.45, 0.0171249625, 1.37),
        ([24.0, 15.0, 18.0], 1.26, 1.23, 1.19 / 15.0, 1.19),
    ];
    for ([x, y, z], ends, middle, at, wall) in parts {
        let case = format!("{x} x {y} x {z}, wall {wall}");
        let b = box_solid(Vec3::ZERO, Vec3::new(x, y, z)).unwrap();
        let radii = [(0.0, ends), (at, middle), (1.0, ends)];
        let b = fillet_variable_points(&b, Vec3::new(0.0, y / 2.0, z), Vec3::new(0.0, 0.0, z), &radii, false).unwrap();
        let fast = with_rigor(rigor::Rigor::Fast, || rigor::within_retry(true, || shell(&b, &[], wall)).0);
        let s = fast.or_else(|_| with_rigor(rigor::Rigor::Certified, || shell(&b, &[], wall)));
        let s = s.unwrap_or_else(|e| panic!("{case}: {e}"));
        assert!(s.validity().is_empty(), "{case}: {:?}", s.validity());
        let (near, long) = (middle - wall, y - 2.0 * wall);
        let far = near + (ends - middle) * (long / (y * (1.0 - at)));
        let round = (1.0 - PI / 4.0) * long * (near * near + near * far + far * far) / 3.0;
        let want = (x - 2.0 * wall) * long * (z - 2.0 * wall) - round;
        let hollow = measure(&b).unwrap().volume - measure(&s).unwrap().volume;
        assert!(rel(hollow, want) < 1e-7, "{case}: {hollow} vs {want}");
        assert_eq!(s.shell_count(), 2, "{case}");
    }
}

/// #14346: a loft through three sections whose corners lie on straight lines has flat sides.
/// Each is a planar face (an extrude can start on it, a sketch can lie on it), its plane through
/// the face and facing out of the material, also when the face is recorded as a B-spline patch.
/// A loft turned between its ends has curved sides, which are not planar.
#[test]
fn flat_loft_sides_are_planar_faces() {
    let rectangle = |x: f64, y: f64| Loop2::polygon(&[Vec2::new(-x, -y), Vec2::new(x, -y), Vec2::new(x, y), Vec2::new(-x, y)]);
    let flat =
        loft(&[(Plane::XY, rectangle(10.0, 6.0)), (Plane::XY.offset(10.0), rectangle(8.0, 5.0)), (Plane::XY.offset(20.0), rectangle(6.0, 4.0))])
            .unwrap();
    // The loft records its flat sides as planes (#13331); to reach the kernel's flatness test
    // each side is recorded again as the same plane in B-spline form, a bilinear patch through
    // the plane's points at its domain's corners, so its (u, v) and the trims stay as they were.
    let mut record = flat.record().clone();
    let mut splines = 0;
    for face in &mut record.faces {
        let solidcore_record::brep::Surface::Plane { origin: o, u_axis: u, v_axis: v } = face.surface else { continue };
        if u[2].abs() < 1e-9 && v[2].abs() < 1e-9 {
            continue; // an end
        }
        let [[u0, u1], [v0, v1]] = face.domain;
        let at = |a: f64, b: f64| [o[0] + a * u[0] + b * v[0], o[1] + a * u[1] + b * v[1], o[2] + a * u[2] + b * v[2]];
        face.surface = solidcore_record::brep::Surface::Spline {
            u_knots: vec![u0, u0, u1, u1],
            v_knots: vec![v0, v0, v1, v1],
            points: vec![vec![at(u0, v0), at(u0, v1)], vec![at(u1, v0), at(u1, v1)]],
        };
        splines += 1;
    }
    assert_eq!(splines, 4, "the loft's sides are planes");
    let flat = crate::smlib_sweeps::body_from_record(&record, "flat loft sides as B-splines").unwrap();
    let splines = flat
        .record()
        .faces
        .iter()
        .filter(|face| {
            matches!(face.surface, solidcore_record::brep::Surface::Spline { .. } | solidcore_record::brep::Surface::RationalSpline { .. })
        })
        .count();
    assert_eq!(splines, 4, "the sides read back as B-splines");
    let faces = flat.faces(0.01).unwrap();
    assert_eq!(faces.len(), 6);
    let centre = Vec3::new(0.0, 0.0, 10.0);
    for face in &faces {
        let plane = flat.planar_face(face.index).unwrap_or_else(|| panic!("face {} is flat", face.index));
        assert!(plane.height(face.centroid).abs() < 1e-6, "face {}: its plane runs through it", face.index);
        assert!((face.centroid - centre).dot(plane.normal()) > 0.0, "face {}: its plane faces out", face.index);
    }
    let (sin, cos) = std::f64::consts::FRAC_PI_6.det_sin_cos();
    let turned = Loop2::polygon(&[(-6.0, -6.0), (6.0, -6.0), (6.0, 6.0), (-6.0, 6.0)].map(|(x, y)| Vec2::new(cos * x - sin * y, sin * x + cos * y)));
    let twisted = loft(&[(Plane::XY, rectangle(10.0, 10.0)), (Plane::XY.offset(20.0), turned)]).unwrap();
    assert_eq!((0..twisted.face_count()).filter(|&i| twisted.planar_face(i).is_some()).count(), 2, "only the ends are flat");
}

#[test]
fn loft_and_sweep() {
    let sq = Loop2::polygon(&[Vec2::new(-20.0, -20.0), Vec2::new(20.0, -20.0), Vec2::new(20.0, 20.0), Vec2::new(-20.0, 20.0)]);
    let top = Plane::XY.offset(40.0);
    let l = loft(&[(Plane::XY, sq), (top, Loop2::circle(Vec2::ZERO, 10.0))]).unwrap();
    // Ruled, each side on the rational quarter of the circle between its corners' directions: the
    // section at t has area (1 − t)² A_S + t² A_C + t(1 − t) M, M = ½∮(S × C' + C × S'), so
    // V = h (A_S/3 + A_C/3 + M/6) = 35080.725 (M = 1433.790 by quadrature; tests/oracle/17-loft).
    let v = measure(&l).unwrap().volume;
    assert!(rel(v, 35080.725116) < 1e-6, "{v}");
    // A tube: up 30, quarter bend of radius 20, across 30.
    let disc = Region2 { outer: Loop2::circle(Vec2::ZERO, 3.0), holes: vec![] };
    let path = [
        PathSeg::Line { a: Vec3::ZERO, b: Vec3::new(0.0, 0.0, 30.0) },
        PathSeg::Arc {
            a: Vec3::new(0.0, 0.0, 30.0),
            center: Vec3::new(20.0, 0.0, 30.0),
            axis: Vec3::new(0.0, 1.0, 0.0),
            angle: std::f64::consts::FRAC_PI_2,
        },
        PathSeg::Line { a: Vec3::new(20.0, 0.0, 50.0), b: Vec3::new(50.0, 0.0, 50.0) },
    ];
    let t = sweep(&Plane::XY, &disc, &path).unwrap();
    let area = PI * 9.0;
    let expect = area * (30.0 + 30.0 + 20.0 * std::f64::consts::FRAC_PI_2);
    assert!(rel(measure(&t).unwrap().volume, expect) < 1e-3, "{} vs {expect}", measure(&t).unwrap().volume);
}

#[test]
fn sweep_pipe_along_contiguous_tangent_3d_arcs_in_different_planes() {
    let round6 = |v: Vec3| Vec3::new((v.x * 1e6).round() / 1e6, (v.y * 1e6).round() / 1e6, (v.z * 1e6).round() / 1e6);
    let arc_from_3 = |a: Vec3, mid: Vec3, b: Vec3| -> PathSeg {
        let (vb, vc) = (mid - a, b - a);
        let n = vb.cross(vc);
        let axis = n.normalized().unwrap();
        let center = a + (n.cross(vb) * vc.len2() + vc.cross(n) * vb.len2()) * (0.5 / n.len2());
        let (u, v) = (a - center, b - center);
        let mut angle = u.cross(v).dot(axis).det_atan2(u.dot(v));
        if angle <= 0.0 {
            angle += std::f64::consts::TAU;
        }
        PathSeg::Arc { a, center, axis, angle }
    };

    let bend_r = 50.0_f64;
    let pipe_r = 3.0_f64;
    let disc = Region2 { outer: Loop2::circle(Vec2::ZERO, pipe_r), holes: vec![] };
    let plane = Plane { origin: Vec3::ZERO, x: Vec3::Y, y: Vec3::Z };
    let ang1 = 53.0_f64.to_radians();
    let ang2 = 60.0_f64.to_radians();
    let ang3 = 45.0_f64.to_radians();

    // Case 1: three directly contiguous exact tangent 3D arcs in perpendicular planes.
    let p1_end = Vec3::new(bend_r * ang1.det_sin(), bend_r * (1.0 - ang1.det_cos()), 0.0);
    let t1 = Vec3::new(ang1.det_cos(), ang1.det_sin(), 0.0);
    let n2 = Vec3::Z;
    let axis2 = t1.cross(n2);
    let p2_end = p1_end + t1 * (bend_r * ang2.det_sin()) + n2 * (bend_r * (1.0 - ang2.det_cos()));
    let t2 = t1 * ang2.det_cos() + n2 * ang2.det_sin();
    let n3 = Vec3::new(-ang1.det_sin(), ang1.det_cos(), 0.0);
    let axis3 = t2.cross(n3);
    let exact_arcs = [
        PathSeg::Arc { a: Vec3::ZERO, center: Vec3::new(0.0, bend_r, 0.0), axis: Vec3::Z, angle: ang1 },
        PathSeg::Arc { a: p1_end, center: p1_end + n2 * bend_r, axis: axis2, angle: ang2 },
        PathSeg::Arc { a: p2_end, center: p2_end + n3 * bend_r, axis: axis3, angle: ang3 },
    ];
    let exact_body = sweep(&plane, &disc, &exact_arcs).unwrap();
    let exact_vol = PI * pipe_r * pipe_r * bend_r * (ang1 + ang2 + ang3);
    assert!(rel(measure(&exact_body).unwrap().volume, exact_vol) < 1e-3, "{} vs {exact_vol}", measure(&exact_body).unwrap().volume);

    // Case 2: lead-in + two tangent 3D arcs in perpendicular planes separated by a 0.0009 mm
    // 6-decimal rounded bridge + a directly contiguous third arc + lead-out (exercises the
    // fitted curve-sweep path where a rounding-tilted short bridge previously folded the net).
    let lead = 20.0_f64;
    let bridge_len = 0.0009_f64;
    let q1_start = Vec3::new(lead, 0.0, 0.0);
    let q1_mid = Vec3::new(lead + bend_r * (ang1 * 0.5).det_sin(), bend_r * (1.0 - (ang1 * 0.5).det_cos()), 0.0);
    let q1_end = Vec3::new(lead + bend_r * ang1.det_sin(), bend_r * (1.0 - ang1.det_cos()), 0.0);
    let q2_start = q1_end + t1 * bridge_len;
    let q2_mid = q2_start + t1 * (bend_r * (ang2 * 0.5).det_sin()) + n2 * (bend_r * (1.0 - (ang2 * 0.5).det_cos()));
    let q2_end = q2_start + t1 * (bend_r * ang2.det_sin()) + n2 * (bend_r * (1.0 - ang2.det_cos()));
    let q3_mid = q2_end + t2 * (bend_r * (ang3 * 0.5).det_sin()) + n3 * (bend_r * (1.0 - (ang3 * 0.5).det_cos()));
    let q3_end = q2_end + t2 * (bend_r * ang3.det_sin()) + n3 * (bend_r * (1.0 - ang3.det_cos()));
    let t3 = t2 * ang3.det_cos() + n3 * ang3.det_sin();
    let q_out = q3_end + t3 * lead;
    let (a1, m1, b1) = (round6(q1_start), round6(q1_mid), round6(q1_end));
    let (a2, m2, b2) = (round6(q2_start), round6(q2_mid), round6(q2_end));
    let (m3, b3) = (round6(q3_mid), round6(q3_end));
    let bridged = [
        PathSeg::Line { a: Vec3::ZERO, b: a1 },
        arc_from_3(a1, m1, b1),
        PathSeg::Line { a: b1, b: a2 },
        arc_from_3(a2, m2, b2),
        arc_from_3(b2, m3, b3),
        PathSeg::Line { a: b3, b: round6(q_out) },
    ];
    let bridged_body = sweep(&plane, &disc, &bridged).unwrap();
    let bridged_vol = PI * pipe_r * pipe_r * (2.0 * lead + bridge_len + bend_r * (ang1 + ang2 + ang3));
    assert!(rel(measure(&bridged_body).unwrap().volume, bridged_vol) < 1e-3, "{} vs {bridged_vol}", measure(&bridged_body).unwrap().volume);
}

#[test]
fn sweep_pipe_3d_corner_after_arc_builds_at_every_diameter() {
    let arc_from_3 = |a: Vec3, mid: Vec3, b: Vec3| -> PathSeg {
        let (vb, vc) = (mid - a, b - a);
        let n = vb.cross(vc);
        let axis = n.normalized().unwrap();
        let center = a + (n.cross(vb) * vc.len2() + vc.cross(n) * vb.len2()) * (0.5 / n.len2());
        let (u, v) = (a - center, b - center);
        let mut angle = u.cross(v).dot(axis).det_atan2(u.dot(v));
        if angle <= 0.0 {
            angle += std::f64::consts::TAU;
        }
        PathSeg::Arc { a, center, axis, angle }
    };
    let start_plane = |seg: &PathSeg| -> Plane {
        let (origin, t0) = match *seg {
            PathSeg::Line { a, b } => (a, (b - a).normalized().unwrap()),
            PathSeg::Arc { a, center, axis, angle } => {
                let r = a - center;
                let t = axis.cross(r).normalized().unwrap();
                (a, if angle >= 0.0 { t } else { -t })
            }
            _ => panic!("unexpected seg"),
        };
        let up = if t0.dot(Vec3::Z).abs() < 0.9 { Vec3::Z } else { Vec3::X };
        let x = up.cross(t0).normalized().unwrap();
        let y = t0.cross(x).normalized().unwrap();
        Plane { origin, x, y }
    };

    // Case 1 (#30355): 3-D arc followed by a line 2.4° off its end tangent.
    let path1 = [
        arc_from_3(Vec3::new(100.0, 0.0, 0.0), Vec3::new(120.0, 20.0, 10.0), Vec3::new(100.0, 40.0, 30.0)),
        PathSeg::Line { a: Vec3::new(100.0, 40.0, 30.0), b: Vec3::new(0.0, 40.0, 60.0) },
    ];
    let len1 = match path1[0] {
        PathSeg::Arc { a, center, angle, .. } => (a - center).len() * angle.abs(),
        _ => panic!("expected arc"),
    } + (Vec3::new(0.0, 40.0, 60.0) - Vec3::new(100.0, 40.0, 30.0)).len();
    let plane1_custom = start_plane(&path1[0]);
    let plane1_pipe = {
        let PathSeg::Arc { a, center, axis, angle } = path1[0] else { panic!("expected arc") };
        let t = axis.cross(a - center).normalized().unwrap();
        Plane::from_normal(a, if angle >= 0.0 { t } else { -t }).unwrap()
    };
    // Case 2 (#30355): line + quarter arc R 50 + 90° corner + line + quarter arc R 50.
    let path2 = [
        PathSeg::Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(100.0, 0.0, 0.0) },
        arc_from_3(Vec3::new(100.0, 0.0, 0.0), Vec3::new(135.355, 0.0, 14.645), Vec3::new(150.0, 0.0, 50.0)),
        PathSeg::Line { a: Vec3::new(150.0, 0.0, 50.0), b: Vec3::new(150.0, 80.0, 50.0) },
        arc_from_3(Vec3::new(150.0, 80.0, 50.0), Vec3::new(150.0, 95.355, 64.645), Vec3::new(150.0, 130.0, 100.0)),
    ];
    let plane2 = Plane::from_normal(Vec3::ZERO, Vec3::X).unwrap();
    let case1_ds = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0, 12.0, 14.0, 16.0, 18.0, 20.0, 24.0, 30.0];
    let case2_ds = [40.0, 44.0, 46.0, 48.0, 50.0, 51.0, 52.0, 54.0, 56.0, 58.0, 60.0, 62.0, 64.0, 70.0, 80.0];
    enum Job {
        Case1(&'static str, Plane, f64),
        Case2(usize, f64),
    }
    let mut jobs = Vec::with_capacity(case1_ds.len() * 2 + case2_ds.len());
    for (i, &d) in case2_ds.iter().enumerate() {
        jobs.push(Job::Case2(i, d));
    }
    for (tag, plane1) in [("pipe", plane1_pipe), ("custom", plane1_custom)] {
        for &d in &case1_ds {
            jobs.push(Job::Case1(tag, plane1, d));
        }
    }
    let case2_vols: Vec<std::sync::Mutex<Option<f64>>> = (0..case2_ds.len()).map(|_| std::sync::Mutex::new(None)).collect();
    let workers = std::thread::available_parallelism().map_or(1, usize::from).min(jobs.len()).clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            handles.push(
                std::thread::Builder::new()
                    .stack_size(8 * 1024 * 1024)
                    .spawn_scoped(scope, || {
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(job) = jobs.get(idx) else { break };
                            match *job {
                                Job::Case1(tag, plane1, d) => {
                                    let r = d * 0.5;
                                    let disc = Region2 { outer: Loop2::circle(Vec2::ZERO, r), holes: vec![] };
                                    let body = sweep(&plane1, &disc, &path1).unwrap_or_else(|e| panic!("case1[{tag}] d={d}: {e}"));
                                    let chk = body.smlib().unwrap().check(solidcraft_smlib::CheckLevel::All).unwrap();
                                    assert!(chk.is_valid(), "case1[{tag}] d={d} invalid: {}", chk.text);
                                    let vol = measure(&body).unwrap().volume;
                                    let expected = std::f64::consts::PI * r * r * len1;
                                    assert!(rel(vol, expected) < 1e-3, "case1[{tag}] d={d}: vol={vol} vs expected={expected}");
                                }
                                Job::Case2(slot, d) => {
                                    let r = d * 0.5;
                                    let disc = Region2 { outer: Loop2::circle(Vec2::ZERO, r), holes: vec![] };
                                    let body = sweep(&plane2, &disc, &path2).unwrap_or_else(|e| panic!("case2 d={d}: {e}"));
                                    let chk = body.smlib().unwrap().check(solidcraft_smlib::CheckLevel::All).unwrap();
                                    assert!(chk.is_valid(), "case2 d={d} invalid: {}", chk.text);
                                    let vol = measure(&body).unwrap().volume;
                                    *case2_vols[slot].lock().unwrap() = Some(vol);
                                }
                            }
                        }
                    })
                    .unwrap(),
            );
        }
        for h in handles {
            h.join().unwrap();
        }
    });
    let mut prev_vol = 0.0_f64;
    for (slot, &d) in case2_ds.iter().enumerate() {
        let vol = case2_vols[slot].lock().unwrap().unwrap();
        assert!(vol > prev_vol, "case2 d={d}: vol={vol} did not grow past {prev_vol}");
        prev_vol = vol;
    }
}

#[test]
fn sweep_round_a_sharp_corner_is_mitred() {
    // A 2 × 2 square centred on an L of two 10 mm lines: lines alone would slide the profile
    // along the second leg within its own plane (an empty, inside-out body). Mitred, the
    // volume is the area times the path length.
    let sq =
        Region2 { outer: Loop2::polygon(&[Vec2::new(-1.0, -1.0), Vec2::new(1.0, -1.0), Vec2::new(1.0, 1.0), Vec2::new(-1.0, 1.0)]), holes: vec![] };
    let path = [
        PathSeg::Line { a: Vec3::ZERO, b: Vec3::new(0.0, 0.0, 10.0) },
        PathSeg::Line { a: Vec3::new(0.0, 0.0, 10.0), b: Vec3::new(10.0, 0.0, 10.0) },
    ];
    let b = sweep(&Plane::XY, &sq, &path).unwrap();
    let m = measure(&b).unwrap();
    assert!(rel(m.volume, 80.0) < 1e-9, "{}", m.volume);
}

#[test]
fn moving_a_body_with_an_intersection_curve_edge_ends() {
    // A cylinder cut by a tilted box keeps an elliptical intersection curve as an edge. Moving
    // such a body scales the curve's tolerance by the matrix norm, whose root refinement cycled
    // forever for about one translation in eight (this one included): the app hung.
    let cyl = cylinder(Vec3::ZERO, Vec3::Z, 5.0, 40.0).unwrap();
    let block = box_solid(Vec3::new(-20.0, -20.0, 20.0), Vec3::new(20.0, 20.0, 60.0)).unwrap();
    let block = crate::ops::transform(&block, Vec3::ZERO, Vec3::new(0.0, 0.0, 20.0), Vec3::X, 0.4).unwrap();
    let cut = boolean(&cyl, &block, BoolOp::Cut).unwrap().unwrap();
    // The ellipse where the tilted plane meets the cylinder is an edge of its own.
    assert!(
        cut.record()
            .edges
            .iter()
            .any(|e| !matches!(e.curve, solidcore_record::brep::Curve::Line { .. } | solidcore_record::brep::Curve::Circle { .. }))
    );
    let t = Vec3::new(0.6911, -0.3337, -0.6127) * 2.334;
    let moved = crate::ops::transform(&cut, t, Vec3::ZERO, Vec3::Z, 0.0).unwrap();
    let (v0, v1) = (measure(&cut).unwrap().volume, measure(&moved).unwrap().volume);
    assert!(rel(v0, v1) < 1e-6, "{v0} vs {v1}");
}

/// Drain pads joined flush under a floor with a drain hole. The floor (100 × 80, top sloping
/// 1°, so not a prism) has a Ø20 hole through it at (50, 40).
/// - A ring whose bore is the hole's wall (coincident cylinders): used to fail.
/// - The same ring 2 mm into the floor: used to fail too.
/// - A disc across the hole: worked before, and must stay exact.
#[test]
fn drain_pads_flush_under_a_floor_with_a_hole() {
    let t = 1f64.to_radians().det_tan();
    let hs = |n: Vec3, p: Vec3| {
        let n = n.normalized().unwrap();
        HalfSpace { n, d: n.dot(p) }
    };
    let slab = convex_polyhedron(&[
        hs(Vec3::X, Vec3::new(100.0, 0.0, 0.0)),
        hs(-Vec3::X, Vec3::ZERO),
        hs(Vec3::Y, Vec3::new(0.0, 80.0, 0.0)),
        hs(-Vec3::Y, Vec3::ZERO),
        hs(-Vec3::Z, Vec3::ZERO),
        hs(Vec3::new(-t, 0.0, 1.0), Vec3::new(0.0, 0.0, 10.0)),
    ])
    .unwrap();
    let hole = cylinder(Vec3::new(50.0, 40.0, -5.0), Vec3::Z, 10.0, 30.0).unwrap();
    let floor = boolean(&slab, &hole, BoolOp::Cut).unwrap().unwrap();
    // Top z = 10 + t x: the slab's volume is its mean height (at x = 50) times its area, the
    // hole's likewise (its top is planar, centred at x = 50).
    let v_floor = (10.0 + t * 50.0) * (8000.0 - PI * 100.0);
    assert!(rel(measure(&floor).unwrap().volume, v_floor) < 2e-5, "{} vs {v_floor}", measure(&floor).unwrap().volume);
    let ring = |z0: f64, z1: f64| {
        let r = Region2 { outer: Loop2::circle(Vec2::new(50.0, 40.0), 20.0), holes: vec![Loop2::circle(Vec2::new(50.0, 40.0), 10.0).reversed()] };
        extrude(&Plane::XY, &[r], z0, z1).unwrap().pop().unwrap()
    };
    // The ring's part inside the floor adds nothing: 5 mm of ring below it either way.
    let v_ring = PI * (400.0 - 100.0) * 5.0;
    let foot = 10.0 + t * 30.0 - 0.2;
    std::thread::scope(|scope| {
        let floor = &floor;
        let run = |f: Box<dyn FnOnce() + Send>| std::thread::Builder::new().stack_size(16 * 1024 * 1024).spawn_scoped(scope, f).unwrap();
        let handles = [
            run(Box::new(move || {
                let u = boolean(floor, &ring(-5.0, 0.0), BoolOp::Union).unwrap().unwrap();
                let v = measure(&u).unwrap().volume;
                assert!(rel(v, v_floor + v_ring) < 2e-5, "ring -5..0: {v} vs {}", v_floor + v_ring);
                assert!(u.validity().is_empty(), "{:?}", u.validity());
            })),
            run(Box::new(move || {
                let u = boolean(floor, &ring(-5.0, 2.0), BoolOp::Union).unwrap().unwrap();
                let v = measure(&u).unwrap().volume;
                assert!(rel(v, v_floor + v_ring) < 2e-5, "ring -5..2: {v} vs {}", v_floor + v_ring);
                assert!(u.validity().is_empty(), "{:?}", u.validity());
            })),
            run(Box::new(move || {
                let disc = cylinder(Vec3::new(50.0, 40.0, -5.0), Vec3::Z, 20.0, 5.0).unwrap();
                let u = boolean(floor, &disc, BoolOp::Union).unwrap().unwrap();
                let v = measure(&u).unwrap().volume;
                let expect = v_floor + PI * 400.0 * 5.0;
                assert!(rel(v, expect) < 2e-5, "disc across the hole: {v} vs {expect}");
            })),
            run(Box::new(move || {
                // A boss ring standing on the sloping top around the hole, its foot just under the top
                // everywhere: it adds its annulus times its height above the top at the centre.
                let u = boolean(floor, &ring(foot, 14.0), BoolOp::Union).unwrap().unwrap();
                let v = measure(&u).unwrap().volume;
                let expect = v_floor + PI * 300.0 * (14.0 - (10.0 + t * 50.0));
                assert!(rel(v, expect) < 2e-5, "boss ring on the slope: {v} vs {expect}");
                assert!(u.validity().is_empty(), "{:?}", u.validity());
            })),
        ];
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// A trough whose floor falls 1° (or 2° toward a drain, in four faces), and short round pads
/// and bosses crossing the fall. The B-rep results were right, but the plausibility check meshed
/// them without refinement: on a round side trimmed to a thin band by the shallow cut, the plain
/// mesh spans the band with triangles cutting through the cylinder, so the check saw missing
/// material, rejected the result, and the planar fallback refused the round pad.
#[test]
fn round_pads_crossing_a_shallow_fall() {
    let hs = |n: Vec3, p: Vec3| {
        let n = n.normalized().unwrap();
        HalfSpace { n, d: n.dot(p) }
    };
    let walls = |floor: &[HalfSpace]| {
        let mut h = vec![
            hs(Vec3::X, Vec3::new(290.0, 0.0, 0.0)),
            hs(-Vec3::X, Vec3::new(10.0, 0.0, 0.0)),
            hs(Vec3::Y, Vec3::new(0.0, 140.0, 0.0)),
            hs(-Vec3::Y, Vec3::new(0.0, 10.0, 0.0)),
            hs(Vec3::Z, Vec3::new(0.0, 0.0, 90.0)),
        ];
        h.extend_from_slice(floor);
        convex_polyhedron(&h).unwrap()
    };
    let block = box_solid(Vec3::ZERO, Vec3::new(300.0, 150.0, 80.0)).unwrap();
    // One fall along x at 1°: floor z = 8 + t (x − 10).
    let t = 1f64.to_radians().det_tan();
    let fall = boolean(&block, &walls(&[hs(Vec3::new(t, 0.0, -1.0), Vec3::new(10.0, 0.0, 8.0))]), BoolOp::Cut).unwrap().unwrap();
    let v0 = measure(&fall).unwrap().volume;
    for x in [60.0, 100.0] {
        // A pad from z = 9 to 12 (its bottom just under the floor, its top 2–3 mm above).
        let pad = cylinder(Vec3::new(x, 75.0, 9.0), Vec3::Z, 15.0, 3.0).unwrap();
        let u = boolean(&fall, &pad, BoolOp::Union).unwrap().unwrap();
        // The part of the pad above the floor: the floor under the disc is planar, so its mean
        // height is the height at the centre (where the floor is below z = 9 everywhere).
        let floor = |x: f64| 8.0 + t * (x - 10.0);
        let above = if floor(x - 15.0) >= 9.0 { PI * 225.0 * (12.0 - floor(x)) } else { f64::NAN };
        let v = measure(&u).unwrap().volume;
        if above.is_finite() {
            assert!(rel(v, v0 + above) < 1e-5, "pad at x {x}: {v} vs {}", v0 + above);
        } else {
            assert!(v > v0 && v < v0 + PI * 225.0 * 3.0, "pad at x {x}: {v}");
        }
    }
    // Four faces falling 2° toward a drain point, and a pad over a valley edge and a wall.
    let t2 = 2f64.to_radians().det_tan();
    let d = Vec3::new(240.0, 110.0, 8.0);
    let hopper = walls(&[
        hs(Vec3::new(t2, 0.0, -1.0), d),
        hs(Vec3::new(-t2, 0.0, -1.0), d),
        hs(Vec3::new(0.0, t2, -1.0), d),
        hs(Vec3::new(0.0, -t2, -1.0), d),
    ]);
    let trough = boolean(&block, &hopper, BoolOp::Cut).unwrap().unwrap();
    let pad = cylinder(Vec3::new(270.0, 70.0, 8.0), Vec3::Z, 25.0, 5.0).unwrap();
    let u = boolean(&trough, &pad, BoolOp::Union).unwrap().unwrap();
    // Integrated over the disc (outside the wall at x = 290): about 6517 mm³ above the floor.
    let gain = measure(&u).unwrap().volume - measure(&trough).unwrap().volume;
    assert!((gain - 6517.0).abs() < 10.0, "{gain}");
}

#[test]
fn planar_booleans_with_coincident_faces() {
    // L-bracket: a wall flush with three sides of its base.
    let base = box_solid(Vec3::ZERO, Vec3::new(80.0, 50.0, 8.0)).unwrap();
    let wall = box_solid(Vec3::new(0.0, 42.0, 8.0), Vec3::new(80.0, 50.0, 50.0)).unwrap();
    let u2 = boolean(&base, &wall, BoolOp::Union).unwrap().unwrap();
    let m = measure(&u2).unwrap();
    assert!(rel(m.volume, 80.0 * 50.0 * 8.0 + 80.0 * 8.0 * 42.0) < 1e-9, "{}", m.volume);
    assert_eq!(m.merged.faces, 8, "{:?}", m.merged);
    assert_eq!(u2.face_count(), 8, "coplanar wall and base faces must merge in the B-rep");
    assert!(u2.validity().is_empty());
    // Two boxes sharing a face, and a cut flush with a side.
    let a = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let b = box_solid(Vec3::new(10.0, 0.0, 0.0), Vec3::new(20.0, 10.0, 10.0)).unwrap();
    let ab = boolean(&a, &b, BoolOp::Union).unwrap().unwrap();
    assert!(rel(measure(&ab).unwrap().volume, 2000.0) < 1e-9);
    assert_eq!(measure(&ab).unwrap().merged.faces, 6);
    let notch = box_solid(Vec3::new(0.0, 0.0, 5.0), Vec3::new(5.0, 10.0, 10.0)).unwrap();
    let c = boolean(&a, &notch, BoolOp::Cut).unwrap().unwrap();
    assert!(rel(measure(&c).unwrap().volume, 1000.0 - 250.0) < 1e-9);
    let i = boolean(&a, &notch, BoolOp::Intersect).unwrap().unwrap();
    assert!(rel(measure(&i).unwrap().volume, 250.0) < 1e-9);
}

#[test]
fn connected_logo_join_preserves_exact_faces_at_edge_contact() {
    let mut body = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 10.0)).unwrap();
    for (i, (lo, hi)) in
        [(Vec3::new(0.0, 0.0, 10.0), Vec3::new(10.0, 10.0, 20.0)), (Vec3::new(-10.0, 0.0, 10.0), Vec3::new(0.0, 10.0, 20.0))].into_iter().enumerate()
    {
        let tool = box_solid(lo, hi).unwrap();
        body = boolean(&body, &tool, BoolOp::Union).unwrap().unwrap();
        assert!(body.validity().is_empty());
        let m = measure(&body).unwrap();
        assert!((m.volume - (3000.0 + i as f64 * 1000.0)).abs() < 1e-6, "join {i}: {}", m.volume);
        assert!((m.bbox.max.z - 20.0).abs() < 1e-9, "join {i}: {}", m.bbox.max.z);
        let tops =
            body.faces(0.01).unwrap().iter().filter(|f| f.plane_normal.is_some_and(|n| n.z > 0.999999) && (f.centroid.z - 20.0).abs() < 1e-9).count();
        assert_eq!(tops, 1, "join {i}: the top must be a single selectable face");
        assert!(m.bbox.min.dist(Vec3::new(if i == 0 { 0.0 } else { -10.0 }, 0.0, 0.0)) < 1e-9);
        assert!(m.bbox.max.dist(Vec3::new(10.0, 20.0, 20.0)) < 1e-9);
    }
    let tool = box_solid(Vec3::new(-10.0, 10.0, 10.0), Vec3::new(0.0, 20.0, 20.0)).unwrap();
    let logo = boolean(&body, &tool, BoolOp::Union).unwrap().unwrap();
    assert!(logo.validity().is_empty());
    let m = measure(&logo).unwrap();
    assert!((m.volume - 5000.0).abs() < 1e-6);
    assert!(m.bbox.min.dist(Vec3::new(-10.0, 0.0, 0.0)) < 1e-9);
    assert!(m.bbox.max.dist(Vec3::new(10.0, 20.0, 20.0)) < 1e-9);
    let tops =
        logo.faces(0.01).unwrap().iter().filter(|f| f.plane_normal.is_some_and(|n| n.z > 0.999999) && (f.centroid.z - 20.0).abs() < 1e-9).count();
    assert_eq!(tops, 1);
    let text = step_export(&[&logo], "SolidCraft").unwrap();
    let imported = step_import(&text).unwrap();
    assert_eq!(imported.bodies.len(), 1);
    let roundtrip = &imported.bodies.first().unwrap().body;
    assert!(roundtrip.validity().is_empty());
    assert!((measure(roundtrip).unwrap().volume - 5000.0).abs() < 1e-6);
    // An intentional overlap removes the pinch without any automatic displacement.
    let overlap = box_solid(Vec3::new(-10.0, 10.0, 10.0), Vec3::new(0.1, 20.0, 20.0)).unwrap();
    let joined = boolean(&body, &overlap, BoolOp::Union).unwrap().unwrap();
    assert!(joined.validity().is_empty());
    let m = measure(&joined).unwrap();
    assert!((m.volume - 5010.0).abs() < 1e-6);
    assert!(m.bbox.min.dist(Vec3::new(-10.0, 0.0, 0.0)) < 1e-9);
    assert!(m.bbox.max.dist(Vec3::new(10.0, 20.0, 20.0)) < 1e-9);
}

#[test]
fn corner_boss_on_stepped_case_has_one_exact_top_face() {
    let outer = box_solid(Vec3::new(-50.0, -25.0, 0.0), Vec3::new(50.0, 25.0, 25.0)).unwrap();
    let cavity = box_solid(Vec3::new(-48.0, -23.0, 2.0), Vec3::new(48.0, 23.0, 26.0)).unwrap();
    let case = boolean(&outer, &cavity, BoolOp::Cut).unwrap().unwrap();
    let boss = cylinder(Vec3::new(-45.0, 20.0, 2.0), Vec3::Z, 5.0, 23.0).unwrap();
    let joined = boolean(&case, &boss, BoolOp::Union).unwrap().unwrap();
    let common = boolean(&case, &boss, BoolOp::Intersect).unwrap().unwrap();
    let cut = boolean(&case, &boss, BoolOp::Cut).unwrap().unwrap();
    let (a, b, u, i, c) =
        (measure(&case).unwrap(), measure(&boss).unwrap(), measure(&joined).unwrap(), measure(&common).unwrap(), measure(&cut).unwrap());
    assert!(rel(u.volume + i.volume, a.volume + b.volume) < 1e-4);
    assert!(rel(c.volume + i.volume, a.volume) < 1e-4);
    for body in [&joined, &common, &cut] {
        assert!(body.validity().is_empty());
    }
    assert!((u.bbox.max.z - 25.0).abs() < 1e-9, "the boss must not be nudged above the rim");
    let top_faces = |body: &Body| {
        body.faces(0.01).unwrap().iter().filter(|f| f.plane_normal.is_some_and(|n| n.z > 0.999999) && (f.centroid.z - 25.0).abs() < 1e-9).count()
    };
    assert_eq!(top_faces(&joined), 1, "the boss and both walls share one top face");
    let rounded = fillet(&joined, &[Vec3::new(-50.0, 25.0, 12.5)], 5.0).unwrap();
    assert!(rounded.validity().is_empty());
    assert_eq!(top_faces(&rounded), 1, "rounding the outside corner must retain the merged top");
}

#[test]
fn sphere_booleans() {
    let s = sphere(Vec3::ZERO, 15.0).unwrap();
    let m = measure(&s).unwrap();
    assert!(rel(m.volume, 4.0 / 3.0 * PI * 3375.0) < 1e-3, "{}", m.volume);
    // One spherical face, closed along its seam from pole to pole.
    assert_eq!((m.merged.faces, m.merged.edges), (1, 1));
    // A ball cut out of the top face of a slab (oracle 14).
    let b = box_solid(Vec3::new(-25.0, -25.0, -20.0), Vec3::new(25.0, 25.0, 0.0)).unwrap();
    let c = boolean(&b, &s, BoolOp::Cut).unwrap().unwrap();
    let m = measure(&c).unwrap();
    assert!(rel(m.volume, 50.0 * 50.0 * 20.0 - 2.0 / 3.0 * PI * 3375.0) < 1e-3, "{}", m.volume);
    // The box's 6 faces and the sphere's; its 12 edges, the rim circle and the sphere's seam down
    // to its pole; its 8 corners, the rim's vertex and the pole.
    assert_eq!((m.merged.faces, m.merged.edges, m.merged.vertices), (7, 14, 10));
}

/// The corner of a box within 0.0001 mm of a ball's axis in x and in y (#29854). The quarter it
/// keeps built before a point beside a pole was read as off it, and must go on building: read so,
/// the whole-face check misses a seam, and the boolean runs again as before. The other corner cuts
/// the ball only with the point read as off the pole; it once came out 19,142 mm³ short.
#[test]
fn a_box_corner_beside_a_balls_poles_builds() {
    let r = 1000.0_f64;
    let ball = sphere(Vec3::ZERO, r).unwrap();
    let whole = 4.0 / 3.0 * PI * r * r * r;
    let slab = |h: f64| PI * (r * r * h - h * h * h / 3.0);
    let wedge = |x: f64, y: f64| whole / 4.0 - (slab(x) + slab(y)) / 2.0 + 2.0 * r * x * y;
    let cases = [(5e-5, 5e-5, BoolOp::Intersect, wedge(5e-5, 5e-5)), (1e-4, -2e-5, BoolOp::Cut, whole - wedge(1e-4, -2e-5))];
    let ball_ref = &ball;
    std::thread::scope(|scope| {
        let handles: Vec<_> = cases
            .into_iter()
            .map(|(x, y, op, want)| {
                std::thread::Builder::new()
                    .stack_size(8 << 20)
                    .spawn_scoped(scope, move || {
                        let tool = box_solid(Vec3::new(x, y, -2.0 * r), Vec3::new(2.0 * r, 2.0 * r, 2.0 * r)).unwrap();
                        // (checked at the end of the feature, as the app does)
                        let made = validating(Validation::EachFeature, || {
                            let made = boolean(ball_ref, &tool, op)?.unwrap();
                            check_kept(&made).map(|()| made)
                        });
                        let got = made.0.unwrap().volume_at(1e-7).unwrap();
                        assert!(rel(got, want) < 1e-10, "corner ({x}, {y}): {got} against {want}");
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// #29854: half a ball and a box whose corner lies `a` from the ball's axis, a side of it 0.00002
/// past the axis. A meridian of the ball ends up to a fifth of the radius from the pole here, and the
/// step that joins it to the next edge moves it only twice as far as its end: too little for a
/// limit of ten times, with which these were refused.
///
/// By hand: a quarter of the cap past `a`, pi (r - a)^2 (2 r + a) / 3, less half the slab of
/// thickness h between the axis and the side, h (r^2 acos(a / r) - a sqrt(r^2 - a^2)).
#[test]
fn half_a_ball_meets_a_box_corner_a_fifth_of_its_radius_from_the_pole() {
    let h = 2e-5;
    for (r, a) in [(25.0_f64, 5.0_f64), (55.44, 11.088), (60.0, 4.487)] {
        let below = box_solid(Vec3::new(-2.5 * r, -2.5 * r, -2.5 * r), Vec3::new(2.5 * r, 2.5 * r, 0.0)).unwrap();
        let tool = box_solid(Vec3::new(a, h, -2.5 * r), Vec3::new(a + 2.5 * r, h + 2.5 * r, 2.5 * r)).unwrap();
        let cap = PI * (r - a) * (r - a) * (2.0 * r + a) / 3.0;
        let want = cap / 4.0 - h * (r * r * (a / r).det_acos() - a * (r * r - a * a).sqrt()) / 2.0;
        let made = validating(Validation::EachFeature, || {
            let half = boolean(&sphere(Vec3::ZERO, r).unwrap(), &below, BoolOp::Cut)?.unwrap();
            let made = boolean(&half, &tool, BoolOp::Intersect)?.unwrap();
            check_kept(&made).map(|()| made)
        });
        let got = made.0.unwrap().volume_at(1e-7).unwrap();
        assert!(rel(got, want) < 1e-9, "radius {r}, corner at {a}: {got} against {want}");
    }
}

/// #29854: a box whose upright edge passes exactly the tolerance, 0.00002, beside a ball's axis, on
/// a side that goes through it. The intersection built before a pole that far off an edge was kept
/// from splitting it, and must go on building: refused so, it is done again with the split.
#[test]
fn a_box_corner_the_tolerance_off_a_balls_axis_meets_the_ball() {
    for r in [5.0_f64, 10.0, 25.0] {
        let ball = sphere(Vec3::ZERO, r).unwrap();
        let h = 2e-5;
        let want = PI * r * r * r / 3.0 + PI * (r * r * h - h * h * h / 3.0) / 2.0;
        let tool = box_solid(Vec3::new(-h, 0.0, -2.0 * r), Vec3::new(2.0 * r, 2.0 * r, 2.0 * r)).unwrap();
        let made = validating(Validation::EachFeature, || {
            let made = boolean(&ball, &tool, BoolOp::Intersect)?.unwrap();
            check_kept(&made).map(|()| made)
        });
        let got = made.0.unwrap().volume_at(1e-7).unwrap();
        assert!(rel(got, want) < 1e-10, "radius {r}: {got} against {want}");
    }
}

/// #41206: an imported block whose edges bow, and a ball with its seam over two of them. Where no
/// answer stands, the intersection is also made with the vertex beside the seam left on its loose
/// edge, once: not again with each of the other ways to read the ball.
#[test]
fn the_other_readings_of_a_ball_do_not_try_its_loose_edges_again() {
    use solidcore_ops::session::{settling_latitudes, settling_splits};
    let text = include_str!("../../engine/src/tests/fixtures/block-bowed-edges-ball-over-two-edges.step");
    let block = step_import(text).unwrap().bodies.remove(0).body;
    let ball = sphere(Vec3::new(18.249822003604955, 28.3672, 45.07997488788512), 18.8868).unwrap();
    let runs = std::cell::RefCell::new(Vec::new());
    let _ = settling_latitudes(
        || {
            runs.borrow_mut().push(0);
            settling_splits(
                || {
                    *runs.borrow_mut().last_mut().unwrap() += 1;
                    crate::smlib_boolean::boolean_as_read(&block, &ball, BoolOp::Intersect, None).is_ok()
                },
                |_| false,
                |_| true,
            )
        },
        |_| false,
    );
    let runs = runs.take();
    let (first, others) = runs.split_first().unwrap();
    assert_eq!(*first, 2);
    assert!(!others.is_empty() && others.iter().all(|n| *n == 1), "{runs:?}");
}

#[test]
fn similar_spheres_meet() {
    // bherbruck/solidcraft#232: the contact test compared every pair of nearby triangles of the
    // two fine sphere meshes and gave up past its work limit, so their join was refused.
    let a = sphere(Vec3::ZERO, 10.0).unwrap();
    for (x, meet) in [(12.0, true), (4.0, true), (20.0, true), (20.5, false)] {
        let b = sphere(Vec3::new(x, 0.0, 0.0), 10.0).unwrap();
        assert_eq!(a.meets(&b).unwrap(), meet, "centres {x} mm apart");
    }
}

#[test]
fn body_contact_checks_every_material_region_for_containment() {
    let remote = box_solid(Vec3::new(-20.0, 0.0, 0.0), Vec3::new(-15.0, 5.0, 5.0)).unwrap();
    let inner = box_solid(Vec3::new(2.0, 2.0, 2.0), Vec3::new(8.0, 8.0, 8.0)).unwrap();
    let outer = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    // One region sits 2 mm inside the outer box. Neither boundary crosses the
    // other body, and the remote region is wholly outside the box.
    for (order, regions) in [[remote.clone(), inner.clone()], [inner, remote]].iter().enumerate() {
        let pieces = join_apart(regions).unwrap().unwrap();
        for angle in [0.0, 0.6] {
            let pieces = transform(&pieces, Vec3::ZERO, Vec3::ZERO, Vec3::Z, angle).unwrap();
            let outer = transform(&outer, Vec3::ZERO, Vec3::ZERO, Vec3::Z, angle).unwrap();
            let m = measure(&pieces).unwrap();
            assert_eq!((pieces.material_region_count(), m.faces, m.edges, m.vertices), (2, 12, 24, 16));
            assert!(pieces.meets(&outer).unwrap(), "compound order {order} at {angle} rad");
            assert!(outer.meets(&pieces).unwrap(), "box against compound order {order} at {angle} rad");
        }
    }
}

#[test]
fn body_contact_propagates_the_stop_token() {
    let a = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let b = box_solid(Vec3::new(8.0, 0.0, 0.0), Vec3::new(18.0, 10.0, 10.0)).unwrap();
    let stop = Stop::new();
    stop.stop();

    let stopped = stop.within(|| a.meets(&b));
    assert!(matches!(&stopped, Err(KernelError::Stopped(s)) if s.contains("cancelled")), "{stopped:?}");
    assert!(a.meets(&b).unwrap());
}

#[test]
fn body_contact_uses_the_distance_across_a_diagonal_gap() {
    let size = Vec3::new(10.0, 10.0, 20.0);
    let a = box_solid(Vec3::ZERO, size).unwrap();
    for angle in [0.0, 0.6] {
        let a = transform(&a, Vec3::ZERO, Vec3::ZERO, Vec3::Z, angle).unwrap();
        // The closest points are on the vertical edges. The contact tolerance is
        // 0.00490 mm at zero rotation and at most 0.00566 mm after rotation.
        // The gaps are sqrt(2) times the axis offsets, 0.00424 and 0.00636 mm.
        for (offset, meets) in [(0.003, true), (0.0045, false)] {
            let min = Vec3::new(10.0 + offset, 10.0 + offset, 0.0);
            let b = box_solid(min, min + size).unwrap();
            let b = transform(&b, Vec3::ZERO, Vec3::ZERO, Vec3::Z, angle).unwrap();
            assert_eq!(a.meets(&b).unwrap(), meets, "axis offset {offset}, rotation {angle} rad");
            assert_eq!(b.meets(&a).unwrap(), meets, "swapped at offset {offset}, rotation {angle} rad");
        }
    }
}

#[test]
fn body_contact_distinguishes_a_clear_bore_from_touching_and_overlap() {
    let hole = cylinder(Vec3::new(30.0, 20.0, -1.0), Vec3::Z, 3.3, 7.0).unwrap();
    let slab = box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 5.0)).unwrap();
    let plate = boolean(&slab, &hole, BoolOp::Cut).unwrap().unwrap();
    let pin = cylinder(Vec3::new(30.0, 20.0, -4.0), Vec3::Z, 3.0, 13.0).unwrap();
    let touching = box_solid(Vec3::new(0.0, 0.0, 5.0), Vec3::new(10.0, 10.0, 15.0)).unwrap();
    let above = box_solid(Vec3::new(12.0, 0.0, 5.02), Vec3::new(22.0, 10.0, 15.02)).unwrap();
    let sunk = box_solid(Vec3::new(50.0, 30.0, -2.0), Vec3::new(60.0, 40.0, 8.0)).unwrap();
    let far = box_solid(Vec3::new(200.0, 0.0, 0.0), Vec3::new(210.0, 10.0, 10.0)).unwrap();

    // The pin has 0.3 mm radial clearance and the lifted cube clears the plate by
    // 0.02 mm. Both gaps exceed the plate's 0.0145 mm contact reach.
    for (a, b, meets) in [
        (&plate, &pin, false),
        (&plate, &touching, true),
        (&plate, &above, false),
        (&plate, &sunk, true),
        (&plate, &far, false),
        (&touching, &above, false),
    ] {
        assert_eq!(a.meets(b).unwrap(), meets);
    }
}

#[test]
fn chamfer_top_loop_mitres() {
    let b = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0)).unwrap();
    let edges = [Vec3::new(0.0, 15.0, 20.0), Vec3::new(20.0, 0.0, 20.0), Vec3::new(40.0, 15.0, 20.0), Vec3::new(20.0, 30.0, 20.0)];
    let c = chamfer(&b, &edges, 2.0).unwrap();
    let m = measure(&c).unwrap();
    assert!(rel(m.volume, 23730.666667) < 1e-6, "{}", m.volume);
    assert_eq!(m.merged.faces, 10);
}

/// #655: chamfers of the square-to-circle loft (`loft_and_sweep`, tests/oracle/17-loft) stay
/// accepted. The action-matrix baseline records every `edge.chamfer` of that body as passing.
/// Each edge is chamfered alone at the matrix distance
/// `round3((min(own length, lengths of the edges that share an endpoint) * 0.1).max(0.01))`
/// (`apps/solidcraft-cli/tests/action_matrix.rs`), the length being the display polyline.
///
/// The square's side is 40, and the creases that meet it are longer (`√(2500 − 400√2)`, from a
/// corner `(±20, ±20, 0)` to the circle point in that direction `(±10/√2, ±10/√2, 40)`), so a
/// bottom edge's distance is 4. Each top edge is a quarter of the radius-10 circle. The display
/// mesh bisects that quarter until a chord sags at most the body's size / 1000 (the box diagonal
/// `40√3`) and turns at most 20°: eight chords, `160 sin(π/32)`. A tenth of that rounds to 1.568,
/// and a crease meets that arc, so it takes 1.568 too. The side faces are ruled, so the chamfer
/// has no closed volume: one valid lump, strictly less than the loft, is the whole check.
#[test]
fn chamfer_square_to_circle_loft() {
    let sq = Loop2::polygon(&[Vec2::new(-20.0, -20.0), Vec2::new(20.0, -20.0), Vec2::new(20.0, 20.0), Vec2::new(-20.0, 20.0)]);
    let body = loft(&[(Plane::XY, sq), (Plane::XY.offset(40.0), Loop2::circle(Vec2::ZERO, 10.0))]).unwrap();
    let loft_volume = measure(&body).unwrap().volume;
    assert!(rel(loft_volume, 35080.725116) < 1e-6, "{loft_volume}");

    // Same `round3` as the action matrix.
    let round3 = |x: f64| {
        let r = (x * 1000.0).round() / 1000.0;
        if r == 0.0 { 0.0 } else { r }
    };
    let side = 40.0;
    let quarter = 10.0 * std::f64::consts::FRAC_PI_2;
    let inset = 20.0 - 5.0 * std::f64::consts::SQRT_2;
    let crease_len = (2.0 * inset * inset + side * side).sqrt();
    // Eight equal chords of the quarter: bisection stops at 11.25°, where the sag
    // `10 (1 − cos(π/32))` is under `40√3 / 1000` and the turn is under 20°.
    let chords = 8.0 * 20.0 * (std::f64::consts::PI / 32.0).det_sin();
    assert!(crease_len > side && side > quarter && quarter > chords, "crease {crease_len}, arc {quarter}, chords {chords}");
    let bottom_d = round3((side * 0.1).max(0.01));
    let top_d = round3((chords * 0.1).max(0.01));
    assert!((bottom_d - 4.0).abs() < 1e-12 && (top_d - 1.568).abs() < 1e-12, "{bottom_d} {top_d}");

    let on_circle = 5.0 * std::f64::consts::SQRT_2;
    let crease_mid = |x: f64, y: f64| Vec3::new((x + x.signum() * on_circle) * 0.5, (y + y.signum() * on_circle) * 0.5, 20.0);
    // Bottoms, then the quarter-circle edges, then the creases (the matrix chamfers each alone).
    let edges = [
        (Vec3::new(0.0, -20.0, 0.0), bottom_d),
        (Vec3::new(20.0, 0.0, 0.0), bottom_d),
        (Vec3::new(0.0, 20.0, 0.0), bottom_d),
        (Vec3::new(-20.0, 0.0, 0.0), bottom_d),
        (Vec3::new(10.0, 0.0, 40.0), top_d),
        (Vec3::new(0.0, 10.0, 40.0), top_d),
        (Vec3::new(-10.0, 0.0, 40.0), top_d),
        (Vec3::new(0.0, -10.0, 40.0), top_d),
        (crease_mid(-20.0, 20.0), top_d),
        (crease_mid(20.0, 20.0), top_d),
        (crease_mid(20.0, -20.0), top_d),
        (crease_mid(-20.0, -20.0), top_d),
    ];
    let next = std::sync::atomic::AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(edges.len());
    std::thread::scope(|scope| {
        let body = &body;
        let edges = &edges;
        let next = &next;
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                std::thread::Builder::new()
                    .stack_size(16 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        loop {
                            let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            if i >= edges.len() {
                                break;
                            }
                            let (point, distance) = edges[i];
                            let made = chamfer(body, &[point], distance).unwrap_or_else(|e| panic!("{point:?} at {distance}: {e}"));
                            assert!(made.validity().is_empty(), "{point:?} at {distance}: {:?}", made.validity());
                            assert_eq!(made.lumps().unwrap_or_else(|e| panic!("{point:?}: {e}")).len(), 1, "{point:?}");
                            let volume = measure(&made).unwrap().volume;
                            assert!(volume < loft_volume, "{point:?} at {distance}: {volume} is not below {loft_volume}");
                        }
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// #655: the four creases of that loft, chamfered together at the same 1.568 mm, stay
/// accepted. Each ends on-vertex at a different point of the circle, so each trace
/// still starts at its tip. Two edges that meet at one point are the tangent bore
/// seam (`fillets/14283-chamfer-tangent-bore-edges`), which starts at the regular end.
#[test]
fn chamfer_square_to_circle_loft_creases_together() {
    let sq = Loop2::polygon(&[Vec2::new(-20.0, -20.0), Vec2::new(20.0, -20.0), Vec2::new(20.0, 20.0), Vec2::new(-20.0, 20.0)]);
    let body = loft(&[(Plane::XY, sq), (Plane::XY.offset(40.0), Loop2::circle(Vec2::ZERO, 10.0))]).unwrap();
    let on_circle = 5.0 * std::f64::consts::SQRT_2;
    let crease_mid = |x: f64, y: f64| Vec3::new((x + x.signum() * on_circle) * 0.5, (y + y.signum() * on_circle) * 0.5, 20.0);
    let edges = [crease_mid(-20.0, 20.0), crease_mid(20.0, 20.0), crease_mid(20.0, -20.0), crease_mid(-20.0, -20.0)];
    let made = chamfer(&body, &edges, 1.568).unwrap_or_else(|e| panic!("{e}"));
    assert!(made.validity().is_empty(), "{:?}", made.validity());
    assert_eq!(made.lumps().unwrap_or_else(|e| panic!("{e}")).len(), 1);
    let volume = measure(&made).unwrap().volume;
    assert!(volume < measure(&body).unwrap().volume, "{volume}");
}

#[test]
fn chamfer_sloped_basin_rim() {
    let slab = box_solid(Vec3::ZERO, Vec3::new(100.0, 60.0, 30.0)).unwrap();
    let rectangle = |x0, y0, x1, y1| Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]);
    let pocket =
        loft(&[(Plane::XY.offset(30.0), rectangle(20.0, 4.0, 80.0, 50.0)), (Plane::XY.offset(10.0), rectangle(30.0, 20.0, 70.0, 40.0))]).unwrap();
    let basin = boolean(&slab, &pocket, BoolOp::Cut).unwrap().unwrap();
    let result = chamfer(&basin, &[Vec3::new(50.0, 4.0, 30.0)], 2.0).unwrap();
    // The removed triangular section has area s² sin(phi)/2. Its length varies
    // linearly between the sloped end walls, so its centroid gives the mean length.
    let wall_slope: f64 = (20.0 - 4.0) / (30.0 - 10.0); // horizontal run / vertical drop
    let drop = 2.0 / (1.0 + wall_slope.det_powi(2)).sqrt();
    let removed = drop * (60.0 - drop / 3.0);
    let before = measure(&basin).unwrap();
    let after = measure(&result).unwrap();
    assert!(rel(after.volume, before.volume - removed) < 1e-8, "{} vs {}", after.volume, before.volume - removed);
    assert_eq!(result.lumps().unwrap().len(), 1);
    assert!(result.validity().is_empty());
    let mesh = result.mesh(&crate::MeshTolerance::chord(0.01)).unwrap();
    assert!(!mesh.contains(Vec3::new(50.0, 3.5, 29.9)));
    assert!(mesh.contains(Vec3::new(50.0, 3.5, 28.0)));
}

/// `chamfer_sloped_basin_rim`'s basin with its front rim `margin` wide at the top.
fn sloped_basin(margin: f64) -> Body {
    let rectangle = |x0, y0, x1, y1| Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]);
    let slab = box_solid(Vec3::ZERO, Vec3::new(100.0, 60.0, 30.0)).unwrap();
    let pocket =
        loft(&[(Plane::XY.offset(30.0), rectangle(20.0, margin, 80.0, 50.0)), (Plane::XY.offset(10.0), rectangle(30.0, 20.0, 70.0, 40.0))]).unwrap();
    boolean(&slab, &pocket, BoolOp::Cut).unwrap().unwrap()
}

/// What an equal-distance chamfer `d` of [`sloped_basin`]'s rim edge at y = `margin` takes, built
/// as if the top went on past the slab's front face y = 0 and then cut by it (the owner's ruling
/// of 2026-10-30, d7: a chamfer that reaches or runs past a rim builds). Its section in (y, z) is
/// the triangle of the edge (margin, 30), the top's contact (margin − d, 30) and the wall's
/// contact d down the wall towards (20, 10) (run 20 − margin over the drop 20), clipped to
/// y >= 0. At height z it runs between the sloped end walls x = 20 + (30 − z)/2 and
/// 80 − (30 − z)/2 (planar, x by z alone), which cut it, so its length there is 30 + z: it takes
/// ∬ (30 + z) dy dz over the clipped section, area · 30 + ∬ z, both exact by the shoelace sums
/// over the polygon (the first moment Σ (z₀ + z₁)(y₀ z₁ − y₁ z₀) / 6).
fn sloped_basin_rim_chamfer_removed(margin: f64, d: f64) -> f64 {
    let len = ((20.0 - margin).det_powi(2) + 400.0).sqrt();
    let (e, t) = ((margin, 30.0), (margin - d, 30.0));
    let w = (margin + d * (20.0 - margin) / len, 30.0 - d * 20.0 / len);
    let poly = if t.0 >= 0.0 {
        vec![e, t, w]
    } else {
        let s = -t.0 / (w.0 - t.0);
        vec![e, (0.0, 30.0), (0.0, t.1 + s * (w.1 - t.1)), w]
    };
    let (mut area, mut moment) = (0.0, 0.0);
    for i in 0..poly.len() {
        let ((y0, z0), (y1, z1)) = (poly[i], poly[(i + 1) % poly.len()]);
        let c = y0 * z1 - y1 * z0;
        area += c / 2.0;
        moment += (z0 + z1) * c / 6.0;
    }
    area.abs() * 30.0 + moment.abs()
}

/// A chamfer as wide as a basin's thin rim (`chamfer_sloped_basin_rim`'s basin with the rim
/// `margin` wide at the top) uses the rim's top up, its leg ending on the slab's front edge:
/// it builds (the owner's ruling of 2026-10-30, d7), taking the whole triangle
/// ([`sloped_basin_rim_chamfer_removed`]: unclipped, d · drop / 2 · (60 − drop / 3) with
/// drop = 20 d / √((20 − margin)² + 400)): 21.662379 at 1 on the 1 mm rim, 5.359321 at 0.5 on
/// the 0.5 mm one.
#[test]
fn chamfer_as_wide_as_sloped_basin_rim_builds() {
    // The formula reads the fitting chamfer of `chamfer_sloped_basin_rim` as that test does.
    let drop = 2.0 / (1.0 + 0.8f64.det_powi(2)).sqrt();
    assert!(rel(sloped_basin_rim_chamfer_removed(4.0, 2.0), drop * (60.0 - drop / 3.0)) < 1e-12);
    for margin in [0.5, 1.0] {
        let b = sloped_basin(margin);
        let made = chamfer(&b, &[Vec3::new(50.0, margin, 30.0)], margin).unwrap_or_else(|e| panic!("{margin}: {e}"));
        assert!(made.validity().is_empty(), "{margin}: {:?}", made.validity());
        let want = measure(&b).unwrap().volume - sloped_basin_rim_chamfer_removed(margin, margin);
        assert!(rel(measure(&made).unwrap().volume, want) < 1e-8, "{margin}: {} vs {want}", measure(&made).unwrap().volume);
    }
}

/// A chamfer wider than a basin's thin rim runs its leg off the rim's top, over the slab's front
/// edge (a cliff): it builds as if the top went on and is cut by the front face (the owner's
/// ruling of 2026-10-30, d7), lowering the front face where it crosses it
/// ([`sloped_basin_rim_chamfer_removed`], clipped to y >= 0): 73.450475 for 2 and 142.112912 for
/// 3 on the 1 mm rim, 184.526613 for 4 on the 0.5 mm one.
#[test]
fn chamfer_wider_than_sloped_basin_rim_builds() {
    for (margin, distance) in [(1.0, 2.0), (1.0, 3.0), (0.5, 4.0)] {
        let b = sloped_basin(margin);
        let made = chamfer(&b, &[Vec3::new(50.0, margin, 30.0)], distance).unwrap_or_else(|e| panic!("{margin}, {distance}: {e}"));
        assert!(made.validity().is_empty(), "{margin}, {distance}: {:?}", made.validity());
        let want = measure(&b).unwrap().volume - sloped_basin_rim_chamfer_removed(margin, distance);
        assert!(rel(measure(&made).unwrap().volume, want) < 1e-8, "{margin}, {distance}: {} vs {want}", measure(&made).unwrap().volume);
    }
}

#[test]
fn mesh_corner_normals_survive_welding_reflection_and_nonuniform_scale() {
    let positions = [Vec3::ZERO, Vec3::X, Vec3::Y];
    let normals = [[Vec3::new(1., 0., 1.), Vec3::new(0., 1., 1.), Vec3::Z]];
    let body = crate::mesh_body_with_normals(&positions, &[[0, 1, 2]], &normals).unwrap();
    let matrix = [[-2., 0., 0., 0.], [0., 3., 0., 0.], [0., 0., 0.5, 0.], [7., 11., 13., 1.]];
    let moved = crate::transform_matrix(&body, matrix).unwrap();
    let mesh = moved.mesh(&crate::MeshTolerance::chord(0.01)).unwrap();
    let expected = [Vec3::new(-0.5, 0., 2.).normalized().unwrap(), Vec3::Z, Vec3::new(0., 1. / 3., 2.).normalized().unwrap()];
    for (actual, expected) in mesh.normals.iter().zip(expected) {
        assert!((*actual - expected).len() < 1e-12);
    }
    let tiny = crate::transform_matrix(&body, [[1e-6, 0., 0., 0.], [0., 1e-6, 0., 0.], [0., 0., 1e-6, 0.], [0., 0., 0., 1.]]).unwrap();
    let tiny = tiny.mesh(&crate::MeshTolerance::chord(0.01)).unwrap();
    assert!((tiny.normals[0] - Vec3::new(1., 0., 1.).normalized().unwrap()).len() < 1e-12);
    assert!((tiny.normals[0].len() - 1.).abs() < 1e-12, "normal magnitude must not depend on a small geometric scale");
    let [a, b, c] = mesh.triangles[0].map(|i| mesh.positions[i as usize]);
    assert!((b - a).cross(c - a).z > 0.);
    assert_eq!(body.triangle_mesh().unwrap().1, &[[0, 1, 2]]);
    assert!(crate::mesh_body_with_normals(&positions, &[[0, 1, 2]], &[[Vec3::ZERO; 3]]).is_err());
    assert!(crate::mesh_body_with_normals(&positions, &[[0, 1, 2]], &[[Vec3::Z; 3]; 2]).is_err());
}

#[test]
fn packed_mesh_winding_repairs_pairs_and_leaves_non_manifold_edges_alone() {
    let positions = [
        [0., 0., 0.],
        [1., 0., 0.],
        [0., 1., 0.],
        [1., 1., 0.],
        [10., 0., 0.],
        [11., 0., 0.],
        [10., 1., 0.],
        [10., 0., 1.],
        [10., -1., 0.],
        [0., 0., 0.],
    ];
    let triangles = [[0, 9, 1], [0, 1, 2], [1, 2, 3], [4, 5, 6], [4, 5, 7], [4, 5, 8]];
    let mut normals = [[0., 0., 1., 0., 0., 1., 0., 0., 1.]; 6];
    normals[2] = [1., 0., 0., 0., 1., 0., 0., 0., 1.];

    let body = crate::Body::from_packed_mesh(&positions, &triangles, &normals).unwrap();
    let (welded_positions, welded_triangles) = body.triangle_mesh().unwrap();
    assert_eq!(welded_positions.len(), 9);
    assert_eq!(welded_triangles, &[[0, 1, 2], [1, 3, 2], [4, 5, 6], [4, 5, 7], [4, 5, 8]]);
    assert_eq!(body.triangle_corner_normals().unwrap()[1], [Vec3::X, Vec3::Z, Vec3::Y]);
    assert!(!body.is_closed_mesh());
}

#[test]
fn a_flat_scan_keeps_its_welded_source_and_rebuilds_the_same_winding() {
    // Two triangles of an open square, sharing a side that runs in the same direction.
    let positions = std::sync::Arc::from([0., 0., 0., 1., 0., 0., 0., 1., 0., 1., 1., 0., 1., 0., 0., 0., 1., 0.]);
    let facets = std::sync::Arc::from([0, 1, 2, 4, 5, 3]);
    let (ready, packed, indexed) = crate::Body::from_packed_flat_mesh_indexed(positions, facets).unwrap();
    assert_eq!(packed.as_chunks::<3>().0, &[[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [1., 1., 0.]]);
    assert_eq!(indexed, [0, 1, 2, 1, 2, 3], "source order is kept for shading");
    let reopened = crate::Body::from_packed_mesh(packed.as_chunks::<3>().0, indexed.as_chunks::<3>().0, &[]).unwrap();
    assert_eq!(ready.triangle_mesh(), reopened.triangle_mesh());
    assert_eq!(reopened.triangle_mesh().unwrap().1, &[[0, 1, 2], [1, 3, 2]]);
}

#[test]
fn fan_diagonals_travel_with_their_vertices_through_welding_and_a_move() {
    // A quad fan split as two triangles, with repeated corners in the file that no triangle
    // needs and a pair that repeats one vertex: the diagonals mark the sides a split added
    // inside a face (#26924).
    let positions = [Vec3::ZERO, Vec3::X, Vec3::new(1., 1., 0.), Vec3::new(0., 1., 0.), Vec3::ZERO, Vec3::X];
    let triangles = [[0, 1, 2], [0, 2, 3]];
    let body = crate::mesh_body_with_fan_diagonals(&positions, &triangles, &[], &[[1, 3], [4, 3], [5, 5], [3, 1]]).unwrap();
    // Welding merges the repeated corners; the diagonals follow their vertices onto the merged
    // ones, and the pair that collapsed onto one vertex marks no side and is left out.
    assert_eq!(body.fan_diagonals().unwrap(), &[[1, 3], [0, 3], [3, 1]]);
    // A move keeps vertex identity, so the diagonals still name their vertices.
    let moved = crate::transform_matrix(&body, [[1., 0., 0., 5.], [0., 1., 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.]]).unwrap();
    assert_eq!(moved.fan_diagonals().unwrap(), &[[1, 3], [0, 3], [3, 1]]);
    // Reduction re-topologizes the mesh: the marks do not name sides of the result.
    let (reduced, _) = crate::reduce_mesh(&body, 2).unwrap();
    assert!(reduced.fan_diagonals().unwrap().is_empty());
    // A diagonal that names a missing vertex is refused like a bad triangle index.
    assert!(crate::mesh_body_with_fan_diagonals(&positions, &triangles, &[], &[[0, 99]]).is_err());
    // A body whose source had no polygons marks nothing.
    assert!(crate::mesh_body(&positions, &triangles).unwrap().fan_diagonals().unwrap().is_empty());
}

#[test]
fn mesh_import_preserves_a_cavity_with_one_reversed_triangle() {
    let mut points = Vec::new();
    let mut faces = Vec::new();
    for (offset, lo, hi) in [(0, 0., 30.), (8, 10., 20.)] {
        points.extend((0..8).map(|i| [1, 2, 4].map(|bit| if i & bit == 0 { lo } else { hi })));
        for [a, b, c, d] in [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]] {
            for [a, b, c] in [[a, b, c], [a, c, d]] {
                faces.push(if offset == 0 { [a, b, c] } else { [a, c, b].map(|v| v + offset) });
            }
        }
    }
    let corner_normals = [1., 0., 0., 0., 1., 0., 0., 0., 1.];
    for reversed in [12, 17] {
        let mut given = faces.clone();
        given[reversed].swap(1, 2);
        let body = Body::from_packed_mesh(&points, &given, &vec![corner_normals; faces.len()]).unwrap();
        assert!(body.is_closed_mesh());
        // The inner cube removes 10³ mm³ from the 30³ mm³ outer cube.
        let volume = measure(&body).unwrap().volume;
        assert!((volume - 26_000.).abs() < 1e-8, "reversed facet {reversed}: {volume}");
        assert_eq!(body.triangle_mesh().unwrap().1, faces);
        for (i, ns) in body.triangle_corner_normals().unwrap().iter().enumerate() {
            let want = if i == reversed { [Vec3::X, Vec3::Z, Vec3::Y] } else { [Vec3::X, Vec3::Y, Vec3::Z] };
            assert_eq!(*ns, want, "facet {i}");
        }
    }
}

#[test]
fn mesh_winding_cannot_close_a_nonorientable_surface() {
    // Six-vertex projective plane. Each side belongs to two triangles, but their
    // directions cannot all be made opposite in one consistent winding.
    let triangles = [[0, 1, 2], [0, 1, 3], [0, 2, 4], [0, 3, 5], [0, 4, 5], [1, 2, 5], [1, 3, 4], [1, 4, 5], [2, 3, 4], [2, 3, 5]];
    let positions = [Vec3::X, Vec3::Y, Vec3::Z, -Vec3::X, -Vec3::Y, -Vec3::Z];
    let body = crate::mesh_body(&positions, &triangles).unwrap();
    let (_, triangles) = body.triangle_mesh().unwrap();
    let mut edges = std::collections::BTreeMap::new();
    for &[a, b, c] in triangles {
        for (from, to) in [(a, b), (b, c), (c, a)] {
            let (uses, balance) = edges.entry((from.min(to), from.max(to))).or_insert((0, 0));
            *uses += 1;
            *balance += if from < to { 1 } else { -1 };
        }
    }
    assert!(edges.values().all(|(uses, _)| *uses == 2));
    assert!(edges.values().any(|(_, balance)| *balance != 0));
    assert!(!body.is_closed_mesh());
}

#[test]
fn mesh_bodies_move_measure_and_refuse_solid_ops() {
    // Unit cube as 12 triangles with repeated corners (welded on construction).
    let c = |i: u32| Vec3::new((i & 1) as f64 * 10.0, ((i >> 1) & 1) as f64 * 10.0, ((i >> 2) & 1) as f64 * 10.0);
    let quads = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
    let mut pos = Vec::new();
    let mut tris = Vec::new();
    for q in quads {
        for t in [[q[0], q[2], q[1]], [q[0], q[3], q[2]]] {
            let n = pos.len() as u32;
            pos.extend(t.iter().map(|i| c(*i)));
            tris.push([n, n + 1, n + 2]);
        }
    }
    let b = crate::mesh_body(&pos, &tris).unwrap();
    assert!(b.is_mesh() && b.is_closed_mesh());
    let m = measure(&b).unwrap();
    assert!((m.volume - 1000.0).abs() < 1e-9 && (m.area - 600.0).abs() < 1e-9, "{m:?}");
    assert_eq!((m.faces, m.edges, m.vertices), (12, 18, 8));
    let moved = crate::transform(&b, Vec3::new(5.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.7).unwrap();
    assert!(moved.is_closed_mesh());
    assert!((measure(&moved).unwrap().volume - 1000.0).abs() < 1e-9);
    let mirrored = crate::transform_matrix(&b, [[-1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]).unwrap();
    assert!(mirrored.is_closed_mesh());
    assert!((measure(&mirrored).unwrap().volume - 1000.0).abs() < 1e-9);
    let solid = box_solid(Vec3::ZERO, Vec3::new(5.0, 5.0, 5.0)).unwrap();
    assert!(fillet(&b, &[Vec3::new(5.0, 0.0, 0.0)], 1.0).unwrap_err().to_string().contains("mesh"));
    assert!(boolean(&solid, &b, BoolOp::Union).is_err());
    assert!(crate::step_export(&[&b], "t").is_err());
    assert!(crate::mesh_body(&pos, &[[0, 1, 99]]).is_err());
    assert!(crate::mesh_body(&[Vec3::new(f64::NAN, 0.0, 0.0)], &[[0, 0, 0]]).is_err());
    assert!(crate::mesh_body(&pos, &[[0, 0, 1]]).is_err());

    // A ray meets the closed mesh with its outward normal, from outside and from inside alike.
    let hit = |b: &Body, o: Vec3, d: Vec3| b.fire_ray(o, d).unwrap().map(|h| (h.depth, h.normal));
    assert_eq!(hit(&b, Vec3::new(5.0, 5.0, 25.0), Vec3::new(0.0, 0.0, -1.0)), Some((15.0, Vec3::Z)));
    assert_eq!(hit(&b, Vec3::new(5.0, 5.0, 5.0), Vec3::Z), Some((5.0, Vec3::Z)));
    assert_eq!(hit(&b, Vec3::new(5.0, 5.0, 5.0), Vec3::new(-1.0, 0.0, 0.0)), Some((5.0, Vec3::new(-1.0, 0.0, 0.0))));
    // An open mesh has no outside: its normal faces the ray, from either side.
    let sheet = crate::mesh_body(&[Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), Vec3::new(0.0, 10.0, 0.0)], &[[0, 1, 2]]).unwrap();
    assert!(!sheet.is_closed_mesh());
    assert_eq!(hit(&sheet, Vec3::new(2.0, 2.0, 4.0), Vec3::new(0.0, 0.0, -1.0)), Some((4.0, Vec3::Z)));
    assert_eq!(hit(&sheet, Vec3::new(2.0, 2.0, -4.0), Vec3::Z), Some((4.0, Vec3::new(0.0, 0.0, -1.0))));
}

/// `Body::face_line_hit` on the Ø40 × 40 cylinder about +Z, exactly, in closed form.
/// - A line through the axis meets the side at the same distance both ways, (±20, 0, 20): the tie
///   goes to the meeting ahead along the direction, whichever way the line points.
/// - A line lying on the side (a ruling, here at 33° and on the side's seam) is no single place
///   on it: `None`, not a failure. Each end meets it once, on its rim, at z = 0 and z = 40.
#[test]
fn a_line_meets_a_cylinders_face_ahead_on_a_tie_and_not_at_all_along_it() {
    let b = cylinder(Vec3::ZERO, Vec3::Z, 20.0, 40.0).unwrap();
    let side = (0..b.face_count()).find(|&f| matches!(face_surface(&b, f), Some(FaceSurface::Cylinder { .. }))).unwrap();
    let ends: Vec<usize> = (0..b.face_count()).filter(|&f| f != side).collect();
    assert_eq!(ends.len(), 2);
    let centre = Vec3::new(0.0, 0.0, 20.0);
    for (dir, ahead) in [(Vec3::X, Vec3::new(20.0, 0.0, 20.0)), (-Vec3::X, Vec3::new(-20.0, 0.0, 20.0))] {
        let got = b.face_line_hit(side, centre, dir).unwrap().unwrap();
        assert!(got.dist(ahead) < 1e-9, "along {dir:?}: {got:?}, not {ahead:?}");
    }
    for a in [33f64.to_radians(), crate::build::SEAM_ANGLE] {
        let rim = Vec3::new(20.0 * a.det_cos(), 20.0 * a.det_sin(), 0.0);
        for (z, dir) in [(30.0, -Vec3::Z), (10.0, Vec3::Z)] {
            let on = rim + Vec3::new(0.0, 0.0, z);
            assert_eq!(b.face_line_hit(side, on, dir).unwrap(), None, "at {a} rad, z = {z}");
            let mut met: Vec<Vec3> = ends.iter().filter_map(|&f| b.face_line_hit(f, on, dir).unwrap()).collect();
            met.sort_by(|p, q| p.z.total_cmp(&q.z));
            assert_eq!(met.len(), 2, "at {a} rad, z = {z}: {met:?}");
            assert!(met[0].dist(rim) < 1e-9 && met[1].dist(rim + Vec3::new(0.0, 0.0, 40.0)) < 1e-9, "at {a} rad, z = {z}: {met:?}");
        }
    }
}

#[test]
fn concave_fillet() {
    // An L made of a base and a wall (one solid), fillet the inside corner.
    let base = box_solid(Vec3::ZERO, Vec3::new(80.0, 50.0, 8.0)).unwrap();
    let wall = box_solid(Vec3::new(0.0, 42.0, 0.0), Vec3::new(80.0, 50.0, 50.0)).unwrap();
    let l = boolean(&base, &wall, BoolOp::Union).unwrap().unwrap();
    let v0 = measure(&l).unwrap().volume;
    let f = fillet(&l, &[Vec3::new(40.0, 42.0, 8.0)], 5.0).unwrap();
    let m = measure(&f).unwrap();
    assert!(rel(m.volume, v0 + (25.0 - 25.0 * PI / 4.0) * 80.0) < 1e-4, "{} vs {}", m.volume, v0 + (25.0 - 25.0 * PI / 4.0) * 80.0);
    assert_eq!(m.merged.face_types.get("cylinder"), Some(&1));
}

#[test]
fn pocket_floor_loop_fillet() {
    let b = box_solid(Vec3::ZERO, Vec3::new(80.0, 60.0, 20.0)).unwrap();
    let p = box_solid(Vec3::new(15.0, 15.0, 12.0), Vec3::new(65.0, 45.0, 25.0)).unwrap();
    let mut cur = boolean(&b, &p, BoolOp::Cut).unwrap().unwrap();
    cur = fillet(&cur, &[Vec3::new(65.0, 15.0, 16.0), Vec3::new(15.0, 15.0, 16.0), Vec3::new(65.0, 45.0, 16.0), Vec3::new(15.0, 45.0, 16.0)], 5.0)
        .unwrap();
    let v1 = measure(&cur).unwrap().volume;
    // The 50 x 30 x 8 pocket, less the four concave R5 rounds of its corners filling r²(1 − π/4)
    // of section along their 8.
    let want1 = 80.0 * 60.0 * 20.0 - 50.0 * 30.0 * 8.0 + 4.0 * 25.0 * (1.0 - PI / 4.0) * 8.0;
    assert!(rel(v1, want1) < 1e-6, "{v1} vs {want1}");
    let floor: Vec<Vec3> = [(40.0, 15.0), (65.0, 30.0), (40.0, 45.0), (15.0, 30.0)].iter().map(|(x, y)| Vec3::new(*x, *y, 12.0)).collect();
    let mut pts = floor.clone();
    let d = 5.0 - 5.0 / 2f64.sqrt();
    pts.extend([(15.0 + d, 15.0 + d), (65.0 - d, 15.0 + d), (65.0 - d, 45.0 - d), (15.0 + d, 45.0 - d)].iter().map(|(x, y)| Vec3::new(*x, *y, 12.0)));
    let f = fillet(&cur, &pts, 2.0).unwrap();
    let m = measure(&f).unwrap();
    // Added: the R2 round's section, a = r²(1 − π/4), along the floor outline's straight 2(40 + 20),
    // and round its four R5 corners by Pappus: a quarter turn each at the radius of the section's
    // centroid, which sits r(10 − 3π)/(3(4 − π)) in from the wall, at 5 from the corner's axis.
    let a = 4.0 * (1.0 - PI / 4.0);
    let centroid = 5.0 - 2.0 * (10.0 - 3.0 * PI) / (3.0 * (4.0 - PI));
    let want = v1 + a * 2.0 * (40.0 + 20.0) + 4.0 * a * (PI / 2.0) * centroid;
    assert!(rel(m.volume, want) < 1e-6, "{} vs {want}", m.volume);
}

#[test]
fn round_every_edge_of_a_box() {
    let b = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0)).unwrap();
    let mut pts = Vec::new();
    for e in b.edges(0.1).unwrap() {
        pts.push(e.mid);
    }
    let f = fillet(&b, &pts, 3.0).unwrap();
    let m = measure(&f).unwrap();
    let r = 3.0f64;
    let (a, bb, c) = (40.0 - 2.0 * r, 30.0 - 2.0 * r, 20.0 - 2.0 * r);
    // Inner box grown by a ball (Steiner): V = abc + 2r(ab+bc+ca) + πr²(a+b+c) + 4/3πr³.
    let want = a * bb * c + 2.0 * r * (a * bb + bb * c + c * a) + PI * r * r * (a + bb + c) + 4.0 / 3.0 * PI * r.det_powi(3);
    assert!(rel(m.volume, want) < 1e-3, "{} vs {want}", m.volume);
    assert_eq!((m.merged.faces, m.merged.edges, m.merged.vertices), (26, 48, 24), "{:?}", m.merged);
}

#[test]
fn coplanar_curved_booleans() {
    // A box and a cylinder standing on the same plane, the cylinder's axis on the box's side.
    let a = box_solid(Vec3::ZERO, Vec3::new(40.0, 40.0, 20.0)).unwrap();
    let c = cylinder(Vec3::new(40.0, 20.0, 0.0), Vec3::Z, 12.0, 40.0).unwrap();
    let half = PI * 144.0 / 2.0;
    let u = boolean(&a, &c, BoolOp::Union).unwrap().unwrap();
    let m = measure(&u).unwrap();
    assert!(rel(m.volume, 32000.0 + half * 40.0 + half * 20.0) < 1e-3, "{}", m.volume);
    let cut = boolean(&a, &c, BoolOp::Cut).unwrap().unwrap();
    assert!(rel(measure(&cut).unwrap().volume, 32000.0 - half * 20.0) < 1e-3);
    let i = boolean(&a, &c, BoolOp::Intersect).unwrap().unwrap();
    assert!(rel(measure(&i).unwrap().volume, half * 20.0) < 1e-3);
    // A cylinder of radius 5 through the middle of a 40 x 30 x 20 box, its caps flush with the
    // box's top or bottom or past them: the cut takes the part inside, π·25 a mm of height, and
    // the union adds the parts outside. A cylinder inside but for a flush cap adds nothing.
    let b = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0)).unwrap();
    let disc = PI * 25.0;
    for (z0, z1, inside, outside) in [
        (0.0, 20.0, 20.0, 0.0),
        (-5.0, 20.0, 20.0, 5.0),
        (0.0, 25.0, 20.0, 5.0),
        (-5.0, 25.0, 20.0, 10.0),
        (5.0, 20.0, 15.0, 0.0),
        (5.0, 25.0, 15.0, 5.0),
    ] {
        let c = cylinder(Vec3::new(20.0, 15.0, z0), Vec3::Z, 5.0, z1 - z0).unwrap();
        let cut = measure(&boolean(&b, &c, BoolOp::Cut).unwrap().unwrap()).unwrap().volume;
        assert!(rel(cut, 24000.0 - disc * inside) < 1e-6, "cut z {z0}..{z1}: {cut}");
        let union = measure(&boolean(&b, &c, BoolOp::Union).unwrap().unwrap()).unwrap().volume;
        assert!(rel(union, 24000.0 + disc * outside) < 1e-6, "union z {z0}..{z1}: {union}");
    }
}

/// #29944: a cylinder r 20 m, 30 m tall, its top rim chamfered 3 m across by 4 m down, shelled
/// from below 5999.99 thick, just short of the wall that closes the chamfer's inner cone (6000).
/// That cone is left a band 0.0083 mm wide 14 m from the axis. Read back from its record, its
/// cone was worked out of that band again, tilted 3e-9 rad, and the body's check refused a gap of
/// 4.2e-5 at its edge. The cavity is the cylinder shrunk by t less the ring the chamfer grown by t
/// leaves (Pappus); the solid is 127223843759914799987/18000000 π = 22204749606533.555 mm³.
#[test]
fn shell_just_short_of_closing_a_rim_chamfer_builds() {
    let c = cylinder(Vec3::ZERO, Vec3::Z, 20000.0, 30000.0).unwrap();
    let rim = Vec3::new(12000.0, 16000.0, 30000.0);
    let b = chamfer_sides(&c, &[rim], 3000.0, ChamferSide::Distance(4000.0), false).unwrap();
    let t = 5999.99;
    let s = shell(&b, &[Vec3::ZERO], t).unwrap_or_else(|e| panic!("wall {t}: {e}"));
    let (a, h) = (3000.0 - t / 2.0, 4000.0 - 2.0 * t / 3.0);
    let ring = 2.0 * PI * (17000.0 - t / 2.0 + 2.0 * (20000.0 - t)) / 3.0 * (a * h / 2.0);
    let cavity = PI * (20000.0 - t) * (20000.0 - t) * (30000.0 - t) - ring;
    let want = 11772e9 * PI - cavity;
    let v = measure(&s).unwrap().volume;
    assert!(rel(v, want) < 1e-12, "{v} vs {want}");
}

/// #34135: the part of [`shell_just_short_of_closing_a_rim_chamfer_builds`] 100 m from the origin.
/// Moving the inner cone's generator there rounded its direction, so the band's form was 1.9e-8 mm
/// off its own cone. That cone was not proved on the form when the record was read back, and the
/// one worked out of the band, tilted 8.4e-9 rad, left a gap of 1.18e-4 at its edges, which the
/// check refused. The body has the same volume, 127223843759914799987/18000000 π, and seven faces.
#[test]
fn shell_just_short_of_closing_a_rim_chamfer_builds_far_from_the_origin() {
    let base = Vec3::new(100_000.0, -200_000.0, 50_000.0);
    let c = cylinder(base, Vec3::Z, 20000.0, 30000.0).unwrap();
    let rim = base + Vec3::new(12000.0, 16000.0, 30000.0);
    let b = chamfer_sides(&c, &[rim], 3000.0, ChamferSide::Distance(4000.0), false).unwrap();
    let t = 5999.99;
    let s = shell(&b, &[base], t).unwrap_or_else(|e| panic!("wall {t}: {e}"));
    let m = measure(&s).unwrap();
    let want = 127_223_843_759_914_799_987.0 / 18_000_000.0 * PI;
    assert!(rel(m.volume, want) < 1e-12, "{} vs {want}", m.volume);
    assert_eq!(m.merged.faces, 7, "{:?}", m.merged);
}

/// #31382: a closed hollow whose sphere or torus faces show a short arc. A box's eight corners
/// cut by a ball leave a patch each that shrinks with the wall (R 37 mm, wall 1.4: a degree and a
/// half of it), and a ring's tube cut by a small ball sweeps about half a degree of the ring. Read
/// back from its record, such a patch's sphere or torus was fitted to the arc, 7e-11 to 3e-9 mm
/// off the spline form beside it, and the body's check refused the result. The solid is the body
/// less its inward offset, each integrated in closed form but for one smooth Gauss sum.
#[test]
fn a_closed_hollow_with_a_short_sphere_or_torus_patch_builds() {
    // Gauss-Legendre, 8 points on each of 8 equal pieces
    let gauss = |a: f64, b: f64, f: &dyn Fn(f64) -> f64| -> f64 {
        const X: [(f64, f64); 4] = [
            (0.183_434_642_495_649_8, 0.362_683_783_378_362),
            (0.525_532_409_916_329, 0.313_706_645_877_887_3),
            (0.796_666_477_413_626_7, 0.222_381_034_453_374_48),
            (0.960_289_856_497_536_3, 0.101_228_536_290_376_26),
        ];
        let h = (b - a) / 16.0;
        (0..8).map(|i| a + h * f64::from(2 * i + 1)).map(|m| X.iter().map(|&(x, w)| w * h * (f(m - h * x) + f(m + h * x))).sum::<f64>()).sum()
    };
    // a box of half sides a, b, c less what a centred ball of radius r leaves of its 8 corners
    let block = |a: f64, b: f64, c: f64, r: f64| {
        let beyond = |z: f64| {
            let q = r * r - z * z;
            let x0 = (q - b * b).sqrt();
            let under = |x: f64| 0.5 * (x * (q - x * x).sqrt() + q * (x / q.sqrt()).det_asin());
            b * (a - x0) - (under(a) - under(x0))
        };
        8.0 * (a * b * c - gauss((r * r - a * a - b * b).max(0.0).sqrt(), c, &beyond))
    };
    let ball_cases = [(37.0, 0.8), (37.0, 1.4), (37.0, 1.6), (37.0, 1.7), (36.5, 2.2), (36.5, 2.4), (35.75, 3.5), (35.75, 3.8)];
    let unique_rs = [37.0_f64, 36.5, 35.75];
    let xz = Plane::new(Vec3::ZERO, Vec3::X, Vec3::new(0.0, 0.0, -1.0)).unwrap();
    let ring = Region2 { outer: Loop2::circle(Vec2::new(50.0, 0.0), 0.5), holes: vec![] };
    // Build the 3 unique ball-rounded boxes and 1 torus-sphere body once in parallel.
    let (ball_bodies, ring_body): (Vec<Body>, Body) = std::thread::scope(|scope| {
        let h_ring = std::thread::Builder::new()
            .stack_size(8 << 20)
            .spawn_scoped(scope, || {
                let t = revolve(&xz, std::slice::from_ref(&ring), Vec2::ZERO, Vec2::new(0.0, -1.0), 2.0 * PI).unwrap().pop().unwrap();
                boolean(&t, &sphere(Vec3::new(50.0, 0.0, 0.0), 0.6).unwrap(), BoolOp::Intersect).unwrap().unwrap()
            })
            .unwrap();
        let handles: Vec<_> = unique_rs
            .into_iter()
            .map(|r| {
                std::thread::Builder::new()
                    .stack_size(8 << 20)
                    .spawn_scoped(scope, move || {
                        let b = box_solid(Vec3::new(-30.0, -20.0, 0.0), Vec3::new(30.0, 20.0, 25.0)).unwrap();
                        boolean(&b, &sphere(Vec3::new(0.0, 0.0, 12.5), r).unwrap(), BoolOp::Intersect).unwrap().unwrap()
                    })
                    .unwrap()
            })
            .collect();
        (handles.into_iter().map(|h| h.join().unwrap()).collect(), h_ring.join().unwrap())
    });
    // a ring of radius 50 mm whose tube has radius m, within a ball of radius r about its tube's
    // centre: at (rho, t) of the tube's section the ball leaves |sin(phi / 2)| <= w
    let lens = |m: f64, r: f64| {
        let n = 48;
        gauss(0.0, m, &|rho| {
            let ring = (0..n).map(|j| {
                let s = 50.0 + rho * (2.0 * PI * f64::from(j) / f64::from(n)).det_cos();
                4.0 * s * ((r * r - rho * rho) / (200.0 * s)).sqrt().det_asin()
            });
            rho * 2.0 * PI / f64::from(n) * ring.sum::<f64>()
        })
    };
    let ring_walls = [0.02_f64, 0.03, 0.04, 0.05];
    let total_jobs = ball_cases.len() + ring_walls.len();
    let workers = std::thread::available_parallelism().map_or(2, usize::from).min(total_jobs).clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                std::thread::Builder::new()
                    .stack_size(8 << 20)
                    .spawn_scoped(scope, || {
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            if idx >= total_jobs {
                                break;
                            }
                            if idx < ball_cases.len() {
                                let (r, wall) = ball_cases[idx];
                                let bi = unique_rs.iter().position(|&u| u == r).unwrap();
                                let s = shell(&ball_bodies[bi], &[], wall).unwrap_or_else(|e| panic!("ball {r}, wall {wall}: {e}"));
                                let want = block(30.0, 20.0, 12.5, r) - block(30.0 - wall, 20.0 - wall, 12.5 - wall, r - wall);
                                let v = measure(&s).unwrap().volume;
                                assert!(rel(v, want) < 1e-12, "ball {r}, wall {wall}: {v} vs {want}");
                            } else {
                                let wall = ring_walls[idx - ball_cases.len()];
                                let s = shell(&ring_body, &[], wall).unwrap_or_else(|e| panic!("ring, wall {wall}: {e}"));
                                let want = lens(0.5, 0.6) - lens(0.5 - wall, 0.6 - wall);
                                let v = measure(&s).unwrap().volume;
                                assert!(rel(v, want) < 1e-10, "ring, wall {wall}: {v} vs {want}");
                            }
                        }
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

#[test]
fn shell_non_convex() {
    // An L-shaped block opened at the top of its tall part.
    let base = box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 10.0)).unwrap();
    let tower = box_solid(Vec3::ZERO, Vec3::new(20.0, 40.0, 40.0)).unwrap();
    let l = boolean(&base, &tower, BoolOp::Union).unwrap().unwrap();
    let s = shell(&l, &[Vec3::new(10.0, 20.0, 40.0)], 2.0).unwrap();
    // Outer volume minus the cavity (the L shrunk by 2, open upward).
    let outer = 60.0 * 40.0 * 10.0 + 20.0 * 40.0 * 30.0;
    let cavity = 56.0 * 36.0 * 6.0 + 16.0 * 36.0 * 32.0;
    let v = measure(&s).unwrap().volume;
    assert!(rel(v, outer - cavity) < 1e-6, "{v} vs {}", outer - cavity);
}

/// A basin: a 100 × 60 × 30 slab with a tapered pocket (60 × 46 at the top, 4 mm from the front,
/// 40 × 20 at its floor 20 down) shelled from below, each wall moved in by t with sharp edges.
/// The cavity is the slab shrunk by t (open at z = 0) less the pocket grown by t, each sloped side
/// moved out along its normal; the volume, slab − pocket − cavity, is a cubic in z integrated by
/// hand. From t ≈ 2.70 the front side's offset passes the front wall's below the 4 mm rim, and
/// the rim stays solid: the cavity's front stops at y = t (from z = (28 − (1 + √1.64) t)/0.8 up).
#[test]
fn shell_of_a_basin_past_its_rim_keeps_the_rim_solid() {
    let slab = box_solid(Vec3::ZERO, Vec3::new(100.0, 60.0, 30.0)).unwrap();
    let rect = |x0: f64, y0: f64, x1: f64, y1: f64| Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]);
    let at = |z: f64| Plane::new(Vec3::new(0.0, 0.0, z), Vec3::X, Vec3::Y).unwrap();
    let pocket = loft(&[(at(30.0), rect(20.0, 4.0, 80.0, 50.0)), (at(10.0), rect(30.0, 20.0, 70.0, 40.0))]).unwrap();
    let basin = boolean(&slab, &pocket, BoolOp::Cut).unwrap().unwrap();
    let open = [Vec3::new(50.0, 30.0, 0.0)];
    // The pocket grown by t at height z: x from 35 − z/2 − t√5/2 to 65 + z/2 + t√5/2, y from
    // 28 − 0.8 z − t√1.64 (or y = t, where that is less) to 35 + z/2 + t√5/2, for
    // z = 10 − t … 30 − t; its sides stay inside the shrunk slab in x and at the back for t ≤ 6.
    let (r5, r164) = (5f64.sqrt(), 1.64f64.sqrt());
    let integral =
        |c: [f64; 3], lo: f64, hi: f64| c[0] * (hi - lo) + c[1] * (hi * hi - lo * lo) / 2.0 + c[2] * (hi.det_powi(3) - lo.det_powi(3)) / 3.0;
    // (w0 + z)(h0 + h1 z) as coefficients in z.
    let product = |w0: f64, h0: f64, h1: f64| [w0 * h0, w0 * h1 + h0, h1];
    let grown = |t: f64| {
        let (lo, hi, w0) = (10.0 - t, 30.0 - t, 30.0 + r5 * t);
        let full = product(w0, 7.0 + t * (r5 / 2.0 + r164), 1.3);
        let z0 = ((28.0 - r164 * t - t) / 0.8).clamp(lo, hi);
        integral(full, lo, z0) + integral(product(w0, 35.0 + (r5 / 2.0 - 1.0) * t, 0.5), z0, hi)
    };
    let volume = |t: f64| 100.0 * 60.0 * 30.0 - grown(0.0) - (100.0 - 2.0 * t) * (60.0 - 2.0 * t) * (30.0 - t) + grown(t);
    let whole = measure(&basin).unwrap();
    assert!(rel(whole.volume, 180_000.0 - grown(0.0)) < 1e-9, "{}", whole.volume);
    for (t, want) in [(1.0, 17_105.624_041_5), (4.0, 63_560.249_228_4), (6.0, 90_113.920_210_1)] {
        assert!(rel(volume(t), want) < 1e-12, "the closed form at {t}: {}", volume(t));
        let m = measure(&shell(&basin, &open, t).unwrap()).unwrap();
        assert!(rel(m.volume, want) < 1e-6, "t {t}: {} vs {want}", m.volume);
        let (lo, hi, c) = (m.bbox.min, m.bbox.max, m.centroid);
        assert!(c.x > lo.x && c.x < hi.x && c.y > lo.y && c.y < hi.y && c.z > lo.z && c.z < hi.z, "{c:?}");
        assert!((c.x - 50.0).abs() < 1e-3, "{c:?}");
    }
}

#[test]
fn circle_loop_fillets_and_chamfers() {
    // A boss on a plate: concave fillet where it meets the plate, convex at its top.
    let plate = box_solid(Vec3::new(-30.0, -30.0, 0.0), Vec3::new(30.0, 30.0, 8.0)).unwrap();
    let boss = cylinder(Vec3::new(0.0, 0.0, 8.0), Vec3::Z, 10.0, 15.0).unwrap();
    let b = boolean(&plate, &boss, BoolOp::Union).unwrap().unwrap();
    let v0 = measure(&b).unwrap().volume;
    let f = fillet(&b, &[Vec3::new(-10.0, 0.0, 8.0)], 3.0).unwrap();
    let v1 = measure(&f).unwrap().volume;
    // Concave: the profile area r²(1 − π/4) swept round a circle of radius ≈ 10 + r/3.
    let added = 9.0 * (1.0 - PI / 4.0) * 2.0 * PI * (10.0 + 3.0 * (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI));
    assert!((v1 - v0 - added).abs() < 0.02 * added, "{} {}", v1 - v0, added);
    let c = chamfer(&f, &[Vec3::new(-10.0, 0.0, 23.0)], 1.0).unwrap();
    let v2 = measure(&c).unwrap().volume;
    // Convex chamfer: a 1×1 triangle round a circle of radius ≈ 10 − 1/3.
    let removed = 0.5 * 2.0 * PI * (10.0 - 1.0 / 3.0);
    assert!((v1 - v2 - removed).abs() < 0.02 * removed, "{} {}", v1 - v2, removed);
}

#[test]
fn trimmed_revolved_faces_measure_exactly() {
    use solidcore_record::Seg2;
    use std::f64::consts::FRAC_PI_2;
    // A slot with concave ends sketched on the plane x = 12.5, cut 4 deep into a revolved shaft
    // of radius 12.5 (the cut faces' triangulation spans wide angles unless refined).
    let segs = vec![
        Seg2::Arc { center: Vec2::new(-45.0, 0.0), radius: 4.0, start: FRAC_PI_2, sweep: PI },
        Seg2::Line { a: Vec2::new(-45.0, -4.0), b: Vec2::new(-75.0, -4.0) },
        Seg2::Arc { center: Vec2::new(-75.0, 0.0), radius: 4.0, start: -FRAC_PI_2, sweep: PI },
        Seg2::Line { a: Vec2::new(-75.0, 4.0), b: Vec2::new(-45.0, 4.0) },
    ];
    let pl = Plane::new(Vec3::new(12.5, 0.0, 0.0), Vec3::new(0.0, 0.0, -1.0), Vec3::Y).unwrap();
    let tool = extrude(&pl, &[Region2 { outer: Loop2 { segs }, holes: vec![] }], -4.0, 1.0).unwrap().pop().unwrap();
    let pts = [(0.0, 0.0), (10.0, 0.0), (10.0, -30.0), (12.5, -30.0), (12.5, -90.0), (10.0, -90.0), (10.0, -120.0), (0.0, -120.0)];
    let segs = (0..8).map(|i| Seg2::Line { a: Vec2::new(pts[i].0, pts[i].1), b: Vec2::new(pts[(i + 1) % 8].0, pts[(i + 1) % 8].1) }).collect();
    let xz = Plane::new(Vec3::ZERO, Vec3::X, Vec3::new(0.0, 0.0, -1.0)).unwrap();
    let shaft = revolve(&xz, &[Region2 { outer: Loop2 { segs }, holes: vec![] }], Vec2::ZERO, Vec2::new(0.0, -1.0), 2.0 * PI).unwrap().pop().unwrap();
    let c = boolean(&shaft, &tool, BoolOp::Cut).unwrap().unwrap();
    // Removed: ∫∫ over the slot of (√(12.5² − y²) − 8.5), by a fine midpoint rule.
    let (n, mut want) = (800, 0.0);
    for i in 0..n {
        let z = 30.0 + 60.0 * (i as f64 + 0.5) / n as f64;
        for j in 0..n {
            let y = -4.0 + 8.0 * (j as f64 + 0.5) / n as f64;
            if (45.0..=75.0).contains(&z) && (z - 45.0).det_powi(2) + y * y >= 16.0 && (z - 75.0).det_powi(2) + y * y >= 16.0 {
                want += ((156.25 - y * y).sqrt() - 8.5) * (60.0 / n as f64) * (8.0 / n as f64);
            }
        }
    }
    let got = measure(&shaft).unwrap().volume - measure(&c).unwrap().volume;
    assert!((got - want).abs() < 0.01 * want, "removed {got}, want {want}");
}

#[test]
fn shell_with_cylindrical_faces() {
    // A box with its four vertical edges rounded, opened at the top.
    let b = box_solid(Vec3::ZERO, Vec3::new(100.0, 60.0, 30.0)).unwrap();
    let edges: Vec<Vec3> = [(0.0, 0.0), (100.0, 0.0), (100.0, 60.0), (0.0, 60.0)].iter().map(|(x, y)| Vec3::new(*x, *y, 15.0)).collect();
    let r = fillet(&b, &edges, 6.0).unwrap();
    let s = shell(&r, &[Vec3::new(50.0, 30.0, 30.0)], 2.0).unwrap();
    let outer = (100.0 * 60.0 - (4.0 - PI) * 36.0) * 30.0;
    let cavity = (96.0 * 56.0 - (4.0 - PI) * 16.0) * 28.0;
    let v = measure(&s).unwrap().volume;
    assert!(rel(v, outer - cavity) < 1e-4, "{v} vs {}", outer - cavity);
    // A plate with a round boss, opened underneath: the cavity follows the boss.
    let plate = box_solid(Vec3::new(-30.0, -30.0, 0.0), Vec3::new(30.0, 30.0, 10.0)).unwrap();
    let boss = cylinder(Vec3::new(0.0, 0.0, 5.0), Vec3::Z, 12.0, 25.0).unwrap();
    let pb = boolean(&plate, &boss, BoolOp::Union).unwrap().unwrap();
    let s = shell(&pb, &[Vec3::new(0.0, 0.0, 0.0)], 2.0).unwrap();
    let outer = 3600.0 * 10.0 + PI * 144.0 * 20.0;
    let cavity = 56.0 * 56.0 * 8.0 + PI * 100.0 * 20.0;
    let v = measure(&s).unwrap().volume;
    assert!(rel(v, outer - cavity) < 1e-4, "{v} vs {}", outer - cavity);
}

#[test]
fn draft_of_a_round_ended_pocket() {
    use solidcore_record::Seg2;
    use std::f64::consts::FRAC_PI_2;
    let block = box_solid(Vec3::ZERO, Vec3::new(80.0, 60.0, 25.0)).unwrap();
    let segs = vec![
        Seg2::Line { a: Vec2::new(25.0, 20.0), b: Vec2::new(55.0, 20.0) },
        Seg2::Arc { center: Vec2::new(55.0, 30.0), radius: 10.0, start: -FRAC_PI_2, sweep: PI },
        Seg2::Line { a: Vec2::new(55.0, 40.0), b: Vec2::new(25.0, 40.0) },
        Seg2::Arc { center: Vec2::new(25.0, 30.0), radius: 10.0, start: FRAC_PI_2, sweep: PI },
    ];
    let tool = extrude(&Plane::XY, &[Region2 { outer: Loop2 { segs }, holes: vec![] }], 15.0, 30.0).unwrap().pop().unwrap();
    let b = boolean(&block, &tool, BoolOp::Cut).unwrap().unwrap();
    let walls = [Vec3::new(15.0, 30.0, 20.0), Vec3::new(40.0, 20.0, 20.0), Vec3::new(65.0, 30.0, 20.0), Vec3::new(40.0, 40.0, 20.0)];
    let a = 5f64.to_radians();
    let d = draft(&b, &walls, &Plane::XY.offset(25.0), Vec3::Z, a).unwrap();
    // The pocket narrows going down: at depth t its walls stand t·tan(a) further in.
    let (n, mut pocket) = (2000, 0.0);
    for k in 0..n {
        let e = (k as f64 + 0.5) / n as f64 * 10.0 * a.det_tan();
        pocket += (30.0 * (20.0 - 2.0 * e) + PI * (10.0 - e).det_powi(2)) * 10.0 / n as f64;
    }
    let v = measure(&d).unwrap().volume;
    assert!(rel(v, 80.0 * 60.0 * 25.0 - pocket) < 1e-4, "{v} vs {}", 80.0 * 60.0 * 25.0 - pocket);
}

/// #25712: drafting walls extruded from near-180° sketch arcs whose ends are ~1e-11 mm off their
/// circles must succeed (not fail `AnalyticSupport::build` with unequal arc-length knots).
#[test]
fn draft_of_arc_slightly_past_semicircle() {
    use solidcore_record::Seg2;
    let p1 = Vec2::new(5.0, -10.0);
    let p2 = Vec2::new(5.0, 10.0);
    let p3 = Vec2::new(-4.999999999993383, 9.99999999998583);
    let p4 = Vec2::new(-4.999999999988708, -10.00000000002003);
    let c1 = Vec2::new(0.0, 10.0);
    let c2 = Vec2::new(0.0, -10.0);
    let a1_start = (p2 - c1).y.det_atan2((p2 - c1).x);
    let a1_end = (p3 - c1).y.det_atan2((p3 - c1).x);
    let a1_sweep = (a1_end - a1_start).rem_euclid(std::f64::consts::TAU);
    let a2_start = (p4 - c2).y.det_atan2((p4 - c2).x);
    let a2_end = (p1 - c2).y.det_atan2((p1 - c2).x);
    let a2_sweep = (a2_end - a2_start).rem_euclid(std::f64::consts::TAU);
    let a1 = Seg2::Arc { center: c1, radius: p2.dist(c1), start: a1_start, sweep: a1_sweep };
    let a2 = Seg2::Arc { center: c2, radius: p4.dist(c2), start: a2_start, sweep: a2_sweep };
    let segs = vec![Seg2::Line { a: a2.end(), b: a1.start() }, a1, Seg2::Line { a: a1.end(), b: a2.start() }, a2];
    let pad = extrude(&Plane::XY, &[Region2 { outer: Loop2 { segs }, holes: vec![] }], -4.0, 4.0).unwrap().pop().unwrap();
    let walls = [Vec3::new(5.0, 0.0, 0.0), Vec3::new(-5.0, 0.0, 0.0), Vec3::new(0.0, 15.0, 0.0), Vec3::new(0.0, -15.0, 0.0)];
    let d = draft(&pad, &walls, &Plane::XY.offset(-4.0), Vec3::Z, 1f64.to_radians()).unwrap();
    assert!(d.validity().is_empty(), "{:?}", d.validity());
    let v = measure(&d).unwrap().volume;
    // Closed-form volume of a 10 × 20 mm stadium slot (L = 20, R = 5) extruded h = 8 mm and
    // drafted inward by θ = 1° from the bottom face (t = tan 1°):
    // ∫_0^h [2 L (R - z t) + π (R - z t)^2] dz = 2 L h (R - h t / 2) + π h (R^2 - R h t + h^2 t^2 / 3)
    // ≈ 2188.592 mm³.
    let (h, r, l, t) = (8.0_f64, 5.0_f64, 20.0_f64, 1.0_f64.to_radians().det_tan());
    let want = 2.0 * l * h * (r - 0.5 * h * t) + std::f64::consts::PI * h * (r * r - r * h * t + h * h * t * t / 3.0);
    assert!((v - want).abs() < 1e-3, "got {v}, want {want}");
}

/// #25714: rounding an edge where a drafted plane meets a drafted cylinder (now a cone of the
/// same draft angle, so the offset intersection is a shallow-cone parabola) must build and
/// certify under both `Rigor::Certified` and `Rigor::Fast` across radii.
#[test]
fn fillet_drafted_plane_meets_drafted_cylinder() {
    use solidcore_record::Seg2;
    let disk = cylinder(Vec3::new(0.0, -8.0, 0.0), Vec3::Y, 50.0, 16.0).unwrap();
    let xz = Plane { origin: Vec3::ZERO, x: Vec3::X, y: -Vec3::Z };
    let pts = [Vec2::new(0.0, -30.0), Vec2::new(30.0, -30.0), Vec2::new(10.0, -100.0), Vec2::new(0.0, -100.0)];
    let segs = (0..4).map(|i| Seg2::Line { a: pts[i], b: pts[(i + 1) % 4] }).collect();
    let web = extrude(&xz, &[Region2 { outer: Loop2 { segs }, holes: vec![] }], -1.6, 1.6).unwrap().pop().unwrap();
    let part = boolean(&disk, &web, BoolOp::Union).unwrap().unwrap();
    let neutral = Plane { origin: Vec3::new(0.0, -8.0, 0.0), x: Vec3::X, y: -Vec3::Z };
    let drafted = draft(&part, &[Vec3::new(35.14, 1.92, 35.57), Vec3::new(26.02, 0.04, 43.93)], &neutral, Vec3::Y, 1.5_f64.to_radians()).unwrap();
    let base_vol = measure(&drafted).unwrap().volume;
    let edge = [Vec3::new(26.45, 0.0, 42.43)];
    let radii = [2.0, 5.0, 10.0, 19.05];
    let (vols, fast_vol) = std::thread::scope(|scope| {
        let drafted = &drafted;
        let edge = &edge;
        let h_fast = std::thread::Builder::new()
            .stack_size(16 << 20)
            .spawn_scoped(scope, move || {
                let fast = crate::rigor::with_rigor(crate::rigor::Rigor::Fast, || fillet(drafted, edge, 5.0)).unwrap();
                measure(&fast).unwrap().volume
            })
            .unwrap();
        let handles: Vec<_> = radii
            .into_iter()
            .map(|r| {
                std::thread::Builder::new()
                    .stack_size(16 << 20)
                    .spawn_scoped(scope, move || {
                        let b = fillet(drafted, edge, r).unwrap_or_else(|e| panic!("R={r} failed: {e}"));
                        assert!(b.validity().is_empty(), "R={r}: {:?}", b.validity());
                        measure(&b).unwrap().volume
                    })
                    .unwrap()
            })
            .collect();
        let vols: Vec<f64> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        (vols, h_fast.join().unwrap())
    });
    let mut prev_vol = base_vol;
    for (r, v) in radii.into_iter().zip(&vols) {
        assert!(*v > prev_vol, "concave fillet R={r} must add volume: {v} <= {prev_vol}");
        prev_vol = *v;
    }
    // Reuse the certified R=5.0 volume already computed above instead of running the identical fillet twice.
    assert!((fast_vol - vols[1]).abs() < 1e-6);
}

/// Rounded edges elsewhere on the body don't stop a draft: only the faces round the drafted
/// walls' corners must be walls or caps, the rest keep their surfaces and edges.
#[test]
fn draft_of_a_pocket_on_a_body_with_a_far_rounded_edge() {
    let block = box_solid(Vec3::ZERO, Vec3::new(80.0, 60.0, 25.0)).unwrap();
    let tool = box_solid(Vec3::new(25.0, 20.0, 15.0), Vec3::new(55.0, 40.0, 30.0)).unwrap();
    let b = boolean(&block, &tool, BoolOp::Cut).unwrap().unwrap();
    // The bottom edge along x at y = 0: a cylinder (and two sphere-free ends) far from the pocket.
    let r = 2.0;
    let b = fillet(&b, &[Vec3::new(40.0, 0.0, 0.0)], r).unwrap();
    let faces_before = measure(&b).unwrap().merged.faces;
    let walls = [Vec3::new(25.0, 30.0, 20.0), Vec3::new(40.0, 20.0, 20.0), Vec3::new(55.0, 30.0, 20.0), Vec3::new(40.0, 40.0, 20.0)];
    let a = 5f64.to_radians();
    let d = draft(&b, &walls, &Plane::XY.offset(25.0), Vec3::Z, a).unwrap();
    // The pocket narrows going down: at depth t its walls stand t·tan(a) further in.
    let (n, mut pocket) = (2000, 0.0);
    for k in 0..n {
        let e = (k as f64 + 0.5) / n as f64 * 10.0 * a.det_tan();
        pocket += (30.0 - 2.0 * e) * (20.0 - 2.0 * e) * 10.0 / n as f64;
    }
    let round = (r * r - PI * r * r / 4.0) * 80.0;
    let want = 80.0 * 60.0 * 25.0 - round - pocket;
    let m = measure(&d).unwrap();
    assert!(rel(m.volume, want) < 1e-4, "{} vs {want}", m.volume);
    assert_eq!(m.merged.faces, faces_before, "the round and every other face survive");
}

/// A round wall is stored in pieces (a cylinder's two halves); one pick drafts all of it (#547).
/// A hole drafted from the top narrows going down: a frustum from R 10 to 10 − 25 · tan 5°.
#[test]
fn draft_of_a_round_hole_from_one_pick() {
    let block = box_solid(Vec3::ZERO, Vec3::new(60.0, 60.0, 25.0)).unwrap();
    let hole = cylinder(Vec3::new(30.0, 30.0, -1.0), Vec3::Z, 10.0, 27.0).unwrap();
    let b = boolean(&block, &hole, BoolOp::Cut).unwrap().unwrap();
    let a = 5f64.to_radians();
    let d = draft(&b, &[Vec3::new(40.0, 30.0, 12.5)], &Plane::XY.offset(25.0), Vec3::Z, a).unwrap();
    let (big, small) = (10.0, 10.0 - 25.0 * a.det_tan());
    let want = 60.0 * 60.0 * 25.0 - PI * 25.0 / 3.0 * (big * big + big * small + small * small);
    let m = measure(&d).unwrap();
    assert!(rel(m.volume, want) < 1e-4, "{} vs {want}", m.volume);
}

#[test]
fn rounded_corners_rounded_again_make_spheres() {
    // Vertical edges first, then the top and bottom loops with the same radius: the corners
    // become sphere octants, as if every edge were rounded at once.
    let (a, b, c, r) = (40.0, 30.0, 20.0, 2.0);
    let bx = box_solid(Vec3::ZERO, Vec3::new(a, b, c)).unwrap();
    let vert: Vec<Vec3> = [(0.0, 0.0), (a, 0.0), (a, b), (0.0, b)].iter().map(|(x, y)| Vec3::new(*x, *y, c / 2.0)).collect();
    let f = fillet(&bx, &vert, r).unwrap();
    // Each loop by one pick and its tangent chain, as the Fillet feature asks for it.
    let f = fillet(&f, &crate::tangent_chain(&f, &[Vec3::new(a / 2.0, 0.0, c)]).unwrap(), r).unwrap();
    let f = fillet(&f, &crate::tangent_chain(&f, &[Vec3::new(a / 2.0, 0.0, 0.0)]).unwrap(), r).unwrap();
    let (ai, bi, ci) = (a - 2.0 * r, b - 2.0 * r, c - 2.0 * r);
    let area = 2.0 * (ai * bi + bi * ci + ai * ci) + PI * r * (ai + bi + ci) * 2.0 + 4.0 * PI * r * r;
    let vol = ai * bi * ci + 2.0 * r * (ai * bi + bi * ci + ai * ci) + PI * r * r * (ai + bi + ci) + 4.0 / 3.0 * PI * r * r * r;
    let m = measure(&f).unwrap();
    println!("area {} want {area}; volume {} want {vol}; faces {:?}", m.area, m.volume, m.merged);
    assert!(rel(m.volume, vol) < 1e-4, "volume {} vs {vol}", m.volume);
    assert!(rel(m.area, area) < 1e-4, "area {} vs {area}", m.area);
}

#[test]
fn every_edge_of_an_l_block() {
    // An L (60 × 40, legs 8 wide) 20 thick with all 18 edges rounded by 2: the inner vertical
    // edge is concave (its corners become tori), the others convex (sphere corners).
    let pts = [(0.0, 0.0), (60.0, 0.0), (60.0, 8.0), (8.0, 8.0), (8.0, 40.0), (0.0, 40.0)];
    let outer = Loop2::polygon(&pts.iter().map(|(x, y)| Vec2::new(*x, *y)).collect::<Vec<_>>());
    let l = extrude(&Plane::XY, &[Region2 { outer, holes: vec![] }], 0.0, 20.0).unwrap().pop().unwrap();
    let edges: Vec<Vec3> = l.edges(0.1).unwrap().iter().map(|e| e.mid).collect();
    let f = fillet(&l, &edges, 2.0).unwrap();
    let m = measure(&f).unwrap();
    // Area by pieces: walls (lengths less the roundings, 16 high), top and bottom (the L shrunk
    // by 2 with a radius-4 inner corner), quarter cylinders along every straight edge, ten
    // sphere octants, and two torus quarters (Pappus: arc π, centroid radius 4 − 4/π, angle π/2).
    let walls = 16.0 * (56.0 + 4.0 + 48.0 + 28.0 + 4.0 + 36.0);
    let caps = 2.0 * (56.0 * 4.0 + 4.0 * 32.0 + 16.0 - 4.0 * PI);
    let vertical = 6.0 * PI * 16.0;
    let horizontal = 2.0 * PI * (56.0 + 4.0 + 48.0 + 28.0 + 4.0 + 36.0);
    let spheres = 10.0 * 2.0 * PI;
    let tori = 2.0 * PI * (4.0 - 4.0 / PI) * PI / 2.0;
    let area = walls + caps + vertical + horizontal + spheres + tori;
    assert!(rel(m.area, area) < 1e-4, "area {} vs {area}", m.area);
    assert_eq!((m.merged.faces, m.merged.edges, m.merged.vertices), (38, 74, 38));
}

#[test]
fn overlapping_holes_and_mirror_joins() {
    // Overlapping through holes in a plate: done on the plate's section, exactly.
    let plate = box_solid(Vec3::new(-50.0, -50.0, 0.0), Vec3::new(50.0, 50.0, 5.0)).unwrap();
    let hole = |x: f64, y: f64| {
        let c = Loop2::circle(Vec2::new(x, y), 5.0);
        extrude(&Plane::XY, &[Region2 { outer: c, holes: vec![] }], -1.0, 6.0).unwrap().pop().unwrap()
    };
    let mut cur = plate;
    for (x, y) in [(30.0, 0.0), (25.0, 0.0)] {
        cur = boolean(&cur, &hole(x, y), BoolOp::Cut).unwrap().unwrap();
    }
    // Two discs of radius 5, centres 5 apart: their union's area is 2·25π − (50π/3 − 25√3/2).
    let lens = 50.0 * PI / 3.0 - 25.0 * 3f64.sqrt() / 2.0;
    let want = 50000.0 - (50.0 * PI - lens) * 5.0;
    assert!(rel(measure(&cur).unwrap().volume, want) < 1e-5, "{} vs {want}", measure(&cur).unwrap().volume);
    // A bracket with rounded corners joined with its mirror image across the face they share.
    let half = box_solid(Vec3::ZERO, Vec3::new(30.0, 40.0, 10.0)).unwrap();
    let half = fillet(&half, &[Vec3::new(30.0, 0.0, 5.0), Vec3::new(30.0, 40.0, 5.0)], 5.0).unwrap();
    let m = [[-1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let other = transform_matrix(&half, m).unwrap();
    let both = boolean(&half, &other, BoolOp::Union).unwrap().unwrap();
    let v = measure(&half).unwrap().volume;
    let mb = measure(&both).unwrap();
    // Both volumes are SMLib's integrals, each good to its relative accuracy (1e-8,
    // measure::ACCURACY): they agree to the two together.
    assert!(rel(mb.volume, 2.0 * v) < 2e-8, "{} vs {}", mb.volume, 2.0 * v);
    // One body: the shared face is gone and the faces either side of it merged.
    assert_eq!(mb.merged.faces, 10, "{:?}", mb.merged);
    // Two equal cylinders on one axis, overlapping: one longer cylinder.
    let c1 = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 30.0).unwrap();
    let c2 = cylinder(Vec3::new(0.0, 0.0, 20.0), Vec3::Z, 10.0, 30.0).unwrap();
    let u = measure(&boolean(&c1, &c2, BoolOp::Union).unwrap().unwrap()).unwrap();
    let v1 = measure(&c1).unwrap().volume;
    assert!(rel(u.volume, v1 * 5.0 / 3.0) < 2e-4, "{} (one: {v1})", u.volume);
    assert_eq!(u.merged.faces, 3, "{:?}", u.merged);
}

#[test]
fn torus_cut_through_its_middle_plane() {
    // A torus whose tube centre lies in a box's top face: the box's top cuts the torus where
    // the tube is vertical. (The revolve profile's seam points used to lie in that plane.)
    let bx = box_solid(Vec3::new(-30.0, -30.0, -10.0), Vec3::new(30.0, 30.0, 0.0)).unwrap();
    let xz = Plane::new(Vec3::ZERO, Vec3::X, Vec3::new(0.0, 0.0, -1.0)).unwrap();
    let ring = Region2 { outer: Loop2::circle(Vec2::new(22.0, 0.0), 4.0), holes: vec![] };
    let torus = revolve(&xz, &[ring], Vec2::ZERO, Vec2::new(0.0, -1.0), 2.0 * PI).unwrap().pop().unwrap();
    let c = boolean(&bx, &torus, BoolOp::Cut).unwrap().unwrap();
    // Half the torus volume (2π²Rr²) is removed.
    let want = 36000.0 - PI * PI * 22.0 * 16.0;
    let v = measure(&c).unwrap().volume;
    assert!(rel(v, want) < 1e-4, "{v} vs {want}");
    // A revolved tube cut across: both walls cross the box's top face (nested loops on it).
    let tube =
        Region2 { outer: Loop2::polygon(&[Vec2::new(5.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, -30.0), Vec2::new(5.0, -30.0)]), holes: vec![] };
    let t = revolve(&xz, &[tube], Vec2::ZERO, Vec2::new(0.0, -1.0), 2.0 * PI).unwrap().pop().unwrap();
    let bx = box_solid(Vec3::new(-40.0, -40.0, -40.0), Vec3::new(40.0, 40.0, 10.0)).unwrap();
    let i = boolean(&t, &bx, BoolOp::Intersect).unwrap().unwrap();
    let v = measure(&i).unwrap().volume;
    assert!(rel(v, PI * 75.0 * 10.0) < 1e-4, "{v}");
}

#[test]
fn fillet_where_a_branch_pipe_meets_a_main_pipe() {
    // A branch (radius 10) on a main pipe (radius 15): the saddle curve between the two
    // cylinders, blended by rolling a ball of radius 3 along it.
    let main = cylinder(Vec3::new(-40.0, 0.0, 0.0), Vec3::X, 15.0, 80.0).unwrap();
    let branch = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 35.0).unwrap();
    let tee = boolean(&main, &branch, BoolOp::Union).unwrap().unwrap();
    let v0 = measure(&tee).unwrap().volume;
    let f = fillet(&tee, &[Vec3::new(0.0, 10.0, 125f64.sqrt())], 3.0).unwrap();
    let m = measure(&f).unwrap();
    // The added material: less than r²(1 − π/4) (a right-angled corner's) swept round the
    // ≈ 65 mm saddle, as the pipes meet at obtuse angles, but well over a third of it.
    let bare = 9.0 * (1.0 - PI / 4.0) * 65.0;
    let added = m.volume - v0;
    assert!(added > 0.35 * bare && added < bare, "added {added} (bare {bare})");
    // Main cylinder, branch cylinder, the blend, the branch's top and the main's two ends.
    assert_eq!(m.merged.faces, 6, "{:?}", m.merged);
}

#[test]
fn fillet_an_open_curved_edge() {
    use solidcore_record::Seg2;
    // A D-shaped block: the round top edge only, ending at the flat wall's sharp corners.
    let d = Loop2 {
        segs: vec![
            Seg2::Arc { center: Vec2::ZERO, radius: 10.0, start: 0.0, sweep: PI },
            Seg2::Line { a: Vec2::new(-10.0, 0.0), b: Vec2::new(10.0, 0.0) },
        ],
    };
    let b = extrude(&Plane::XY, &[Region2 { outer: d, holes: vec![] }], 0.0, 15.0).unwrap().pop().unwrap();
    let f = fillet(&b, &[Vec3::new(0.0, 10.0, 15.0)], 2.0).unwrap();
    // Exact volumes (SMLib's, to 1e-8): the difference of two mesh volumes magnifies their sag.
    let removed = measure(&b).unwrap().volume - measure(&f).unwrap().volume;
    // Pappus: the corner's cross-section r²(1 − π/4), its centroid 0.2234 r in from the wall.
    let r = 2.0;
    let want = r * r * (1.0 - PI / 4.0) * (10.0 - r * (10.0 - 3.0 * PI) / (3.0 * (4.0 - PI))) * PI;
    assert!(rel(removed, want) < 1e-3, "{removed} vs {want}");
}

fn mixed_arc_and_line_prism() -> Body {
    use solidcore_record::Seg2;
    let d = Loop2 {
        segs: vec![
            Seg2::Arc { center: Vec2::ZERO, radius: 10.0, start: 0.0, sweep: PI },
            Seg2::Line { a: Vec2::new(-10.0, 0.0), b: Vec2::new(10.0, 0.0) },
        ],
    };
    extrude(&Plane::XY, &[Region2 { outer: d, holes: vec![] }], 0.0, 15.0).unwrap().pop().unwrap()
}

#[test]
fn fillet_smooth_arc_and_line_loop_keeps_exact_removal() {
    use solidcore_record::Seg2;
    // A stadium: four tangent joints, none of which should use a sharp-corner mitre.
    let outline = Loop2 {
        segs: vec![
            Seg2::Line { a: Vec2::new(-10.0, -10.0), b: Vec2::new(10.0, -10.0) },
            Seg2::Arc { center: Vec2::new(10.0, 0.0), radius: 10.0, start: -PI / 2.0, sweep: PI },
            Seg2::Line { a: Vec2::new(10.0, 10.0), b: Vec2::new(-10.0, 10.0) },
            Seg2::Arc { center: Vec2::new(-10.0, 0.0), radius: 10.0, start: PI / 2.0, sweep: PI },
        ],
    };
    let body = extrude(&Plane::XY, &[Region2 { outer: outline, holes: vec![] }], 0.0, 15.0).unwrap().pop().unwrap();
    let blended =
        fillet(&body, &[Vec3::new(0.0, -10.0, 15.0), Vec3::new(20.0, 0.0, 15.0), Vec3::new(0.0, 10.0, 15.0), Vec3::new(-20.0, 0.0, 15.0)], 0.5)
            .unwrap();
    assert!(blended.validity().is_empty(), "{:?}", blended.validity());
    let r = 0.5;
    let area = r * r * (1.0 - PI / 4.0);
    let centroid = r * (10.0 - 3.0 * PI) / (3.0 * (4.0 - PI));
    let want = area * (40.0 + 2.0 * PI * (10.0 - centroid));
    let fine = |b: &Body| b.mesh(&crate::MeshTolerance::chord(1e-4)).unwrap().measure().volume;
    let removed = fine(&body) - fine(&blended);
    assert!(rel(removed, want) < 1e-3, "{removed} vs {want}");
}

#[test]
fn fillet_rounded_rectangle_with_tiny_end_edges() {
    // #2498: the 4.29 mm corners leave 0.02 mm straight edges on an 8.6 mm end.
    let (w, h, r, height) = (26.4, 8.6, 4.29, 8.4);
    let p = |x, y| Vec2::new(10.0 + x, 10.0 + y);
    let outline = Loop2 {
        segs: vec![
            Seg2::Line { a: p(r, 0.0), b: p(w - r, 0.0) },
            Seg2::Arc { center: p(w - r, r), radius: r, start: -PI / 2.0, sweep: PI / 2.0 },
            Seg2::Line { a: p(w, r), b: p(w, h - r) },
            Seg2::Arc { center: p(w - r, h - r), radius: r, start: 0.0, sweep: PI / 2.0 },
            Seg2::Line { a: p(w - r, h), b: p(r, h) },
            Seg2::Arc { center: p(r, h - r), radius: r, start: PI / 2.0, sweep: PI / 2.0 },
            Seg2::Line { a: p(0.0, h - r), b: p(0.0, r) },
            Seg2::Arc { center: p(r, r), radius: r, start: PI, sweep: PI / 2.0 },
        ],
    };
    let body = extrude(&Plane::XY, &[Region2 { outer: outline, holes: vec![] }], 0.0, height).unwrap().pop().unwrap();
    let picks = [
        Vec3::new(23.2, 10.0, 8.4),
        Vec3::new(35.14348809129028, 11.25651190870971, 8.4),
        Vec3::new(11.256511908709715, 11.256511908709712, 8.4),
        Vec3::new(10.0, 14.3, 8.4),
        Vec3::new(11.256511908709713, 17.343488091290293, 8.4),
        Vec3::new(23.2, 18.6, 8.4),
        Vec3::new(35.14348809129028, 17.34348809129029, 8.4),
        Vec3::new(36.4, 14.3, 8.4),
    ];
    let radius = 2.0;
    // Pappus: the removed cross-section swept along the straight sides and four quarters.
    let area = radius * radius * (1.0 - PI / 4.0);
    let centroid = radius * (10.0 - 3.0 * PI) / (3.0 * (4.0 - PI));
    let removed = area * (2.0 * (w + h - 4.0 * r) + 2.0 * PI * (r - centroid));
    let fine = |b: &Body| b.mesh(&crate::MeshTolerance::chord(1e-4)).unwrap().measure().volume;
    // Every rim edge, the tiny end alone (tangent chain), the opposite selection order, and the
    // oversized radius refusal, all concurrently with measuring `initial`.
    let selections = [picks.to_vec(), vec![picks[3]], picks.into_iter().rev().collect()];
    let (initial, vols) = std::thread::scope(|scope| {
        let body = &body;
        let h_init = std::thread::Builder::new().stack_size(16 << 20).spawn_scoped(scope, move || fine(body)).unwrap();
        let h_err = std::thread::Builder::new()
            .stack_size(16 << 20)
            .spawn_scoped(scope, move || {
                assert!(fillet(body, &picks, 9.0).is_err());
            })
            .unwrap();
        let handles: Vec<_> = selections
            .into_iter()
            .map(|selection| {
                std::thread::Builder::new()
                    .stack_size(16 << 20)
                    .spawn_scoped(scope, move || {
                        let blended = fillet(body, &crate::tangent_chain(body, &selection).unwrap(), radius).unwrap();
                        assert!(blended.validity().is_empty(), "{:?}", blended.validity());
                        assert_eq!(blended.crossed_face_loops().unwrap(), 0);
                        assert_eq!((blended.face_count(), blended.edge_count(), blended.vertex_count()), (18, 40, 24));
                        fine(&blended)
                    })
                    .unwrap()
            })
            .collect();
        let initial = h_init.join().unwrap();
        h_err.join().unwrap();
        let vols: Vec<f64> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        (initial, vols)
    });
    for v in vols {
        let actual = initial - v;
        assert!(rel(actual, removed) < 1e-3, "{actual} vs {removed}");
    }
}

#[test]
fn fillet_sharp_arc_and_arc_loop() {
    use solidcore_record::Seg2;
    // The intersection of two radius-10 disks whose centres are 10 mm apart.
    let outline = Loop2 {
        segs: vec![
            Seg2::Arc { center: Vec2::new(-5.0, 0.0), radius: 10.0, start: -PI / 3.0, sweep: 2.0 * PI / 3.0 },
            Seg2::Arc { center: Vec2::new(5.0, 0.0), radius: 10.0, start: 2.0 * PI / 3.0, sweep: 2.0 * PI / 3.0 },
        ],
    };
    let body = extrude(&Plane::XY, &[Region2 { outer: outline, holes: vec![] }], 0.0, 15.0).unwrap().pop().unwrap();
    let blended = fillet(&body, &[Vec3::new(5.0, 0.0, 15.0), Vec3::new(-5.0, 0.0, 15.0)], 0.5).unwrap();
    assert!(blended.validity().is_empty(), "{:?}", blended.validity());
    let mesh = blended.mesh(&crate::MeshTolerance::chord(1e-4)).unwrap();
    for p in &mesh.positions {
        assert!((p.x - 5.0).det_hypot(p.y) <= 10.0 + 1e-3 && (p.x + 5.0).det_hypot(p.y) <= 10.0 + 1e-3, "outside the lens: {p:?}");
    }
    let area = |rho: f64| 2.0 * rho * rho * (5.0 / rho).det_acos() - 10.0 * (rho * rho - 25.0).sqrt();
    let dt = (PI / 2.0) / 8192.0;
    let want: f64 = (0..8192)
        .map(|i| {
            let theta = (f64::from(i) + 0.5) * dt;
            (area(10.0) - area(10.0 - 0.5 * (1.0 - theta.det_cos()))) * 0.5 * theta.det_cos() * dt
        })
        .sum();
    // Exact volumes (SMLib's, to 1e-8): the difference of two mesh volumes magnifies their sag.
    let removed = measure(&body).unwrap().volume - measure(&blended).unwrap().volume;
    assert!(rel(removed, want) < 1e-3, "{removed} vs {want}");
}

/// The area of the tabbed plate's outline (`fillet_tabbed_plate_outer_loop_and_partial_selection_after_hole`)
/// with the R25 arc moved in by `da` and the tab's run (its sides, R2 corners and top) by `dt`,
/// each element parallel to itself, by Green's theorem: an arc about c of radius ρ from a to b
/// gives ½ (ρ² (b − a) + ρ (cx (sin b − sin a) − cy (cos b − cos a))), a segment p→q ½ (p × q).
/// At the concave corners (±4, y) the moved elements meet where they cross: where one side moves
/// the round runs into the other wall, where both do the two rounds are mitred (the owner's
/// ruling for rounds meeting at a concave corner beside an unpicked sharp edge, 2026-10-30).
fn tabbed_plate_area(da: f64, dt: f64) -> f64 {
    let cy = 280.0 / 9.0;
    let (big, rho) = (25.0 - da, 2.0 - dt);
    let tab = rho * rho * PI + 2.0 * rho * (2.0 + cy) + 4.0 * (cy + rho);
    let yc = (big * big - (4.0 - dt).det_powi(2)).sqrt();
    let at = yc.det_atan2(4.0 - dt);
    0.5 * (big * big * (PI + 2.0 * at) + tab) + (4.0 - dt) * (cy - yc)
}

/// The tabbed plate's outer outline, reconstructed from its seven public pick coordinates: an R25
/// plate, x = ±4 tab sides, R2 corners centred at (±2, 280/9) and a 4 mm straight top.
fn tabbed_plate_outline() -> Loop2 {
    use solidcore_record::Seg2;
    let theta = (4.0_f64 / 25.0).det_acos();
    let y = (625.0_f64 - 16.0).sqrt();
    let corner_y = 280.0 / 9.0;
    Loop2 {
        segs: vec![
            Seg2::Arc { center: Vec2::ZERO, radius: 25.0, start: PI - theta, sweep: PI + 2.0 * theta },
            Seg2::Line { a: Vec2::new(4.0, y), b: Vec2::new(4.0, corner_y) },
            Seg2::Arc { center: Vec2::new(2.0, corner_y), radius: 2.0, start: 0.0, sweep: PI / 2.0 },
            Seg2::Line { a: Vec2::new(2.0, corner_y + 2.0), b: Vec2::new(-2.0, corner_y + 2.0) },
            Seg2::Arc { center: Vec2::new(-2.0, corner_y), radius: 2.0, start: PI / 2.0, sweep: PI / 2.0 },
            Seg2::Line { a: Vec2::new(-4.0, corner_y), b: Vec2::new(-4.0, y) },
        ],
    }
}

/// solidcore#2223: the tabbed plate's R25 rim and one R2 tab corner arc, which share no vertex,
/// rounded together at r 0.5 on the plate 2 high (no hole). Each rounds alone; together they
/// failed 1001 in cliff_overflow. They take off the sum: the rim alone's closed form,
/// 7.958672911836132 (its spandrel (1 − π/4) r² revolved about the disc's axis outside |x| < 4,
/// solidcore#2176's test; the rim's End, `fillet_blend_corner`, builds it to 5e-8), and the
/// corner arc's Pappus volume with flat ends, 0.15913583972191622 (the spandrel about the
/// corner's axis at 2 − its centroid over a quarter turn), 8.117808752.
#[test]
fn fillet_tabbed_plate_rim_and_one_corner_arc_together() {
    let body = extrude(&Plane::XY, &[Region2 { outer: tabbed_plate_outline(), holes: vec![] }], 0.0, 2.0).unwrap().pop().unwrap();
    let r = 0.5;
    let (spandrel, centroid) = ((1.0 - PI / 4.0) * r * r, r * (10.0 - 3.0 * PI) / (3.0 * (4.0 - PI)));
    let corner = spandrel * (PI / 2.0) * (2.0 - centroid);
    assert!((corner - 0.159_135_839_721_916_22).abs() < 1e-12, "{corner}");
    let want = 7.958_672_911_836_132 + corner;
    let picks = [
        Vec3::new(-24.91935125502191, -2.0064727829797544, 2.0),
        Vec3::new(24.919351255429795, -2.006472777913911, 2.0),
        Vec3::new(3.4142135598750105, 32.525324672801695, 2.0),
    ];
    let blended = fillet(&body, &picks, r).unwrap_or_else(|e| panic!("rim and corner arc together: {e}"));
    assert!(blended.validity().is_empty(), "{:?}", blended.validity());
    assert_eq!(blended.face_count(), 12);
    let got = measure(&body).unwrap().volume - measure(&blended).unwrap().volume;
    assert!((got - want).abs() < 1e-7, "removed {got}, expected {want}");
}

#[test]
fn fillet_tabbed_plate_outer_loop_and_partial_selection_after_hole() {
    // The hole's dimensions come from the public reproduction, not an original design file.
    let theta = (4.0_f64 / 25.0).det_acos();
    let y = (625.0_f64 - 16.0).sqrt();
    let corner_y = 280.0 / 9.0;
    let hole_y = 262.0 / 9.0;
    let outline = tabbed_plate_outline();
    let body =
        extrude(&Plane::XY, &[Region2 { outer: outline, holes: vec![Loop2::circle(Vec2::new(0.0, hole_y), 1.5)] }], 0.0, 2.0).unwrap().pop().unwrap();
    let r = 0.5;
    // The section a round takes off, (1 − π/4) r², and its centroid's distance from both faces.
    let (spandrel, centroid) = ((1.0 - PI / 4.0) * r * r, r * (10.0 - 3.0 * PI) / (3.0 * (4.0 - PI)));
    // The outline's area (Green's theorem, checked against the disc, the tab's rectangle and its
    // two R2 corners), the plate its prism 2 high less the hole.
    let outline_area = tabbed_plate_area(0.0, 0.0);
    let parts = 312.5 * (PI + 2.0 * theta) + 4.0 * y + 8.0 * (corner_y - y) + 8.0 + 2.0 * PI;
    assert!(rel(outline_area, parts) < 1e-14, "{outline_area} vs {parts}");
    assert!(rel(measure(&body).unwrap().volume, 2.0 * (outline_area - PI * 2.25)) < 1e-9);
    // The hole's rim round (Pappus: the spandrel about the hole's axis at 1.5 + its centroid).
    let inner = fillet(&body, &[Vec3::new(1.5, hole_y, 2.0)], r).unwrap();
    let rim = spandrel * 2.0 * PI * (1.5 + centroid);
    let holed = measure(&inner).unwrap().volume;
    assert!(rel(measure(&body).unwrap().volume - holed, rim) < 1e-5, "{} vs {rim}", measure(&body).unwrap().volume - holed);
    let edges = [
        Vec3::new(-24.91935125502191, -2.0064727829797544, 2.0),
        Vec3::new(24.919351255429795, -2.006472777913911, 2.0),
        Vec3::new(3.999999997492012, 27.894518234675537, 2.0),
        Vec3::new(3.4142135598750105, 32.525324672801695, 2.0),
        Vec3::new(-2.480541994032137e-9, 33.11111111046627, 2.0),
        Vec3::new(-3.4142135648720653, 32.52532467287703, 2.0),
        Vec3::new(-4.0000000025087745, 27.89451823429679, 2.0),
    ];
    // The selections that end only at the sharp concave corners at (±4, y): the R25 arc (its two
    // edges, tangent at the bottom), the tab's run (tangent through its R2 corners), and both.
    // Each takes off the outline's section less the section moved in by d = r (1 − cos φ) at the
    // height r sin φ into the round, integrated over that height (midpoint rule in φ).
    let removed = |arc: bool, tab: bool, steps: u32| {
        let dphi = (PI / 2.0) / f64::from(steps);
        (0..steps)
            .map(|i| {
                let phi = (f64::from(i) + 0.5) * dphi;
                let d = r * (1.0 - phi.det_cos());
                (outline_area - tabbed_plate_area(if arc { d } else { 0.0 }, if tab { d } else { 0.0 })) * r * phi.det_cos() * dphi
            })
            .sum::<f64>()
    };
    let volume_checks = [(0b0000011_u32, true, false), (0b1111100, false, true), (0b1111111, true, true)];
    let wants: [(u32, bool, bool, f64); 3] = volume_checks.map(|(mask, arc, tab)| {
        let want = removed(arc, tab, 8192);
        assert!((want - removed(arc, tab, 4096)).abs() < 1e-7 * want, "the reference quadrature must converge");
        (mask, arc, tab, want)
    });
    // All 127 nonempty subsets: the whole rim, each individual edge, and every contiguous or
    // disjoint partial selection of the issue's seven picks (checking the three exact-volume
    // masks in the same pass without refilleting them).
    let total = (1_u32 << edges.len()) - 1;
    let next = std::sync::atomic::AtomicU32::new(1);
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(total as usize);
    std::thread::scope(|scope| {
        let inner = &inner;
        let edges = &edges;
        let wants = &wants;
        let next = &next;
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                std::thread::Builder::new()
                    .stack_size(16 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        loop {
                            let mask = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            if mask > total {
                                break;
                            }
                            let picks: Vec<_> = edges.iter().enumerate().filter(|(i, _)| mask & (1 << i) != 0).map(|(_, p)| *p).collect();
                            let blended = fillet(inner, &picks, r).unwrap_or_else(|e| panic!("{picks:?}: {e}"));
                            assert!(blended.validity().is_empty(), "{picks:?}: {:?}", blended.validity());
                            if let Some(&(_, arc, tab, want)) = wants.iter().find(|&&(m, _, _, _)| m == mask) {
                                // Exact volumes (SMLib's, to 1e-8); the blend's surfaces are SMLib's fits.
                                let got = holed - measure(&blended).unwrap().volume;
                                assert!(rel(got, want) < 1e-5, "arc {arc}, tab {tab}: removed {got}, expected {want}");
                            }
                            let mesh = blended.mesh(&crate::MeshTolerance::chord(0.01)).unwrap();
                            for p in &mesh.positions {
                                let inside = p.x.det_hypot(p.y) <= 25.001
                                    || (p.x.abs() <= 4.001 && p.y >= y - 0.001 && p.y <= corner_y)
                                    || (p.x.abs() <= 2.001 && p.y >= corner_y && p.y <= corner_y + 2.001)
                                    || (p.x - 2.0).det_hypot(p.y - corner_y) <= 2.001
                                    || (p.x + 2.0).det_hypot(p.y - corner_y) <= 2.001;
                                assert!(inside && p.z >= -0.001 && p.z <= 2.001, "outside the plate: {p:?}");
                            }
                        }
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

fn partial_mixed_run_prism() -> Body {
    use solidcore_record::Seg2;
    let outline = Loop2 {
        segs: vec![
            Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(40.0, 0.0) },
            Seg2::Line { a: Vec2::new(40.0, 0.0), b: Vec2::new(40.0, 20.0) },
            Seg2::Line { a: Vec2::new(40.0, 20.0), b: Vec2::new(30.0, 20.0) },
            Seg2::Arc { center: Vec2::new(20.0, 20.0), radius: 10.0, start: 0.0, sweep: PI },
            Seg2::Line { a: Vec2::new(10.0, 20.0), b: Vec2::new(0.0, 20.0) },
            Seg2::Line { a: Vec2::new(0.0, 20.0), b: Vec2::new(0.0, 0.0) },
        ],
    };
    extrude(&Plane::XY, &[Region2 { outer: outline, holes: vec![] }], 0.0, 15.0).unwrap().pop().unwrap()
}

#[test]
fn fillet_mixed_arc_and_line_perimeter_edges() {
    let body = mixed_arc_and_line_prism();
    let blended = fillet(&body, &[Vec3::new(0.0, 10.0, 15.0), Vec3::new(5.0, 0.0, 15.0)], 0.5).unwrap();
    assert!(blended.validity().is_empty(), "{:?}", blended.validity());
    let display_tol = (blended.size() * 1e-3).max(1e-3);
    for mesh in [
        blended.mesh(&crate::MeshTolerance::chord(1e-4)).unwrap(),
        blended.mesh(&crate::MeshTolerance { chord: display_tol, angle: Some(crate::DISPLAY_ANGLE) }).unwrap(),
        blended.mesh(&crate::MeshTolerance { chord: display_tol, angle: Some(crate::DISPLAY_ANGLE) }).unwrap(),
    ] {
        let bounds = mesh.bounds();
        let tol = 1e-3;
        assert!(
            bounds.min.x >= -10.0 - tol
                && bounds.max.x <= 10.0 + tol
                && bounds.min.y >= -tol
                && bounds.max.y <= 10.0 + tol
                && bounds.min.z >= -tol
                && bounds.max.z <= 15.0 + tol,
            "{bounds:?}"
        );
        for p in &mesh.positions {
            assert!(p.x.det_hypot(p.y) <= 10.0 + tol, "outside the source semicircle: {p:?}");
        }
    }
}

/// Integrate exact inward-offset D slices, including the arc/line corner overlaps.
/// At height H-r+r*sin(theta), the inset is d=r*(1-cos(theta)); the remaining
/// slice is the circular segment of radius R-d above y=d. No kernel geometry is used.
fn d_fillet_removed_reference(r: f64, steps: u32) -> f64 {
    let dt = (PI / 2.0) / f64::from(steps);
    (0..steps)
        .map(|i| {
            let theta = (f64::from(i) + 0.5) * dt;
            let d = r * (1.0 - theta.det_cos());
            let rho = 10.0 - d;
            let remaining = rho * rho * (d / rho).det_acos() - d * (rho * rho - d * d).sqrt();
            (PI * 50.0 - remaining) * r * theta.det_cos() * dt
        })
        .sum()
}

#[test]
fn fillet_mixed_arc_and_line_removed_volume_converges() {
    let body = mixed_arc_and_line_prism();
    let tolerances = [1e-4, 2.5e-5];
    let source = measure(&body).unwrap();
    let (source_volumes, results): (Vec<f64>, Vec<(f64, Body, f64, f64)>) = std::thread::scope(|scope| {
        let body = &body;
        let h_src: Vec<_> = tolerances
            .into_iter()
            .map(|tol| {
                std::thread::Builder::new()
                    .stack_size(16 * 1024 * 1024)
                    .spawn_scoped(scope, move || body.mesh(&crate::MeshTolerance::chord(tol)).unwrap().measure().volume)
                    .unwrap()
            })
            .collect();
        let h_fil: Vec<_> = [0.5_f64, 0.25]
            .into_iter()
            .map(|r| {
                std::thread::Builder::new()
                    .stack_size(16 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        let want = d_fillet_removed_reference(r, 8192);
                        assert!((want - d_fillet_removed_reference(r, 4096)).abs() < 1e-7, "reference quadrature must converge");
                        if r == 0.5 {
                            assert!((want - 2.715578447526581).abs() < 1e-7, "{want}");
                        }
                        let blended = fillet(body, &[Vec3::new(0.0, 10.0, 15.0), Vec3::new(5.0, 0.0, 15.0)], r).unwrap();
                        // The removal from the exact volumes (SMLib's, to 1e-8): the reference to a hundred
                        // thousandth (the blend's surfaces are SMLib's fits; the rig's
                        // fillets/485-fillet-d-prism-top-outline-arc-and-flat grades the same round).
                        let done = measure(&blended).unwrap();
                        let exact = source.volume - done.volume;
                        assert!(rel(exact, want) < 1e-5, "r={r}: removed {exact}, expected {want}");
                        (r, blended, exact, done.area)
                    })
                    .unwrap()
            })
            .collect();
        let sv = h_src.into_iter().map(|h| h.join().unwrap()).collect();
        let res = h_fil.into_iter().map(|h| h.join().unwrap()).collect();
        (sv, res)
    });
    // From meshes, the removal converges on it: each mesh lies within its chord of its
    // faces, so the two differ from the exact removal by at most their areas times it.
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(results.len() * tolerances.len());
        for (r, blended, exact, done_area) in &results {
            for (&tol, &source_mesh) in tolerances.iter().zip(&source_volumes) {
                let (r, exact, done_area) = (*r, *exact, *done_area);
                handles.push(
                    std::thread::Builder::new()
                        .stack_size(16 * 1024 * 1024)
                        .spawn_scoped(scope, move || {
                            let removed = source_mesh - blended.mesh(&crate::MeshTolerance::chord(tol)).unwrap().measure().volume;
                            let bound = (source.area + done_area) * tol;
                            assert!((removed - exact).abs() <= bound, "r={r}, tol={tol}: mesh removal {removed}, exact {exact} (within {bound})");
                        })
                        .unwrap(),
                );
            }
        }
        for h in handles {
            h.join().unwrap();
        }
    });
}

#[test]
fn fillet_partial_mixed_arc_and_line_perimeter_run() {
    let body = partial_mixed_run_prism();
    let blended = fillet(&body, &[Vec3::new(35.0, 20.0, 15.0), Vec3::new(20.0, 30.0, 15.0), Vec3::new(5.0, 20.0, 15.0)], 0.5).unwrap();
    assert!(blended.validity().is_empty(), "{:?}", blended.validity());
    let mesh = blended.mesh(&crate::MeshTolerance::chord(1e-4)).unwrap();
    let bounds = mesh.bounds();
    let tol = 1e-3;
    assert!(
        bounds.min.x >= -tol
            && bounds.max.x <= 40.0 + tol
            && bounds.min.y >= -tol
            && bounds.max.y <= 30.0 + tol
            && bounds.min.z >= -tol
            && bounds.max.z <= 15.0 + tol,
        "{bounds:?}"
    );
    for p in &mesh.positions {
        if p.y > 20.0 + tol {
            assert!((p.x - 20.0).det_hypot(p.y - 20.0) <= 10.0 + tol, "outside the source semicircle: {p:?}");
        }
    }
}

/// Issue #23570: a ring sector with a screwed groove, cut by the screw sweep of a disc lying
/// square to the axis at the groove's top or bottom wall. The swept disc's wall touches the
/// groove's corner helices exactly; the two walls' nets disagree there by more than the boolean's
/// resolution, the intersection loop stays open, and main returned the sector unchanged
/// (volume 20π) as success. The right cut is 479π/24 (kernel cases
/// `booleans/23570-sector-groove-cut-by-screwed-disc-*`); until it is built (a filed follow-up)
/// the cut is refused by name, never returned unchanged. The tangent contact must be refused by name before radial-sector classification.
#[test]
fn a_cut_by_a_screwed_disc_touching_a_groove_is_refused_not_returned_unchanged() {
    let (lead, a0, turns) = (0.5, (-140f64).to_radians(), 280.0 / 360.0);
    let lift = lead * a0 / (2.0 * PI);
    let turned = |v: Vec3| Vec3::new(a0.det_cos() * v.x - a0.det_sin() * v.y, a0.det_sin() * v.x + a0.det_cos() * v.y, v.z);
    let rect = |x0: f64, x1: f64, y0: f64, y1: f64| Region2 {
        outer: Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]),
        holes: Vec::new(),
    };
    let xz = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
    let sector = revolve(&xz, &[rect(8.0, 12.0, -1.0, 1.0)], Vec2::ZERO, Vec2::new(0.0, 1.0), PI / 3.0).unwrap().pop().unwrap();
    let section = Plane { origin: Vec3::new(0.0, 0.0, lift), x: turned(Vec3::X), y: Vec3::Z };
    let groove = sweep_helix(&section, &rect(9.0, 11.0, -0.5, 0.5), Vec3::ZERO, Vec3::Z, lead, turns).unwrap();
    let cut1 = boolean(&sector, &groove, BoolOp::Cut).unwrap().unwrap();
    // the screw walls are nets within the sweep's tolerance, 5e-5 (|pitch| 1e-4), of their exact
    // surfaces: about 62.8 mm^2 of them in the sector (helicoids 2 x 20 x pi/3, walls (9 + 11) x 1
    // x pi/3) move the volume by at most 3.1e-3 mm^3, 5e-5 of 20 pi
    assert!(rel(measure(&cut1).unwrap().volume, 20.0 * PI) < 5e-5);
    std::thread::scope(|scope| {
        let cut1 = &cut1;
        let handles: Vec<_> = [0.5_f64, -0.5_f64]
            .into_iter()
            .map(|wall| {
                std::thread::Builder::new()
                    .stack_size(16 << 20)
                    .spawn_scoped(scope, move || {
                        let at = Plane { origin: Vec3::new(0.0, 0.0, wall + lift), x: turned(Vec3::X), y: turned(Vec3::Y) };
                        let disc = Region2 { outer: Loop2::circle(Vec2::new(10.0, 0.0), 1.0), holes: Vec::new() };
                        let ramp = sweep_helix(&at, &disc, Vec3::ZERO, Vec3::Z, lead, turns).unwrap();
                        match boolean(cut1, &ramp, BoolOp::Cut) {
                            Err(e) => {
                                let reason = e.to_string();
                                assert!(
                                    reason.contains("screw-swept wall") || reason.contains("the intersection loop is left open across the cut"),
                                    "wall {wall}: {e}"
                                );
                            }
                            Ok(r) => {
                                let v = r.map(|b| measure(&b).unwrap().volume);
                                // a built cut: the same 5e-5 nets over about 85 mm^2 of walls, 6.8e-5 relative
                                assert!(v.is_some_and(|v| rel(v, 479.0 * PI / 24.0) < 1e-4), "wall {wall}: {v:?}");
                            }
                        }
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// Issue #38044: the disc of #23570 along the top wall of a groove a hair narrower than it, 2e-6
/// on each side, so within the tolerance of it. The disc's wall was lost against the groove's
/// walls, the top face inside the disc was kept, and the sector came back unchanged as success.
///
/// By hand: the sector from radius 8 to 12 and 2 high is `(144 - 64) π / 6 * 2`, the groove takes
/// its section 2 x 1 at radius 10 through `π / 3`, which leaves `20 π`. The disc's section square
/// to the axis, `π` in area, rises `lead / 6` over the sector, and the half of it above the top
/// wall takes `π lead / 12`; what it takes of the side walls, 2e-6 deep, is below the bound here.
/// The other disc, radius 0.75 along the middle of the groove, lies wholly in the groove and takes
/// nothing.
#[test]
fn a_screwed_disc_a_hair_wider_than_its_groove_cuts_its_end_or_is_refused() {
    let (a0, turns, off) = ((-140f64).to_radians(), 280.0 / 360.0, 2e-6);
    let turned = |v: Vec3| Vec3::new(a0.det_cos() * v.x - a0.det_sin() * v.y, a0.det_sin() * v.x + a0.det_cos() * v.y, v.z);
    let rect = |x0: f64, x1: f64, y0: f64, y1: f64| Region2 {
        outer: Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]),
        holes: Vec::new(),
    };
    let xz = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
    let sector = revolve(&xz, &[rect(8.0, 12.0, -1.0, 1.0)], Vec2::ZERO, Vec2::new(0.0, 1.0), PI / 3.0).unwrap().pop().unwrap();
    for lead in [0.75, 0.9] {
        let lift = lead * a0 / (2.0 * PI);
        let section = Plane { origin: Vec3::new(0.0, 0.0, lift), x: turned(Vec3::X), y: Vec3::Z };
        let groove = sweep_helix(&section, &rect(9.0 + off, 11.0 - off, -0.5, 0.5), Vec3::ZERO, Vec3::Z, lead, turns).unwrap();
        let grooved = boolean(&sector, &groove, BoolOp::Cut).unwrap().unwrap();
        assert!(rel(measure(&grooved).unwrap().volume, 20.0 * PI) < 5e-5, "lead {lead}");
        let disc_at = |height: f64, radius: f64| {
            let at = Plane { origin: Vec3::new(0.0, 0.0, height + lift), x: turned(Vec3::X), y: turned(Vec3::Y) };
            let disc = Region2 { outer: Loop2::circle(Vec2::new(10.0, 0.0), radius), holes: Vec::new() };
            sweep_helix(&at, &disc, Vec3::ZERO, Vec3::Z, lead, turns).unwrap()
        };
        // a refusal is an answer here; a body must have the disc's half taken out of it
        if let Ok(cut) = boolean(&grooved, &disc_at(0.5, 1.0), BoolOp::Cut) {
            let got = cut.map(|b| measure(&b).unwrap().volume);
            let want = 20.0 * PI - PI * lead / 12.0;
            assert!(got.is_some_and(|v| rel(v, want) < 1e-4), "lead {lead}: {got:?}, want {want}");
        }
        let missed = boolean(&grooved, &disc_at(0.0, 0.75), BoolOp::Cut).unwrap().unwrap();
        assert!(rel(measure(&missed).unwrap().volume, 20.0 * PI) < 5e-5, "lead {lead}");
    }
}

/// Issue #38044: right cuts of the same family stay built. A screwed disc along the top wall of a
/// screwed groove, narrower than the groove by 1e-5 and by 1e-7 on each side, so its wall runs
/// along the groove's walls.
///
/// By hand: a 60° sector of radius `ri` to `ro` and half height `hh`, less a groove of radius
/// `gi` to `go` and half height `h` that runs through it, holds
/// `π / 6 ((ro² - ri²) 2 hh - (go² - gi²) 2 h)`. In the screw's own coordinates the disc is
/// centred on the groove's top wall, so its half above that wall is taken. At radius `r` it rises
/// `pitch / 2π` times its angle there, and the integral of that angle times `r` over the radius
/// is half the disc's area, so the sector loses `π/3 · pitch / 2π · π rho² / 2`, which is
/// `π pitch rho² / 12`.
#[test]
fn a_screwed_disc_along_a_groove_wall_cuts_its_half_above_the_groove() {
    let rect = |x0: f64, x1: f64, y0: f64, y1: f64| Region2 {
        outer: Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]),
        holes: Vec::new(),
    };
    let xz = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
    // sector [ri, ro, hh], start direction [x, y], groove [gi, go, h, height], disc
    // [centre radius, rho, height], pitch, turns
    for ([ri, ro, hh], [x, y], [gi, go, h, zg], [c, rho, zd], pitch, turns) in [
        (
            [2.997313881534504, 7.36876770906642, 1.298635443023604],
            [-0.758878968916432, -0.6512316872944167],
            [3.775987319836456, 5.476012680163544, 0.33090370668406166, -0.8071583452782691],
            [4.626, 0.8500026801635442, -0.47625463859420747],
            2.085,
            0.768,
        ),
        (
            [11.462671258159865, 16.60492834615828, 1.650370028179826],
            [0.6325688521722475, -0.7745041299189342],
            [12.59250221928192, 14.71349778071808, 0.4956520749500177, -0.45825087471270926],
            [13.653, 1.0604976807180808, 0.037401100237308416],
            3.25,
            0.406,
        ),
    ] {
        let sector = revolve(&xz, &[rect(ri, ro, -hh, hh)], Vec2::ZERO, Vec2::new(0.0, 1.0), PI / 3.0).unwrap().pop().unwrap();
        let sector = crate::transform(&sector, Vec3::ZERO, Vec3::ZERO, Vec3::Z, PI / 6.0).unwrap();
        let section = Plane { origin: Vec3::new(0.0, 0.0, zg), x: Vec3::new(x, y, 0.0), y: Vec3::Z };
        let groove = sweep_helix(&section, &rect(gi, go, -h, h), Vec3::ZERO, Vec3::Z, pitch, turns).unwrap();
        let grooved = boolean(&sector, &groove, BoolOp::Cut).unwrap().unwrap();
        let before = PI / 6.0 * ((ro * ro - ri * ri) * 2.0 * hh - (go * go - gi * gi) * 2.0 * h);
        assert!(rel(measure(&grooved).unwrap().volume, before) < 5e-5, "pitch {pitch}");

        let at = Plane { origin: Vec3::new(0.0, 0.0, zd), x: Vec3::new(x, y, 0.0), y: Vec3::new(-y, x, 0.0) };
        let disc = Region2 { outer: Loop2::circle(Vec2::new(c, 0.0), rho), holes: Vec::new() };
        let tool = sweep_helix(&at, &disc, Vec3::ZERO, Vec3::Z, pitch, turns).unwrap();
        let cut = boolean(&grooved, &tool, BoolOp::Cut).unwrap().unwrap();
        let want = before - PI * pitch * rho * rho / 12.0;
        let got = measure(&cut).unwrap().volume;
        assert!(rel(got, want) < 1e-4, "pitch {pitch}: {got}, want {want}");
    }
}

/// Issue #38141: a disc ramped along the floor or roof of a screwed groove, 1e-5 wider than the
/// groove, takes the half of its sweep that lies in the sector's material: `pi r^2` times half its
/// rise over the sector's angle. The part came back uncut, with no error. The disc's width past
/// the groove takes under 1e-3 of that more. The issue's own part, of 30 degrees, is cut; it may be
/// refused with the disc only half the tolerance wider, and so may the wider sectors: right or
/// refused, never left uncut.
#[test]
fn a_disc_a_hair_wider_than_a_screwed_groove_is_cut_out_of_it() {
    let rect = |x0: f64, x1: f64, y0: f64, y1: f64| Region2 {
        outer: Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]),
        holes: Vec::new(),
    };
    // the sector's degrees, inner and outer radius and half height; the groove's middle, half
    // width, half height (negative: the disc runs along the floor), lead, turns and start direction
    #[rustfmt::skip]
    let parts = [
        (30.0_f64, [9.680638456021594, 13.769695881784383, 1.9593416240348198],
         [12.049, 1.159572859528498, -0.30465925996406107, 3.633, 0.412], [0.2686680881338935, -0.96323281631103]),
        (60.0, [6.674785495038945, 12.200974237289977, 4.206176000652755],
         [9.107, 1.4017114475247115, -0.7841081640228005, 4.008, 0.366], [0.12016411124236773, -0.9927540412253842]),
        (120.0, [5.535381280235801, 10.287033567340535, 4.877513920172873],
         [8.177, 0.9391020311477716, 0.7703333180134722, 4.262, 0.552], [0.29656504804290107, -0.9550126555597637]),
    ];
    for (degrees, [inner, outer, half], [middle, width, wall, lead, turns], [c, s]) in parts {
        let angle = degrees.to_radians();
        let (x, y) = (Vec3::new(c, s, 0.0), Vec3::new(-s, c, 0.0));
        let lift = lead * s.det_atan2(c) / (2.0 * PI);
        // (a sketch on x and Z turns about Z towards its back: from half the angle to minus it)
        let from = angle / 2.0;
        let xz = Plane { origin: Vec3::ZERO, x: Vec3::new(from.det_cos(), from.det_sin(), 0.0), y: Vec3::Z };
        let whole = revolve(&xz, &[rect(inner, outer, -half, half)], Vec2::ZERO, Vec2::new(0.0, 1.0), angle).unwrap().pop().unwrap();
        let section = Plane { origin: Vec3::new(0.0, 0.0, lift), x, y: Vec3::Z };
        let high = wall.abs();
        let groove = sweep_helix(&section, &rect(middle - width, middle + width, -high, high), Vec3::ZERO, Vec3::Z, lead, turns).unwrap();
        let grooved = boolean(&whole, &groove, BoolOp::Cut).unwrap().unwrap();
        let before = measure(&grooved).unwrap().volume;
        let taken = PI * width * width * lead * degrees / 720.0;
        for past in [5e-6, 1e-5] {
            let at = Plane { origin: Vec3::new(0.0, 0.0, lift + wall), x, y };
            let disc = Region2 { outer: Loop2::circle(Vec2::new(middle, 0.0), width + past), holes: Vec::new() };
            let ramp = sweep_helix(&at, &disc, Vec3::ZERO, Vec3::Z, lead, turns).unwrap();
            let made = boolean(&grooved, &ramp, BoolOp::Cut).map(Option::unwrap);
            let kept = made.and_then(|made| crate::validation::check_kept(&made).map(|()| made));
            let made = match kept {
                Ok(made) => made,
                Err(e) => {
                    assert!(degrees != 30.0 || past < 1e-5, "{degrees} degrees, {past} past: {e}");
                    continue;
                }
            };
            let got = before - measure(&made).unwrap().volume;
            assert!(rel(got, taken) < 2e-3, "{degrees} degrees, {past} past: {got} taken, not {taken}");
        }
    }
}

/// PR #37975: a disc square to the axis, as wide as a groove screwed through a ring sector and
/// ramped along the groove's roof or floor, touches the groove's corners. Half of what it sweeps
/// in the sector is material: `pi r^2` times half its rise over the sector's angle. Built with
/// that volume or refused, never the sector as it was or another volume.
#[test]
fn a_disc_as_wide_as_a_screwed_groove_never_leaves_the_sector_whole() {
    // the sector's first angle and its angle (degrees), radii and half height; the groove's middle radius, half width
    // and half height; the lead; where the ramp starts (degrees) and its turns; the disc's height
    // on the groove, and how far past the walls it sits
    let cases = [
        (-30.0, 60.0, 6.24, 10.56, 6.574262, 8.4, 1.16, 0.67, 3.162, 161.64, 1.102, 0.67, 0.0),
        (0.0, 60.0, 7.35, 12.35, 2.0, 9.85, 1.0, 0.514, 0.853, 220.0, 280.0 / 360.0, -0.514, 1e-6),
    ];
    std::thread::scope(|scope| {
        let handles: Vec<_> = cases
            .into_iter()
            .map(|(from, angle, inner, outer, half, middle, width, high, lead, start, turns, wall, past)| {
                std::thread::Builder::new()
                    .stack_size(16 << 20)
                    .spawn_scoped(scope, move || {
                        let case = format!("lead {lead}");
                        let a0 = f64::to_radians(start - 360.0);
                        let lift = lead * a0 / (2.0 * PI);
                        let turned = |v: Vec3| Vec3::new(a0.det_cos() * v.x - a0.det_sin() * v.y, a0.det_sin() * v.x + a0.det_cos() * v.y, v.z);
                        let rect = |x0: f64, x1: f64, y0: f64, y1: f64| Region2 {
                            outer: Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]),
                            holes: Vec::new(),
                        };
                        let angle = f64::to_radians(angle);
                        let from = f64::to_radians(from);
                        let xz = Plane { origin: Vec3::ZERO, x: Vec3::new(from.det_cos(), from.det_sin(), 0.0), y: Vec3::Z };
                        let whole = revolve(&xz, &[rect(inner, outer, -half, half)], Vec2::ZERO, Vec2::new(0.0, 1.0), angle).unwrap().pop().unwrap();
                        let section = Plane { origin: Vec3::new(0.0, 0.0, lift), x: turned(Vec3::X), y: Vec3::Z };
                        let groove =
                            sweep_helix(&section, &rect(middle - width, middle + width, -high, high), Vec3::ZERO, Vec3::Z, lead, turns).unwrap();
                        let grooved = boolean(&whole, &groove, BoolOp::Cut).unwrap().unwrap();
                        let before = measure(&grooved).unwrap().volume;
                        let at = Plane { origin: Vec3::new(0.0, 0.0, wall + lift - past), x: turned(Vec3::X), y: turned(Vec3::Y) };
                        let disc = Region2 { outer: Loop2::circle(Vec2::new(middle, 0.0), width), holes: Vec::new() };
                        let ramp = sweep_helix(&at, &disc, Vec3::ZERO, Vec3::Z, lead, turns).unwrap();
                        let taken = PI * width * width * lead * angle / (4.0 * PI);
                        match boolean(&grooved, &ramp, BoolOp::Cut) {
                            // the second groove is refused either way: by the screw wall's rule until #37196, and
                            // since then before it, because the traced crossing curves do not close
                            Err(e) => {
                                let why = e.to_string();
                                assert!(["screw-swept wall", "intersection loop is left open"].iter().any(|w| why.contains(w)), "{case}: {why}");
                            }
                            Ok(made) => {
                                let left = made.map_or(0.0, |b| measure(&b).unwrap().volume);
                                assert!((before - left - taken).abs() < 0.02 * taken, "{case}: {before} to {left}, {taken} to take");
                            }
                        }
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// Issue #37611: a round wire, sketched square to the axis, coiled 1e-7 to 4e-6 past touching a
/// rod or a bore on its axis. These sizes were refused as a screw wall lying along the other
/// body's ("the two bodies meet along an edge of a screw-swept wall"). What the wire shares with
/// the ring, or puts past it, is a crescent at most `d` wide and about `2 sqrt(2 d r)` long times
/// its rise, under 1e-7 of the ring: so a wire inside a rod adds nothing to it, and one outside
/// it, or in a ring's bore, takes nothing away.
#[test]
fn a_round_coil_a_hair_past_touching_a_rod_or_a_bore_is_combined_with_it() {
    let xy = Plane { origin: Vec3::new(0.0, 0.0, 1.0), x: Vec3::X, y: Vec3::Y };
    // the operation; the ring's outer radius, bore and height; the wire's centre and radius, its
    // pitch and turns
    let cases = [
        (BoolOp::Union, 8.489, 0.0, 14.772515540633739, [-0.4528829998893538, -6.776759662317002], 1.6971253730177434, 4.689132397299126, 2.0),
        (BoolOp::Cut, 10.973, 0.0, 7.196237321685958, [-10.500124078920473, -6.007583080072946], 1.1242584727348839, 2.9477203762161905, 1.0),
        (BoolOp::Cut, 5.444, 0.0, 9.670071132658626, [5.669761890128191, 3.866211815014913], 1.4184927988519964, 4.833085534954633, 1.0),
        (BoolOp::Cut, 14.589, 6.589, 11.079510349639206, [2.9728390703789416e-16, 4.855014641688931], 1.7339893583110688, 5.47466500782153, 1.025),
    ];
    std::thread::scope(|scope| {
        let xy = &xy;
        let handles: Vec<_> = cases
            .into_iter()
            .map(|(op, outer, bore, height, centre, wire, pitch, turns)| {
                std::thread::Builder::new()
                    .stack_size(16 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        let case = format!("wire {wire}, ring {outer} with bore {bore}, {op:?}");
                        let mut ring = cylinder(Vec3::ZERO, Vec3::Z, outer, height).unwrap();
                        if bore > 0.0 {
                            let hole = cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, bore, height + 2.0).unwrap();
                            ring = boolean(&ring, &hole, BoolOp::Cut).unwrap().unwrap();
                        }
                        let section = Region2 { outer: Loop2::circle(Vec2::new(centre[0], centre[1]), wire), holes: Vec::new() };
                        let coil = sweep_helix(xy, &section, Vec3::ZERO, Vec3::Z, pitch, turns).unwrap();
                        // square to the axis the section keeps its area: it holds that times its rise
                        let held = measure(&coil).unwrap().volume;
                        assert!(rel(held, PI * wire * wire * pitch * turns) < 1e-6, "{case}: the wire holds {held}");
                        let made = boolean(&ring, &coil, op).unwrap_or_else(|e| panic!("{case}: {e}")).unwrap();
                        crate::validation::check_kept(&made).unwrap_or_else(|e| panic!("{case}: {e}"));
                        let v = measure(&made).unwrap().volume;
                        assert!(rel(v, PI * (outer * outer - bore * bore) * height) < 1e-7, "{case}: {v}");
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// A coil of an elliptic wire inside a rod, 2e-5 past its wall, joins to the rod: the volume is
/// the rod's and at most a skin 2e-5 thick more. Outside the rod, 1.1e-5 into its wall, the coil
/// is never lost: the join is refused, or its volume is the rod's and the coil's, less a skin.
/// 0.70.0 returned the rod alone.
#[test]
fn a_coil_a_hair_through_a_rods_wall_joins_to_it_and_one_outside_is_never_lost() {
    let ellipse = |x: f64, y: f64, long: f64, short: f64| {
        let quarter = |a: [f64; 2], b: [f64; 2]| {
            let at = |p: [f64; 2]| Vec2::new(x + long * p[0], y + short * p[1]);
            Seg2::Conic { a: at(a), apex: at([a[0] + b[0], a[1] + b[1]]), b: at(b), w: 0.5f64.sqrt() }
        };
        let ends = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]];
        Region2 { outer: Loop2 { segs: (0..4).map(|i| quarter(ends[i], ends[(i + 1) % 4])).collect() }, holes: Vec::new() }
    };
    let (radius, height) = (11.895, 5.542386803200897);
    let (at, long, short) = (11.061222403534615, 0.833797596465384, 1.0456456850492175);
    let xz = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
    let rod = cylinder(Vec3::ZERO, Vec3::Z, radius, height).unwrap();
    let inside = sweep_helix(&xz, &ellipse(at, 1.0 + short, long, short), Vec3::ZERO, Vec3::Z, 2.902190866204925, 0.5).unwrap();
    let joined = boolean(&rod, &inside, BoolOp::Union).unwrap().unwrap();
    let whole = PI * radius * radius * height;
    let skin = 2e-5 * 2.0 * PI * radius * height;
    let got = measure(&joined).unwrap().volume;
    assert!((got - whole).abs() <= skin, "{got}, not {whole}");

    let (radius, height, long) = (5.512, 4.2, 0.8);
    let rod = cylinder(Vec3::ZERO, Vec3::Z, radius, height).unwrap();
    let outside = sweep_helix(&xz, &ellipse(radius + long - 1.1e-5, 2.0, long, 1.0), Vec3::ZERO, Vec3::Z, 3.93, 0.128).unwrap();
    let whole = PI * radius * radius * height + measure(&outside).unwrap().volume;
    if let Ok(joined) = boolean(&rod, &outside, BoolOp::Union) {
        let got = measure(&joined.unwrap()).unwrap().volume;
        assert!((got - whole).abs() <= 1.1e-5 * 2.0 * PI * radius * height, "{got}, not {whole}");
    }
}

/// Issue #21194: a cylinder cut 0.000013 to 0.000019 mm deep into the top of a block, which is
/// then hollowed, open below or open at the top. The cut and the shell build, and hold what they
/// hold by hand: the block, and the block less its inset by the wall of 0.8 on every closed side.
/// The groove's own volume, two thirds of its depth times its width of 0.03 times the 65 it is
/// long, is under 0.00003. With the groove kept in the cut, the first shell was refused, the
/// second came apart in two bodies and the third left half of the top closed.
#[test]
fn a_block_cut_a_hair_deep_by_a_cylinder_is_hollowed_as_a_whole_block() {
    // the block; the cylinder's base, radius and length; where the shell is open
    for (block, base, radius, length, open) in [
        ([65.7, 40.0, 25.2], [4.0, 10.7, 30.179985869886554], 4.98, 56.7, [32.85, 20.37, 0.0]),
        ([61.7, 34.67, 10.4], [4.0, 20.1, 15.399980931116223], 5.0, 52.7, [0.6, 0.6, 10.4]),
        ([65.25, 38.0, 27.0], [-4.0, 20.1, 29.699986714070604], 2.7, 73.25, [0.6, 0.6, 27.0]),
    ] {
        let at = |[x, y, z]: [f64; 3]| Vec3::new(x, y, z);
        let holds = |body: &Body, want: f64, what: &str| {
            crate::validation::check_kept(body).unwrap_or_else(|e| panic!("{block:?}, {what}: {e}"));
            let m = measure(body).unwrap();
            assert_eq!(m.shells, 1, "{block:?}, {what}");
            assert!((m.volume - want).abs() < 1e-3, "{block:?}, {what}: {} not {want}", m.volume);
        };
        let [x, y, z] = block;
        let cutter = cylinder(at(base), Vec3::X, radius, length).unwrap();
        let cut = boolean(&box_solid(Vec3::ZERO, at(block)).unwrap(), &cutter, BoolOp::Cut).unwrap().unwrap();
        holds(&cut, x * y * z, "the cut");
        let hollow = shell(&cut, &[at(open)], 0.8).unwrap_or_else(|e| panic!("{block:?}: {e}"));
        holds(&hollow, x * y * z - (x - 1.6) * (y - 1.6) * (z - 0.8), "the shell");
    }
}

/// Issue #21194: a cylinder of radius 5 along the top of a block, sunk into it by a hair less
/// than twice the tolerance of 0.00001, joins it. The join was refused ("the merge put a face in
/// the wrong sector"): at the bodies' own tolerance the strip under the cylinder is neither told
/// from the top nor taken for it all along. By hand, the two hold their volumes less the groove, the
/// circular segment `d` deep over the block's 40. The top is parted in two (7 faces) and loses
/// the middle of its two short edges to the groove's arcs (12 + 2 + 2 edges and the two lines, 8 + 4
/// vertices); the cylinder adds its wall and two caps, their rims and its seam, and the seam's ends.
#[test]
fn a_cylinder_sunk_just_under_twice_the_tolerance_into_a_block_joins_it() {
    let radius: f64 = 5.0;
    for d in [1.99e-5, 1.999e-5] {
        let block = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
        let bar = cylinder(Vec3::new(-5.0, 15.0, 10.0 + radius - d), Vec3::X, radius, 50.0).unwrap();
        let segment = 2.0 / 3.0 * d * 2.0 * (d * (2.0 * radius - d)).sqrt();
        let want = 12_000.0 + PI * radius * radius * 50.0 - 40.0 * segment;
        for joined in [boolean(&block, &bar, BoolOp::Union).map(Option::unwrap), union_all(&[&block, &bar])] {
            let joined = joined.unwrap_or_else(|e| panic!("{d}: {e}"));
            crate::validation::check_kept(&joined).unwrap_or_else(|e| panic!("{d}: {e}"));
            let m = measure(&joined).unwrap();
            assert!((m.volume - want).abs() < 1e-6, "{d}: {} not {want}", m.volume);
            assert_eq!((m.shells, m.faces, m.edges, m.vertices), (1, 10, 21, 14), "{d}");
            assert_eq!(joined.tolerance(), block.tolerance(), "{d}: the finer tolerance is the join's alone");
        }
    }
}

/// #38456: a ball inside a coil that reaches 1.6e-5 to 2.4e-5 into its wire, along a sliver of less
/// than 1e-8 mm³. Only an arc of the sliver's rim is found at some of these depths, and the ball or
/// the coil came back whole as what the two share. Each combine is right or refused.
#[test]
fn a_ball_that_touches_a_coil_never_comes_back_whole_as_what_they_share() {
    let section = Region2 { outer: Loop2::circle(Vec2::new(-8.870478707027642, 7.406703785568259), 1.6521721908887108), holes: vec![] };
    let level = Plane { origin: Vec3::Z, x: Vec3::X, y: Vec3::Y };
    let coil = sweep_helix(&level, &section, Vec3::ZERO, Vec3::Z, 1.7445469970198157, 1.074).unwrap();
    let volume = |b: &Option<Body>| b.as_ref().map_or(0.0, |b| measure(b).unwrap().volume);
    let wire = measure(&coil).unwrap().volume;
    for more in [-4e-6, -2e-6, 0.0, 2e-6, 4e-6] {
        let radius = 9.904 + more;
        let ball = sphere(Vec3::new(0.0, 0.0, 1.8171456990830435), radius).unwrap();
        let round = 4.0 / 3.0 * PI * radius * radius * radius;
        for (what, a, b, op, want) in [
            ("shared, ball first", &ball, &coil, BoolOp::Intersect, 0.0),
            ("shared, coil first", &coil, &ball, BoolOp::Intersect, 0.0),
            ("ball less coil", &ball, &coil, BoolOp::Cut, round),
            ("coil less ball", &coil, &ball, BoolOp::Cut, wire),
        ] {
            if let Ok(made) = boolean(a, b, op) {
                let got = volume(&made);
                assert!((got - want).abs() < 1e-4, "{what}, radius {radius}: {got} for {want}");
            }
        }
    }
}

/// Issue #23809: a coil whose section has an edge on the axis (a 4 x 2 rectangle from the axis
/// out, pitch 8, 3 turns) was refused with "SMLib failed (status 1001)". It builds, its walls
/// meeting along the axis, with Pappus' volume `2 pi * 3 * 8 * 2 = 96 pi` (the geometry is
/// solidcore's test `a_section_with_an_edge_on_the_axis_builds_its_coil`): here the coil also
/// takes its names and passes the check a feature's body passes.
#[test]
fn a_coil_with_an_edge_on_the_axis_builds() {
    let xz = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
    let section =
        Region2 { outer: Loop2::polygon(&[Vec2::new(0.0, -1.0), Vec2::new(4.0, -1.0), Vec2::new(4.0, 1.0), Vec2::new(0.0, 1.0)]), holes: Vec::new() };
    let coil = sweep_helix(&xz, &section, Vec3::ZERO, Vec3::Z, 8.0, 3.0).unwrap();
    crate::validation::check_kept(&coil).unwrap();
    let m = measure(&coil).unwrap();
    assert_eq!(m.shells, 1);
    // the walls are within 8e-4 (|pitch| 1e-4) of their screw surfaces, under 600 mm^2 of them
    // (the helicoids 2 x 3 x 2 pi x 9.9, the cylinder 3 x 2 pi x 4 x 2): within 0.48 mm^3, 1.6e-3
    // of 96 pi
    assert!(rel(m.volume, 96.0 * PI) < 1.6e-3, "{}", m.volume);
}

/// Issue #37976: a flat coil that lies in a ring and touches its bore (1e-7 clear of it) is cut
/// out of the ring or refused. The ring came back whole, with no error. A section square to the axis keeps
/// its area as it rises, so the coil holds that times its rise, and its turns do not meet.
#[test]
fn a_flat_coil_touching_a_bore_never_leaves_the_ring_whole() {
    let (outer, bore, height) = (13.24, 5.24, 7.489398904711423);
    let (wire, pitch, turns) = (1.7217130445857263, 0.5899575592675808, 3.468);
    let disc = cylinder(Vec3::ZERO, Vec3::Z, outer, height).unwrap();
    let hole = cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, bore, height + 2.0).unwrap();
    let ring = boolean(&disc, &hole, BoolOp::Cut).unwrap().unwrap();
    let xy = Plane { origin: Vec3::new(0.0, 0.0, 1.0), x: Vec3::X, y: Vec3::Y };
    let section = Region2 { outer: Loop2::circle(Vec2::new(3.2283898407853173, 6.167896638515584), wire), holes: Vec::new() };
    let coil = sweep_helix(&xy, &section, Vec3::ZERO, Vec3::Z, pitch, turns).unwrap();
    let left = PI * ((outer * outer - bore * bore) * height - wire * wire * pitch * turns);
    match boolean(&ring, &coil, BoolOp::Cut) {
        Ok(made) => {
            let made = made.unwrap();
            crate::validation::check_kept(&made).unwrap_or_else(|e| panic!("{e}"));
            let v = measure(&made).unwrap().volume;
            assert!(rel(v, left) < 1e-7, "{v}, not {left}");
        }
        Err(e) => assert!(e.to_string().contains("an intersection was missed"), "{e}"),
    }
}

/// Issue #23808: a coil whose section crosses the axis on a plane through it (a 4 x 2 rectangle
/// centred on the axis, pitch 8, 3 turns) built a body whose volume could not be measured, and
/// the coil feature's check refused it as folding, asking for a plane through the axis it was
/// already on. Its two sides' coils meet along the axis alone where the sweep starts and ends,
/// which no solid holds (solidcore's test `a_section_across_the_axis_is_refused_with_the_reason`):
/// both refuse it, saying it crosses the axis.
#[test]
fn a_coil_across_the_axis_is_refused_with_the_reason() {
    let xz = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
    let section = Region2 {
        outer: Loop2::polygon(&[Vec2::new(-2.0, -1.0), Vec2::new(2.0, -1.0), Vec2::new(2.0, 1.0), Vec2::new(-2.0, 1.0)]),
        holes: Vec::new(),
    };
    let swept = sweep_helix(&xz, &section, Vec3::ZERO, Vec3::Z, 8.0, 3.0).map(|b| measure(&b).map(|m| m.volume));
    assert!(matches!(&swept, Err(e) if e.to_string().contains("crosses the axis")), "{swept:?}");
    let checked = require_unfolded_screw_section(&xz, &section, Vec3::ZERO, Vec3::Z, 8.0);
    assert!(matches!(&checked, Err(e) if e.to_string().contains("crosses the axis")), "{checked:?}");
}

#[test]
fn booleans_found_by_the_survey() {
    // A tool wholly inside: a void (the solid keeps an inner shell).
    let sp = sphere(Vec3::new(-2.894, 7.008, 8.081), 8.869).unwrap();
    let slab = box_solid(Vec3::new(-5.0, 0.0, 5.0), Vec3::new(-2.5, 5.0, 6.5)).unwrap();
    let c = boolean(&sp, &slab, BoolOp::Cut).unwrap().unwrap();
    let want = 4.0 / 3.0 * PI * 8.869f64.det_powi(3) - 18.75;
    assert!(rel(measure(&c).unwrap().volume, want) < 1e-3, "{}", measure(&c).unwrap().volume);
    // A sphere clipping a box's corner: the result comes out outward-facing.
    let sp = sphere(Vec3::new(-8.226, 9.539, -1.251), 11.8435).unwrap();
    let bx = box_solid(Vec3::new(0.0, -5.0, -5.0), Vec3::new(15.0, 7.0, 4.0)).unwrap();
    let c = boolean(&bx, &sp, BoolOp::Cut).unwrap().unwrap();
    let v = measure(&c).unwrap().volume;
    assert!(v > 1400.0 && v < 1620.0, "{v}");
    // A cylinder and a box sharing an end plane, the box's side near-tangent to the cylinder.
    let cy = cylinder(Vec3::new(-5.0, 0.0, 0.0), Vec3::X, 8.0, 20.0).unwrap();
    let bx = box_solid(Vec3::new(0.0, -5.0, -5.0), Vec3::new(15.0, 7.0, 4.0)).unwrap();
    let u = boolean(&cy, &bx, BoolOp::Union).unwrap().unwrap();
    let vu = measure(&u).unwrap().volume;
    assert!(vu > PI * 64.0 * 20.0 && vu < PI * 64.0 * 20.0 + 1620.0, "{vu}");
}

/// #27209: a pocket in a block's top whose corner stops 0.00002 mm, the bodies' tolerance, short
/// of the block's side, its wall there turned from the side by a millionth of the block's depth
/// over its length. With the block's top edge split at that corner the full check refuses these two
/// in a design that does not certify its geometry, the default; the cut then runs again without the
/// split, whether each step is checked or the feature's end is, and is the block less the pocket.
/// With the wall parallel to the side the cut is right at once.
#[test]
fn a_pocket_a_tolerance_short_of_a_side_is_cut_where_the_split_edge_is_refused() {
    use crate::validation::{Validation, check_kept, validating};
    // the pocket from x0 to x1 and from y0 to the wall, at `far` at x0 and `near` at x1
    for (block, [x0, x1, y0], [far, near], floor) in [
        (Vec3::new(4.5, 6.0, 2.8), [0.45, 3.375, 1.8], [5.99998, 5.999974], 1.12),
        (Vec3::new(0.6, 0.4, 0.25), [0.06, 0.45, 0.12], [0.39998, 0.3999796], 0.1),
    ] {
        let part = box_solid(Vec3::ZERO, block).unwrap();
        for near in [near, far] {
            let profile = [Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, near), Vec2::new(x0, far)];
            let region = Region2 { outer: Loop2::polygon(&profile), holes: vec![] };
            let pocket = extrude(&Plane::XY, &[region], floor, block.z).unwrap().pop().unwrap();
            let area = (x1 - x0) * ((far + near) / 2.0 - y0);
            let want = block.x * block.y * block.z - area * (block.z - floor);
            for mode in [Validation::EachStep, Validation::EachFeature] {
                let (cut, _) = crate::with_rigor(crate::rigor::Rigor::Fast, || validating(mode, || boolean(&part, &pocket, BoolOp::Cut)));
                let cut = cut.unwrap().unwrap();
                check_kept(&cut).unwrap();
                assert_eq!(cut.face_count(), 11, "{mode:?} {near}");
                let got = cut.volume_at(1e-9).unwrap();
                assert!((got - want).abs() <= 1e-12 * want.max(1.0), "{mode:?} {near}: {got} is not {want}");
            }
        }
    }
}

/// #27209: a pocket in a turned block's top that stops 0.00002 mm short of a side. With the top
/// edge split at the pocket's corners the wall came off the block as a solid of its own, two
/// faces that meet all round; the two together pass the full check and have the right volume, but
/// a design keeps each as a body and the check refuses that sheet ("Bad Infinite Region"). The
/// cut then runs again without the split, and is one solid that keeps its wall, whichever corner
/// the outlines start at: the block less the pocket, by their own areas and heights.
#[test]
fn a_pocket_a_tolerance_short_of_a_turned_blocks_side_leaves_one_solid() {
    use crate::validation::{Validation, check_kept, validating};
    let block =
        [[0.0, 0.0], [0.6062177826491071, 0.3499999999999999], [0.10621778264910714, 1.2160254037844387], [-0.49999999999999994, 0.8660254037844387]];
    let pocket = [
        [-0.028756443470178555, 0.3298076211353316],
        [0.2137306695894643, 0.4698076211353316],
        [-0.13625933041053567, 1.076008083276363],
        [-0.3787464434701785, 0.936008083276363],
    ];
    let area = |p: [[f64; 2]; 4]| p.iter().zip(p.iter().cycle().skip(1)).map(|(a, b)| a[0] * b[1] - b[0] * a[1]).sum::<f64>() / 2.0;
    let prism = |mut p: [[f64; 2]; 4], first: usize, start: f64, end: f64| {
        p.rotate_left(first);
        let region = Region2 { outer: Loop2::polygon(&p.map(|[x, y]| Vec2::new(x, y))), holes: vec![] };
        extrude(&Plane::XY, &[region], start, end).unwrap().pop().unwrap()
    };
    let (floor, top) = (0.3196, 0.47);
    let want = area(block) * top - area(pocket) * (top - floor);
    for first in 0..16 {
        let (part, tool) = (prism(block, first % 4, 0.0, top), prism(pocket, first / 4, floor, top));
        for mode in [Validation::EachStep, Validation::EachFeature] {
            let (cut, _) = crate::with_rigor(crate::rigor::Rigor::Fast, || validating(mode, || boolean(&part, &tool, BoolOp::Cut)));
            let cut = cut.unwrap().unwrap();
            check_kept(&cut).unwrap();
            assert_eq!((cut.material_region_count(), cut.face_count()), (1, 11), "{mode:?} {first}");
            let got = cut.volume_at(1e-9).unwrap();
            assert!((got - want).abs() <= 1e-12, "{mode:?} {first}: {got} is not {want}");
        }
    }
}

/// #27209: two pockets in a turned block's top that both stop 0.00002 mm short of the same side.
/// The first left its thin wall, and the second was refused ("Face has partially Coincident
/// Edges") in a design that does not certify its geometry, the default: turned, the side and the
/// pockets' walls lean by a rounding, and the wall between them was not told apart. The block
/// less both pockets, by their own areas and heights, whichever is cut first.
#[test]
fn two_pockets_a_tolerance_short_of_a_turned_blocks_side_are_both_cut() {
    use crate::validation::{Validation, check_kept, validating};
    let block =
        [[18.98, 16.81], [56.816649891342124, 38.654999999999994], [43.74164989134213, 61.301564308963066], [5.905000000000003, 39.45656430896307]];
    let pockets = [
        [
            [25.281786569065126, 38.060985483924036],
            [31.51621684836892, 41.66043548392404],
            [26.06772684836892, 51.09749698845499],
            [19.833296569065126, 47.49804698845499],
        ],
        [
            [34.54314883967629, 43.40803548392404],
            [40.77757911898009, 47.007485483924036],
            [35.32908911898009, 56.44454698845499],
            [29.094658839676292, 52.845096988455],
        ],
    ];
    let area = |p: [[f64; 2]; 4]| p.iter().zip(p.iter().cycle().skip(1)).map(|(a, b)| a[0] * b[1] - b[0] * a[1]).sum::<f64>() / 2.0;
    let prism = |p: [[f64; 2]; 4], start: f64, height: f64| {
        let region = Region2 { outer: Loop2::polygon(&p.map(|[x, y]| Vec2::new(x, y))), holes: vec![] };
        let plane = Plane { origin: Vec3::new(0.0, 0.0, start), ..Plane::XY };
        extrude(&plane, &[region], 0.0, height).unwrap().pop().unwrap()
    };
    let (floor, depth, top) = (8.165, 11.485, 19.65);
    let want = area(block) * top - pockets.map(area).iter().sum::<f64>() * depth;
    for order in [[0, 1], [1, 0]] {
        for mode in [Validation::EachStep, Validation::EachFeature] {
            let mut part = prism(block, 0.0, top);
            for (i, faces) in order.into_iter().zip([11, 16]) {
                let tool = prism(pockets[i], floor, depth);
                let (cut, _) = crate::with_rigor(crate::rigor::Rigor::Fast, || validating(mode, || boolean(&part, &tool, BoolOp::Cut)));
                part = cut.unwrap().unwrap();
                check_kept(&part).unwrap();
                assert_eq!((part.material_region_count(), part.face_count()), (1, faces), "{mode:?} {order:?}");
            }
            // (a wall is 7.2 long, 11.485 high and 0.00002 thick: 0.0017)
            let got = part.volume_at(1e-9).unwrap();
            assert!((got - want).abs() <= 1e-7, "{mode:?} {order:?}: {got} is not {want}");
        }
    }
}

#[test]
fn fillet_two_edges_meeting_at_a_corner() {
    // Two top edges of a box meeting at a corner (the vertical edge there stays sharp): the
    // fillets meet in a mitre and stop square at the far walls.
    let b = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0)).unwrap();
    let f = fillet(&b, &[Vec3::new(20.0, 0.0, 20.0), Vec3::new(0.0, 15.0, 20.0)], 3.0).unwrap();
    let removed = 24000.0 - measure(&f).unwrap().volume;
    // Each edge loses r²(1 − π/4) along its length; at the mitred corner the two cuts overlap
    // in a region of volume r³(1 − π/4)·… — bounded between the sum less one corner and the sum.
    let a = 9.0 * (1.0 - PI / 4.0);
    let (lo, hi) = (a * (40.0 + 30.0) - a * 3.0, a * (40.0 + 30.0));
    assert!(removed > lo && removed < hi, "removed {removed} in ({lo}, {hi})");
    // Three edges: front, left and back.
    let f3 = fillet(&b, &[Vec3::new(20.0, 0.0, 20.0), Vec3::new(0.0, 15.0, 20.0), Vec3::new(20.0, 30.0, 20.0)], 3.0).unwrap();
    assert!(measure(&f3).unwrap().volume < measure(&f).unwrap().volume);
}

#[test]
fn fillet_three_edges_at_a_corner() {
    // The three edges meeting at one corner of a box: the corner becomes a sphere octant.
    let b = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0)).unwrap();
    let r = 3.0;
    let f = fillet(&b, &[Vec3::new(20.0, 0.0, 20.0), Vec3::new(0.0, 15.0, 20.0), Vec3::new(0.0, 0.0, 10.0)], r).unwrap();
    let removed = 24000.0 - measure(&f).unwrap().volume;
    // Three edges lose r²(1 − π/4) each along their length; the corner, a cube r³ less an
    // octant of the ball, was counted three times over and is removed once (r³ − πr³/6).
    let a = r * r * (1.0 - PI / 4.0);
    let want = a * (40.0 + 30.0 + 20.0) - 3.0 * a * r + (r * r * r - PI * r * r * r / 6.0);
    assert!(rel(removed, want) < 2e-3, "removed {removed} vs {want}");
    // The corner is one face: SMLib builds it as a rational patch exactly on the ball's sphere
    // (a ball patch, not SMLib's sphere), between the three cylinders and the six planes; the
    // record keeps its sphere, so it counts as one.
    let m = measure(&f).unwrap().merged;
    assert_eq!(
        (m.faces, m.face_types.get("plane"), m.face_types.get("cylinder"), m.face_types.get("sphere")),
        (10, Some(&6), Some(&3), Some(&1)),
        "{m:?}"
    );
}

/// #31742: a 60 x 40 x 25 mm box with its upright edges rounded off by a ball about its centre,
/// shelled open at its top. At each wall here but the first the insets of two sides meet at the
/// corner before the ball's does, and each of those walls was refused. The body is convex, so the
/// cavity is the box and the ball each moved in by the wall; the volumes are the body less that,
/// by Simpson's rule over 200 000 slices.
#[test]
fn shell_open_at_the_top_of_a_box_rounded_off_by_a_ball() {
    let cases = [
        (35.75, 0.7, 4968.970037),
        (35.75, 0.8, 5657.289824),
        (35.75, 0.9, 6340.259719),
        (35.75, 0.95, 6679.733653),
        (35.9, 0.5, 3584.086422),
        (35.95, 0.5, 3586.587381),
        (35.95, 1.0, 7036.602915),
        (36.0, 0.3, 2169.851474),
        (36.0, 0.5, 3588.964138),
        (36.0, 1.0, 7040.771951),
        (36.0, 2.0, 13536.816912),
    ];
    let unique_rs = [35.75_f64, 35.9, 35.95, 36.0];
    // Build the 4 unique ball-rounded boxes once in parallel (instead of 11 times).
    let bodies: Vec<Body> = std::thread::scope(|scope| {
        let handles: Vec<_> = unique_rs
            .into_iter()
            .map(|r| {
                std::thread::Builder::new()
                    .stack_size(8 << 20)
                    .spawn_scoped(scope, move || {
                        let b = box_solid(Vec3::new(-30.0, -20.0, 0.0), Vec3::new(30.0, 20.0, 25.0)).unwrap();
                        boolean(&b, &sphere(Vec3::new(0.0, 0.0, 12.5), r).unwrap(), BoolOp::Intersect).unwrap().unwrap()
                    })
                    .unwrap()
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let workers = std::thread::available_parallelism().map_or(2, usize::from).min(cases.len()).clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                std::thread::Builder::new()
                    .stack_size(8 << 20)
                    .spawn_scoped(scope, || {
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(&(r, wall, want)) = cases.get(idx) else { break };
                            let bi = unique_rs.iter().position(|&u| u == r).unwrap();
                            let s = shell(&bodies[bi], &[Vec3::new(0.0, 0.0, 25.0)], wall).unwrap_or_else(|e| panic!("ball {r}, wall {wall}: {e}"));
                            let v = measure(&s).unwrap().volume;
                            assert!(rel(v, want) < 1e-9, "ball {r}, wall {wall}: {v} vs {want}");
                        }
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

#[test]
fn shell_with_spherical_and_conical_faces() {
    // A cylinder capped by a hemisphere (a dome), revolved, opened at the bottom.
    use solidcore_record::Seg2;
    let xz = Plane::new(Vec3::ZERO, Vec3::X, Vec3::new(0.0, 0.0, -1.0)).unwrap();
    let segs = vec![
        Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) },
        Seg2::Line { a: Vec2::new(10.0, 0.0), b: Vec2::new(10.0, -20.0) },
        Seg2::Arc { center: Vec2::new(0.0, -20.0), radius: 10.0, start: 0.0, sweep: -PI / 2.0 },
        Seg2::Line { a: Vec2::new(0.0, -30.0), b: Vec2::new(0.0, 0.0) },
    ];
    let b = revolve(&xz, &[Region2 { outer: Loop2 { segs }, holes: vec![] }], Vec2::ZERO, Vec2::new(0.0, -1.0), 2.0 * PI).unwrap().pop().unwrap();
    let s = shell(&b, &[Vec3::new(0.0, 0.0, 0.0)], 1.0).unwrap();
    let outer = PI * 100.0 * 20.0 + 2.0 / 3.0 * PI * 1000.0;
    let inner = PI * 81.0 * 20.0 + 2.0 / 3.0 * PI * 729.0;
    let v = measure(&s).unwrap().volume;
    assert!(rel(v, outer - inner) < 2e-3, "{v} vs {}", outer - inner);
    // A cone frustum (a revolved trapezoid), opened at its wide base.
    let prof =
        Region2 { outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(5.0, -10.0), Vec2::new(0.0, -10.0)]), holes: vec![] };
    let fr = revolve(&xz, &[prof], Vec2::ZERO, Vec2::new(0.0, -1.0), 2.0 * PI).unwrap().pop().unwrap();
    let v0 = measure(&fr).unwrap().volume;
    let s = shell(&fr, &[Vec3::new(0.0, 0.0, 0.0)], 1.0).unwrap();
    let v = measure(&s).unwrap().volume;
    assert!(v > 0.1 * v0 && v < 0.6 * v0, "{v} of {v0}");
}

#[test]
fn smooth_loft_through_three_sections() {
    // Squares 40 → 20 → 40 wide, 0, 20 and 40 up: the middle is pinched smoothly (no edge there).
    let sq = |s: f64| Loop2::polygon(&[Vec2::new(-s, -s), Vec2::new(s, -s), Vec2::new(s, s), Vec2::new(-s, s)]);
    let l = loft(&[(Plane::XY, sq(20.0)), (Plane::XY.offset(20.0), sq(10.0)), (Plane::XY.offset(40.0), sq(20.0))]).unwrap();
    let m = measure(&l).unwrap();
    // Smooth: between the ruled (two frustums, 2 · 20 · (1600 + 400 + 800)/3) and the box.
    let ruled = 2.0 * 20.0 * (1600.0 + 400.0 + 800.0) / 3.0;
    assert!(m.volume < ruled && m.volume > 40.0 * 400.0, "{}", m.volume);
    // Four sides and two caps; the middle section leaves no edges.
    assert_eq!(m.merged.faces, 6, "{:?}", m.merged);
    assert_eq!(m.merged.edges, 12, "{:?}", m.merged);
    // A circle, a square and a circle: valid and between the inner and outer bounds.
    let c = loft(&[
        (Plane::XY, Loop2::circle(Vec2::ZERO, 10.0)),
        (Plane::XY.offset(15.0), sq(12.0)),
        (Plane::XY.offset(30.0), Loop2::circle(Vec2::ZERO, 8.0)),
    ])
    .unwrap();
    let v = measure(&c).unwrap().volume;
    assert!(v > PI * 64.0 * 30.0 && v < 576.0 * 30.0, "{v}");
}

/// A loft from the basin's whole outline (10 up) down to a drain pad in a corner (1 up), cut
/// from a 3 mm shell: its top edges lie on the outer walls. One order of the sections failed
/// the cut ("shell not oriented and closed", or a panic inside the intersection), the other
/// worked; both orders now build the same body, valid and outward.
#[test]
fn loft_section_order_gives_the_same_body() {
    let r = |x0: f64, y0: f64, x1: f64, y1: f64| Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]);
    let at = |z: f64| Plane::new(Vec3::new(0.0, 0.0, z), Vec3::X, Vec3::Y).unwrap();
    let big = (at(10.0), r(0.0, 0.0, 100.0, 60.0));
    let small = (at(1.0), r(80.0, 40.0, 90.0, 50.0));
    let basin = shell(&box_solid(Vec3::ZERO, Vec3::new(100.0, 60.0, 30.0)).unwrap(), &[Vec3::new(50.0, 30.0, 30.0)], 3.0).unwrap();
    // The material inside the loft: the floor from 1 to 3 up, the walls from 3 to 10.
    let v0 = measure(&basin).unwrap().volume;
    let removed = v0 - 41582.028;
    let mut volumes = Vec::new();
    for secs in [vec![big.clone(), small.clone()], vec![small.clone(), big.clone()]] {
        let l = loft(&secs).unwrap();
        let m = measure(&l).unwrap();
        assert!(m.volume > 0.0, "{}", m.volume);
        volumes.push(m.volume);
        let cut = boolean(&basin, &l, BoolOp::Cut).unwrap().unwrap();
        let v = measure(&cut).unwrap().volume;
        assert!((v0 - v - removed).abs() < 0.01 * removed, "{v} vs {}", v0 - removed);
        let joined = boolean(&basin, &l, BoolOp::Union).unwrap().unwrap();
        assert!(measure(&joined).unwrap().volume > v0);
    }
    assert!(rel(volumes[0], volumes[1]) < 1e-12, "{volumes:?}");
    // Reversed in z too (large below, small above, and sketched on planes facing down).
    let down = |z: f64| Plane::new(Vec3::new(0.0, 0.0, z), Vec3::Y, Vec3::X).unwrap();
    for secs in [
        vec![(at(0.0), r(0.0, 0.0, 100.0, 60.0)), (at(20.0), r(40.0, 20.0, 60.0, 40.0))],
        vec![(down(20.0), r(20.0, 40.0, 40.0, 60.0)), (at(0.0), r(0.0, 0.0, 100.0, 60.0))],
    ] {
        // Prismoid: h/6 · (A0 + 4 Amid + A1).
        let want = 20.0 / 6.0 * (6000.0 + 4.0 * 60.0 * 40.0 + 400.0);
        let back: Vec<(Plane, Loop2)> = secs.iter().rev().cloned().collect();
        for b in [loft(&secs).unwrap(), loft(&back).unwrap()] {
            let v = measure(&b).unwrap().volume;
            assert!(rel(v, want) < 1e-6, "{v} vs {want}");
        }
    }
}

#[test]
fn tangent_holes_pinch_alike() {
    // Holes at ±15 and ±25 touch along a line (x = ±20); ±30 overlaps ±25. A tangent line
    // contact does not split a face (#307, as the reference kernel counts it): the ±25 wall is one
    // face on both sides, so 6 planes and 6 hole walls.
    let mut b = box_solid(Vec3::new(-50.0, -20.0, 0.0), Vec3::new(50.0, 20.0, 5.0)).unwrap();
    for x in [15.0, 25.0, 30.0, -15.0, -25.0, -30.0] {
        let plane = Plane::XY.offset(-1.0);
        let disc = Region2 { outer: Loop2::circle(Vec2::new(x, 0.0), 5.0), holes: vec![] };
        let t = extrude(&plane, &[disc], 0.0, 7.0).unwrap().pop().unwrap();
        b = boolean(&b, &t, BoolOp::Cut).unwrap().unwrap();
    }
    let m = measure(&b).unwrap();
    assert_eq!(m.merged.faces, 12, "{:?}", m.merged);
}

/// A d10 tube bent at R5: the inside of the bend is a horn torus pinched to a point, so the
/// sweep just doesn't fold over itself. It is a valid solid of Pappus' volume, πr² times the
/// path's length (20 + 5π/2 + 20).
#[test]
fn a_bend_as_tight_as_the_tube_sweeps_a_valid_solid() {
    use crate::build::PathSeg;
    let region = Region2 { outer: Loop2::circle(Vec2::ZERO, 5.0), holes: vec![] };
    let path = [
        PathSeg::Line { a: Vec3::ZERO, b: Vec3::new(0.0, 0.0, 20.0) },
        PathSeg::Arc {
            a: Vec3::new(0.0, 0.0, 20.0),
            center: Vec3::new(5.0, 0.0, 20.0),
            axis: Vec3::new(0.0, 1.0, 0.0),
            angle: std::f64::consts::FRAC_PI_2,
        },
        PathSeg::Line { a: Vec3::new(5.0, 0.0, 25.0), b: Vec3::new(25.0, 0.0, 25.0) },
    ];
    let b = sweep(&Plane::XY, &region, &path).unwrap();
    assert!(b.validity().is_empty(), "{:?}", b.validity());
    let pi = std::f64::consts::PI;
    let want = pi * 25.0 * (40.0 + 2.5 * pi);
    let v = measure(&b).unwrap().volume;
    assert!(rel(v, want) < 1e-6, "{v} vs {want}");
}

/// A quarter turn of a rectangle with an edge on the axis: no zero-area face along the axis, so
/// a cylinder can be cut through the corner (it failed in every boolean attempt before).
#[test]
fn partial_revolve_on_the_axis() {
    let sq =
        Region2 { outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 7.5), Vec2::new(0.0, 7.5)]), holes: vec![] };
    let plane = Plane { y: Vec3::Z, ..Plane::XZ }; // This fixture's rectangle is above z = 0.
    let pie = revolve(&plane, &[sq], Vec2::ZERO, Vec2::Y, std::f64::consts::FRAC_PI_2).unwrap().pop().unwrap();
    assert!(pie.validity().is_empty(), "{:?}", pie.validity());
    let v = measure(&pie).unwrap().volume;
    assert!((v - PI * 400.0 / 4.0 * 7.5).abs() < 1e-3 * v, "{v}");
    assert_eq!(measure(&pie).unwrap().merged.faces, 5);
    let cyl = cylinder(Vec3::new(2.5, 0.0, 5.0), Vec3::Z, 3.75, 22.5).unwrap();
    let cut = boolean(&pie, &cyl, BoolOp::Cut).unwrap().unwrap();
    assert!(cut.validity().is_empty());
    let vc = measure(&cut).unwrap().volume;
    assert!(vc < v - 1.0 && vc > v - PI * 3.75 * 3.75 * 2.5, "{vc}");
}

/// #17528: a profile corner 0.0000119 mm from the axis, as a sketch leaves it when nothing holds
/// the corner on the axis line. It goes onto the axis, so the turn has no hair-thin cone face along
/// the axis. That face went to STEP with its apex kilometres away: slicers hung on the file and
/// SolidCraft read the body back open.
#[test]
fn revolve_puts_a_corner_next_to_the_axis_on_it() {
    let off = 1.19e-5;
    std::thread::scope(|scope| {
        let h_peg = std::thread::Builder::new()
            .stack_size(16 << 20)
            .spawn_scoped(scope, move || {
                let profile = Region2 {
                    outer: Loop2::polygon(&[
                        Vec2::new(0.0, -9.0),
                        Vec2::new(2.1, -9.0),
                        Vec2::new(4.25, -6.85),
                        Vec2::new(4.25, 6.5),
                        Vec2::new(off, 6.5),
                    ]),
                    holes: vec![],
                };
                let body = revolve(&Plane::XZ, &[profile], Vec2::ZERO, Vec2::Y, 2.0 * PI).unwrap().pop().unwrap();
                assert!(body.validity().is_empty(), "{:?}", body.validity());
                // The top and bottom discs, the cylinder and the cone: no face from the edge beside the axis.
                assert_eq!(measure(&body).unwrap().merged.faces, 4);
                let text = step_export(&[&body], "peg").unwrap();
                let back = step_import(&text).unwrap().bodies.remove(0).body;
                assert!(back.validity().is_empty(), "{:?}", back.validity());
                assert_eq!(measure(&back).unwrap().merged.faces, 4);
            })
            .unwrap();
        let h_cyl = std::thread::Builder::new()
            .stack_size(16 << 20)
            .spawn_scoped(scope, move || {
                // A corner as near on the far side of the axis doesn't count as crossing it: the rectangle
                // turns into a cylinder, two discs and its side.
                let across = Region2 {
                    outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(5.0, 0.0), Vec2::new(5.0, 5.0), Vec2::new(-off, 5.0)]),
                    holes: vec![],
                };
                let cylinder = revolve(&Plane::XZ, &[across], Vec2::ZERO, Vec2::Y, 2.0 * PI).unwrap().pop().unwrap();
                let m = measure(&cylinder).unwrap();
                assert!(rel(m.volume, PI * 25.0 * 5.0) < 5e-4);
                assert_eq!(m.merged.faces, 3);
            })
            .unwrap();
        let quarter = |r: Region2| revolve(&Plane::XY, &[r], Vec2::ZERO, Vec2::Y, PI / 2.0).unwrap().pop().unwrap().outline_bounds();
        let h_sliver = std::thread::Builder::new()
            .stack_size(16 << 20)
            .spawn_scoped(scope, move || {
                // A partial turn goes toward the sketch normal's side from where the profile is once its
                // corners are on the axis, not from the centroid it had before (here on the other side).
                let sliver =
                    Region2 { outer: Loop2::polygon(&[Vec2::new(-9e-5, 0.0), Vec2::new(1.1e-4, 1.0), Vec2::new(-9e-5, 2.0)]), holes: vec![] };
                quarter(sliver)
            })
            .unwrap();
        let on_axis = Region2 { outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(1.1e-4, 1.0), Vec2::new(0.0, 2.0)]), holes: vec![] };
        let b = quarter(on_axis);
        let a = h_sliver.join().unwrap();
        assert!(a.min.dist(b.min) < 1e-9 && a.max.dist(b.max) < 1e-9, "{a:?} vs {b:?}");
        h_peg.join().unwrap();
        h_cyl.join().unwrap();
    });
}

/// #29324: `Body::edges_may_reach` never rules out a body with an edge within reach of a pick
/// (what `nearest_edge` finds): on a box and on tilted cylinders (their rims are not in the box's
/// planes), with picks from on an edge to far off; anything not finite keeps the search.
#[test]
fn edges_may_reach_never_rules_out_an_edge_within_reach() {
    let mut seed = 29324u64;
    let mut rnd = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 11) as f64 / (1u64 << 53) as f64
    };
    let mut bodies = vec![box_solid(Vec3::new(1.0, 2.0, 3.0), Vec3::new(11.0, 5.0, 4.0)).unwrap()];
    for k in 0..6 {
        let axis = Vec3::new(rnd() - 0.5, rnd() - 0.5, 0.1 + rnd());
        bodies.push(cylinder(Vec3::new(rnd() * 50.0, rnd() * 50.0, 0.0), axis, 1.0 + f64::from(k) * 4.0, 0.5 + rnd() * 20.0).unwrap());
    }
    let (mut ruled_out, mut checked) = (0, 0);
    for body in &bodies {
        let size = body.size();
        let (tol, reach) = ((size * 1e-3).max(1e-3), size * 0.05 + 1e-3);
        let lines = body.edge_polylines(tol).unwrap();
        for _ in 0..400 {
            let line = &lines[(rnd() * lines.len() as f64) as usize];
            // Any direction, from a hundredth of the body's size to ten times it.
            let off = Vec3::new(rnd() - 0.5, rnd() - 0.5, rnd() - 0.5) * (size * 10f64.det_powf(rnd() * 3.0 - 2.0));
            let p = line[(rnd() * line.len() as f64) as usize] + off;
            let (_, d) = body.nearest_edge(p, tol).unwrap().unwrap();
            checked += 1;
            if !body.edges_may_reach(p, reach) {
                ruled_out += 1;
                assert!(d > reach, "{p:?} is {d} from an edge, within {reach}, but ruled out");
            }
        }
        assert!(body.edges_may_reach(Vec3::new(f64::NAN, 0.0, 0.0), reach));
        assert!(body.edges_may_reach(Vec3::new(f64::INFINITY, 0.0, 0.0), reach));
    }
    assert!(ruled_out > checked / 4, "{ruled_out} of {checked} ruled out");
}

/// A plate 2 thick whose one side is an eighth of the circle of radius 10 about the z axis, held as
/// a rational spline.
fn eighth_plate() -> Body {
    let c = std::f64::consts::FRAC_1_SQRT_2 * 10.0;
    let (half_sin, half_cos) = (PI / 8.0).det_sin_cos();
    let (a, b) = (Vec2::new(10.0, 0.0), Vec2::new(c, c));
    let arc = Seg2::Conic { a, apex: Vec2::new(10.0, 10.0 * half_sin / half_cos), b, w: half_cos };
    let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
    let (p, q) = (Vec2::new(12.0, c), Vec2::new(12.0, 0.0));
    let region = Region2 { outer: Loop2 { segs: vec![arc, line(b, p), line(p, q), line(q, a)] }, holes: vec![] };
    extrude(&Plane::XY, &[region], 0.0, 2.0).unwrap().pop().unwrap()
}

/// `Body::circle_edges_may_reach` never rules out a pick `circle_edge_at` takes, and rules out far
/// ones: on a cylinder, and on a plate and a ring's eighth whose arcs are held as rational splines,
/// their centre well outside the box of their control points.
#[test]
fn circle_edges_may_reach_the_centre_of_an_arc_held_as_a_spline() {
    let plate = eighth_plate();
    let profile = Loop2::polygon(&[Vec2::new(10.0, 0.0), Vec2::new(12.0, 0.0), Vec2::new(12.0, 2.0), Vec2::new(10.0, 2.0)]);
    let ring = revolve(&Plane::XY, &[Region2 { outer: profile, holes: vec![] }], Vec2::ZERO, Vec2::Y, PI / 4.0).unwrap().pop().unwrap();
    let splines = |b: &Body| b.record().edges.iter().filter(|e| matches!(e.parameters(), Curve::RationalSpline { .. })).count();
    assert_eq!([splines(&plate), splines(&ring)], [2, 4]);
    let reach = 0.1;
    let shift = |x: f64| [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [x, 0.0, 0.0, 1.0]];
    let mut rng = Lcg(42580);
    for (body, spline) in [(plate, true), (ring, true), (cylinder(Vec3::ZERO, Vec3::Z, 3.0, 5.0).unwrap(), false)] {
        assert_eq!(body.edges_may_reach(Vec3::ZERO, reach), !spline, "a spline's control points are about 7 from its centre");
        for x in [0.0, 100.0] {
            let copy = transform_matrix(&body, shift(x)).unwrap();
            let centre = Vec3::new(x, 0.0, 0.0);
            let unmoved = copy.has_pending_lazy_record();
            assert!(copy.circle_edges_may_reach(centre, reach));
            for far in [Vec3::new(x + 50.0, 0.0, 0.0), Vec3::new(x, 0.0, -30.0), Vec3::new(x - 6.0, -6.0, 0.0)] {
                assert!(!copy.circle_edges_may_reach(far, reach), "{far:?}");
            }
            assert_eq!(copy.has_pending_lazy_record(), unmoved, "asking moves no record");
            assert!(circle_edge_at(&copy, centre, reach, &[]).unwrap().is_some_and(|(_, d)| d < 1e-9));
            for _ in 0..200 {
                let mut off = || rng.range(-0.15, 0.15);
                let p = centre + Vec3::new(off(), off(), off());
                let taken = circle_edge_at(&copy, p, reach, &[]).unwrap().is_some();
                assert!(!taken || copy.circle_edges_may_reach(p, reach), "{p:?} is taken but ruled out");
            }
        }
    }
}

/// `Body::circle_edges_may_reach` holds the centre of an arc the kernel reads from more than its
/// record's spline of degree 2 over its trim: one labelled a circle on a form of degree 3, one
/// trimmed so short that its points in binary64 lie on one line, and one that short in all, on a
/// copy not moved yet whose part is near the pick.
#[test]
fn circle_edges_may_reach_the_centre_of_a_labelled_and_of_a_short_arc() {
    let with_arcs = |change: &dyn Fn(&mut brep::Edge, f64)| {
        let mut record = eighth_plate().record().clone();
        let mut arcs = 0;
        for e in &mut record.edges {
            let Curve::RationalSpline { homogeneous, .. } = e.parameters() else { continue };
            assert_eq!((homogeneous.len(), e.interval[0]), (3, 0.0));
            assert!((homogeneous[0][0] - 10.0).abs() < 1e-12, "the arc runs anticlockwise from (10, 0)");
            let z = homogeneous[0][2];
            change(e, z);
            arcs += 1;
        }
        assert_eq!(arcs, 2);
        Body::from_record(record).unwrap()
    };
    let raised = with_arcs(&|e, z| {
        let Curve::RationalSpline { homogeneous: h, .. } = e.parameters() else { panic!("an arc is on a spline") };
        let mid = |a: [f64; 4], b: [f64; 4]| std::array::from_fn(|i| (a[i] + 2.0 * b[i]) / 3.0);
        let homogeneous = vec![h[0], mid(h[0], h[1]), mid(h[2], h[1]), h[2]];
        e.nurbs = Some(Curve::RationalSpline { knots: [[0.0; 4], [e.interval[1]; 4]].concat(), homogeneous }.into());
        e.curve = Curve::Circle { frame: brep::Frame { origin: [0.0, 0.0, z], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] }, radius: 10.0 };
    });
    // These two without a label: the spline alone says what they are.
    let trimmed = with_arcs(&|e, _| {
        let Curve::RationalSpline { homogeneous, .. } = e.parameters() else { panic!("an arc is on a spline") };
        // The spline runs on a billion times past the edge's end.
        e.curve = Curve::RationalSpline { knots: [[0.0; 3], [1e9 * e.interval[1]; 3]].concat(), homogeneous: homogeneous.clone() };
        e.nurbs = None;
    });
    let short = with_arcs(&|e, z| {
        let turn: f64 = 5e-5;
        let (s, w) = (0.5 * turn).det_sin_cos();
        let (end_y, end_x) = turn.det_sin_cos();
        let homogeneous = vec![[10.0, 0.0, z, 1.0], [10.0 * w, 10.0 * s, z * w, w], [10.0 * end_x, 10.0 * end_y, z, 1.0]];
        e.curve = Curve::RationalSpline { knots: [[0.0; 3], [e.interval[1]; 3]].concat(), homogeneous };
        e.nurbs = None;
    });
    let reach = 0.05;
    let (mut ruled_out, mut far_kept) = (Vec::new(), Vec::new());
    for (name, body) in [("raised", raised), ("trimmed", trimmed), ("short", short)] {
        // Placed 14 along x, the centre is 4 from the part's arc and 2 from the part.
        for x in [0.0, 14.0] {
            let shift = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [x, 0.0, 0.0, 1.0]];
            let copy = if x > 0.0 { transform_matrix(&body, shift).unwrap() } else { body.clone() };
            assert_eq!(copy.has_pending_lazy_record(), x > 0.0);
            let centre = Vec3::new(x, 0.0, 0.0);
            assert!(!copy.edges_may_reach(centre, reach), "{name} at {x}: the edges' own box is off the centre");
            let asked = copy.circle_edges_may_reach(centre, reach);
            assert_eq!(copy.has_pending_lazy_record(), x > 0.0, "asking moves no record");
            assert!(circle_edge_at(&copy, centre, reach, &[]).unwrap().is_some(), "{name} at {x}: the kernel takes the pick");
            if !asked {
                ruled_out.push(format!("{name} at {x}"));
            }
            if copy.circle_edges_may_reach(Vec3::new(x, 0.0, -30.0), reach) {
                far_kept.push(format!("{name} at {x}"));
            }
        }
    }
    assert!(ruled_out.is_empty(), "picks the kernel takes are ruled out: {ruled_out:?}");
    assert!(far_kept.is_empty(), "far picks are not ruled out: {far_kept:?}");
}

/// #42580: `Body::edges_within` finds an edge by any point on its own curve, that edge alone away
/// from its ends, and measures it exactly. On a tilted cylinder (its rims and its seam), a cone, a
/// spring of twelve turns, and a plate whose side is the cubic y = 100 t (t - 1/2)(t - 1) over
/// x = 100 t: halfway it is back on the line between its ends, and its two ends run the same way,
/// so neither tells it from a straight edge, but at t = 1/4 it is 4.6875 off that line. The
/// plate's lower edges lie in z = 0, so a point half a millimetre under one is that far from it.
#[test]
fn edges_within_finds_every_edge_by_a_point_on_its_curve() {
    let v = |x: f64, y: f64| Vec2::new(x, y);
    let bend = Seg2::Cubic { p0: v(0.0, 0.0), p1: v(100.0 / 3.0, 50.0 / 3.0), p2: v(200.0 / 3.0, -50.0 / 3.0), p3: v(100.0, 0.0) };
    let sides = [(v(100.0, 0.0), v(100.0, 60.0)), (v(100.0, 60.0), v(0.0, 60.0)), (v(0.0, 60.0), v(0.0, 0.0))].map(|(a, b)| Seg2::Line { a, b });
    let outer = Loop2 { segs: std::iter::once(bend).chain(sides).collect() };
    let plate = extrude(&Plane::XY, &[Region2 { outer, holes: vec![] }], 0.0, 5.0).unwrap().pop().unwrap();
    let quarter = Vec3::new(25.0, 4.6875, 0.0);
    let [(side, off)] = plate.edges_within(quarter, 1e-6).unwrap()[..] else { panic!("one edge passes through {quarter:?}") };
    assert!(off < 1e-9, "{off}");
    let under = plate.edges_within(quarter - Vec3::Z * 0.5, 0.6).unwrap();
    assert!(matches!(under[..], [(e, off)] if e == side && (off - 0.5).abs() < 1e-9), "{under:?}");
    assert_eq!(plate.edges_within(quarter - Vec3::Z * 0.5, 0.4).unwrap(), []);
    let square = Region2 { outer: Loop2::polygon(&[v(18.0, -2.0), v(22.0, -2.0), v(22.0, 2.0), v(18.0, 2.0)]), holes: vec![] };
    let spring = sweep_helix(&Plane::XZ, &square, Vec3::ZERO, Vec3::Z, 8.0, 12.0).unwrap();
    let pin = cylinder(Vec3::new(3.0, -2.0, 1.0), Vec3::new(0.3, 0.4, 1.0), 6.0, 15.0).unwrap();
    let half = Region2 { outer: Loop2::polygon(&[v(0.0, 0.0), v(9.0, 0.0), v(0.0, 12.0)]), holes: vec![] };
    let cone = revolve(&Plane::XZ, &[half], Vec2::ZERO, Vec2::Y, 2.0 * PI);
    for (what, body) in [("plate", plate), ("spring", spring), ("cylinder", pin), ("cone", cone.unwrap().pop().unwrap())] {
        let mut found = 0;
        for e in 0..body.edge_count() {
            let Some(curve) = body.edge_curve(e).filter(|c| c.tangent(c.interval()[0]).is_some()) else { continue };
            let [t0, t1] = curve.interval();
            for k in 0..23 {
                let on = curve.point(t0 + (t1 - t0) * (f64::from(k) + 0.6) / 23.0).unwrap();
                let near = body.edges_within(on, 1e-6).unwrap();
                assert!(matches!(near[..], [(f, off)] if f == e && off < 1e-8), "{what}: edge {e} at {on:?}: {near:?}");
                found += 1;
            }
        }
        assert!(found >= 2 * 23, "{what}: {found} points");
        assert_eq!(body.edges_within(Vec3::new(f64::NAN, 0.0, 0.0), 1.0).unwrap(), [], "{what}");
        assert_eq!(body.edges_within(Vec3::new(1e3, 1e3, 1e3), 1.0).unwrap(), [], "{what}");
    }
}

/// Boolean identities on primitives the robustness runs found failing: cylinders tangent to box
/// faces from inside and out, crossing cylinders touching along a line (their seams used to lie
/// exactly where the other body cut them).
#[test]
fn boolean_identity_on_tangent_primitives() {
    // Independent seeds, one thread each.
    let cases: Vec<_> = std::thread::scope(|scope| {
        let workers = [1, 32, 169].map(|seed| scope.spawn(move || (seed, crate::fuzz::boolean_case(seed))));
        workers.into_iter().map(|w| w.join().unwrap()).collect()
    });
    for (seed, c) in cases {
        assert_eq!(c.outcome, "ok", "seed {seed}: {} {:?} {:?}", c.detail, c.a, c.b);
    }
}

/// Repair mesh first stops on Cancel: the stop token of the work it runs under reaches the
/// repair, which then refuses, saying it was cancelled; without the token it repairs.
/// #1989: a boolean watched by someone who cancelled (an agent's request cancelled while it
/// computes off the window thread) does not start, saying so; unwatched, or watched and not
/// cancelled, it runs as before.
#[test]
fn a_cancelled_watch_stops_the_boolean() {
    struct Cancelled(bool);
    impl crate::watch::Watch for Cancelled {
        fn cancelled(&self) -> bool {
            self.0
        }
        fn progress(&self, _: &'static str, _: usize, _: usize) {}
    }
    let a = cylinder(Vec3::new(0.0, 0.0, -10.0), Vec3::Z, 3.0, 20.0).unwrap();
    let b = cylinder(Vec3::new(-10.0, 0.0, 0.0), Vec3::X, 2.0, 20.0).unwrap();
    let e = crate::watch::watching(std::sync::Arc::new(Cancelled(true)), || boolean(&a, &b, BoolOp::Intersect)).unwrap_err();
    assert!(e.to_string().contains("cancelled"), "{e}");
    let r = crate::watch::watching(std::sync::Arc::new(Cancelled(false)), || boolean(&a, &b, BoolOp::Intersect));
    assert!(r.is_ok_and(|r| r.is_some()));
    assert!(boolean(&a, &b, BoolOp::Intersect).unwrap().is_some());
}

/// A body in two pieces: booleans go a piece at a time.
#[test]
fn boolean_of_a_body_in_pieces() {
    let a = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let b = box_solid(Vec3::new(20.0, 0.0, 0.0), Vec3::new(30.0, 10.0, 10.0)).unwrap();
    let two = boolean(&a, &b, BoolOp::Union).unwrap().unwrap();
    assert_eq!(two.shell_count(), 2);
    let tool = cylinder(Vec3::new(-5.0, 5.0, 5.0), Vec3::X, 2.0, 40.0).unwrap();
    let cut = boolean(&two, &tool, BoolOp::Cut).unwrap().unwrap();
    assert_eq!(cut.shell_count(), 2);
    assert!(cut.validity().is_empty(), "{:?}", cut.validity());
    let v = measure(&cut).unwrap().volume;
    assert!((v - (2000.0 - 2.0 * PI * 4.0 * 10.0)).abs() < 1.0, "{v}");
}

/// Measuring a body of 5000 faces (a modelled thread is like that) counts right (it took 13 s,
/// a per-face recomputation of the body's size; now under a second).
#[test]
fn measure_of_a_body_with_many_faces() {
    let n = 5000;
    let pts: Vec<Vec2> = (0..n)
        .map(|i| {
            let a = std::f64::consts::TAU * i as f64 / n as f64;
            Vec2::new(20.0 * a.det_cos(), 20.0 * a.det_sin())
        })
        .collect();
    let b = extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&pts), holes: vec![] }], 0.0, 10.0).unwrap().pop().unwrap();
    let m = measure(&b).unwrap();
    assert_eq!((m.merged.faces, m.merged.edges, m.merged.vertices), (n + 2, 3 * n, 2 * n), "{:?}", m.merged);
}

/// The time it takes (run alone, the suite's other tests share the machine):
/// `cargo test --release -p solidcraft-kernel perf_measure_5000_faces -- --ignored`.
#[test]
#[ignore]
fn perf_measure_5000_faces() {
    let pts: Vec<Vec2> = (0..5000)
        .map(|i| {
            let a = std::f64::consts::TAU * i as f64 / 5000.0;
            Vec2::new(20.0 * a.det_cos(), 20.0 * a.det_sin())
        })
        .collect();
    let b = extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&pts), holes: vec![] }], 0.0, 10.0).unwrap().pop().unwrap();
    let t = std::time::Instant::now();
    measure(&b).unwrap();
    assert!(t.elapsed().as_secs_f64() < 1.5, "{:?}", t.elapsed());
}

/// A body wholly on the kept side of a plane is kept without a boolean, with the history the intersection with the
/// half-space box reports: over the body and the box, each face and edge the body's own, so the names of a body a
/// later step keeps whole come from that body, not from the step that built it.
#[test]
fn a_half_space_keeping_all_of_a_body_reports_its_faces_as_the_bodys_own() {
    use crate::history::BodyHistory;
    let block = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap();
    // A step of its own first, so its history is not already an identity over one operand.
    let notch = box_solid(Vec3::new(4.0, -1.0, 25.0), Vec3::new(6.0, 21.0, 31.0)).unwrap();
    let body = boolean(&block, &notch, BoolOp::Cut).unwrap().unwrap();
    let below = Plane::from_normal(Vec3::new(0.0, 0.0, -5.0), Vec3::Z).unwrap();
    let (kept, tool) = half_space(&body, &below, true).unwrap();
    let kept = kept.unwrap();
    let history = kept.history().unwrap();
    assert_eq!(history.operands, 2);
    assert_eq!(history.faces.len(), body.face_count());
    for (k, face) in history.faces.iter().enumerate() {
        assert_eq!(face.origins, vec![crate::history::FaceOrigin::Face { operand: 0, face: k }]);
    }
    history.check(&kept, &[&body, &tool]).unwrap();
    assert!(half_space(&body, &below, false).unwrap().0.is_none());
}

#[test]
fn half_space_part_matches_half_space_body_and_history_bit_for_bit() {
    let block = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap();
    let notch = box_solid(Vec3::new(4.0, -1.0, 25.0), Vec3::new(6.0, 21.0, 31.0)).unwrap();
    let body = boolean(&block, &notch, BoolOp::Cut).unwrap().unwrap();

    let below = Plane::from_normal(Vec3::new(0.0, 0.0, -5.0), Vec3::Z).unwrap();
    let mid = Plane::from_normal(Vec3::new(0.0, 0.0, 15.0), Vec3::Z).unwrap();

    for (label, plane, positive) in [("kept", &below, true), ("away", &below, false), ("cut", &mid, true)] {
        let fast = half_space_part(&body, plane, positive).unwrap();
        let (full, _) = half_space(&body, plane, positive).unwrap();
        match (fast, full) {
            (None, None) => {}
            (Some(a), Some(b)) => {
                assert_eq!(a.face_count(), b.face_count(), "{label}: face count");
                assert_eq!(a.edge_count(), b.edge_count(), "{label}: edge count");
                assert_eq!(a.face_sources(), b.face_sources(), "{label}: face_sources");
                assert_eq!(a.history(), b.history(), "{label}: history bit-equality");
                let ar = serde_json::to_vec(&brep_record(&a).unwrap()).unwrap();
                let br = serde_json::to_vec(&brep_record(&b).unwrap()).unwrap();
                assert_eq!(ar, br, "{label}: brep record bytes");
                if label == "kept" {
                    assert!(a.same(&b), "{label}: shared body identity");
                }
            }
            (a, b) => panic!("{label}: presence mismatch: {} vs {}", a.is_some(), b.is_some()),
        }
    }
}

#[test]
fn half_space_part_skips_half_box_sweep_when_wholly_on_one_side() {
    let block = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap();
    let below = Plane::from_normal(Vec3::new(0.0, 0.0, -5.0), Vec3::Z).unwrap();
    let mid = Plane::from_normal(Vec3::new(0.0, 0.0, 15.0), Vec3::Z).unwrap();

    let (kept, kept_builds) = crate::ops::half_box_builds_during(|| half_space_part(&block, &below, true).unwrap());
    assert!(kept.is_some());
    assert_eq!(kept_builds, 0, "wholly kept body must skip half_box extrusion");

    let (away, away_builds) = crate::ops::half_box_builds_during(|| half_space_part(&block, &below, false).unwrap());
    assert!(away.is_none());
    assert_eq!(away_builds, 0, "wholly discarded body must skip half_box extrusion");

    let (cut, cut_builds) = crate::ops::half_box_builds_during(|| half_space_part(&block, &mid, true).unwrap());
    assert!(cut.is_some());
    assert_eq!(cut_builds, 1, "crossing cut still builds half_box once");
}

/// The volumes of both halves of `body` at `plane`, 0 for none: [`half_space`] and [`half_space_part`] must agree,
/// and every half pass the full check.
fn half_volumes(body: &Body, plane: &Plane) -> [f64; 2] {
    [true, false].map(|positive| {
        let volume = |half: Option<Body>| {
            half.map_or(0.0, |half| {
                assert_eq!(half.validity(), Vec::<String>::new());
                half.volume_at(0.0).unwrap()
            })
        };
        let full = volume(half_space(body, plane, positive).unwrap().0);
        assert_eq!(volume(half_space_part(body, plane, positive).unwrap()), full);
        full
    })
}

/// A plane 2e-5 inside a face of a 60 x 40 x 25 m block, twice the distance at which two faces touch, cuts a slab
/// off: a billionth of the block's size, 7.6e-5, is no measure of what the kernel can hold. The slab is the face's
/// area times 2e-5, near the origin and 200 m from it, at both ends of an axis and with the plane facing either way.
/// A plane as far outside the face, or nearer it than the kernel tells apart, leaves the block whole.
#[test]
fn a_plane_a_hair_inside_a_large_block_cuts_a_slab_off() {
    let d = Vec3::new(6e4, 4e4, 2.5e4);
    let whole = 6e13;
    let ats = [Vec3::ZERO, Vec3::new(1e5, -2e5, 5e4)];
    let blocks: Vec<Body> = ats.iter().map(|&at| box_solid(at, at + d).unwrap()).collect();
    let mut jobs = Vec::new();
    for (at_idx, &at) in ats.iter().enumerate() {
        for (axis, area) in [(Vec3::X, 1e9_f64), (Vec3::Z, 2.4e9_f64)] {
            let ends = [at, at + axis * axis.dot(d)];
            for (end, inward) in [(ends[0], axis), (ends[1], -axis)] {
                for facing in [1.0_f64, -1.0_f64] {
                    for (depth, is_slab) in [(2e-5, true), (7.6e-5, true), (0.0, false), (5e-6, false), (-2e-5, false)] {
                        jobs.push((at_idx, at, axis, area, end, inward, facing, depth, is_slab));
                    }
                }
            }
        }
    }
    let workers = std::thread::available_parallelism().map_or(2, usize::from).min(jobs.len()).clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                let blocks = &blocks;
                let jobs = &jobs;
                let next = &next;
                std::thread::Builder::new()
                    .stack_size(16 << 20)
                    .spawn_scoped(scope, move || {
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            if idx >= jobs.len() {
                                break;
                            }
                            let (at_idx, at, axis, area, end, inward, facing, depth, is_slab) = jobs[idx];
                            let block = &blocks[at_idx];
                            let plane = Plane::from_normal(end + inward * depth, inward * facing).unwrap();
                            let [towards, away] = half_volumes(block, &plane);
                            if at == Vec3::ZERO {
                                // the box sized from the body cuts the same slab
                                let sized = half_space_body_sized(block, &plane, true).unwrap().0.map_or(0.0, |half| half.volume_at(0.0).unwrap());
                                assert!((sized - towards).abs() <= 1e-5 * towards, "{axis:?} {facing} {depth}: {sized}");
                            }
                            // the slab lies on the side the plane faces when it faces out of the block
                            let [slab, rest] = if facing < 0.0 { [towards, away] } else { [away, towards] };
                            if is_slab {
                                assert!((slab / (area * depth) - 1.0).abs() < 1e-5, "{axis:?} {facing} {depth}: {slab}");
                                assert!((rest + slab - whole).abs() < 1e-9 * whole, "{axis:?} {facing} {depth}: {rest}");
                            } else {
                                assert_eq!([slab, rest], [0.0, whole], "{axis:?} {facing} {depth}");
                            }
                        }
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// A split of a 60 m block 2e-5 inside its top, stopped at the kernel's checks: at a spread of them, and at every one
/// of the last hundred, where the second half is checked and its volume measured. The slab is never given as nothing
/// because the work was stopped.
#[test]
fn a_thin_slab_split_stopped_anywhere_says_so() {
    let d = Vec3::new(6e4, 4e4, 2.5e4);
    let plane = Plane::from_normal(Vec3::new(0.0, 0.0, d.z - 2e-5), Vec3::Z).unwrap();
    let block = box_solid(Vec3::ZERO, d).unwrap();
    let _ = block.smlib();
    let split = |polls: u64| {
        let (half, spent) = crate::within_polls(polls, || half_space_part(&block, &plane, true));
        match half {
            Ok(half) => {
                let volume = half.unwrap_or_else(|| panic!("check {polls}: the split left nothing")).volume_at(0.0).unwrap();
                assert!((volume / 48000.0 - 1.0).abs() < 1e-5, "check {polls}: {volume}");
            }
            Err(e) => assert!(spent, "check {polls}: {e}"),
        }
        spent
    };
    // the first number of checks the split is done within
    let (mut stopped, mut done) = (0, 1);
    while split(done) {
        (stopped, done) = (done, 2 * done);
    }
    while done - stopped > 1 {
        let middle = stopped + (done - stopped) / 2;
        if split(middle) { stopped = middle } else { done = middle }
    }
    assert!(done > 100, "{done}");
    let poll_list: Vec<u64> = (1..done).step_by((done / 20).max(1) as usize).chain(done - 100..done).collect();
    let workers = std::thread::available_parallelism().map_or(2, usize::from).min(poll_list.len()).clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                let poll_list = &poll_list;
                let next = &next;
                let split = &split;
                std::thread::Builder::new()
                    .stack_size(16 << 20)
                    .spawn_scoped(scope, move || {
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            if idx >= poll_list.len() {
                                break;
                            }
                            let polls = poll_list[idx];
                            assert!(split(polls), "done within {polls} checks, and not within {stopped}");
                        }
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// A plane that leans by a billionth of a radian, as a computed one can, runs out through the top of a 60 m block: it
/// leaves a wedge that thins out to nothing, which no boolean can hold. The block stays whole, as with a plane that
/// touches it, and is not refused.
#[test]
fn a_plane_leaning_by_rounding_leaves_a_large_block_whole() {
    let d = Vec3::new(6e4, 4e4, 2.5e4);
    let block = box_solid(Vec3::ZERO, d).unwrap();
    for lean in [1e-9, -1e-9] {
        // through the middle of the top, 3e-5 past it at one end and 3e-5 short of it at the other
        let plane = Plane::from_normal(Vec3::new(3e4, 2e4, d.z), Vec3::new(lean, 0.0, 1.0)).unwrap();
        assert_eq!(half_volumes(&block, &plane), [0.0, 6e13], "{lean}");
    }
}

#[test]
fn half_space_part_refuses_non_finite_plane_like_half_space() {
    let body = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let nan_origin = Plane { origin: Vec3::new(f64::NAN, 0.0, -5.0), ..Plane::XY };
    let stretched = Plane { origin: Vec3::new(0.0, 0.0, -5.0), x: Vec3::new(2.0, 0.0, 0.0), y: Vec3::Y };
    for bad in [&nan_origin, &stretched] {
        for positive in [true, false] {
            let expected = half_space(&body, bad, positive).unwrap_err().to_string();
            let got = half_space_part(&body, bad, positive).unwrap_err().to_string();
            assert_eq!(got, expected);
        }
    }
}

#[test]
fn half_space_part_refuses_out_of_range_distance_like_half_space() {
    let body = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let far = Plane::from_normal(Vec3::new(crate::build::BUILD_PARAMETER_LIMIT, 0.0, -5.0), Vec3::Z).unwrap();
    for positive in [true, false] {
        let expected = half_space(&body, &far, positive).unwrap_err().to_string();
        let got = half_space_part(&body, &far, positive).unwrap_err().to_string();
        assert_eq!(got, expected);
    }
}

#[test]
fn half_space_part_refuses_mesh_body_like_half_space() {
    let mesh = mesh_body(&[Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), Vec3::new(0.0, 10.0, 0.0)], &[[0, 1, 2]]).unwrap();
    let below = Plane::from_normal(Vec3::new(0.0, 0.0, -5.0), Vec3::Z).unwrap();
    for positive in [true, false] {
        let expected = half_space(&mesh, &below, positive).unwrap_err().to_string();
        let got = half_space_part(&mesh, &below, positive).unwrap_err().to_string();
        assert_eq!(got, expected);
    }
}

#[test]
fn orientation_mesh_reuses_missing_face_check_at_matching_tolerance() {
    for scale in [0.001, 1.0, 1000.0] {
        let body = box_solid(Vec3::ZERO, Vec3::new(10., 20., 30.) * scale).unwrap();
        let tol = (body.size() * 0.01).max(1e-3);
        let mesh = body.mesh(&crate::MeshTolerance::chord(tol)).unwrap();
        let mut present = vec![false; body.face_count()];
        for face in mesh.tri_face {
            present[face as usize] = true;
        }
        assert_eq!(body.unmeshed_faces(), present.iter().filter(|p| !**p).count());
    }
}

#[test]
fn loft_joined_onto_a_box_top_is_one_shell() {
    // #396: a loft from a Ø12 circle on the box top (z = 20) to a hexagon at z = 35. The union
    // returned both shells side by side, touching on the disc, which an STL shows as two parts.
    let bx = box_solid(Vec3::new(-20.0, -15.0, 0.0), Vec3::new(20.0, 15.0, 20.0)).unwrap();
    let hex: Vec<Vec2> = (0..6).map(|k| Vec2::new(4.0 * (PI / 3.0 * k as f64).det_cos(), 4.0 * (PI / 3.0 * k as f64).det_sin())).collect();
    let loft_at = |x: f64| {
        let hex: Vec<Vec2> = hex.iter().map(|p| *p + Vec2::new(x, 0.0)).collect();
        loft(&[(Plane::XY.offset(20.0), Loop2::circle(Vec2::new(x, 0.0), 6.0)), (Plane::XY.offset(35.0), Loop2::polygon(&hex))]).unwrap()
    };
    let l = loft_at(0.0);
    let u = boolean(&bx, &l, BoolOp::Union).unwrap().unwrap();
    assert_eq!((u.shell_count(), u.face_count()), (1, 6 + 8 - 1), "the loft's bottom disc goes");
    assert!(u.validity().is_empty(), "{:?}", u.validity());
    let (v, vl) = (measure(&u).unwrap().volume, measure(&l).unwrap().volume);
    assert!(rel(v, 24000.0 + vl) < 1e-5, "{v} vs {}", 24000.0 + vl);
    // Either order of the operands.
    let w = boolean(&l, &bx, BoolOp::Union).unwrap().unwrap();
    assert_eq!(w.shell_count(), 1);
    assert!(rel(measure(&w).unwrap().volume, 24000.0 + vl) < 1e-5);
    // Overhanging the box edge (x = 20) the disc is not inside the top face: whatever the join
    // does, it never returns touching shells as one body.
    if let Ok(Some(r)) = boolean(&bx, &loft_at(17.0), BoolOp::Union) {
        assert!(r.shell_count() == 1 || r.lumps().is_ok(), "{} touching shells", r.shell_count());
    }
}

/// A disc whose circular edge is rounded smaller than the wall (#319): moved in by the
/// thickness the round collapses to a sharp edge, where the floor meets the side along a
/// circle (two arcs with the same ends), not a straight line.
#[test]
fn shell_of_a_disc_rounded_smaller_than_the_wall() {
    use std::f64::consts::PI;
    let (rd, h, r) = (15.0, 5.0, 1.5);
    let disc = cylinder(Vec3::new(0.0, 0.0, -h), Vec3::Z, rd, h).unwrap();
    // The round takes a corner of area r²(1 − π/4) whose centroid is r(10 − 3π)/(3(4 − π))
    // in from the rim, swept round the axis (Pappus).
    let corner = r * r * (1.0 - PI / 4.0) * 2.0 * PI * (rd - r * (10.0 - 3.0 * PI) / (3.0 * (4.0 - PI)));
    let (top, bottom) = ([Vec3::ZERO], [Vec3::new(0.0, 0.0, -h)]);
    let v0 = PI * rd * rd * h - corner;
    // Build each distinct rounded disc once (previously `-h` was filleted twice) in parallel.
    let (rounded_bot, rounded_top) = std::thread::scope(|scope| {
        let disc = &disc;
        let h_bot = std::thread::Builder::new()
            .stack_size(16 << 20)
            .spawn_scoped(scope, move || fillet(disc, &[Vec3::new(0.0, rd, -h), Vec3::new(0.0, -rd, -h)], r).unwrap())
            .unwrap();
        let rounded_top = fillet(disc, &[Vec3::new(0.0, rd, 0.0), Vec3::new(0.0, -rd, 0.0)], r).unwrap();
        (h_bot.join().unwrap(), rounded_top)
    });
    let jobs = [
        (-h, &rounded_bot, &top, 1.6_f64),
        (-h, &rounded_bot, &top, 2.0_f64),
        (-h, &rounded_bot, &bottom, 1.6_f64),
        (-h, &rounded_bot, &bottom, 2.0_f64),
        (0.0, &rounded_top, &bottom, 1.6_f64),
        (0.0, &rounded_top, &bottom, 2.0_f64),
    ];
    let workers = std::thread::available_parallelism().map_or(2, usize::from).min(jobs.len()).clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                let jobs = &jobs;
                let next = &next;
                std::thread::Builder::new()
                    .stack_size(16 << 20)
                    .spawn_scoped(scope, move || {
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            if idx >= jobs.len() {
                                break;
                            }
                            let (edge_z, rounded, open, t) = jobs[idx];
                            let s = shell(rounded, open, t).unwrap_or_else(|e| panic!("round at z {edge_z}, t {t}: {e}"));
                            assert!(s.validity().is_empty(), "round at z {edge_z}, t {t}: {:?}", s.validity());
                            // The cavity: a plain cylinder the thickness in from the side and the closed end.
                            let want = v0 - PI * (rd - t).det_powi(2) * (h - t);
                            let v = measure(&s).unwrap().volume;
                            assert!(rel(v, want) < 1e-3, "round at z {edge_z}, t {t}: {v} vs {want}");
                        }
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// The cache-budget estimate counts faces and edge uses on the record, 2048 bytes a face and
/// 512 + 96 an edge use, and adds what the record holds on the heap and the record itself
/// (#19629).
#[test]
fn retained_bytes_matches_the_iterator_counts() {
    let block = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
    let hole = cylinder(Vec3::new(20.0, 15.0, -5.0), Vec3::Z, 5.0, 30.0).unwrap();
    let drilled = boolean(&block, &hole, BoolOp::Cut).unwrap().unwrap();
    for body in [&block, &hole, &drilled] {
        let r = body.record();
        let uses: usize = r.edges.iter().map(|e| e.uses.len()).sum();
        let walked = r.faces.len() * 2048 + uses * (512 + 96);
        assert_eq!(body.retained_bytes(), walked + r.heap_bytes() + std::mem::size_of::<solidcore_record::brep::Brep>());
    }
}

/// A body with a spline wall is charged its spline (#19629): the loft over the arch has a
/// B-spline wall, and its charge is the topology's plus exactly what its record holds.
#[test]
fn retained_bytes_charges_a_spline_wall_by_its_record() {
    let secs = [(Plane::XY, arch_section(1.0, &[])), (Plane::XY.offset(30.0), arch_section(0.6, &[]))];
    let joins: Vec<bool> = secs.iter().flat_map(|(_, l)| (0..l.segs.len()).map(|i| i > 0 && i + 1 < l.segs.len())).collect();
    let loft = crate::loft_with_rails_joined(&secs, &joins, &[], crate::RailFit::Scale).unwrap();
    let r = loft.record();
    assert!(r.faces.iter().any(|f| matches!(
        f.nurbs.as_deref().unwrap_or(&f.surface),
        solidcore_record::brep::Surface::Spline { .. } | solidcore_record::brep::Surface::RationalSpline { .. }
    )));
    let uses: usize = r.edges.iter().map(|e| e.uses.len()).sum();
    let topology = r.faces.len() * 2048 + uses * (512 + 96);
    assert_eq!(loft.retained_bytes(), topology + r.heap_bytes() + std::mem::size_of::<solidcore_record::brep::Brep>());
}

/// Distances measured in one pass ([`Body::nearest_distances`]) are each point's distance to
/// its nearest face, as measured alone: above, in the bore, off an end and inside the block.
#[test]
fn nearest_distances_in_one_pass_are_each_points_nearest_face() {
    let block = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
    let hole = cylinder(Vec3::new(20.0, 15.0, -5.0), Vec3::Z, 5.0, 30.0).unwrap();
    let drilled = boolean(&block, &hole, BoolOp::Cut).unwrap().unwrap();
    let points = [Vec3::new(20.0, 5.0, 13.0), Vec3::new(20.0, 15.0, 5.0), Vec3::new(-7.0, 15.0, 5.0), Vec3::new(10.0, 10.0, 5.0)];
    let batch = drilled.nearest_distances(&points);
    for (p, d) in points.iter().zip(&batch) {
        let one = drilled.nearest_face(*p).unwrap().0;
        assert!((d - one).abs() < 1e-9, "{p:?}: {d} in one pass, {one} alone");
    }
    // 3 above the top, 5 from the bore on its axis, 7 off the end
    assert!((batch[0] - 3.0).abs() < 1e-9 && (batch[1] - 5.0).abs() < 1e-9 && (batch[2] - 7.0).abs() < 1e-9, "{batch:?}");
}

/// Many points at once ([`Body::surface_distances`]), more than one part of them: a block's
/// 40 × 30 top moved 3 up lies 3 from it, moved 5000 up 5000, in the points' own order. A mesh
/// body and a slack that is no length are refused, and a stop is a stop.
#[test]
fn surface_distances_of_many_points_keep_their_order() {
    let block = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
    let up = |i: usize| if i.is_multiple_of(3) { 5000.0 } else { 3.0 };
    let points: Vec<Vec3> = (0..10_000).map(|i| Vec3::new((i % 40) as f64 + 0.5, (i / 40 % 30) as f64 + 0.5, 10.0 + up(i))).collect();
    let got = block.surface_distances(&points, 1e-6).unwrap();
    assert_eq!(got.len(), points.len());
    for (i, d) in got.iter().enumerate() {
        let (d, material) = d.unwrap();
        assert!((d - up(i)).abs() < 1e-5 && material == Some(false), "{i}: {d} ({material:?}), not {}", up(i));
    }
    assert!(block.surface_distances(&points, -1.0).is_err());
    assert!(block.surface_distances(&[], 0.0).unwrap().is_empty());
    for slack in [-1.0, f64::NAN, f64::INFINITY] {
        let refused = block.surface_distances(&[], slack);
        assert!(matches!(refused, Err(KernelError::Invalid(_))), "{slack}: {refused:?}");
    }
    let mesh = crate::mesh_body(&[Vec3::ZERO, Vec3::X, Vec3::Y], &[[0, 1, 2]]).unwrap();
    assert!(mesh.surface_distances(&points, 0.0).is_err());
    let stop = Stop::new();
    stop.stop();
    let stopped = stop.within(|| block.surface_distances(&points, 0.0));
    assert!(matches!(stopped, Err(KernelError::Stopped(_))), "{stopped:?}");
}

/// Which side many points lie on ([`Body::material_at_points`]), more than one part of them: every
/// third 5 inside a 40 × 30 × 10 block, the others 3 above it, each clear of faces by its own
/// distance; the same with none given. A mesh body and a clear distance too few are refused.
#[test]
fn material_at_points_of_many_points_keeps_their_order() {
    let block = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
    let within = |i: usize| i.is_multiple_of(3);
    let points: Vec<Vec3> =
        (0..10_000).map(|i| Vec3::new((i % 30) as f64 + 5.5, (i / 30 % 20) as f64 + 5.5, if within(i) { 5.0 } else { 13.0 })).collect();
    let clear: Vec<f64> = (0..points.len()).map(|i| if within(i) { 5.0 } else { 3.0 }).collect();
    let want: Vec<Option<bool>> = (0..points.len()).map(|i| Some(within(i))).collect();
    assert_eq!(block.material_at_points(&points, &clear).unwrap(), want);
    assert_eq!(block.material_at_points(&points[..5000], &vec![0.0; 5000]).unwrap(), want[..5000]);
    assert!(block.material_at_points(&points, &clear[1..]).is_err());
    let mesh = crate::mesh_body(&[Vec3::ZERO, Vec3::X, Vec3::Y], &[[0, 1, 2]]).unwrap();
    assert!(mesh.material_at_points(&points, &clear).is_err());
}

/// #24180 W6: asked at a growing reach, the nearest face and its distance are those of one ask
/// at the full reach (every face measured): near the drilled block, a few reaches out, far off
/// and inside it.
#[test]
fn nearest_face_at_a_growing_reach_is_the_nearest_of_every_face() {
    let block = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
    let hole = cylinder(Vec3::new(20.0, 15.0, -5.0), Vec3::Z, 5.0, 30.0).unwrap();
    let drilled = boolean(&block, &hole, BoolOp::Cut).unwrap().unwrap();
    let full = drilled.size().max(1.0) * 100.0;
    for p in [Vec3::new(20.0, 15.0, 10.5), Vec3::new(20.0, -25.0, 5.0), Vec3::new(500.0, 15.0, 5.0), Vec3::new(20.0, 15.0, 5.0)] {
        let all = drilled.faces_within(p, full).unwrap().into_iter().min_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
        let (d, f) = drilled.nearest_face(p).unwrap();
        assert!(f == all.0 && (d - all.1).abs() < 1e-9, "{p:?}: face {f} at {d}, every face measured: face {} at {}", all.0, all.1);
        assert!((drilled.nearest_distances(&[p])[0] - all.1).abs() < 1e-9, "{p:?}: in one pass");
    }
}

/// #39268: the faces within reach of many points at once: on one face, on an edge, on a corner,
/// in the bore's opening (within the top's box, on no face), off the body, and at a longer reach.
#[test]
fn faces_within_reach_of_many_points_are_those_of_each_point() {
    let block = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
    let hole = cylinder(Vec3::new(20.0, 15.0, -5.0), Vec3::Z, 5.0, 30.0).unwrap();
    let drilled = boolean(&block, &hole, BoolOp::Cut).unwrap().unwrap();
    let points = [[5.0, 5.0, 10.0], [40.0, 5.0, 10.0], [0.0, 0.0, 0.0], [20.0, 15.0, 10.0], [25.0, 15.0, 5.0], [90.0, 5.0, 10.0]].map(Vec3::from);
    let every: Vec<usize> = (0..drilled.face_count()).collect();
    let counts = |reach: f64| -> Vec<usize> {
        let each = drilled.faces_within_each(&points, &every, reach).unwrap();
        for (p, faces) in points.iter().zip(&each) {
            let alone: Vec<usize> = drilled.faces_within(*p, reach).unwrap().into_iter().map(|(face, _)| face).collect();
            assert_eq!(*faces, alone, "{p:?} within {reach}");
        }
        each.iter().map(Vec::len).collect()
    };
    assert_eq!(counts(1e-4), [1, 2, 3, 0, 1, 0]);
    // The middle of the opening is 5 from the top and from the bore.
    assert_eq!(counts(5.5), [3, 3, 3, 2, 3, 0]);
    // Only the faces asked for, and a point inside each of them is on it alone.
    let some = [6, 0, 3];
    let inside: Vec<Vec3> = drilled.points_inside_faces(&some).unwrap().into_iter().map(|at| at.unwrap().0).collect();
    assert_eq!(drilled.faces_within_each(&inside, &every, 1e-4).unwrap(), some.map(|face| vec![face]));
    assert_eq!(drilled.faces_within_each(&inside, &some[..1], 1e-4).unwrap(), [vec![6], vec![], vec![]]);
}

/// #19629: a body lets go of its kernel forms, which are several times its record once it was
/// measured, and the record gives each again on its next use with the same answers. Clones
/// share the forms, so letting go through one lets go for all. A 40 x 30 x 10 block less a
/// Ø 10 hole through it: 12 000 − 250 π mm³, and the point 3 above the middle of its top's
/// front half is 3 from the top, its nearest face.
#[test]
fn released_kernel_forms_are_made_again_from_the_record() {
    let block = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
    let hole = cylinder(Vec3::new(20.0, 15.0, -5.0), Vec3::Z, 5.0, 30.0).unwrap();
    let drilled = boolean(&block, &hole, BoolOp::Cut).unwrap().unwrap();
    assert!(!drilled.holds_kernel_form(), "the record alone until a use asks for a form");
    // The SMLib form.
    let before = drilled.smlib().unwrap().volume(1e-8).unwrap();
    assert!(drilled.holds_kernel_form());
    drilled.clone().release_kernel_form();
    assert!(!drilled.holds_kernel_form(), "clones share the form");
    let after = drilled.smlib().unwrap().volume(1e-8).unwrap();
    assert!(drilled.holds_kernel_form(), "made again by the next use");
    assert_eq!(before.to_bits(), after.to_bits(), "the record gives the same body");
    let exact = 12_000.0 - 250.0 * std::f64::consts::PI;
    assert!((after - exact).abs() < 1e-6 * exact, "{after} against {exact}");
    // The solidcore-ops form.
    drilled.release_kernel_form();
    let above = Vec3::new(20.0, 5.0, 13.0);
    let near = drilled.nearest_face(above).unwrap();
    assert!(drilled.holds_kernel_form());
    drilled.clone().release_kernel_form();
    assert!(!drilled.holds_kernel_form());
    let again = drilled.nearest_face(above).unwrap();
    assert!(drilled.holds_kernel_form(), "made again by the next use");
    assert_eq!((near.0.to_bits(), near.1), (again.0.to_bits(), again.1), "the record gives the same body");
    assert!((again.0 - 3.0).abs() < 1e-9, "{again:?}");
    // A measurement on forms made again is the measurement on forms in use, to the bit.
    let warm = format!("{:?}", crate::measure(&drilled).unwrap());
    drilled.release_kernel_form();
    assert_eq!(format!("{:?}", crate::measure(&drilled).unwrap()), warm);
    // So is an operation: a slot cut into the block with its forms in use, and let go.
    let slot = box_solid(Vec3::new(5.0, 10.0, 5.0), Vec3::new(10.0, 20.0, 15.0)).unwrap();
    let on_warm = boolean(&drilled, &slot, BoolOp::Cut).unwrap().unwrap();
    drilled.release_kernel_form();
    slot.release_kernel_form();
    let on_cold = boolean(&drilled, &slot, BoolOp::Cut).unwrap().unwrap();
    assert_eq!(format!("{:?}", on_cold.record()), format!("{:?}", on_warm.record()));
    // The forms are let go without the body in hand too, until the body itself is gone.
    let forms = drilled.kernel_forms();
    drilled.smlib().unwrap();
    assert!(forms.held() && !forms.gone());
    forms.release();
    assert!(!drilled.holds_kernel_form() && !forms.held());
    drop(drilled);
    assert!(forms.gone());
    forms.release();
}

/// #38997: a boolean is looked at for another try on the found cylinders only where a body was read
/// on a written cylinder off the found one, as 100 m out. A look is a full check and makes the
/// result's form, so an ordinary cut near the origin is to have none, with its bodies' forms kept
/// or not. The cut takes 5 x 10 x 5 out of a drilled block, clear of the hole.
#[test]
fn only_a_boolean_on_a_far_written_cylinder_is_looked_at_for_another_try() {
    use crate::smlib_boolean::{boolean_as_read, cylinders_found};
    for (at, looks) in [(Vec3::ZERO, 0), (Vec3::new(100_009.999_98, -200_000.0, 50_000.0), 1)] {
        let block = box_solid(at, at + Vec3::new(40.0, 30.0, 10.0)).unwrap();
        let hole = cylinder(at + Vec3::new(20.0, 15.0, -5.0), Vec3::Z, 5.0, 30.0).unwrap();
        let drilled = boolean(&block, &hole, BoolOp::Cut).unwrap().unwrap();
        let slot = box_solid(at + Vec3::new(5.0, 10.0, 5.0), at + Vec3::new(10.0, 20.0, 15.0)).unwrap();
        for kept in [false, true] {
            drilled.release_kernel_form();
            if kept {
                drilled.smlib().unwrap();
            }
            let asked = std::cell::Cell::new(0);
            let made = cylinders_found(
                &[&drilled, &slot],
                || boolean_as_read(&drilled, &slot, BoolOp::Cut, None),
                |r| {
                    asked.set(asked.get() + 1);
                    r.is_ok()
                },
            );
            assert_eq!(asked.get(), looks, "at {at:?}, form kept: {kept}");
            assert_eq!(drilled.holds_kernel_form(), kept, "at {at:?}: the question makes no form");
            let (volume, exact) = (made.unwrap().unwrap().measured_volume().unwrap(), 12_000.0 - 250.0 * std::f64::consts::PI - 250.0);
            assert!((volume - exact).abs() < 1e-6 * exact, "at {at:?}: {volume} against {exact}");
        }
    }
}

/// #38997: a first try made before the search for another on the found cylinders still starts it where
/// that try read a body on a written cylinder, though the search reads none itself and no form is kept.
#[test]
fn a_try_made_before_says_that_it_read_a_written_cylinder() {
    use crate::smlib_boolean::{boolean_as_read, cylinders_found, tried_before};
    for (at, looks) in [(Vec3::ZERO, 0), (Vec3::new(100_009.999_98, -200_000.0, 50_000.0), 1)] {
        let block = box_solid(at, at + Vec3::new(40.0, 30.0, 10.0)).unwrap();
        let hole = cylinder(at + Vec3::new(20.0, 15.0, -5.0), Vec3::Z, 5.0, 30.0).unwrap();
        let drilled = boolean(&block, &hole, BoolOp::Cut).unwrap().unwrap();
        let slot = box_solid(at + Vec3::new(5.0, 10.0, 5.0), at + Vec3::new(10.0, 20.0, 15.0)).unwrap();
        drilled.release_kernel_form();
        let cut = || boolean_as_read(&drilled, &slot, BoolOp::Cut, None);
        let mut before = Some(solidcore_ops::session::noting_written_cylinders(cut));
        assert!(!drilled.holds_kernel_form(), "at {at:?}: no form is kept to be asked instead");
        let asked = std::cell::Cell::new(0);
        let made = cylinders_found(
            &[&drilled, &slot],
            || tried_before(&mut before).unwrap_or_else(cut),
            |r| {
                asked.set(asked.get() + 1);
                r.is_ok()
            },
        );
        assert!(made.is_ok() && before.is_none(), "at {at:?}");
        assert_eq!(asked.get(), looks, "at {at:?}");
    }
}

/// #881: a pleated band lofted to a nearly flat one, both 18 vertices from (-26, 3), counter-
/// clockwise and mirror-symmetric about x = 0. The zig-zag's centroid sits well above its first
/// vertex, so that vertex pointed nowhere near the lead's: the loft started three vertices round,
/// twisted (14 820 mm³, centre of mass at x = 5.3). Vertex to vertex, it is a prismoid.
#[test]
fn loft_pairs_the_vertices_of_matching_non_convex_sections() {
    let bottom = [
        (-26.0, 3.0),
        (-24.76384, 3.0),
        (-16.0568, 14.97217),
        (-8.0, 4.90117),
        (0.0, 14.90117),
        (8.0, 4.90117),
        (16.0568, 14.97217),
        (24.76384, 3.0),
        (26.0, 3.0),
        (26.0, 0.0),
        (23.23616, 0.0),
        (15.9432, 10.02783),
        (8.0, 0.09883),
        (0.0, 10.09883),
        (-8.0, 0.09883),
        (-15.9432, 10.02783),
        (-23.23616, 0.0),
        (-26.0, 0.0),
    ];
    let top = [
        (-26.0, 3.0),
        (-24.02812, 3.0),
        (-16.0, 3.30105),
        (-8.0, 3.00105),
        (0.0, 3.30105),
        (8.0, 3.00105),
        (16.0, 3.30105),
        (24.02812, 3.0),
        (26.0, 3.0),
        (26.0, 0.0),
        (23.97188, 0.0),
        (16.0, 0.29895),
        (8.0, -0.00105),
        (0.0, 0.29895),
        (-8.0, -0.00105),
        (-16.0, 0.29895),
        (-23.97188, 0.0),
        (-26.0, 0.0),
    ];
    let v = |p: &[(f64, f64)]| p.iter().map(|&(x, y)| Vec2::new(x, y)).collect::<Vec<_>>();
    let mid: Vec<Vec2> = v(&bottom).into_iter().zip(v(&top)).map(|(a, b)| (a + b) * 0.5).collect();
    // Prismoid: h/6 · (A0 + 4 Amid + A1) = 17 914.43.
    let area = |p: &[Vec2]| Loop2::polygon(p).signed_area().abs();
    let want = 90.0 / 6.0 * (area(&v(&bottom)) + 4.0 * area(&mid) + area(&v(&top)));
    let secs = [(Plane::XY, Loop2::polygon(&v(&bottom))), (Plane::XY.offset(90.0), Loop2::polygon(&v(&top)))];
    let m = measure(&loft(&secs).unwrap()).unwrap();
    // Twisted ruled faces measure a little under the prismoid (17 884; a square lofted to a
    // skewed quad, one twisted face, 0.3 % under), so the bounds leave room for that.
    assert!(rel(m.volume, want) < 5e-3, "{} vs {want}", m.volume);
    assert!(m.centroid.x.abs() < 0.05, "centre of mass x {}", m.centroid.x);
}

/// #11849: a 25 × 15 rectangle ending in a point (two tangent arcs meeting at (37, 7.5)) lofted
/// 15 up to a 40.4 × 25 slot, both symmetric about y = 7.5. The slot's four segments had to become
/// five, and splitting its longest one in half split a long side (40.4) rather than the round end
/// (39.3): the loft twisted, its seams ran diagonally and its centre of mass sat at y = 7.363.
/// Each slot vertex pairs with the corner it lines up with and the point with the middle of the
/// round end.
#[test]
fn loft_pairs_a_point_with_the_middle_of_a_round_end() {
    let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
    // A counter-clockwise arc about `c` from `a` to `b`.
    let arc = |c: (f64, f64), a: (f64, f64), b: (f64, f64)| {
        let start = (a.1 - c.1).det_atan2(a.0 - c.0);
        let sweep = ((b.1 - c.1).det_atan2(b.0 - c.0) - start).rem_euclid(2.0 * PI);
        Seg2::Arc { center: Vec2::new(c.0, c.1), radius: Vec2::new(a.0 - c.0, a.1 - c.1).len(), start, sweep }
    };
    let tip = (37.0, 7.5);
    let point = Loop2 {
        segs: vec![
            line((0.0, 0.0), (25.0, 0.0)),
            arc((25.0, 13.35), (25.0, 0.0), tip),
            arc((25.0, 1.65), tip, (25.0, 15.0)),
            line((25.0, 15.0), (0.0, 15.0)),
            line((0.0, 15.0), (0.0, 0.0)),
        ],
    };
    let x = 35.4;
    let slot = Loop2 {
        segs: vec![
            line((-5.0, 20.0), (-5.0, -5.0)),
            line((-5.0, -5.0), (x, -5.0)),
            arc((x, 7.5), (x, -5.0), (x, 20.0)),
            line((x, 20.0), (-5.0, 20.0)),
        ],
    };
    let secs = [(Plane::XY, point), (Plane::XY.offset(15.0), slot)];
    let body = loft(&secs).unwrap();
    let m = measure(&body).unwrap();
    assert!((m.centroid.y - 7.5).abs() < 1e-6, "centre of mass y {}", m.centroid.y);
    let at = |p: Vec3| body.record().vertices.iter().any(|v| Vec3::from(v.point).dist(p) < 1e-6);
    assert!(at(Vec3::new(x + 12.5, 7.5, 15.0)), "the round end splits at its middle");
    assert_eq!(body.record().vertices.len(), 10);
    // The same with the sections given the other way round.
    let back = [secs[1].clone(), secs[0].clone()];
    let m = measure(&loft(&back).unwrap()).unwrap();
    assert!((m.centroid.y - 7.5).abs() < 1e-6, "reversed: centre of mass y {}", m.centroid.y);
}

/// The loft's sections as its walls are built through them ([`crate::build::loft_numbered_loops`]):
/// in the order given, each cut to the vertices it shares with the others.
fn matched_sections(secs: &[(Plane, Loop2)]) -> Vec<Loop2> {
    let numbered: Vec<_> = secs.iter().map(|(p, _)| *p).zip(crate::numbered::number_loops(secs.iter().map(|(_, l)| l))).collect();
    let reversed = crate::build::loft_reversed(secs).unwrap();
    let mut out: Vec<Loop2> = crate::build::loft_numbered_loops(&numbered, reversed).unwrap().into_iter().map(|(_, l)| l.lp).collect();
    if reversed {
        out.reverse();
    }
    out
}

/// The two ends of every edge of `body`.
fn edge_ends(body: &Body) -> Vec<(Vec3, Vec3)> {
    let r = body.record();
    let point = |k: u32| r.vertices.get(k as usize).map(|v| Vec3::from(v.point));
    r.edges.iter().filter_map(|e| Some((point(e.vertices[0])?, point(e.vertices[1])?))).collect()
}

/// Whether an edge of `body` runs from `p` to `q` (either way).
fn joins(body: &Body, p: Vec3, q: Vec3) -> bool {
    edge_ends(body).iter().any(|&(a, b)| (a.dist(p) < 1e-6 && b.dist(q) < 1e-6) || (a.dist(q) < 1e-6 && b.dist(p) < 1e-6))
}

/// The ends of the edges of `body` that run from `p` to a point with `x` = `to_x`.
fn joined_to(body: &Body, p: Vec3, to_x: f64) -> Vec<Vec3> {
    edge_ends(body)
        .into_iter()
        .filter_map(|(a, b)| {
            if a.dist(p) < 1e-6 {
                Some(b)
            } else if b.dist(p) < 1e-6 {
                Some(a)
            } else {
                None
            }
        })
        .filter(|q| (q.x - to_x).abs() < 1e-6)
        .collect()
}

/// Two hood profiles (a thin band with a hooked lip at each end) on the planes x = 29 and x = 50:
/// 17 and 18 vertices, and each has a vertex the other lacks, on a straight side or nearly so (the
/// second's right side has a point on it at (27.6, 40.8), its left side one at (-22.8, 41.25); the
/// first's arch one at (-11.25, 48.47)). Splitting the one with fewer vertices to 18 shifted one
/// of the lips by a vertex, so its seams ran diagonally across it (and an earlier rule sheared the
/// whole top band). Each corner now pairs with the corner it lines up with, and each of the three
/// extra vertices splits the other profile's side where it lands: 19 vertices in each section.
const HOOD_A: [(f64, f64); 17] = [
    (22.275732672046672, 42.4194875370215),
    (24.15373450104431, 42.5852135407361),
    (24.15373450104431, 46.40321410660799),
    (13.601185077757782, 48.265425651573544),
    (-7.956143139645345, 49.24551439515723),
    (-11.252079715296125, 48.4718337596306),
    (-18.555464567800477, 45.80523471830436),
    (-18.50202907367915, 43.007831671402265),
    (-17.2, 42.906809746055835),
    (-17.2, 41.46),
    (-18.723959594727756, 41.251188115959096),
    (-22.8, 41.251188115959096),
    (-22.8, 52.6),
    (27.600000000000005, 52.6),
    (27.600000000000005, 40.800000000000004),
    (24.1, 40.800000000000004),
    (22.31070331305888, 40.957898711557526),
];

/// The second hood profile ([`HOOD_A`]).
const HOOD_B: [(f64, f64); 18] = [
    (-22.8, 41.251188115959096),
    (-22.8, 52.6),
    (27.600000000000005, 52.6),
    (27.600000000000005, 40.800000000000004),
    (27.600000000000005, 38.0),
    (24.0, 38.0),
    (22.405477280919964, 38.20705014188878),
    (22.405477280919964, 39.550000000000004),
    (24.924192673472707, 39.772267172447684),
    (24.924192673472707, 42.84813511542108),
    (15.250770475114546, 45.97354789328374),
    (-9.315605172301247, 47.10818298471791),
    (-19.42968353817282, 42.3110290048853),
    (-19.42968353817282, 40.25972628736644),
    (-17.525020629683333, 40.10220901755372),
    (-17.525020629683333, 38.64960388282376),
    (-19.327507117348198, 38.51668382378396),
    (-22.398563727493077, 38.51668382378396),
];

/// A hood profile on the plane x = `x` (sketch x along Y, sketch y along Z).
fn hood_section(x: f64, points: &[(f64, f64)]) -> (Plane, Loop2) {
    let plane = Plane::new(Vec3::new(x, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap();
    (plane, Loop2::polygon(&points.iter().map(|&(u, v)| Vec2::new(u, v)).collect::<Vec<_>>()))
}

#[test]
fn loft_pairs_the_corners_of_two_profiles_that_each_have_a_vertex_the_other_lacks() {
    let secs = [hood_section(29.0, &HOOD_A), hood_section(50.0, &HOOD_B)];
    let counts: Vec<usize> = matched_sections(&secs).iter().map(|l| l.segs.len()).collect();
    assert_eq!(counts, [19, 19], "19 vertices in each section");
    let body = loft(&secs).unwrap();
    let at = |x: f64, p: (f64, f64)| Vec3::new(x, p.0, p.1);
    // Each corner of the first profile joins the corner of the second it lines up with.
    let pairs = [
        (0, 7),
        (1, 8),
        (2, 9),
        (3, 10),
        (4, 11),
        (6, 12),
        (7, 13),
        (8, 14),
        (9, 15),
        (10, 16),
        (11, 17),
        (12, 1),
        (13, 2),
        (14, 4),
        (15, 5),
        (16, 6),
    ];
    for (i, j) in pairs {
        assert!(joins(&body, at(29.0, HOOD_A[i]), at(50.0, HOOD_B[j])), "{:?} joins {:?}", HOOD_A[i], HOOD_B[j]);
    }
    // The second profile's point on its left side splits the first's left side: the wall there
    // stays in the plane y = -22.8. (Its point on the right side, where both right sides are
    // straight, leaves the right wall one flat face in y = 27.6, between the corner pairs.)
    let ends = joined_to(&body, at(50.0, HOOD_B[0]), 29.0);
    assert!(ends.len() == 1 && ends.iter().all(|q| (q.y + 22.8).abs() < 1e-9 && q.z > 41.25 && q.z < 52.6), "{:?} joins {ends:?}", HOOD_B[0]);
    let right = matched_sections(&secs);
    let lone = right[1].segs.iter().position(|s| s.start().dist(Vec2::new(HOOD_B[3].0, HOOD_B[3].1)) < 1e-9).unwrap();
    let partner = right[0].segs[lone].start();
    assert!((partner.x - 27.6).abs() < 1e-9 && partner.y > 40.8 && partner.y < 52.6, "the right side's point pairs with {partner:?}");
    // The first profile's vertex on its arch splits the second's arch between the corners
    // either side of it.
    let ends = joined_to(&body, at(29.0, HOOD_A[5]), 50.0);
    let (p, q) = (Vec2::new(HOOD_B[11].0, HOOD_B[11].1), Vec2::new(HOOD_B[12].0, HOOD_B[12].1));
    assert_eq!(ends.len(), 1);
    assert!(
        ends.iter().all(|e| {
            let r = Vec2::new(e.y, e.z);
            (r - p).cross(q - p).abs() < 1e-9 * (q - p).len2() && (r - p).dot(q - p) > 0.0 && (r - q).dot(p - q) > 0.0
        }),
        "the arch vertex joins {ends:?}"
    );
    // The sections given the other way round build the same body.
    let v = measure(&body).unwrap().volume;
    let back = measure(&loft(&[secs[1].clone(), secs[0].clone()]).unwrap()).unwrap().volume;
    assert!(rel(back, v) < 1e-9, "{back} vs {v}");
}

/// A 40 x 20 rectangle with a point in the middle of its left side lofted 30 up to one with a
/// point in the middle of its right side. Both have five vertices, so nothing was split: the
/// vertices were paired in turn from the best start, which twisted two side faces (the left
/// side's point joined a corner). Each point now splits the other rectangle's side: six vertices
/// each, every side face flat, and the loft is the 40 x 20 x 30 box.
#[test]
fn loft_splits_a_straight_side_at_a_point_only_the_other_section_has() {
    let poly = |p: &[(f64, f64)]| Loop2::polygon(&p.iter().map(|&(x, y)| Vec2::new(x, y)).collect::<Vec<_>>());
    let left = poly(&[(0.0, 0.0), (40.0, 0.0), (40.0, 20.0), (0.0, 20.0), (0.0, 10.0)]);
    let right = poly(&[(0.0, 0.0), (40.0, 0.0), (40.0, 10.0), (40.0, 20.0), (0.0, 20.0)]);
    let secs = [(Plane::XY, left), (Plane::XY.offset(30.0), right)];
    let matched = matched_sections(&secs);
    let points = |l: &Loop2| l.segs.iter().map(|s| s.start()).collect::<Vec<_>>();
    assert_eq!(points(&matched[0]), points(&matched[1]), "each vertex runs straight up");
    assert_eq!(matched[0].segs.len(), 6);
    let body = loft(&secs).unwrap();
    let m = measure(&body).unwrap();
    assert!(rel(m.volume, 24_000.0) < 1e-9, "{}", m.volume);
    for (x, y) in [(0.0, 0.0), (40.0, 0.0), (40.0, 20.0), (0.0, 20.0)] {
        assert!(joins(&body, Vec3::new(x, y, 0.0), Vec3::new(x, y, 30.0)), "({x}, {y}) runs straight up");
    }
}

/// A 40 x 20 rectangle lofted 20 up to the same rectangle with its corners rounded (radius 4).
/// Each corner joins a point near the middle of its rounded corner, and the rounded corners' ends
/// split the rectangle's sides next to the corners: the loft is symmetric about both middle
/// planes. Pairing a corner with one end of its rounded corner made it lopsided.
#[test]
fn loft_joins_a_corner_to_the_middle_of_a_rounded_corner() {
    let (w, h, r) = (40.0, 20.0, 4.0);
    let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
    let corner = |c: (f64, f64), start: f64| Seg2::Arc { center: Vec2::new(c.0, c.1), radius: r, start, sweep: PI / 2.0 };
    let rounded = Loop2 {
        segs: vec![
            line((r, 0.0), (w - r, 0.0)),
            corner((w - r, r), -PI / 2.0),
            line((w, r), (w, h - r)),
            corner((w - r, h - r), 0.0),
            line((w - r, h), (r, h)),
            corner((r, h - r), PI / 2.0),
            line((0.0, h - r), (0.0, r)),
            corner((r, r), PI),
        ],
    };
    let square = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(w, 0.0), Vec2::new(w, h), Vec2::new(0.0, h)]);
    for secs in [
        [(Plane::XY, square.clone()), (Plane::XY.offset(20.0), rounded.clone())],
        [(Plane::XY, rounded.clone()), (Plane::XY.offset(20.0), square.clone())],
    ] {
        assert!(matched_sections(&secs).iter().all(|l| l.segs.len() == 12), "12 vertices in each section");
        let body = loft(&secs).unwrap();
        let m = measure(&body).unwrap();
        assert!((m.centroid.x - w / 2.0).abs() < 1e-9 && (m.centroid.y - h / 2.0).abs() < 1e-9, "centre of mass {:?}", m.centroid);
        let z = if secs[0].1.segs.len() == 4 { 0.0 } else { 20.0 };
        for (x, y, cx, cy) in [(0.0, 0.0, r, r), (w, 0.0, w - r, r), (w, h, w - r, h - r), (0.0, h, r, h - r)] {
            let ends = edge_ends(&body)
                .into_iter()
                .filter_map(|(a, b)| {
                    if a.dist(Vec3::new(x, y, z)) < 1e-6 {
                        Some(b)
                    } else if b.dist(Vec3::new(x, y, z)) < 1e-6 {
                        Some(a)
                    } else {
                        None
                    }
                })
                .filter(|q| (q.z - 20.0 + z).abs() < 1e-6)
                .collect::<Vec<_>>();
            // On the rounded corner, within 10 degrees of its middle.
            let (c, diagonal) = (Vec2::new(cx, cy), Vec2::new(x - cx, y - cy));
            let near_middle = |q: &Vec3| {
                let d = Vec2::new(q.x, q.y) - c;
                (d.len() - r).abs() < 1e-9 && d.dot(diagonal) / (d.len() * diagonal.len()) > (10.0f64).to_radians().det_cos()
            };
            assert!(ends.len() == 1 && ends.iter().all(near_middle), "corner ({x}, {y}) joins {ends:?}");
        }
    }
}

/// A 112.24 x 148.34 rectangle lofted 100 up to a circle of radius 55.76, the circle's arcs split
/// at the directions of the rectangle's corners (#19478). The rule `solid.loft` uses between
/// paired vertices, pinned here: each wall is ruled (degree 1 across the two sections), and each
/// span runs on its own parameter (a line's linear one, an arc's rational Bezier one), so a point
/// at share t of a rectangle side is paired with the arc point at share t of the arc's Bezier
/// parameter, not its share of the arc length. The two 105.8 degree arcs are two conic spans each
/// (`conic_data`, solidcore/crates/solidcore/src/nurbs/crv_basic.rs, the quarter-turn bound), so
/// the x-sides are each two walls, meeting at their middle with the circle's 0 and 180 degree
/// points; the 74.2 degree arcs are one span, so the y-sides are one wall each. The volume is that
/// surface's integral (Gauss-Legendre, 40 points a span): 1 312 579.22 mm3.
/// The expected volume for the same sections is 1 310 514.00 mm3, with four corner-to-corner walls. The
/// same rule with each 105.8 degree arc as one span gives 1 310 501.28 mm3, so the two-span arcs
/// account for the 2065 mm3. The remaining 12.72 mm3 is not the pairing points, which are exact
/// (radius 55.76, and the corner directions to the last digit); the arc-length spans give
/// 1 313 109.39 mm3 and the chord-length spans 1 313 370.97 mm3 on the kernel's walls.
#[test]
fn loft_rectangle_to_circle_pairs_each_span_on_its_own_parameter() {
    let rect = Loop2::polygon(&[Vec2::new(56.12, -74.17), Vec2::new(56.12, 74.17), Vec2::new(-56.12, 74.17), Vec2::new(-56.12, -74.17)]);
    let r = 55.76;
    let secs = [(Plane::XY, rect), (Plane::XY.offset(100.0), Loop2::circle(Vec2::ZERO, r))];
    let body = loft(&secs).unwrap();
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    // Six side walls and two caps.
    assert_eq!(body.face_count(), 8);
    let m = measure(&body).unwrap();
    // The rule's integral, computed independently: 1 312 579.2213408777 mm3.
    assert!(rel(m.volume, 1_312_579.221_340_877) < 1e-9, "{}", m.volume);
    // The four corners' side edges run straight to their paired circle points, and the x-sides'
    // middles to the circle's 0 and 180 degree points.
    let (cx, cy) = (33.644_666_293_548_83, 44.465_874_892_952_9);
    for (x, y, px, py) in [(56.12, -74.17, cx, -cy), (56.12, 74.17, cx, cy), (-56.12, 74.17, -cx, cy), (-56.12, -74.17, -cx, -cy)] {
        assert!(joins(&body, Vec3::new(x, y, 0.0), Vec3::new(px, py, 100.0)), "({x}, {y}) joins its paired point");
    }
    assert!(joins(&body, Vec3::new(56.12, 0.0, 0.0), Vec3::new(r, 0.0, 100.0)), "the x-side's middle joins the circle's 0 degree point");
    assert!(joins(&body, Vec3::new(-56.12, 0.0, 0.0), Vec3::new(-r, 0.0, 100.0)), "the x-side's middle joins the circle's 180 degree point");
}

/// A loft section at `scale`: the cubic Bézier from (20, 0) to (-20, 0) with the control points
/// (20, 30) and (-20, 30) between, closed by the line back. The curve is given whole, or divided
/// where `cuts` say (each the fraction of what is left of its parameter), so its pieces are that
/// same curve.
fn arch_section(scale: f64, cuts: &[f64]) -> Loop2 {
    let p = |x: f64, y: f64| Vec2::new(x * scale, y * scale);
    let (start, end) = (p(20.0, 0.0), p(-20.0, 0.0));
    let mut rest = Seg2::Cubic { p0: start, p1: p(20.0, 30.0), p2: p(-20.0, 30.0), p3: end };
    let mut segs = Vec::new();
    for &t in cuts {
        let (head, tail) = rest.split_at(t);
        segs.push(head);
        rest = tail;
    }
    segs.push(rest);
    segs.push(Seg2::Line { a: end, b: start });
    Loop2 { segs }
}

/// A cut across a loft's wall over a spline passes the kernel's check however the spline is
/// divided into spans (#22319), the spans given as the one drawn curve they are. The sections are
/// one arch at two sizes ([`arch_section`]), so the loft is the same body for every division of
/// the arch. Each piece of a section used to be one
/// unit of the wall's parameter whatever its length, so where pieces of different lengths met
/// the wall's first derivative jumped, and the trim of a cut's edge that crossed that knot line
/// turned its corner beside the line: with the arch in pieces of 1/4 and 3/4 of its parameter,
/// or of 1/2, 1/4, 1/8 and 1/8, the cut by a slanted plane was refused ("Bad CurveCusp").
#[test]
fn loft_wall_over_a_spline_takes_a_slanted_cut_however_the_spline_is_divided() {
    // The arch encloses 720 mm2 with its line: x'(t) = -240 t (1 - t) and y(t) = 90 t (1 - t), and
    // the integral of y (-x') over [0, 1] is 21600 / 30. The section at height z is the arch at
    // 1 - 0.4 z / 30 of its size, so the loft holds 720 * 30 * (1 + 0.6 + 0.36) / 3 mm3.
    let whole = 14_112.0;
    // Everything above the plane z = 15 + x / 2, drawn on the front plane (its sketch y is -Z).
    let above = Region2 {
        outer: Loop2::polygon(&[Vec2::new(-100.0, 35.0), Vec2::new(100.0, -65.0), Vec2::new(100.0, -200.0), Vec2::new(-100.0, -200.0)]),
        holes: vec![],
    };
    let tool = extrude(&Plane::XZ, std::slice::from_ref(&above), -100.0, 100.0).unwrap().pop().unwrap();
    let divisions: [&[f64]; 7] = [&[], &[0.5], &[0.5, 0.5], &[0.5, 0.5, 0.5], &[0.25], &[0.45], &[0.4]];
    let mut left: Option<f64> = None;
    for cuts in divisions {
        let secs = [(Plane::XY, arch_section(1.0, cuts)), (Plane::XY.offset(30.0), arch_section(0.6, cuts))];
        // The arch's pieces are one drawn curve, as the app says of a spline's spans (#17014).
        let joins: Vec<bool> = secs.iter().flat_map(|(_, l)| (0..l.segs.len()).map(|i| i > 0 && i + 1 < l.segs.len())).collect();
        let (body, _) = validating(Validation::EachStep, || crate::loft_with_rails_joined(&secs, &joins, &[], crate::RailFit::Scale));
        let body = body.unwrap_or_else(|e| panic!("{cuts:?}: {e}"));
        // One wall over the arch, one on the line, and the two caps.
        assert_eq!(body.face_count(), 4, "{cuts:?}");
        let volume = measure(&body).unwrap().volume;
        assert!(rel(volume, whole) < 1e-9, "{cuts:?}: {volume}");
        let (parts, _) = validating(Validation::EachStep, || {
            Ok::<_, KernelError>((boolean(&body, &tool, BoolOp::Cut)?, boolean(&body, &tool, BoolOp::Intersect)?))
        });
        let (below, over) = parts.unwrap_or_else(|e| panic!("{cuts:?}: {e}"));
        let (below, over) = (measure(&below.unwrap()).unwrap().volume, measure(&over.unwrap()).unwrap().volume);
        // What the cut leaves and what it takes are the loft, however the arch is divided.
        assert!(rel(below + over, whole) < 1e-9, "{cuts:?}: {below} + {over}");
        let first = *left.get_or_insert(below);
        assert!(rel(below, first) < 1e-9, "{cuts:?}: {below} against {first}");
    }
}

/// Three sections, the first hood profile, the second, then the first again ([`HOOD_A`]): the
/// middle one gains the vertex only the outer ones have, and that vertex pairs with theirs, so all
/// three get the same 19 vertices and the outer two are cut alike.
#[test]
fn loft_through_three_sections_pairs_each_with_the_next() {
    let secs = [hood_section(29.0, &HOOD_A), hood_section(50.0, &HOOD_B), hood_section(71.0, &HOOD_A)];
    let matched = matched_sections(&secs);
    let counts: Vec<usize> = matched.iter().map(|l| l.segs.len()).collect();
    assert_eq!(counts, [19, 19, 19]);
    let (first, last) = (&matched[0].segs, &matched[2].segs);
    for (a, b) in first.iter().zip(last) {
        assert!(a.start().dist(b.start()) < 1e-9, "{:?} vs {:?}", a.start(), b.start());
    }
    // Vertex for vertex, the middle section's are the second profile's corners where the outer
    // ones have the first's.
    let middle: Vec<Vec2> = matched[1].segs.iter().map(|s| s.start()).collect();
    for (i, j) in [(15, 5), (10, 16), (14, 4)] {
        let a = Vec2::new(HOOD_A[i].0, HOOD_A[i].1);
        let k = first.iter().position(|s| s.start().dist(a) < 1e-9).unwrap();
        assert!(middle[k].dist(Vec2::new(HOOD_B[j].0, HOOD_B[j].1)) < 1e-9, "{a:?} pairs with {:?}", middle[k]);
    }
    // The loft through them is symmetric about the middle section's plane.
    let m = measure(&loft(&secs).unwrap()).unwrap();
    assert!((m.centroid.x - 50.0).abs() < 1e-6, "centre of mass {:?}", m.centroid);
}

/// A corner drawn twice (a segment of no length) is left out of the matching: the loft is the
/// box it was before the matching paired the sections' vertices.
#[test]
fn loft_builds_through_a_section_with_a_segment_of_no_length() {
    let poly = |p: &[(f64, f64)]| Loop2::polygon(&p.iter().map(|&(x, y)| Vec2::new(x, y)).collect::<Vec<_>>());
    let mut twice = poly(&[(0.0, 0.0), (40.0, 0.0), (40.0, 20.0), (0.0, 20.0)]);
    twice.segs.insert(1, Seg2::Line { a: Vec2::new(40.0, 0.0), b: Vec2::new(40.0, 0.0) });
    let plain = poly(&[(0.0, 0.0), (40.0, 0.0), (40.0, 20.0), (0.0, 20.0)]);
    let m = measure(&loft(&[(Plane::XY, twice), (Plane::XY.offset(10.0), plain)]).unwrap()).unwrap();
    assert!(rel(m.volume, 8000.0) < 1e-9, "{}", m.volume);
    assert_eq!(m.faces, 6, "four walls and two caps");
    assert!(m.bbox.min.dist(Vec3::ZERO) < 1e-9 && m.bbox.max.dist(Vec3::new(40.0, 20.0, 10.0)) < 1e-9, "{:?}", m.bbox);
}

/// Two 5000-gons (a grid of their pairing would be past its bound): paired through a band of
/// the grid, the loft builds, the regular prism to 1e-9.
#[test]
fn loft_through_sections_too_large_to_pair_builds() {
    let n = 5000;
    let gon = |r: f64| Loop2::polygon(&(0..n).map(|k| Vec2::from_angle(k as f64 * std::f64::consts::TAU / n as f64) * r).collect::<Vec<_>>());
    let m = measure(&loft(&[(Plane::XY, gon(10.0)), (Plane::XY.offset(10.0), gon(10.0))]).unwrap()).unwrap();
    let area = n as f64 / 2.0 * 100.0 * (std::f64::consts::TAU / n as f64).det_sin();
    assert!(rel(m.volume, area * 10.0) < 1e-9, "{} vs {}", m.volume, area * 10.0);
}

/// Sections too large to match that turn from each other: the same half disc on a block, 120
/// degrees round the z axis from itself, starts where the first one does. Compared by the corners'
/// directions in space, which that turn half reverses, it started on the block's back.
#[test]
fn turned_sections_too_large_to_match_start_at_the_same_corner() {
    let profile = Loop2 {
        segs: vec![
            Seg2::Line { a: Vec2::new(40.0, 4.0), b: Vec2::new(34.0, 4.0) },
            Seg2::Line { a: Vec2::new(34.0, 4.0), b: Vec2::new(34.0, -4.0) },
            Seg2::Line { a: Vec2::new(34.0, -4.0), b: Vec2::new(40.0, -4.0) },
            Seg2::Arc { center: Vec2::new(40.0, 0.0), radius: 4.0, start: -std::f64::consts::FRAC_PI_2, sweep: std::f64::consts::PI },
        ],
    };
    for sin in [0.75_f64.sqrt(), -0.75_f64.sqrt()] {
        let planes = [Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z }, Plane { origin: Vec3::ZERO, x: Vec3::new(-0.5, sin, 0.0), y: Vec3::Z }];
        let numbered: Vec<_> = planes.into_iter().zip(crate::numbered::number_loops([&profile, &profile])).collect();
        let out = crate::build::resplit_numbered_loops(&numbered).unwrap();
        let starts = |l: &Loop2| l.segs.iter().map(Seg2::start).collect::<Vec<_>>();
        let (a, b) = (starts(&out[0].1.lp), starts(&out[1].1.lp));
        assert!(a.iter().zip(&b).all(|(a, b)| a.dist(*b) < 1e-9), "{a:?} against {b:?}");
    }
}

/// The re-splitting that sections too large to match fall back to
/// ([`crate::build::resplit_numbered_loops`]), on a small case: a 40 x 20 rectangle and the same
/// rectangle with its bottom in thirds, numbered from its top right corner. The rectangle takes
/// the most segments a section has (six) by halving its longest sides, the top first, each half
/// over the side it came from; the thirded one is not split; and each is turned once, to the
/// start whose vertices line up best (the largest sum of dot products of their directions from
/// the centroids) with those of the same number in the section it follows (the rectangle follows
/// the thirded one, which has the most segments, and the thirded one follows the rectangle).
#[test]
fn sections_too_large_to_match_are_re_split_and_turned_once() {
    let poly = |p: &[(f64, f64)]| Loop2::polygon(&p.iter().map(|&(x, y)| Vec2::new(x, y)).collect::<Vec<_>>());
    let rect = poly(&[(0.0, 0.0), (40.0, 0.0), (40.0, 20.0), (0.0, 20.0)]);
    let thirds = poly(&[(40.0, 20.0), (0.0, 20.0), (0.0, 0.0), (40.0 / 3.0, 0.0), (80.0 / 3.0, 0.0), (40.0, 0.0)]);
    let secs = [(Plane::XY, rect), (Plane::XY.offset(10.0), thirds.clone())];
    let numbered: Vec<_> = secs.iter().map(|(p, _)| *p).zip(crate::numbered::number_loops(secs.iter().map(|(_, l)| l))).collect();
    let out = crate::build::resplit_numbered_loops(&numbered).unwrap();
    let [(_, a), (_, b)] = out.as_slice() else { panic!("two sections") };
    assert_eq!((a.lp.segs.len(), b.lp.segs.len()), (6, 6));
    assert!(a.lp.segs.iter().all(|s| (s.length() - 20.0).abs() < 1e-12), "the long sides halved: {:?}", a.lp.segs);
    // Every half runs over the side it came from (the rectangle's segments are 0..4, bottom,
    // right, top, left), in the order round the rectangle, from wherever it was turned to start.
    let sides: Vec<usize> = a.from.iter().map(|f| *f.first().unwrap()).collect();
    let round = [0, 0, 1, 2, 2, 3];
    assert!((0..6).any(|k| (0..6).all(|i| sides[i] == round[(i + k) % 6])), "{:?}", a.from);
    // The thirded section is not split: its segments as given, in their order round.
    let starts = |l: &Loop2| l.segs.iter().map(Seg2::start).collect::<Vec<_>>();
    let given = starts(&thirds);
    let (sa, sb) = (starts(&a.lp), starts(&b.lp));
    assert!((0..6).any(|k| (0..6).all(|i| sb[i] == given[(i + k) % 6])), "{sb:?}");
    // Each is turned to the best start against the one it follows: no turn of it fits better.
    let fit = |pts: &[Vec2], of: &Loop2, to: &[Vec2], to_of: &Loop2, k: usize| -> f64 {
        let (c, d) = (of.centroid(), to_of.centroid());
        (0..6).map(|i| (pts[(i + k) % 6] - c).dot(to[i] - d)).sum()
    };
    for k in 1..6 {
        assert!(fit(&sa, &a.lp, &given, &thirds, 0) >= fit(&sa, &a.lp, &given, &thirds, k) - 1e-9, "the rectangle turned by {k} fits better");
        assert!(fit(&sb, &b.lp, &sa, &a.lp, 0) >= fit(&sb, &b.lp, &sa, &a.lp, k) - 1e-9, "the thirded one turned by {k} fits better");
    }
}

/// The 40 x 20 rectangle in `n` segments, all but three of them along its bottom side (or its
/// top side).
fn rectangle_split_along(top: bool, n: usize) -> Loop2 {
    let split = n - 3;
    let along = |k: usize| 40.0 * k as f64 / split as f64;
    let mut pts = vec![Vec2::new(0.0, 0.0)];
    if top {
        pts.extend([Vec2::new(40.0, 0.0), Vec2::new(40.0, 20.0)]);
        pts.extend((1..split).map(|k| Vec2::new(40.0 - along(k), 20.0)));
        pts.push(Vec2::new(0.0, 20.0));
    } else {
        pts.extend((1..split).map(|k| Vec2::new(along(k), 0.0)));
        pts.extend([Vec2::new(40.0, 0.0), Vec2::new(40.0, 20.0), Vec2::new(0.0, 20.0)]);
    }
    Loop2::polygon(&pts)
}

/// Two sections of 12 000 segments whose vertices do not pair (one's along the bottom of the
/// rectangle, the other's along its top): solidcore's match would give each about 24 000
/// segments, past the kernel's 20 000, so the ops call gives `None` and the sections are re-split
/// as main split them, 12 000 each ([`crate::build::loft_numbered_loops`]). The solid loft of them
/// is still refused, as on main: 24 000 curves are past the smlib wrapper's `MAX_CURVES` (16 384)
/// whichever way they are matched. (A solid loft whose match is past 20 000 a section is always
/// past that bound re-split too; the surface loft, which skins each column on its own, is what
/// this fallback builds.)
#[test]
fn sections_whose_match_is_past_the_segment_bound_are_re_split() {
    let n = 12_000;
    let secs = [(Plane::XY, rectangle_split_along(false, n)), (Plane::XY.offset(10.0), rectangle_split_along(true, n))];
    let given: Vec<_> = secs.iter().map(|(p, l)| solidcore_ops::sweep::LoftSection { plane: *p, segs: l.segs.clone() }).collect();
    std::thread::scope(|scope| {
        let h_match = std::thread::Builder::new()
            .stack_size(16 << 20)
            .spawn_scoped(scope, || {
                assert!(solidcore_ops::sweep::match_loft_sections(&given, 20_000).unwrap().is_none(), "the match is past the bound");
            })
            .unwrap();
        let h_resplit = std::thread::Builder::new()
            .stack_size(16 << 20)
            .spawn_scoped(scope, || {
                for l in matched_sections(&secs) {
                    assert_eq!(l.segs.len(), n, "re-split to the most segments a section has");
                }
            })
            .unwrap();
        assert!(loft(&secs).is_err(), "24 000 curves are past the wrapper's bound, as on main");
        h_match.join().unwrap();
        h_resplit.join().unwrap();
    });
}

/// A 40 x 0.001 strip whose bottom side is cut at `cuts` of the points 40 k / 8200 (k = 1 to
/// 8199): each of `missing` left out.
fn strip_cut_at(missing: &[usize]) -> Loop2 {
    let mut pts = vec![Vec2::new(0.0, 0.0)];
    pts.extend((1..8200).filter(|k| !missing.contains(k)).map(|k| Vec2::new(40.0 * k as f64 / 8200.0, 0.0)));
    pts.extend([Vec2::new(40.0, 0.0), Vec2::new(40.0, 0.001), Vec2::new(0.0, 0.001)]);
    Loop2::polygon(&pts)
}

/// Two sections of 8103 segments each, a 40 x 0.001 strip whose bottom side is cut at the same
/// points except 100 that each leaves out where the other has one (30 points apart, so pairing
/// them would shift 30 pairs a step along). Those 200 vertices do not pair: matching gives each
/// section 8203 segments, 16 406 curves in all, past the 16 384 the smlib wrapper takes (`MAX_CURVES`), so the sections
/// are re-split as before the matching (each to the most segments a section has, numbered from
/// where they line up best), 16 206 curves, and the loft builds: the strip's prism, as the
/// sections are the same strip. Main refuses no fewer: two sections of 12 000 segments are
/// 24 000 curves, past the wrapper's bound whichever way they are matched.
#[test]
fn loft_through_sections_whose_match_is_past_the_skins_bound_builds() {
    let left: Vec<usize> = (0..100).map(|i| 50 + 80 * i).collect();
    let right: Vec<usize> = left.iter().map(|k| k + 30).collect();
    let secs = [(Plane::XY, strip_cut_at(&left)), (Plane::XY.offset(10.0), strip_cut_at(&right))];
    let given: Vec<_> = secs.iter().map(|(p, l)| solidcore_ops::sweep::LoftSection { plane: *p, segs: l.segs.clone() }).collect();
    let (matched, m) = std::thread::scope(|scope| {
        let h_match = std::thread::Builder::new()
            .stack_size(16 << 20)
            .spawn_scoped(scope, || {
                solidcore_ops::sweep::match_loft_sections(&given, 20_000).unwrap().unwrap().iter().map(|m| m.segs.len()).collect::<Vec<usize>>()
            })
            .unwrap();
        let m = measure(&loft(&secs).unwrap()).unwrap();
        (h_match.join().unwrap(), m)
    });
    assert_eq!(matched, vec![8203, 8203], "the 200 lone vertices cut the other section");
    assert!(matched.iter().sum::<usize>() > solidcraft_smlib::sweeps::MAX_CURVES);
    assert!(rel(m.volume, 40.0 * 0.001 * 10.0) < 1e-9, "{}", m.volume);
    assert!(m.bbox.min.dist(Vec3::ZERO) < 1e-9 && m.bbox.max.dist(Vec3::new(40.0, 0.001, 10.0)) < 1e-9, "{:?}", m.bbox);
}

/// A plate 3 m long and 2 mm thick with ten holes of radius `r` along a diagonal, turned by
/// `tilt` about the X axis and read back from STEP (each rim is then two half circles).
fn long_plate_with_small_holes(r: f64, tilt: f64) -> (Body, Vec<Vec3>) {
    let mut p = box_solid(Vec3::new(-1500.0, -150.0, 0.0), Vec3::new(1500.0, 150.0, 2.0)).unwrap();
    let centres: Vec<Vec3> = (0..10).map(|i| Vec3::new(-1259.3 + 271.3 * i as f64, -120.0 + 27.7 * i as f64, 0.0)).collect();
    for &c in &centres {
        let tool = cylinder(c - Vec3::Z, Vec3::Z, r, 4.0).unwrap();
        p = boolean(&p, &tool, BoolOp::Cut).unwrap().unwrap();
    }
    let shift = Vec3::new(0.0, 300.0, 300.0);
    let p = transform(&p, shift, Vec3::ZERO, Vec3::X, tilt).unwrap();
    let text = step_export(&[&p], "plate").unwrap();
    let p = step_import(&text).unwrap().bodies.remove(0).body;
    let (s, c) = tilt.det_sin_cos();
    let placed = centres.iter().map(|q| Vec3::new(q.x, q.y * c - q.z * s, q.y * s + q.z * c) + shift).collect();
    (p, placed)
}

/// A small hole in a face of a large body, divided by a boolean. The boolean's tolerance follows
/// the larger body (a few millimetres on a part a few metres long), so each half circle of the
/// hole's rim was a single chord; the rim's polygon in the face's parameters had no area, and its
/// sign, which tells a hole from a face piece, came out at random. The hole then became a face of
/// its own, inside out, and the face it was cut in was left whole: a box cut round such a hole
/// gave a piece without it, and the shared part of that piece and a pin in the hole came out
/// negative or not at all.
#[test]
fn a_box_cut_round_a_small_hole_of_a_long_plate_keeps_the_hole() {
    let plates: Vec<(f64, f64, Body, Vec<Vec3>)> = std::thread::scope(|scope| {
        let handles: Vec<_> = [(1.8_f64, 0.27_f64), (1.8_f64, 0.7_f64)]
            .into_iter()
            .map(|(r, tilt)| {
                std::thread::Builder::new()
                    .stack_size(16 << 20)
                    .spawn_scoped(scope, move || {
                        let (p, centres) = long_plate_with_small_holes(r, tilt);
                        (r, tilt, p, centres)
                    })
                    .unwrap()
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let jobs: Vec<(usize, Vec3)> = plates.iter().enumerate().flat_map(|(pi, (_, _, _, centres))| centres.iter().map(move |&q| (pi, q))).collect();
    let workers = std::thread::available_parallelism().map_or(2, usize::from).min(jobs.len()).clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                let plates = &plates;
                let jobs = &jobs;
                let next = &next;
                std::thread::Builder::new()
                    .stack_size(16 << 20)
                    .spawn_scoped(scope, move || {
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            if idx >= jobs.len() {
                                break;
                            }
                            let (pi, q) = jobs[idx];
                            let (r, tilt, p, _) = &plates[pi];
                            let g = Vec3::new(8.0, 8.0, 8.0);
                            let cut = box_solid(q - g, q + g).unwrap();
                            let piece = boolean(p, &cut, BoolOp::Intersect).unwrap().unwrap();
                            let walls =
                                (0..piece.face_count()).filter(|&i| matches!(face_surface(&piece, i), Some(FaceSurface::Cylinder { .. }))).count();
                            // Both faces of the plate in the box keep the hole: an outer loop and the rim.
                            let holed = piece.record().faces.iter().filter(|f| f.loops.len() == 2).count();
                            assert!(walls >= 1 && holed == 2, "r {r}, tilt {tilt}, hole at {q:?}: {walls} walls, {holed} faces with a hole");
                            assert!(measure(&piece).unwrap().volume > 0.0, "r {r}, tilt {tilt}, hole at {q:?}");
                        }
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// A refusal is kept with its body for every later reader: which face it names doesn't depend on
/// whether the job that found it had been stopped, whose probes would all be refused.
#[test]
fn a_stopped_job_does_not_decide_which_face_a_refusal_names() {
    let body = crate::build::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let why = solidcraft_smlib::Error::Argument;
    let plain = crate::body::refusal_of(body.record(), &why);
    assert_eq!(plain.face, None, "every face of a box is taken on its own");
    let stop = crate::Stop::new();
    stop.stop();
    let stopped = stop.within(|| crate::body::refusal_of(body.record(), &why));
    assert_eq!(stopped.face, plain.face);
}

/// Points measured against a body's faces in one call stop with the job over them: stopped at
/// the kernel's first checks the call is an error, never an answer with points left out, and
/// with no stop it measures (5 above the top of a 10 mm box, and 3-4-5 off its far edge).
#[test]
fn points_measured_in_one_call_stop_with_the_job() {
    let body = crate::build::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let faces: Vec<usize> = (0..body.face_count()).collect();
    let points = [[5.0, 5.0, 15.0], [13.0, 14.0, 5.0]];
    let whole = body.closest_to_points(&faces, &points).unwrap();
    let distances: Vec<f64> = whole.iter().map(|c| c.as_ref().unwrap().distance).collect();
    assert!((distances[0] - 5.0).abs() < 1e-9 && (distances[1] - 5.0).abs() < 1e-9, "{distances:?}");
    for checks in 1..=4 {
        let (found, spent) = crate::within_polls(checks, || body.closest_to_points(&faces, &points));
        let stopped = found.expect_err("a stopped call has no answer");
        assert!(spent && stopped.to_string().contains("ancel"), "check {checks}: {stopped}");
    }
    let stop = crate::Stop::new();
    stop.stop();
    assert!(stop.within(|| body.closest_to_points(&faces, &points)).is_err());
    let (found, spent) = crate::within_polls(u64::MAX, || body.closest_to_points(&faces, &points));
    assert!(!spent && found.unwrap().iter().all(Option::is_some));
}

/// A boss R 5 standing 10 out of a 40 x 40 x 10 block (sunk 5 into it), its axis turned 0 to 3
/// degrees off square to the block's top, its root rounded 1. Turned, the supports are a plane
/// and a cylinder not square to it: a canal round, its spine an ellipse, whose net the
/// definition's certificate cannot always prove on the offsets to rounding
/// (tangency-labs/solidcraft#14000). The round is built as with the axis square, keeping a
/// definition where it is proved and none where it is not. Square, it adds by Pappus
/// 2 pi (R + x) r^2 (1 - pi / 4), x = r (10 - 3 pi) / (12 - 3 pi). Turned by a, the corner's
/// angle round the root is 90 degrees + a cos t, so the change in its area is first order in a
/// and cancels over the turn: the round adds the square amount to within O(a^2), held to 1 %.
#[test]
fn a_round_on_a_boss_tilted_a_few_degrees_is_built() {
    let (big_r, r) = (5.0, 1.0);
    let x = r * (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI);
    let square = 2.0 * PI * (big_r + x) * r * r * (1.0 - PI / 4.0);
    let degs = [0.0_f64, 0.5, 1.0, 2.0, 3.0];
    let next = std::sync::atomic::AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(degs.len());
    std::thread::scope(|scope| {
        let degs = &degs;
        let next = &next;
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                std::thread::Builder::new()
                    .stack_size(16 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        loop {
                            let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            if i >= degs.len() {
                                break;
                            }
                            let deg = degs[i];
                            let a = deg.to_radians();
                            let block = box_solid(Vec3::new(-20.0, -20.0, 0.0), Vec3::new(20.0, 20.0, 10.0)).unwrap();
                            let boss = cylinder(Vec3::new(0.0, 0.0, 5.0), Vec3::new(a.det_sin(), 0.0, a.det_cos()), big_r, 15.0).unwrap();
                            let body = boolean(&block, &boss, BoolOp::Union).unwrap().unwrap();
                            let before = measure(&body).unwrap().volume;
                            // the root, where the wall meets the top, as a tangent chain from a point on it off the
                            // turn's plane (as the fillet command takes it)
                            let root = crate::blend::tangent_chain(&body, &[Vec3::new(5.0 * a.det_tan(), big_r, 10.0)]).unwrap();
                            let round = fillet(&body, &root, r).unwrap_or_else(|e| panic!("{deg} degrees: {e}"));
                            assert!(round.validity().is_empty(), "{deg} degrees: {:?}", round.validity());
                            let added = measure(&round).unwrap().volume - before;
                            // and meshed fine, the round's volume the same to the chord's accuracy
                            let fine = |b: &Body| b.mesh(&crate::MeshTolerance::chord(1e-4)).unwrap().measure().volume;
                            let added_fine = fine(&round) - fine(&body);
                            assert!(rel(added_fine, added) < 1e-3, "{deg} degrees: meshed {added_fine}, exact {added}");
                            // square: the closed form, to the volumes' accuracy (a difference of two of them);
                            // turned: to 1 % of the round's
                            let bound = if deg == 0.0 { 1e-9 * before } else { 1e-2 * square };
                            assert!((added - square).abs() <= bound, "{deg} degrees: adds {added}, square {square}");
                        }
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// The record edge passing nearest `p` (its exact curve sampled along its interval).
fn edge_near(b: &Body, p: Vec3) -> usize {
    let record = b.record();
    let off = |e: &solidcore_record::brep::Edge| {
        let c = solidcore_ops::eval_curve::ExactCurve::read(e.parameters()).unwrap();
        let [t0, t1] = e.interval;
        (0..=1024).filter_map(|k| c.point(t0 + (t1 - t0) * k as f64 / 1024.0)).map(|q| q.dist(p)).fold(f64::INFINITY, f64::min)
    };
    let (i, d) = record.edges.iter().map(off).enumerate().min_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
    assert!(d < 0.05, "no edge passes near {p:?} (nearest {i} at {d})");
    i
}

/// A ball of radius 12.5 resting on the origin, a 10 wide slot cut from its top down to z = 15
/// right through it: walls at x = ±5 (`walls_x`) or at y = ±5.
fn slotted_ball(walls_x: bool) -> Body {
    let ball = sphere(Vec3::new(0.0, 0.0, 12.5), 12.5).unwrap();
    let (a, b) =
        if walls_x { (Vec3::new(-5.0, -20.0, 15.0), Vec3::new(5.0, 20.0, 30.0)) } else { (Vec3::new(-20.0, -5.0, 15.0), Vec3::new(20.0, 5.0, 30.0)) };
    let slotted = boolean(&ball, &box_solid(a, b).unwrap(), BoolOp::Cut).unwrap().unwrap();
    assert!(slotted.validity().is_empty(), "{:?}", slotted.validity());
    slotted
}

/// The ball's seam (its meridian at y = 0, x > 0) ends on the slot's rim, at the top of the x = +5
/// wall's arc: that arc is two record edges, the x = -5 arc one (#16122). They are one edge each
/// to the user; nothing else joins.
#[test]
fn a_slot_arc_split_by_a_balls_seam_is_one_whole_edge() {
    let b = slotted_ball(true);
    let mesh = b.mesh(&MeshTolerance::chord(1e-3)).unwrap();
    let seams = seam_flags(&b, &mesh);
    let (top, z) = (12.5 + (12.5f64 * 12.5 - 25.0).sqrt(), 21.5376);
    let (plus_a, plus_b) = (edge_near(&b, Vec3::new(5.0, 7.0407, z)), edge_near(&b, Vec3::new(5.0, -7.0407, z)));
    assert_ne!(plus_a, plus_b, "the seam splits the x = +5 arc");
    let both = {
        let mut v = vec![plus_a, plus_b];
        v.sort_unstable();
        v
    };
    assert_eq!(whole_edge(&b, plus_a), both);
    assert_eq!(whole_edge(&b, plus_b), both);
    let minus = edge_near(&b, Vec3::new(-5.0, 0.0, top));
    assert_eq!(whole_edge(&b, minus), vec![minus]);
    let seam = edge_near(&b, Vec3::new(12.5 * 0.5f64.sqrt(), 0.0, 12.5 - 12.5 * 0.5f64.sqrt()));
    assert!(seams[seam], "the meridian at y = 0 is the seam");
    for e in [
        seam,
        edge_near(&b, Vec3::new(0.0, 12.2474, 15.0)),
        edge_near(&b, Vec3::new(0.0, -12.2474, 15.0)),
        edge_near(&b, Vec3::new(5.0, 0.0, 15.0)),
        edge_near(&b, Vec3::new(-5.0, 0.0, 15.0)),
    ] {
        assert_eq!(whole_edge(&b, e), vec![e], "edge {e}");
    }
    for e in [b.record().edges.len(), 10_000, usize::MAX] {
        assert_eq!(whole_edge(&b, e), vec![e]);
    }
}

/// [`RunningOn::whole_edge`], the table hover and picks read (#7961), gives [`whole_edge`]'s own
/// answer for every edge of bodies where pieces join (a ball's seam ending on a slot's wall arc
/// or floor arc, a slotted pin's rim, a ball cut level) and where nothing does (a box, a split
/// face's authored line), and for indices past the edges.
#[test]
fn the_running_on_table_gives_whole_edges_own_pieces() {
    let block = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let side = block.faces(0.01).unwrap().iter().position(|f| f.plane_normal.is_some_and(|n| n.dot(Vec3::X) > 0.99)).unwrap();
    let split = split_faces(&block, &[side], &SplitTool::Plane(Plane { origin: Vec3::new(0.0, 0.0, 5.0), ..Plane::XY })).unwrap();
    let pin = cylinder(Vec3::ZERO, Vec3::Z, 5.0, 10.0).unwrap();
    let slotted = boolean(&pin, &box_solid(Vec3::new(-1.0, -10.0, 9.0), Vec3::new(1.0, 10.0, 12.0)).unwrap(), BoolOp::Cut).unwrap().unwrap();
    let ball = sphere(Vec3::new(0.0, 0.0, 12.5), 12.5).unwrap();
    let topped = boolean(&ball, &box_solid(Vec3::new(-20.0, -20.0, 20.0), Vec3::new(20.0, 20.0, 30.0)).unwrap(), BoolOp::Cut).unwrap().unwrap();
    let mut gathered = 0;
    for (what, b) in [
        ("ball, walls along x", slotted_ball(true)),
        ("ball, walls along y", slotted_ball(false)),
        ("box", block),
        ("split box", split),
        ("slotted pin", slotted),
        ("ball cut level", topped),
    ] {
        let table = RunningOn::of(&b);
        let n = b.record().edges.len();
        for e in (0..n).chain([n, n + 1, usize::MAX]) {
            let want = whole_edge(&b, e);
            gathered += usize::from(want.len() > 1);
            assert_eq!(table.whole_edge(e), want, "{what}: edge {e}");
        }
    }
    assert!(gathered >= 6, "the fixtures join pieces ({gathered} edges gathered)");
}

/// The slot turned a quarter: the seam ends on the +x floor arc, whose two pieces are one edge;
/// the wall arcs are whole. The -x floor arc comes in two pieces as well, at (-12.2474, 0, 15),
/// a vertex no other edge reaches: two pieces of one edge, between the same faces, running on
/// into each other, which are one edge too.
#[test]
fn a_floor_arc_split_by_a_balls_seam_is_one_whole_edge() {
    let b = slotted_ball(false);
    let y = 2.4774;
    for x in [11.9943, -11.9943] {
        let pieces = [edge_near(&b, Vec3::new(x, y, 15.0)), edge_near(&b, Vec3::new(x, -y, 15.0))];
        assert_ne!(pieces[0], pieces[1], "the floor arc at x = {x} is two record edges");
        let mut both = pieces.to_vec();
        both.sort_unstable();
        for e in pieces {
            assert_eq!(whole_edge(&b, e), both, "x = {x}");
        }
    }
    // Nothing but the two pieces meets at the -x floor arc's middle vertex.
    let record = b.record();
    let middle = record.vertices.iter().position(|v| Vec3::from(v.point).dist(Vec3::new(-12.5 * 0.96f64.sqrt(), 0.0, 15.0)) < 1e-6).unwrap();
    assert_eq!(record.edges.iter().filter(|e| e.vertices.contains(&(middle as u32))).count(), 2);
    let top = 12.5 + (12.5f64 * 12.5 - 25.0).sqrt();
    for p in [Vec3::new(0.0, 5.0, top), Vec3::new(0.0, -5.0, top)] {
        let e = edge_near(&b, p);
        assert_eq!(whole_edge(&b, e), vec![e]);
    }
}

/// The vertices inside an edge are where its pieces run on into each other, as [`whole_edge`]
/// joins them (#18508): for the slot along y, where the ball's seam ends on the x = +5 arc,
/// at its top; for the slot along x, where it ends on the +x floor arc and the -x floor arc's
/// middle, `(±√150, 0, 15)` (the ball's section at z = 15 has radius √(12.5² − 2.5²)). A box
/// has none. Each piece of the split +5 arc runs on at the seam's end only, its other end the
/// slot's corner: [`RunningOn`] marks that one end of each.
#[test]
fn the_vertices_inside_a_balls_split_arcs_are_where_the_pieces_meet() {
    let points = |b: &Body| -> Vec<Vec3> {
        let record = b.record();
        let mut out: Vec<Vec3> = running_on_vertices(b).into_iter().map(|v| Vec3::from(record.vertices[v as usize].point)).collect();
        out.sort_by(|p, q| p.x.total_cmp(&q.x));
        out
    };
    let top = 12.5 + (12.5f64 * 12.5 - 25.0).sqrt();
    let along_y = slotted_ball(true);
    let got = points(&along_y);
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(got[0].dist(Vec3::new(5.0, 0.0, top)) < 1e-6, "{got:?}");
    let floor = 150f64.sqrt();
    let got = points(&slotted_ball(false));
    assert_eq!(got.len(), 2, "{got:?}");
    assert!(got[0].dist(Vec3::new(-floor, 0.0, 15.0)) < 1e-6 && got[1].dist(Vec3::new(floor, 0.0, 15.0)) < 1e-6, "{got:?}");
    assert!(running_on_vertices(&box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap()).is_empty());

    let ends = RunningOn::of(&along_y);
    let record = along_y.record();
    for y in [7.0407, -7.0407] {
        let piece = edge_near(&along_y, Vec3::new(5.0, y, 21.5376));
        let at_seam = record.edges[piece].vertices.map(|v| Vec3::from(record.vertices[v as usize].point).dist(Vec3::new(5.0, 0.0, top)) < 1e-6);
        assert_eq!(at_seam.iter().filter(|x| **x).count(), 1, "y = {y}");
        assert_eq!([ends.at(piece, 0), ends.at(piece, 1)], at_seam, "y = {y}");
    }
    let minus = edge_near(&along_y, Vec3::new(-5.0, 0.0, top));
    assert_eq!([ends.at(minus, 0), ends.at(minus, 1)], [false, false], "the x = -5 arc ends at the slot's corners");
    assert!(!ends.at(record.edges.len(), 0));
}

/// A real corner, two tangent arcs of different radii, and an authored split keep their edges
/// apart, each stopped by the edge that is not a seam at their vertex (the arcs' by the line
/// between their two sides); a cylinder's rim, split by the side's seams, is gathered whole and
/// the walk ends. No body built here reaches the face pair or the tangency rule alone: see
/// `runs_on`.
#[test]
fn whole_edge_keeps_corners_tangent_arcs_and_authored_splits_apart() {
    let block = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    for e in 0..block.record().edges.len() {
        assert_eq!(whole_edge(&block, e), vec![e], "box edge {e}");
    }
    // An arc of radius 10 running on tangentially into one of radius 20 at (10, 0). Their sides
    // are two surfaces, so the upright line between them is not a seam and stops the walk.
    let outline = Loop2 {
        segs: vec![
            Seg2::Arc { center: Vec2::ZERO, radius: 10.0, start: -PI / 2.0, sweep: PI / 2.0 },
            Seg2::Arc { center: Vec2::new(-10.0, 0.0), radius: 20.0, start: 0.0, sweep: PI / 2.0 },
            Seg2::Line { a: Vec2::new(-10.0, 20.0), b: Vec2::new(-10.0, -10.0) },
            Seg2::Line { a: Vec2::new(-10.0, -10.0), b: Vec2::new(0.0, -10.0) },
        ],
    };
    let cam = extrude(&Plane::XY, &[Region2 { outer: outline, holes: vec![] }], 0.0, 5.0).unwrap().pop().unwrap();
    let s = 0.5f64.sqrt();
    let small = edge_near(&cam, Vec3::new(10.0 * s, -10.0 * s, 5.0));
    let large = edge_near(&cam, Vec3::new(-10.0 + 20.0 * s, 20.0 * s, 5.0));
    assert_ne!(small, large);
    assert_eq!(whole_edge(&cam, small), vec![small]);
    assert_eq!(whole_edge(&cam, large), vec![large]);
    // Where they meet stays a vertex: nothing on the cam runs on (#18508).
    assert_eq!(running_on_vertices(&cam), Vec::<u32>::new());
    // Split Face on the block's +x side along z = 5 divides its vertical edges there.
    let side = block.faces(0.01).unwrap().iter().position(|f| f.plane_normal.is_some_and(|n| n.dot(Vec3::X) > 0.99)).unwrap();
    let split = split_faces(&block, &[side], &SplitTool::Plane(Plane { origin: Vec3::new(0.0, 0.0, 5.0), ..Plane::XY })).unwrap();
    let (low, high) = (edge_near(&split, Vec3::new(10.0, 0.0, 2.5)), edge_near(&split, Vec3::new(10.0, 0.0, 7.5)));
    assert_ne!(low, high);
    assert_eq!(whole_edge(&split, low), vec![low]);
    assert_eq!(whole_edge(&split, high), vec![high]);
    // The split's ends on the side's edges stay vertices.
    assert_eq!(running_on_vertices(&split), Vec::<u32>::new());
    // Split Face across a cylinder's side, through its axis: its rim's pieces stay apart at the
    // authored line, though the side's pieces are one surface.
    let pin = cylinder(Vec3::ZERO, Vec3::Z, 5.0, 10.0).unwrap();
    let round: Vec<usize> = (0..pin.record().faces.len())
        .filter(|f| !matches!(crate::offset::surf_of(pin.record(), *f), Some(crate::offset::Surf::Plane { .. })))
        .collect();
    let cut_pin = split_faces(&pin, &round, &SplitTool::Plane(Plane::YZ)).unwrap();
    let rim = |b: &Body| -> Vec<usize> {
        let r = b.record();
        (0..r.edges.len())
            .filter(|e| {
                crate::heal::edge_points(r, *e as u32)
                    .iter()
                    .all(|p| (p.z - 10.0).abs() < 1e-6 && ((p.x * p.x + p.y * p.y).sqrt() - 5.0).abs() < 1e-6)
            })
            .collect()
    };
    for e in rim(&cut_pin) {
        let whole = whole_edge(&cut_pin, e);
        let pts: Vec<Vec3> = whole.iter().flat_map(|w| crate::heal::edge_points(cut_pin.record(), *w as u32)).collect();
        assert!(pts.iter().all(|p| p.x >= -1e-6) || pts.iter().all(|p| p.x <= 1e-6), "rim piece {e} gathers {whole:?} across the split at x = 0");
    }
    // Where the split line crosses a rim stays a vertex; where a rim's pieces meet at the side's
    // seam is none.
    let r = cut_pin.record();
    let joins: Vec<Vec3> = running_on_vertices(&cut_pin).into_iter().map(|v| Vec3::from(r.vertices[v as usize].point)).collect();
    assert!(!joins.is_empty() && joins.iter().all(|p| p.x.abs() > 1e-6), "{joins:?}");
    // A whole rim is one closed edge, itself alone.
    let whole_rim = rim(&pin);
    assert_eq!(whole_rim.len(), 1);
    assert_eq!(whole_edge(&pin, whole_rim[0]), whole_rim);
    // A slot across the pin's top: the side's seam ends on one of the rim's two arcs, which is
    // two edges and one to the user; the other arc is one edge.
    let slotted = boolean(&pin, &box_solid(Vec3::new(-1.0, -10.0, 9.0), Vec3::new(1.0, 10.0, 12.0)).unwrap(), BoolOp::Cut).unwrap().unwrap();
    let arcs = rim(&slotted);
    assert_eq!(arcs.len(), 3, "{arcs:?}");
    let mut split: Vec<usize> = arcs.iter().copied().filter(|e| whole_edge(&slotted, *e).len() == 2).collect();
    split.sort_unstable();
    assert_eq!(split.len(), 2, "{arcs:?}");
    for e in &arcs {
        assert_eq!(whole_edge(&slotted, *e), if split.contains(e) { split.clone() } else { vec![*e] });
    }
    // The ball with its top cut off level: its rim is a closed ring of pieces meeting where the
    // seam ends. The walk gathers the ring and stops.
    let ball = sphere(Vec3::new(0.0, 0.0, 12.5), 12.5).unwrap();
    let capped = boolean(&ball, &box_solid(Vec3::new(-20.0, -20.0, 15.0), Vec3::new(20.0, 20.0, 30.0)).unwrap(), BoolOp::Cut).unwrap().unwrap();
    let r = capped.record();
    let ring: Vec<usize> = (0..r.edges.len()).filter(|e| crate::heal::edge_points(r, *e as u32).iter().all(|p| (p.z - 15.0).abs() < 1e-6)).collect();
    assert!(ring.len() >= 2, "{ring:?}");
    for &e in &ring {
        assert_eq!(whole_edge(&capped, e), ring, "ring {ring:?}");
    }
}

/// Two tubes of radius 40 mitred at a right angle on the plane x + z = 80 meet along an ellipse,
/// smooth all round, that is concave on the inside of the bend (x > 0) and convex on the outside
/// (x < 0). At (0, ±40, 80) the tubes are tangent: there the ellipse is two edges to the user,
/// each half gathered whole, so a blend can take either on its own. Each tube is revolved from
/// a profile lying where its seam is to be, the upright's through (0, 40, 80) and the level
/// one's through (0, -40, 80), so the ellipse has its vertices at the tangent points (as a part
/// another CAD made may have them) and each half ends on a seam.
#[test]
fn a_mitred_elbows_seam_is_two_edges_where_its_tubes_are_tangent() {
    let rect = |u0: f64, u1: f64, v0: f64, v1: f64| Region2 {
        outer: Loop2::polygon(&[Vec2::new(u0, v0), Vec2::new(u1, v0), Vec2::new(u1, v1), Vec2::new(u0, v1)]),
        holes: vec![],
    };
    // About the z axis, the profile on the y/z plane at y in [0, 40]: the seam at (0, 40, z).
    let up = Plane { origin: Vec3::ZERO, x: Vec3::Y, y: Vec3::Z };
    let upright = revolve(&up, &[rect(0.0, 40.0, 0.0, 120.0)], Vec2::ZERO, Vec2::Y, 2.0 * PI).unwrap().pop().unwrap();
    // About the line y = 0, z = 80 along x, the profile on z = 80 at y in [-40, 0]: the seam at
    // (x, -40, 80).
    let flat = Plane { origin: Vec3::new(0.0, 0.0, 80.0), x: Vec3::X, y: -Vec3::Y };
    let level = revolve(&flat, &[rect(-40.0, 80.0, 0.0, 40.0)], Vec2::ZERO, Vec2::X, 2.0 * PI).unwrap().pop().unwrap();
    // The side x + z >= 80, past both tubes.
    let outline = Loop2 {
        segs: vec![
            Seg2::Line { a: Vec2::new(-50.0, 130.0), b: Vec2::new(90.0, -10.0) },
            Seg2::Line { a: Vec2::new(90.0, -10.0), b: Vec2::new(90.0, 130.0) },
            Seg2::Line { a: Vec2::new(90.0, 130.0), b: Vec2::new(-50.0, 130.0) },
        ],
    };
    let plane = Plane { y: Vec3::Z, ..Plane::XZ };
    let beyond = extrude(&plane, &[Region2 { outer: outline, holes: vec![] }], -60.0, 60.0).unwrap().pop().unwrap();
    let low = boolean(&upright, &beyond, BoolOp::Cut).unwrap().unwrap();
    let high = boolean(&level, &beyond, BoolOp::Intersect).unwrap().unwrap();
    let elbow = boolean(&low, &high, BoolOp::Union).unwrap().unwrap();
    assert!(elbow.validity().is_empty(), "{:?}", elbow.validity());
    let r = elbow.record();
    let mitre: Vec<usize> =
        (0..r.edges.len()).filter(|e| crate::heal::edge_points(r, *e as u32).iter().all(|p| (p.x + p.z - 80.0).abs() < 1e-6)).collect();
    assert!(mitre.len() >= 2, "{mitre:?}");
    let mut halves = std::collections::BTreeSet::new();
    for &e in &mitre {
        let whole = whole_edge(&elbow, e);
        let pts: Vec<Vec3> = whole.iter().flat_map(|w| crate::heal::edge_points(r, *w as u32)).collect();
        assert!(pts.iter().all(|p| p.x >= -1e-6) || pts.iter().all(|p| p.x <= 1e-6), "piece {e} gathers {whole:?} past a tangent point");
        halves.insert(whole);
    }
    assert_eq!(halves.len(), 2, "{halves:?}");
    // A blend's tangent chain from either half stays on that half.
    let s = 40.0 * 0.5f64.sqrt();
    for pick in [Vec3::new(40.0, 0.0, 40.0), Vec3::new(-s, s, 80.0 + s)] {
        let chain = tangent_chain_edges(&elbow, &[pick]).unwrap();
        let pts: Vec<Vec3> = chain.iter().flat_map(|w| crate::heal::edge_points(r, *w as u32)).collect();
        assert!(pts.iter().all(|p| p.x >= -1e-6) || pts.iter().all(|p| p.x <= 1e-6), "the chain from {pick:?} is {chain:?}");
    }
    // The tangent points stay vertices.
    let joins: Vec<Vec3> = running_on_vertices(&elbow).into_iter().map(|v| Vec3::from(r.vertices[v as usize].point)).collect();
    assert!(joins.iter().all(|p| p.x.abs() > 1e-6), "{joins:?}");
}

/// A boolean looks for creases that turn over ([`crate::blend::split_crease_flips`]) only on
/// the edges it makes between faces that can touch there: a tee of unequal tubes and a rod with
/// pins have none, so their joins build no form for the look; two equal tubes crossing, and a
/// mitred elbow's ellipse, do.
#[test]
fn a_boolean_looks_for_crease_turns_only_where_its_faces_can_touch() {
    let rod = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 60.0).unwrap();
    let thin = cylinder(Vec3::new(-30.0, 0.0, 30.0), Vec3::X, 6.0, 60.0).unwrap();
    let tee = boolean(&rod, &thin, BoolOp::Union).unwrap().unwrap();
    assert!(crate::blend::crease_candidates(&tee).is_empty(), "{:?}", crate::blend::crease_candidates(&tee));
    let mut pinned = rod.clone();
    for i in 0..4 {
        let a = f64::from(i) * PI / 2.0;
        let d = Vec3::new(a.det_cos(), a.det_sin(), 0.0);
        let pin = cylinder(d * 5.0 + Vec3::Z * (10.0 + 10.0 * f64::from(i)), d, 2.5, 20.0).unwrap();
        pinned = boolean(&pinned, &pin, BoolOp::Union).unwrap().unwrap();
        assert!(crate::blend::crease_candidates(&pinned).is_empty(), "pin {i}: {:?}", crate::blend::crease_candidates(&pinned));
    }
    let equal = cylinder(Vec3::new(-30.0, 0.0, 30.0), Vec3::X, 10.0, 60.0).unwrap();
    let cross = boolean(&rod, &equal, BoolOp::Union).unwrap().unwrap();
    assert!(!crate::blend::crease_candidates(&cross).is_empty());
    let elbow =
        mitred_elbow(&cylinder(Vec3::ZERO, Vec3::Z, 40.0, 120.0).unwrap(), &cylinder(Vec3::new(80.0, 0.0, 80.0), -Vec3::X, 40.0, 120.0).unwrap());
    assert!(!crate::blend::crease_candidates(&elbow).is_empty());
}

/// Two tubes of radius 40 mitred on x + z = 80: the upright one, and the level one along x,
/// each as `upright` and `level` give them, joined.
pub(crate) fn mitred_elbow(upright: &Body, level: &Body) -> Body {
    let outline = Loop2 {
        segs: vec![
            Seg2::Line { a: Vec2::new(-50.0, 130.0), b: Vec2::new(90.0, -10.0) },
            Seg2::Line { a: Vec2::new(90.0, -10.0), b: Vec2::new(90.0, 130.0) },
            Seg2::Line { a: Vec2::new(90.0, 130.0), b: Vec2::new(-50.0, 130.0) },
        ],
    };
    let plane = Plane { y: Vec3::Z, ..Plane::XZ };
    let beyond = extrude(&plane, &[Region2 { outer: outline, holes: vec![] }], -60.0, 60.0).unwrap().pop().unwrap();
    let low = boolean(upright, &beyond, BoolOp::Cut).unwrap().unwrap();
    let high = boolean(level, &beyond, BoolOp::Intersect).unwrap().unwrap();
    boolean(&low, &high, BoolOp::Union).unwrap().unwrap()
}

/// A mitred elbow's ellipse is cut where its tubes are tangent, at (0, ±40, 80), however the
/// tubes were made: from cylinders, whose seams cut the ellipse elsewhere and whose join leaves
/// another vertex on it, or revolved with each tube's seam at one of those points. Each half,
/// rounded or chamfered alone or with the other in one blend, is one face (the tubes' seams
/// turned through one end of the half, its pieces joined), and Delete Face takes each off,
/// both together giving back the elbow. One elbow and one size: its 6 cases (the inner half, the
/// outer and both, each rounded and chamfered). The four tests below are the 24 cases together.
fn check_mitred_elbow_halves(revolved: bool, size: f64) {
    let rect = |u0: f64, u1: f64, v0: f64, v1: f64| Region2 {
        outer: Loop2::polygon(&[Vec2::new(u0, v0), Vec2::new(u1, v0), Vec2::new(u1, v1), Vec2::new(u0, v1)]),
        holes: vec![],
    };
    let up = Plane { origin: Vec3::ZERO, x: Vec3::Y, y: Vec3::Z };
    let flat = Plane { origin: Vec3::new(0.0, 0.0, 80.0), x: Vec3::X, y: -Vec3::Y };
    let (name, elbow) = if revolved {
        (
            "seams at the tangent points",
            mitred_elbow(
                &revolve(&up, &[rect(0.0, 40.0, 0.0, 120.0)], Vec2::ZERO, Vec2::Y, 2.0 * PI).unwrap().pop().unwrap(),
                &revolve(&flat, &[rect(-40.0, 80.0, 0.0, 40.0)], Vec2::ZERO, Vec2::X, 2.0 * PI).unwrap().pop().unwrap(),
            ),
        )
    } else {
        (
            "cylinders",
            mitred_elbow(&cylinder(Vec3::ZERO, Vec3::Z, 40.0, 120.0).unwrap(), &cylinder(Vec3::new(80.0, 0.0, 80.0), -Vec3::X, 40.0, 120.0).unwrap()),
        )
    };
    let elbow = &elbow;
    let mut cases = 0;
    assert!(elbow.validity().is_empty(), "{name}: {:?}", elbow.validity());
    let r = elbow.record();
    let mitre: Vec<usize> =
        (0..r.edges.len()).filter(|e| crate::heal::edge_points(r, *e as u32).iter().all(|p| (p.x + p.z - 80.0).abs() < 1e-6)).collect();
    // vertices at both tangent points
    for y in [40.0, -40.0] {
        let tip = Vec3::new(0.0, y, 80.0);
        assert!(r.vertices.iter().any(|v| Vec3::from(v.point).dist(tip) < 1e-6), "{name}: no vertex at {tip:?}");
    }
    let mids: Vec<Vec3> = mitre.iter().map(|&e| crate::heal::edge_points(r, e as u32)[2]).collect();
    let volume = measure(elbow).unwrap().volume;
    for (what, picks, rounds) in [
        ("inner", mids.iter().copied().filter(|p| p.x > 1e-6).collect::<Vec<_>>(), 1),
        ("outer", mids.iter().copied().filter(|p| p.x < -1e-6).collect(), 1),
        ("both", mids.clone(), 2),
    ] {
        for (kind, blended) in [("fillet", fillet(elbow, &picks, size)), ("chamfer", chamfer(elbow, &picks, size / 2.0))] {
            let at = format!("{name}, {what} {kind} of {size}");
            let b = blended.unwrap_or_else(|e| panic!("{at}: {e}"));
            assert!(b.validity().is_empty(), "{at}: {:?}", b.validity());
            let made: Vec<usize> = b
                .history()
                .unwrap_or_else(|| panic!("{at}: no history"))
                .faces
                .iter()
                .enumerate()
                .filter(|(_, f)| f.change == crate::history::Change::Generated)
                .map(|(i, _)| i)
                .collect();
            assert_eq!(made.len(), rounds, "{at}: {made:?}");
            for f in &made {
                let healed = delete_faces(&b, &[*f]).unwrap_or_else(|e| panic!("{at}, deleting face {f}: {e}"));
                assert!(healed.validity().is_empty(), "{at}, deleting face {f}: {:?}", healed.validity());
            }
            let healed = delete_faces(&b, &made).unwrap_or_else(|e| panic!("{at}, deleting all: {e}"));
            let got = measure(&healed).unwrap().volume;
            assert!(rel(got, volume) < 1e-6, "{at}, deleting all: volume {got}, the elbow's {volume}");
            cases += 1;
        }
    }
    assert_eq!(cases, 6);
}

#[test]
fn a_mitred_elbows_halves_are_blended_by_5_and_deleted_as_one_face_each() {
    check_mitred_elbow_halves(false, 5.0);
}

#[test]
fn a_mitred_elbows_halves_are_blended_by_12_and_deleted_as_one_face_each() {
    check_mitred_elbow_halves(false, 12.0);
}

#[test]
fn a_revolved_mitred_elbows_halves_are_blended_by_5_and_deleted_as_one_face_each() {
    check_mitred_elbow_halves(true, 5.0);
}

#[test]
fn a_revolved_mitred_elbows_halves_are_blended_by_12_and_deleted_as_one_face_each() {
    check_mitred_elbow_halves(true, 12.0);
}

/// A round built fast and not proved stays unchecked through a boolean whose result has its
/// edges cut where their crease turns over (a mitre between two tubes): the cut rebuilds the
/// body, and the faces' certainty goes with them.
#[test]
fn a_crease_cut_keeps_an_operands_unchecked_round_unchecked() {
    use crate::rigor::{Rigor, with_rigor};
    // a tee low down on the upright tube, its quartic edge rounded fast
    let post = cylinder(Vec3::ZERO, Vec3::Z, 40.0, 120.0).unwrap();
    let arm = cylinder(Vec3::new(0.0, 0.0, 20.0), Vec3::Y, 15.0, 70.0).unwrap();
    let tee = boolean(&post, &arm, BoolOp::Union).unwrap().unwrap();
    let level = cylinder(Vec3::new(80.0, 0.0, 80.0), -Vec3::X, 40.0, 120.0).unwrap();
    let (upright, elbow) = with_rigor(Rigor::Fast, || {
        let upright = fillet(&tee, &[Vec3::new(0.0, 40.0, 35.0)], 2.0).unwrap();
        let elbow = mitred_elbow(&upright, &level);
        (upright, elbow)
    });
    assert!(!upright.unchecked_faces().is_empty(), "the round comes back unchecked");
    let r = elbow.record();
    for y in [40.0, -40.0] {
        let tip = Vec3::new(0.0, y, 80.0);
        assert!(r.vertices.iter().any(|v| Vec3::from(v.point).dist(tip) < 1e-6), "the mitre's edge is cut at {tip:?}");
    }
    let unchecked = elbow.unchecked_faces();
    assert_eq!(unchecked.len(), upright.unchecked_faces().len(), "the round's faces stay unchecked: {unchecked:?}");
    let blends = crate::rigor::blend_face_indices(r);
    assert!(unchecked.iter().all(|f| blends.contains(f)), "unchecked {unchecked:?}, blend faces {blends:?}");
}

/// A round larger than a narrow concave round on its tangent chain is refused at once, naming
/// that round's radius. A stem whose outline has three slight inward kinks (3, 5 and 9 degrees
/// where its arcs meet) is joined into a bulged bar and its six corners are rounded at 2: at the
/// kinks those rounds are concave faces 0.1 to 0.3 mm wide. A ball of 8 or of 5 does not roll
/// inside a round of 2, so the round of the stem's foot does not fit them. The kernel found no
/// ball on those three edges and let them pass; it went on for 18 s to refuse two of the chain's
/// bands as overlapping, with 0.158 mm as the radius that fits.
#[test]
fn a_foot_round_wider_than_a_narrow_concave_round_on_its_chain_is_refused_naming_it() {
    let bar_plane = Plane { origin: Vec3::new(0.0, 0.0, 3.0), x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
    let bar_loop = Loop2 {
        segs: vec![
            Seg2::Line { a: Vec2::new(-30.0, 0.0), b: Vec2::new(30.0, 0.0) },
            Seg2::Line { a: Vec2::new(30.0, 0.0), b: Vec2::new(30.0, 17.5) },
            // from (30, 17.5) through (0, 22.5) to (-30, 17.5)
            Seg2::Arc { center: Vec2::new(0.0, -70.0), radius: 92.5, start: 1.240498971965643, sweep: 0.6605947096585074 },
            Seg2::Line { a: Vec2::new(-30.0, 17.5), b: Vec2::new(-30.0, 0.0) },
        ],
    };
    let bar = revolve(&bar_plane, &[Region2 { outer: bar_loop, holes: vec![] }], Vec2::ZERO, Vec2::new(1.0, 0.0), 2.0 * PI).unwrap().remove(0);
    // The stem's outline: five arcs and a line, corner to corner, each arc given by the three
    // points the sketch drew it through (its start, a point on it, its end).
    let corners = [[21.54, -6.4], [13.71, 13.47], [-12.17, 14.52], [-21.5, -5.01], [-15.57, -15.06], [13.88, -15.91]];
    let segs = vec![
        // through (18.8, 4)
        Seg2::Arc {
            center: Vec2::new(-23.764857456221563, -12.77514513750452),
            radius: 45.75120309514059,
            start: 0.13979868890741112,
            sweep: 0.4711554890184193,
        },
        // through (0.94, 17.9)
        Seg2::Arc {
            center: Vec2::new(-0.020515226704094107, -5.489318159144774),
            radius: 23.409032304869626,
            start: 0.9440065846664395,
            sweep: 1.1724802229343485,
        },
        // through (-17.68, 5.16)
        Seg2::Arc {
            center: Vec2::new(39.13116330153082, -21.98152348199092),
            radius: 62.96165954449315,
            start: 2.5231805421562297,
            sweep: 0.3454829737892329,
        },
        // through (-20.99, -11.41)
        Seg2::Arc {
            center: Vec2::new(-14.535971623535861, -7.675374301250519),
            radius: 7.456668920769142,
            start: 2.7760583061845803,
            sweep: 1.7972107229845715,
        },
        Seg2::Line { a: Vec2::new(-15.57, -15.06), b: Vec2::new(13.88, -15.91) },
        // through (20.24, -13.18)
        Seg2::Arc {
            center: Vec2::new(14.49239208224037, -8.563320015768795),
            radius: 7.372159171714493,
            start: -1.6539603698181953,
            sweep: 1.9517884128893068,
        },
    ];
    let stem_plane = Plane { origin: Vec3::new(0.0, 0.0, 65.0), ..Plane::XY };
    let stem = extrude(&stem_plane, &[Region2 { outer: Loop2 { segs }, holes: vec![] }], -55.0, 0.0).unwrap().remove(0);
    let body = boolean(&bar, &stem, BoolOp::Union).unwrap().unwrap();
    let picks: Vec<Vec3> = corners.iter().map(|c| Vec3::new(c[0], c[1], 45.0)).collect();
    let body = fillet(&body, &picks, 2.0).unwrap();
    let chain = tangent_chain(&body, &[Vec3::new(-0.85, -15.48, 19.32)]).unwrap();
    assert_eq!(chain.len(), 14, "the foot: six sides, six corner rounds and the bar's seam twice");
    // solidcore's estimate is the narrow round's own 2 mm, which is itself refused there: the
    // refusal keeps that geometric upper bound but names no usable fit.
    // All 5 fillet calls read `&body` and `&chain` independently; `with_estimated_sizes` is thread-local.
    let jobs: [(f64, bool, bool); 5] = [(8.0, true, false), (8.0, false, false), (5.0, true, false), (5.0, false, false), (2.0, false, true)];
    let workers = std::thread::available_parallelism().map_or(2, usize::from).min(jobs.len()).max(1);
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                std::thread::Builder::new()
                    .stack_size(8 << 20)
                    .spawn_scoped(scope, || {
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(&(r, estimated_only, plain_check)) = jobs.get(idx) else { break };
                            let start = std::time::Instant::now();
                            if estimated_only {
                                let estimated = solidcore_ops::with_estimated_sizes(|| fillet(&body, &chain, r));
                                eprintln!("foot round r {r}: estimate alone {:?}", start.elapsed());
                                assert!(matches!(estimated, Err(KernelError::TooLarge(_))), "{r}");
                            } else if plain_check {
                                assert!(matches!(fillet(&body, &chain, r), Err(KernelError::TooLarge(_))), "2 mm itself is refused");
                            } else {
                                let refused = fillet(&body, &chain, r);
                                eprintln!("foot round r {r}: with its one build {:?}", start.elapsed());
                                let Err(KernelError::TooLarge(why)) = refused else { panic!("{r}: refused as too large") };
                                assert!(why.contains("the rolling ball does not fit a face it rolls on"), "{r}: {why}");
                                assert_eq!(named_fit(&why), None, "{r}: {why}");
                                assert!(why.contains("the geometry limits the radius to 2 mm"), "{r}: {why}");
                            }
                        }
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// Issue #19602: Boolean cut of a block with a 3.6° tilted jamb less a cylinder.
/// When the cylinder cut creates partition faces in void space outside the material
/// solid, SMLib export must omit void-void boundary faces without error.
#[test]
fn test_issue_19602_tilted_jamb_block_cylinder_cut() {
    let planes = [
        [-0.99812, -0.0561, -0.02475, 1.3166],
        [1., 0., 0., 4.7812],
        [0., 0., -1., -8.5],
        [0., 0., 1., 27.52],
        [0., -1., 0., -2.],
        [0., 1., 0., 9.5],
        [1., 0., 0., 60.],
        [-1., 0., 0., 60.],
        [0., 1., 0., 60.],
        [0., -1., 0., 60.],
        [0., 0., 1., 60.],
        [0., 0., -1., 60.],
    ];
    let hs: Vec<HalfSpace> = planes
        .iter()
        .map(|&[a, b, c, d]: &[f64; 4]| {
            let k = (a * a + b * b + c * c).sqrt();
            HalfSpace { n: Vec3::new(a / k, b / k, c / k), d: d / k }
        })
        .collect();
    let block = convex_polyhedron(&hs).expect("block polyhedron must build");
    let a = [-0.05545f64, 1., -0.02618];
    let k = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    let arch = cylinder(Vec3::new(2.392, 2.0057, 27.5982), Vec3::new(a[0] / k, a[1] / k, a[2] / k), 4.5, 8.).expect("cylinder must build");
    let r = boolean(&block, &arch, BoolOp::Cut);
    assert!(r.is_ok(), "{r:?}");
    let solid = r.unwrap().expect("cut should produce a non-empty solid");
    assert!(solid.validity().is_empty(), "{:?}", solid.validity());
    // The volume the two share, integrated over 1500 x 1500 cells of (y, z), is 202.910; their
    // intersection once came back as the whole cylinder, 508.938.
    let taken = measure(&block).unwrap().volume - measure(&solid).unwrap().volume;
    assert!(rel(taken, 202.910) < 1e-4, "{taken}");
    if let Ok(common) = boolean(&block, &arch, BoolOp::Intersect) {
        let common = common.map_or(0.0, |b| measure(&b).unwrap().volume);
        assert!(rel(common, 202.910) < 1e-4, "{common}");
    }
}

#[test]
fn iso_line_crosses_a_quadratic_trim_twice_within_one_sample_step() {
    use solidcore_record::brep as b;
    let tol = 1e-7;
    let c: f64 = 33.0 / 128.0;
    let r: f64 = 1.0 / 256.0;
    // The bottom trim is y = 1000 ((t - c)^2 - r^2), x = 1000 t.
    // Its two roots are strictly between adjacent samples 16/64 and 17/64.
    let y0 = 1000.0 * (c * c - r * r);
    let y1 = 1000.0 * ((1.0 - c) * (1.0 - c) - r * r);
    let uv = [[0.0, y0], [1000.0, y1], [1000.0, 900.0], [0.0, 900.0]];
    let xyz = |p: [f64; 2]| [p[0], p[1], 0.0];
    let mut edges = vec![];
    let mut oriented = vec![];
    for i in 0..4 {
        let next = (i + 1) % 4;
        let points = if i == 0 { vec![uv[i], [500.0, y0 - 1000.0 * c], uv[next]] } else { vec![uv[i], uv[next]] };
        let knots: Vec<f64> = [vec![0.0; points.len()], vec![1.0; points.len()]].concat();
        edges.push(b::Edge {
            curve: b::Curve::Spline { knots: knots.clone(), points: points.iter().copied().map(xyz).collect() },
            nurbs: None,
            interval: [0.0, 1.0],
            vertices: [i as u32, next as u32],
            tolerance: tol,
            uses: vec![b::EdgeUseRef { face: 0, r#loop: 0, position: i as u32, upper: false }],
        });
        oriented.push(b::OrientedEdge { edge: i as u32, forward: true, pcurve: b::Curve2::Spline { points, knots }.into() });
    }
    let record = b::Brep {
        version: b::VERSION,
        tolerance: tol,
        regions: vec![b::Region { shells: vec![0], void: false }],
        shells: vec![b::Shell::Faces { faces: vec![b::OrientedFace { face: 0, forward: true }], wires: vec![] }],
        faces: vec![b::Face {
            surface: b::Surface::Plane { origin: [0.0; 3], u_axis: [1.0, 0.0, 0.0], v_axis: [0.0, 1.0, 0.0] },
            nurbs: None,
            domain: [[0.0, 1000.0], [-1.0, 900.0]],
            loops: vec![b::Loop::Edges { edges: oriented }],
        }],
        edges,
        vertices: uv.map(|p| b::Vertex { point: xyz(p), tolerance: tol }).to_vec(),
    };
    let mut rational = record.clone();
    // Weights 1, 2, 4 reparameterize the same parabola by t = 2s/(1+s).
    let b::Loop::Edges { edges: boundary } = &mut rational.faces[0].loops[0] else { panic!("edge loop") };
    let b::Curve2::Spline { knots, points } = &*boundary[0].pcurve else { panic!("quadratic trim") };
    let h: Vec<_> = points.iter().zip([1.0, 2.0, 4.0]).map(|(p, w)| [p[0] * w, p[1] * w, w]).collect();
    rational.edges[0].curve = b::Curve::RationalSpline { knots: knots.clone(), homogeneous: h.iter().map(|&[x, y, w]| [x, y, 0.0, w]).collect() };
    boundary[0].pcurve = b::Curve2::RationalSpline { knots: knots.clone(), homogeneous: h }.into();
    for data in [record, rational] {
        let body = Body::from_record(data).unwrap();
        for y in [1.0, 0.0] {
            let pieces = iso_curves(&body, 0, Vec3::new(1000.0 * c, y, 0.0), true).unwrap();
            let half = 1000.0 * (r * r + y / 1000.0).sqrt();
            assert_eq!(pieces.len(), 1);
            let b::Curve::Line { start, end } = pieces[0].0 else { panic!("expected a line") };
            assert!((start[0] - (1000.0 * c - half)).abs() < 1e-7 && (end[0] - (1000.0 * c + half)).abs() < 1e-7);
        }
        assert!(iso_curves(&body, 0, Vec3::new(1000.0 * c, -0.02, 0.0), true).is_err());
        let boundary = iso_curves(&body, 0, Vec3::new(500.0, 900.0, 0.0), true).unwrap();
        assert_eq!(boundary.len(), 1);
        let b::Curve::Line { start, end } = boundary[0].0 else { panic!("expected the upper boundary") };
        assert_eq!((start, end), ([0.0, 900.0, 0.0], [1000.0, 900.0, 0.0]));
    }
}

#[test]
fn iso_line_across_a_round_hole_stops_at_both_sides() {
    use solidcore_ops::eval_curve::ExactCurve;
    use solidcore_ops::eval_surface::ExactSurface;
    let region = Region2 { outer: rect(40.0, 30.0).outer, holes: vec![Loop2::circle(Vec2::new(20.0, 15.0), 5.0).reversed()] };
    let body = extrude(&Plane::XY, &[region], 0.0, 5.0).unwrap().pop().unwrap();
    let (fi, face) = body.record().faces.iter().enumerate().find(|(_, f)| f.loops.len() == 2).unwrap();
    let surface = ExactSurface::new(face.parameters()).unwrap();
    let center = Vec3::new(20.0, 15.0, surface.point([0.0, 0.0]).unwrap().z);
    let uv = surface.project(center, None, 1e-7).unwrap();
    let dir = surface.partials(uv[0], uv[1]).unwrap()[1][0].normalized().unwrap();
    let sections = iso_curves(&body, fi, center + dir * 8.0, true).unwrap();
    assert_eq!(sections.len(), 2);
    for ((curve, range), end) in sections.iter().zip([1, 0]) {
        let point = ExactCurve::read(curve).unwrap().point(range[end]).unwrap();
        assert!((point.dist(center) - 5.0).abs() < 1e-7);
    }
}

#[test]
fn ray_meets_exact_bounds_culls_misses_and_keeps_hits_for_solid_and_mesh() {
    let solid = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    assert!(solid.ray_meets_exact_bounds(Vec3::new(5.0, 5.0, 50.0), Vec3::new(0.0, 0.0, -1.0)));
    assert!(solid.ray_meets_exact_bounds(Vec3::new(5.0, 5.0, 5.0), Vec3::X));
    assert!(!solid.ray_meets_exact_bounds(Vec3::new(5.0, 5.0, 50.0), Vec3::Z));
    assert!(!solid.ray_meets_exact_bounds(Vec3::new(25.0, 5.0, 50.0), Vec3::new(0.0, 0.0, -1.0)));

    let mesh = mesh_body(&[Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), Vec3::new(0.0, 10.0, 0.0)], &[[0, 1, 2]]).unwrap();
    assert!(mesh.ray_meets_exact_bounds(Vec3::new(2.0, 2.0, 10.0), Vec3::new(0.0, 0.0, -1.0)));
    assert!(!mesh.ray_meets_exact_bounds(Vec3::new(25.0, 2.0, 10.0), Vec3::new(0.0, 0.0, -1.0)));
}

/// #24499: the box entry is the distance along the ray to the padded exact box, never beyond the
/// ray's hit on the body, 0 from inside, and `None` exactly where the ray misses the box.
#[test]
fn ray_bounds_entry_is_never_beyond_the_hit() {
    let solid = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let down = (Vec3::new(5.0, 5.0, 50.0), Vec3::new(0.0, 0.0, -4.0));
    let entry = solid.ray_bounds_entry(down.0, down.1).unwrap();
    let hit = solid.fire_ray(down.0, down.1).unwrap().unwrap();
    assert!(entry <= hit.depth && hit.depth - entry < 1e-2, "{entry} {}", hit.depth);
    assert_eq!(solid.ray_bounds_entry(Vec3::new(5.0, 5.0, 5.0), Vec3::X), Some(0.0));
    for (o, d) in [(Vec3::new(5.0, 5.0, 50.0), Vec3::Z), (Vec3::new(25.0, 5.0, 50.0), Vec3::new(0.0, 0.0, -1.0)), down] {
        assert_eq!(solid.ray_bounds_entry(o, d).is_some(), solid.ray_meets_exact_bounds(o, d), "{o} {d}");
    }
}

/// #7961 review: a body whose exact box is not measured yet culls rays with its loose box (its
/// vertices', edges' and faces' own boxes, grown by tolerance), and gets the same hits as with the
/// exact box. Each shape is built twice: one copy is fired at fresh, the other after its exact box
/// is measured. A sphere, a torus, and a loft through circles of radius 5, 12 and 5 whose side
/// bulges 7 mm past its end edges; the rays pass through each, graze each bulge just inside and
/// just outside, and miss. The loose box must hold the exact one, the fresh copy must still have
/// no exact box after firing (so it was the loose box that culled), and the loft's loose box must
/// differ from its exact one (so that path is reached).
#[test]
fn rays_culled_by_the_loose_box_hit_what_the_exact_box_lets_through() {
    let loft_of = || {
        loft(&[
            (Plane::XY, Loop2::circle(Vec2::ZERO, 5.0)),
            (Plane::XY.offset(10.0), Loop2::circle(Vec2::ZERO, 12.0)),
            (Plane::XY.offset(20.0), Loop2::circle(Vec2::ZERO, 5.0)),
        ])
        .unwrap()
    };
    let x = Vec3::X;
    let down = Vec3::new(0.0, 0.0, -1.0);
    // (shape, its two copies, rays as (origin, direction))
    let cases: Vec<(&str, Body, Body, Vec<(Vec3, Vec3)>)> = vec![
        (
            "sphere",
            sphere(Vec3::ZERO, 10.0).unwrap(),
            sphere(Vec3::ZERO, 10.0).unwrap(),
            vec![
                (Vec3::new(-50.0, 0.0, 0.0), x),
                (Vec3::new(-50.0, 9.99, 0.0), x),
                (Vec3::new(-50.0, 10.01, 0.0), x),
                // off the pole: a ray through it meets the face where its normal is not defined,
                // and fails there with or without the loose box
                (Vec3::new(1.0, 2.0, 50.0), down),
                (Vec3::new(30.0, 30.0, 50.0), down),
            ],
        ),
        (
            "torus",
            torus(Vec3::ZERO, 10.0, 3.0).unwrap(),
            torus(Vec3::ZERO, 10.0, 3.0).unwrap(),
            vec![
                (Vec3::new(-50.0, 10.0, 2.99), x),
                (Vec3::new(-50.0, 10.0, 3.01), x),
                (Vec3::new(12.99, 0.0, 50.0), down),
                (Vec3::new(13.01, 0.0, 50.0), down),
                (Vec3::new(0.0, 0.0, 50.0), down),
            ],
        ),
        (
            "bulging loft",
            loft_of(),
            loft_of(),
            vec![
                (Vec3::new(-50.0, 0.0, 10.0), x),
                (Vec3::new(-50.0, 11.9, 10.0), x),
                (Vec3::new(-50.0, 12.1, 10.0), x),
                (Vec3::new(11.0, 0.0, 50.0), down),
                (Vec3::new(30.0, 0.0, 50.0), down),
            ],
        ),
    ];
    let mut loose_differs = false;
    for (name, fresh, measured, rays) in &cases {
        assert!(!fresh.has_cached_bounds(), "{name}: the fresh copy has no exact box yet");
        let loose = fresh.ray_box().expect("a loose box");
        let exact = measured.exact_bounds().unwrap();
        let holds = |v: f64, lo: f64, hi: f64| v >= lo - 1e-9 && v <= hi + 1e-9;
        for (e, l, h) in [
            (exact.min.x, loose.min.x, loose.max.x),
            (exact.max.x, loose.min.x, loose.max.x),
            (exact.min.y, loose.min.y, loose.max.y),
            (exact.max.y, loose.min.y, loose.max.y),
            (exact.min.z, loose.min.z, loose.max.z),
            (exact.max.z, loose.min.z, loose.max.z),
        ] {
            assert!(holds(e, l, h), "{name}: the loose box {loose:?} holds the exact one {exact:?}");
        }
        loose_differs |= loose != exact;
        let by_loose = crate::ray_pick::fire_rays_at(&[fresh], rays, true);
        let by_exact = crate::ray_pick::fire_rays_at(&[measured], rays, true);
        assert!(fresh.cached_bounds().is_none(), "{name}: firing left the fresh copy on its loose box");
        assert_eq!(by_loose, by_exact, "{name}: the same hits with the loose box as with the exact one");
        // A failed firing is listed as a hit with its error: equal errors would pass the
        // comparison above, so every answer must be a real intersection.
        assert!(by_loose.iter().flatten().all(|h| h.hit.is_ok()), "{name}: every ray answered without an error: {by_loose:?}");
        let hits = by_loose.iter().filter(|h| h.iter().any(|h| h.hit.is_ok())).count();
        assert!(hits >= 2 && hits < rays.len(), "{name}: some rays hit and some miss ({hits} of {})", rays.len());
    }
    assert!(loose_differs, "at least one loose box is not the exact box, so the loose path is reached");
}

/// #24499: rays fired at a body together answer each as fired alone, in order: a face, an edge, a
/// miss, a ray that is no ray (its own error, the others still answered), a ray from inside.
#[test]
fn rays_fired_together_at_a_body_answer_as_each_alone() {
    let solid = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let rays = [
        (Vec3::new(3.0, 4.0, 20.0), Vec3::new(0.0, 0.0, -2.0)),
        (Vec3::new(10.0, 5.0, 20.0), Vec3::new(0.0, 0.0, -1.0)),
        (Vec3::new(30.0, 5.0, 20.0), Vec3::new(0.0, 0.0, -1.0)),
        (Vec3::new(3.0, 4.0, 20.0), Vec3::ZERO),
        (Vec3::new(5.0, 5.0, 5.0), Vec3::X),
    ];
    let together = solid.fire_rays(&rays);
    let alone: Vec<_> = rays.iter().map(|&(o, d)| solid.fire_ray(o, d)).collect();
    assert_eq!(together, alone);
    assert!(matches!(together[3], Err(KernelError::Invalid(_))), "{:?}", together[3]);
    assert!(together[0].as_ref().is_ok_and(|h| h.is_some_and(|h| (h.depth - 10.0).abs() < 1e-9)), "{:?}", together[0]);
    assert!(together[1].as_ref().is_ok_and(|h| h.is_some_and(|h| h.edge.is_some())), "{:?}", together[1]);
    assert_eq!(together[2], Ok(None));
    assert!(solid.fire_rays(&[]).is_empty());
}

/// #24499: the faces a ray's hit reads, kept with the body, share the body's record rather than
/// copy it: the kept faces' record is the body's own, and a clone of the body (which shares the
/// record) shares them too.
#[test]
fn the_faces_a_ray_reads_share_the_bodys_record() {
    let solid = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    assert!(solid.fire_ray(Vec3::new(3.0, 4.0, 20.0), Vec3::new(0.0, 0.0, -1.0)).is_ok_and(|h| h.is_some()));
    let kept = solid.ray_faces().unwrap();
    assert!(std::sync::Arc::ptr_eq(&kept.0.rec, solid.record.arc()), "the kept faces copied the record");
    assert!(std::sync::Arc::ptr_eq(&kept, &solid.clone().ray_faces().unwrap()));
}

/// #28834: `nearest_edge` is `nearest_edge_on_lines` on the polylines it samples, to the bit, on a
/// plate with four holes at random points (fixed seed) and at the limits (a vertex several edges
/// meet at, NaN, infinite, 1e300), at several chords; polylines with no segment give none.
#[test]
fn nearest_edge_is_the_scan_of_its_own_polylines() {
    let holes = (0..4u8).map(|k| Loop2::circle(Vec2::new(10.0 + 13.0 * f64::from(k), 20.0), 3.0).reversed()).collect();
    let plate = extrude(&Plane::XY, &[Region2 { outer: rect(60.0, 40.0).outer, holes }], 0.0, 10.0).unwrap().pop().unwrap();
    let mut seed = 28834u64;
    let mut next = move || {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 40) as f64 / f64::from(1u32 << 24)
    };
    let mut points: Vec<Vec3> = (0..30).map(|_| Vec3::new(next() * 80.0 - 10.0, next() * 60.0 - 10.0, next() * 20.0 - 5.0)).collect();
    points.extend([Vec3::ZERO, Vec3::new(f64::NAN, 0.0, 0.0), Vec3::new(f64::INFINITY, 1.0, 0.0), Vec3::new(1e300, 1e300, 1e300)]);
    let bits = |a: Option<(usize, f64)>| a.map(|(e, d)| (e, d.to_bits()));
    for tol in [0.05, 1e-3, 2.0, f64::NAN] {
        let lines = plate.edge_polylines(tol).unwrap();
        for &p in &points {
            assert_eq!(bits(plate.nearest_edge(p, tol).unwrap()), bits(Body::nearest_edge_on_lines(&lines, p)), "{p:?} at {tol}");
        }
    }
    assert_eq!(Body::nearest_edge_on_lines(&[], Vec3::ZERO), None);
    assert_eq!(Body::nearest_edge_on_lines(&[vec![], vec![Vec3::X]], Vec3::ZERO), None);
}

/// #24499: a grid of rays through boxes that overlap along the rays, two of them sharing a top
/// face: every hit and every error of firing each ray at each body alone is what `fire_rays_at`
/// lists without `nearest`, in the bodies' order. With `nearest`, its nearest hit (the lowest
/// body at a tie) is the one of that whole list, and some rays are fired at fewer bodies.
#[test]
fn rays_at_many_bodies_give_the_brute_force_hits() {
    let boxes = [
        box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap(),
        box_solid(Vec3::new(0.0, 0.0, 20.0), Vec3::new(10.0, 10.0, 30.0)).unwrap(),
        box_solid(Vec3::new(5.0, 0.0, 15.0), Vec3::new(15.0, 10.0, 25.0)).unwrap(),
        // Its top is the second box's: a ray down meets both at one depth.
        box_solid(Vec3::new(0.0, 0.0, 5.0), Vec3::new(10.0, 10.0, 30.0)).unwrap(),
        box_solid(Vec3::new(40.0, 40.0, 0.0), Vec3::new(50.0, 50.0, 10.0)).unwrap(),
    ];
    let bodies: Vec<&Body> = boxes.iter().collect();
    let mut rays = Vec::new();
    for x in [2.5, 7.5, 12.5, 45.0, 60.0] {
        for y in [2.5, 7.5, 45.0] {
            rays.push((Vec3::new(x, y, 100.0), Vec3::new(0.0, 0.0, -3.0)));
            rays.push((Vec3::new(x, y, -100.0), Vec3::new(0.0, 0.0, 1.0)));
        }
    }
    rays.push((Vec3::new(-50.0, 5.0, 22.0), Vec3::X));
    let every = fire_rays_at(&bodies, &rays, false);
    let near = fire_rays_at(&bodies, &rays, true);
    assert_eq!(every.len(), rays.len());
    assert_eq!(near.len(), rays.len());
    // The nearest hit of a list in the bodies' order, the first at a tie (as view.pick takes it).
    let first = |list: &[BodyRayHit]| -> Option<(usize, f64)> {
        list.iter().filter_map(|h| h.hit.as_ref().ok().map(|p| (h.body, p.depth))).fold(None, |best: Option<(usize, f64)>, (b, t)| match best {
            Some((_, bt)) if bt <= t => best,
            _ => Some((b, t)),
        })
    };
    let mut fewer = false;
    for (i, &(o, d)) in rays.iter().enumerate() {
        let brute: Vec<BodyRayHit> = bodies
            .iter()
            .enumerate()
            .filter_map(|(b, body)| match body.fire_ray(o, d) {
                Ok(None) => None,
                Ok(Some(p)) => Some(BodyRayHit { body: b, hit: Ok(p) }),
                Err(e) => Some(BodyRayHit { body: b, hit: Err(e) }),
            })
            .collect();
        assert_eq!(every[i], brute, "ray {i}");
        assert_eq!(first(&near[i]), first(&brute), "ray {i}");
        assert!(near[i].iter().all(|h| brute.contains(h)), "ray {i}");
        fewer |= near[i].len() < brute.len();
    }
    assert!(fewer, "a nearest hit leaves out the bodies behind it");
    // Straight down at (2.5, 2.5): the second and fourth boxes' tops at depth 70, both listed.
    let down: Vec<usize> = near[0].iter().map(|h| h.body).collect();
    assert_eq!(down, [1, 3], "{:?}", near[0]);
    assert!(first(&near[0]).is_some_and(|(b, t)| (b == 1 || b == 3) && (t - 70.0).abs() < 1e-9), "{:?}", near[0]);
}

/// #21519: a panic the mesher catches is one a crash report marks recovered. Two loops with
/// corners 1e-9 apart stop the triangulation library on an assertion; the mesher's own guard
/// catches it and returns an internal error, but the crash reports read [`guarded`], which did
/// not count the mesher's guard, so a caught panic was reported as a crash.
#[test]
fn a_panic_the_mesher_catches_counts_as_guarded() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let loops = vec![
        vec![
            [1.999999999609, 4.000000000408],
            [2.999999999249, 5.77e-10],
            [1.000000000478, 2.000000000614],
            [1.000000000991, 1.000000000228],
            [2.000000000482, 3.99999999949],
            [1.999999999672, -9.53e-10],
            [3.000000000364, 0.99999999994],
            [-1.05e-10, 3.999999999914],
            [1.999999999286, 1.000000000788],
        ],
        vec![
            [4.000000000261, 1.999999999246],
            [1.999999999553, -4.57e-10],
            [1.999999999469, 1.000000000877],
            [3.999999999666, 2.000000000137],
            [3.76e-10, 2.99999999915],
            [4.000000000737, 3.000000000668],
            [1.000000000447, 1.000000000422],
            [0.999999999585, 0.999999999164],
            [0.999999999585, 3.000000000598],
        ],
    ];
    let me = std::thread::current().id();
    let (panics, unguarded) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (p, u) = (panics.clone(), unguarded.clone());
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |_| {
        if std::thread::current().id() == me {
            p.fetch_add(1, Ordering::SeqCst);
            if !guarded() {
                u.fetch_add(1, Ordering::SeqCst);
            }
        }
    }));
    let result = solidcore_tess::triangulate_planar(&loops);
    std::panic::set_hook(prev);
    assert!(matches!(&result, Err(solidcore_tess::TessError::Internal(m)) if m.contains("previous_region")), "{result:?}");
    assert_eq!(panics.load(Ordering::SeqCst), 1, "the triangulation library panics once");
    assert_eq!(unguarded.load(Ordering::SeqCst), 0, "the panic is inside a guard the crash reports see");
}

/// A curve chain picked by edge index walks from that edge, even where a picked point would be
/// ambiguous: every edge of a box (each a chain of its own) at the corner all three share, and an
/// index the body does not have is refused.
#[test]
fn a_curve_chain_by_edge_index_starts_from_that_edge() {
    let b = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap();
    let at_corner: Vec<usize> = [Vec3::new(5.0, 0.0, 0.0), Vec3::new(0.0, 10.0, 0.0), Vec3::new(0.0, 0.0, 15.0)].map(|p| edge_near(&b, p)).to_vec();
    for &e in &at_corner {
        let chain = crate::curve_chain_of_edges(&b, &[e], solidcraft_geom::TANGENT_CHAIN).unwrap();
        assert_eq!(chain, vec![e], "edge {e}");
    }
    let count = b.record().edges.len();
    assert!(crate::curve_chain_of_edges(&b, &[count], solidcraft_geom::TANGENT_CHAIN).is_err());
    assert!(crate::curve_chain_of_edges(&b, &[], solidcraft_geom::TANGENT_CHAIN).is_err());
}

/// A face chain picked by face index runs round a slot's side: from a flat side, across the
/// tangent edges onto both half cylinders and the other flat side, never onto the top or bottom it
/// meets at sharp edges (#22845). An index the body does not have is refused.
#[test]
fn a_face_chain_by_face_index_runs_round_a_slots_tangent_side() {
    let slab = box_solid(Vec3::new(-10.0, -15.0, 0.0), Vec3::new(10.0, 15.0, 12.0)).unwrap();
    let mut b = slab;
    for y in [-15.0, 15.0] {
        let end = cylinder(Vec3::new(0.0, y, 0.0), Vec3::new(0.0, 0.0, 1.0), 10.0, 12.0).unwrap();
        b = crate::boolean(&b, &end, crate::BoolOp::Union).unwrap().unwrap();
    }
    let face = |p: Vec3| b.face_at_point(p).unwrap().unwrap();
    let side = face(Vec3::new(10.0, 0.0, 6.0));
    let chain = crate::tangent_face_chain_of_faces(&b, &[side], solidcraft_geom::TANGENT_CHAIN).unwrap();
    assert_eq!(chain.first(), Some(&side));
    for p in [Vec3::new(-10.0, 0.0, 6.0), Vec3::new(0.0, 25.0, 6.0), Vec3::new(0.0, -25.0, 6.0)] {
        assert!(chain.contains(&face(p)), "{p:?} in {chain:?}");
    }
    for p in [Vec3::new(0.0, 0.0, 12.0), Vec3::new(0.0, 0.0, 0.0)] {
        assert!(!chain.contains(&face(p)), "{p:?} not in {chain:?}");
    }
    let count = b.record().faces.len();
    assert!(crate::tangent_face_chain_of_faces(&b, &[count], solidcraft_geom::TANGENT_CHAIN).is_err());
    assert!(crate::tangent_face_chain_of_faces(&b, &[], solidcraft_geom::TANGENT_CHAIN).is_err());
}

/// Whether a path of body edges lies in one plane is decided over each free-form span's whole
/// length from its control points, not from its directions at sampled points. A degree 9 span
/// along x whose height is the integral of `c (t - 1/8) (t - 2/8) … (t - 1)` runs level at eight
/// of the nine points the old check sampled and rises 0.01 mm off the plane between them; it is
/// refused. A rational span in a tilted plane with uneven weights, followed by a line in that
/// plane, is accepted with the plane's normal, and refused once one control point is 0.001 mm
/// off the plane.
#[test]
fn a_free_form_span_that_bows_out_of_plane_between_samples_has_no_plane() {
    use crate::build::PathSeg;
    use solidcraft_geom::bspline::HPoint;
    const N: usize = 9;
    let binomial = |n: usize, k: usize| (0..k).fold(1.0, |acc, i| acc * (n - i) as f64 / (i + 1) as f64);
    // The height's derivative, power basis, lowest first: zero at t = 1/8 … 1.
    let mut dz = vec![1.0];
    for k in 1..=8 {
        let mut next = vec![0.0; dz.len() + 1];
        for (i, c) in dz.iter().enumerate() {
            next[i] -= c * k as f64 / 8.0;
            next[i + 1] += c;
        }
        dz = next;
    }
    let z: Vec<f64> = std::iter::once(0.0).chain(dz.iter().enumerate().map(|(i, c)| c / (i + 1) as f64)).collect();
    // Bernstein coefficients of a power-basis polynomial of degree N or less.
    let bernstein =
        |a: &[f64]| -> Vec<f64> { (0..=N).map(|j| (0..=j.min(a.len() - 1)).map(|i| binomial(j, i) / binomial(N, i) * a[i]).sum()).collect() };
    // The span bends in the plane z = 0 (`y = 10 t (1 - t)`), so that plane is the only one it
    // can lie in, and the height lifts it off that plane.
    let (sideways, heights) = (bernstein(&[0.0, 10.0, -10.0]), bernstein(&z));
    let span = |scale: f64| {
        let ctrl: Vec<HPoint> =
            (0..=N).map(|i| HPoint::weighted(Vec3::new(40.0 * i as f64 / N as f64, sideways[i], heights[i] * scale), 1.0)).collect();
        SpaceBezier::new(&ctrl).unwrap()
    };
    let flat = span(0.0);
    let n = crate::build::path_plane_normal(&[PathSeg::Bezier(flat)], 1e-6).unwrap();
    assert!(n.cross(Vec3::Z).len() < 1e-9, "{n:?}");
    let peak = (0..=4000).map(|i| flat.point(i as f64 / 4000.0).unwrap().z.abs()).fold(0.0, f64::max);
    assert!(peak == 0.0);
    let unit = span(1.0);
    let rise = (0..=4000).map(|i| unit.point(i as f64 / 4000.0).unwrap().z.abs()).fold(0.0, f64::max);
    let bowed = span(0.01 / rise);
    let rise = (0..=4000).map(|i| bowed.point(i as f64 / 4000.0).unwrap().z.abs()).fold(0.0, f64::max);
    assert!((rise - 0.01).abs() < 1e-6, "{rise}");
    for k in 1..=8 {
        let d = bowed.derivative(k as f64 / 8.0).unwrap();
        assert!(d.z.abs() <= 1e-9 * d.len(), "level at {k}/8: {d:?}");
    }
    assert_eq!(crate::build::path_plane_normal(&[PathSeg::Bezier(bowed)], 1e-6), None);

    // A rational span in the plane through the origin tilted 30° about x, then a line in it.
    let (s, c) = (30f64.to_radians().det_sin(), 30f64.to_radians().det_cos());
    let normal = Vec3::new(0.0, -s, c);
    let at = |u: f64, v: f64, lift: f64| Vec3::new(u, v * c, v * s) + normal * lift;
    let tilted = |lift: f64| {
        let pts = [at(0.0, 0.0, 0.0), at(5.0, 8.0, lift), at(15.0, -6.0, 0.0), at(20.0, 3.0, 0.0)];
        let ctrl: Vec<HPoint> = pts.iter().zip([1.0, 3.0, 0.5, 1.0]).map(|(p, w)| HPoint::weighted(*p, w)).collect();
        SpaceBezier::new(&ctrl).unwrap()
    };
    let path = |lift: f64| {
        let b = tilted(lift);
        vec![PathSeg::Bezier(b), PathSeg::Line { a: b.end(), b: at(30.0, 10.0, 0.0) }]
    };
    let n = crate::build::path_plane_normal(&path(0.0), 1e-6).unwrap();
    assert!(n.cross(normal).len() < 1e-9, "{n:?}");
    assert_eq!(crate::build::path_plane_normal(&path(1e-3), 1e-6), None);
}

#[test]
fn offset_face_refusal_names_known_limits_and_smaller_distance_advice() {
    use solidcore_ops::{Error, OffsetRefusal};
    use solidcraft_smlib::Error as SmError;
    let refusal = |why| SmError::Refused(Error::OffsetRefused { face: Some(2), why });
    let cases = [
        (OffsetRefusal::Collapses { distance: -5.0, radius: 4.0 }, "less than 4 mm"),
        (OffsetRefusal::PastSide { largest: 2.5 }, "below 2.5 mm"),
        (OffsetRefusal::FaceCloses { largest: 1.25 }, "below 1.25 mm"),
        (OffsetRefusal::FacesApart, "a smaller distance may work"),
        (OffsetRefusal::EdgeVanishes { closes: None }, "a smaller distance may work"),
    ];
    for (why, expected) in cases {
        let error = crate::offset_backend::refused("offset faces", None, refusal(why));
        assert!(error.to_string().contains(expected), "{error}");
    }
    let diagnostic = |why| SmError::RefusedWithDiagnostic { refusal: Error::OffsetRefused { face: Some(2), why }, diagnostic: "offset::test".into() };
    for (why, expected) in [
        (OffsetRefusal::Collapses { distance: -5.0, radius: 4.0 }, "less than 4 mm"),
        (OffsetRefusal::PastSide { largest: 2.5 }, "below 2.5 mm"),
        (OffsetRefusal::FaceCloses { largest: 1.25 }, "below 1.25 mm"),
        (OffsetRefusal::FacesApart, "a smaller distance may work"),
        (OffsetRefusal::EdgeVanishes { closes: None }, "a smaller distance may work"),
    ] {
        let error = crate::offset_backend::refused("offset faces", None, diagnostic(why.clone()));
        assert!(error.to_string().contains(expected), "{error}");
        let shell = crate::offset_backend::refused("shell", Some(2.0), diagnostic(why));
        assert!(!shell.to_string().contains(expected), "{shell}");
    }
    let unresolved =
        crate::offset_backend::refused("offset faces", None, refusal(OffsetRefusal::DistanceUnresolved { distance: 1e-10, resolution: 1e-6 }));
    assert!(!unresolved.to_string().contains("smaller distance"), "{unresolved}");
    assert!(unresolved.to_string().contains("below the body's resolution"), "{unresolved}");
    let too_far = [
        OffsetRefusal::LoopGapUncertified,
        OffsetRefusal::ReachUncertified,
        OffsetRefusal::Unsound { what: solidcore_ops::Unsoundness::NotManifoldSolid },
    ];
    for why in too_far {
        for op in ["offset faces", "transform face"] {
            for e in [refusal(why.clone()), diagnostic(why.clone())] {
                let error = crate::offset_backend::refused(op, None, e).to_string();
                assert!(error.contains("can't be moved by this amount; another distance may work, or one move in place of several"), "{error}");
            }
        }
        let shell = crate::offset_backend::refused("shell", Some(2.0), refusal(why)).to_string();
        assert!(!shell.contains("by this amount"), "{shell}");
    }
    // Only local face moves receive the new guidance; shell and draft retain their wording.
    let shell = crate::offset_backend::refused("shell", Some(2.0), refusal(OffsetRefusal::FacesApart));
    assert!(!shell.to_string().contains("a smaller distance may work"), "{shell}");
    let draft = crate::offset_backend::refused("draft", None, refusal(OffsetRefusal::DraftConeCloses));
    assert!(draft.to_string().contains("a drafted cone would close within the face"), "{draft}");
    // A drafted plane that would tip past square to the pull names the largest angle that fits (#29743).
    let tipped = crate::offset_backend::refused("draft", None, refusal(OffsetRefusal::DraftLeansPastSquare { largest: 0.5 }));
    assert!(tipped.to_string().contains("a draft angle of at most 28.6478° keeps it below"), "{tipped}");
    // Rounded toward zero, so a limit just under 85° is not shown as 85°, which is past it.
    let just_under = crate::offset_backend::refused("draft", None, refusal(OffsetRefusal::DraftBeyondHinge { largest: 85f64.to_radians() - 1e-12 }));
    assert!(just_under.to_string().contains("the face can turn by at most 84.9999°"), "{just_under}");
    let no_room = crate::offset_backend::refused("offset faces", None, SmError::NoRoom);
    assert!(no_room.to_string().contains("the face may move in too far"), "{no_room}");
}

// `body::edge_points` evaluates each point of an edge once and splits a segment by pushing its
// midpoint, where it used to evaluate both ends of the segment again on every step, insert the
// midpoint in the middle of the list, and evaluate every point once more at the end (#28211).
// The old code is kept here as the reference: the points, their order and the errors are the
// same, bit for bit.

/// What the old code did, counted: curve points evaluated, and list entries `insert` moved.
#[derive(Default)]
struct Before {
    evaluations: Cell<usize>,
    moved: Cell<usize>,
}

/// [`crate::body::edge_points`] before #28211, word for word but for the two counters and the
/// test that a spline stays within the chord between the three points (#37225), or another curve's piece near its chord. It reads the curve
/// with the same evaluator (`ExactCurve` since #28560): another one may round a rational curve's
/// points differently.
fn edge_points_before(e: &brep::Edge, chord: f64, count: &Before) -> Result<Vec<Vec3>> {
    const MAX_POINTS: usize = 4096;
    let curve = solidcore_ops::eval_curve::ExactCurve::read(e.parameters()).map_err(|err| KernelError::Invalid(err.to_string()))?;
    let [t0, t1] = e.interval;
    let at = |t: f64| {
        count.evaluations.set(count.evaluations.get() + 1);
        curve.point(t).ok_or_else(|| KernelError::Invalid(format!("edge curve has no point at {t}")))
    };
    if let Curve::Line { .. } = e.curve {
        return Ok(vec![at(t0)?, at(t1)?]);
    }
    let half_turn = (DISPLAY_ANGLE * 0.5).det_cos();
    let spline = crate::body::edge_spline(e.parameters());
    let mut ts = vec![t0, t1];
    let mut k = 0;
    while k + 1 < ts.len() && ts.len() < MAX_POINTS {
        let (a, b) = (ts[k], ts[k + 1]);
        let m = 0.5 * (a + b);
        let (pa, pb, pm) = (at(a)?, at(b)?, at(m)?);
        let (first, second) = (pa.dist(pm), pm.dist(pb));
        let across = pa.dist(pb);
        let turns = first.min(second) > 1e-3 && (across * across - first * first - second * second) / (2.0 * first * second) < half_turn;
        let spline_strays = || spline.as_ref().is_some_and(|(knots, ctrl)| solidcraft_geom::bspline::strays(knots, ctrl, [a, b], [pa, pb], chord));
        if turns
            || pm.dist(pa.lerp(pb, 0.5)) > chord
            || spline_strays()
            || (spline.is_none() && crate::body::strays(e.parameters(), [a, b], 2.0 * chord))
        {
            count.moved.set(count.moved.get() + ts.len() - (k + 1));
            ts.insert(k + 1, m);
        } else {
            k += 1;
        }
    }
    ts.into_iter().map(at).collect()
}

/// The points as bits, or the error as written.
type Bits = std::result::Result<Vec<[u64; 3]>, String>;

fn bits(r: &Result<Vec<Vec3>>) -> Bits {
    match r {
        Ok(points) => Ok(points.iter().map(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]).collect()),
        Err(e) => Err(format!("{e:?}")),
    }
}

/// Both versions on `e`: (old evaluations, old moves, new evaluations, the result). Panics unless
/// they give the same points or error.
fn same(e: &brep::Edge, chord: f64, what: &str) -> (usize, usize, usize, Result<Vec<Vec3>>) {
    let before = Before::default();
    let old = edge_points_before(e, chord, &before);
    crate::body::EDGE_POINTS_EVALUATED.with(|n| n.set(0));
    let new = crate::body::edge_points(e, chord);
    let evaluated = crate::body::EDGE_POINTS_EVALUATED.with(Cell::get);
    assert_eq!(bits(&old), bits(&new), "{what}: chord {chord}, interval {:?}", e.interval);
    (before.evaluations.get(), before.moved.get(), evaluated, new)
}

fn edge(curve: Curve, interval: [f64; 2]) -> brep::Edge {
    brep::Edge { curve, nurbs: None, interval, vertices: [0, 0], tolerance: 0.0, uses: Vec::new() }
}

fn circle(radius: f64) -> Curve {
    Curve::Circle { frame: brep::Frame { origin: [1.0, -2.0, 3.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] }, radius }
}

fn ellipse(radii: [f64; 2]) -> Curve {
    Curve::Ellipse { frame: brep::Frame { origin: [0.0, 0.0, 0.0], x_axis: [0.0, 1.0, 0.0], y_axis: [0.0, 0.0, 1.0] }, radii }
}

/// A clamped B-spline of `degree` through `points`, knots evenly spaced on [0, 1].
fn spline(degree: usize, points: Vec<[f64; 3]>) -> Curve {
    let inner = points.len() - degree;
    let mut knots = vec![0.0; degree];
    knots.extend((0..=inner).map(|i| i as f64 / inner as f64));
    knots.extend(std::iter::repeat_n(1.0, degree));
    Curve::Spline { knots, points }
}

fn quarter_circle() -> Curve {
    let w = std::f64::consts::FRAC_1_SQRT_2;
    Curve::RationalSpline {
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        homogeneous: vec![[20.0, 0.0, 0.0, 1.0], [20.0 * w, 20.0 * w, 0.0, w], [0.0, 20.0, 0.0, 1.0]],
    }
}

/// Fixed-seed numbers in [0, 1).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(0x5851_F42D_4C95_7F2D).wrapping_add(0x1405_7B7E_F767_814F);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }

    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.next()
    }
}

#[test]
fn edge_points_random_edges_give_the_same_points_in_the_same_order() {
    let mut rng = Lcg(28211);
    for case in 0..300 {
        let size = 10f64.det_powf(rng.range(-5.0, 3.0));
        let point = |rng: &mut Lcg| [rng.range(-size, size), rng.range(-size, size), rng.range(-size, size)];
        let kind = (rng.next() * 6.0) as usize;
        let (curve, interval) = match kind {
            0 => (Curve::Line { start: point(&mut rng), end: point(&mut rng) }, [rng.range(-1.0, 1.0), rng.range(0.0, 2.0)]),
            1 => (circle(size), [rng.range(-7.0, 7.0), rng.range(-7.0, 7.0)]),
            2 => (ellipse([size, size * rng.range(0.01, 1.0)]), [rng.range(-4.0, 4.0), rng.range(-4.0, 4.0)]),
            3 => {
                let degree = 1 + (rng.next() * 3.0) as usize;
                let count = degree + 1 + (rng.next() * 6.0) as usize;
                (spline(degree, (0..count).map(|_| point(&mut rng)).collect()), [rng.range(0.0, 0.5), rng.range(0.5, 1.0)])
            }
            4 => {
                let count = 2 + (rng.next() * 8.0) as usize;
                (Curve::Polyline { points: (0..count).map(|_| point(&mut rng)).collect() }, [rng.range(-1.0, 2.0), rng.range(0.0, count as f64)])
            }
            _ => (quarter_circle(), [rng.range(0.0, 0.5), rng.range(0.5, 1.0)]),
        };
        let chord = match case % 7 {
            0 => (size * 2e-3).max(1e-3),
            1 => size * 1e-4,
            _ => size * 10f64.det_powf(rng.range(-5.0, 0.0)),
        };
        let (old, _, new, out) = same(&edge(curve, interval), chord, &format!("case {case}, kind {kind}"));
        if let Ok(points) = out {
            // Each step evaluates one midpoint where it used to evaluate three points, and the
            // points are not evaluated again at the end.
            assert_eq!(old, 3 * (new - 2) + points.len(), "case {case}");
        }
    }
}

#[test]
fn edge_points_edge_cases_give_the_same_points_or_errors() {
    let tau = std::f64::consts::TAU;
    let plane = |v_axis: [f64; 3]| Box::new(Surface::Plane { origin: [0.0; 3], u_axis: [1.0, 0.0, 0.0], v_axis });
    // A leader whose fourth piece has no length: the intersection has no point along it.
    let stalled = Curve::SurfaceIntersection {
        surfaces: [plane([0.0, 0.0, 1.0]), plane([0.0, 1.0, 0.0])],
        leader: Box::new(Curve::Polyline {
            points: vec![[0.0; 3], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0], [3.0, 0.0, 0.0], [3.0, 0.0, 0.0], [4.0, 0.0, 0.0]],
        }),
        tolerance: 1e-7,
    };
    let cases: Vec<(&str, Curve, [f64; 2], f64)> = vec![
        ("line", Curve::Line { start: [0.0; 3], end: [1.0, 2.0, 3.0] }, [0.0, 1.0], 0.01),
        ("line from NaN", Curve::Line { start: [0.0; 3], end: [1.0, 2.0, 3.0] }, [f64::NAN, 1.0], 0.01),
        ("full circle", circle(10.0), [0.0, tau], 0.01),
        ("reversed", circle(10.0), [tau, 0.0], 0.01),
        ("one parameter", circle(10.0), [1.0, 1.0], 0.01),
        ("below a micron", circle(1e-4), [0.0, tau], 1e-9),
        ("chord exactly a midpoint's", circle(1.0), [0.0, std::f64::consts::FRAC_PI_2], 1.0 - std::f64::consts::FRAC_PI_4.det_cos()),
        ("chord 0", circle(10.0), [0.0, tau], 0.0),
        ("chord below 0: capped", circle(10.0), [0.0, tau], -1.0),
        ("chord NaN", circle(10.0), [0.0, tau], f64::NAN),
        ("chord inf", circle(10.0), [0.0, tau], f64::INFINITY),
        ("start NaN", circle(10.0), [f64::NAN, 1.0], 0.01),
        ("end inf", circle(10.0), [0.0, f64::INFINITY], 0.01),
        ("start -inf", circle(10.0), [f64::NEG_INFINITY, 0.0], 0.01),
        ("midpoint overflows", circle(10.0), [1e308, 1.7e308], 0.01),
        ("huge interval", circle(10.0), [-1e300, 1e300], 0.01),
        ("huge radius", circle(1e300), [0.0, 1.0], 0.01),
        ("NaN radius", circle(f64::NAN), [0.0, 1.0], 0.01),
        ("flat ellipse", ellipse([5.0, 0.0]), [0.0, tau], 0.01),
        ("rational", quarter_circle(), [0.0, 1.0], 1e-4),
        ("zigzag", Curve::Polyline { points: vec![[0.0; 3], [1.0, 1.0, 0.0], [2.0, 0.0, 0.0], [3.0, 1.0, 0.0]] }, [0.0, 3.0], 1e-3),
        ("duplicate points", Curve::Polyline { points: vec![[0.0; 3], [0.0; 3], [1.0, 0.0, 0.0], [1.0, 0.0, 0.0]] }, [0.0, 3.0], 1e-3),
        ("spline out of its knots", spline(2, vec![[0.0; 3], [5.0, 5.0, 0.0], [10.0, 0.0, 0.0]]), [-1.0, 2.0], 0.01),
        ("degree 0 spline", Curve::Spline { knots: vec![0.0, 1.0], points: vec![[0.0; 3], [1.0, 0.0, 0.0]] }, [0.0, 1.0], 0.01),
        ("intersection that stalls", stalled, [0.0, 5.0], 0.01),
    ];
    for (what, curve, interval, chord) in cases {
        let _ = same(&edge(curve, interval), chord, what);
    }
    // Errors met after the ends are evaluated, in the middle of the halving, are the old ones.
    let (.., out) = same(&edge(circle(10.0), [1e308, 1.7e308]), 0.01, "midpoint overflows");
    assert!(out.is_err_and(|e| format!("{e:?}").contains("no point at inf")));
    // The cap stops at the same point, and the old one shifted most of the list on every split.
    let (_, moved, _, out) = same(&edge(circle(10.0), [0.0, tau]), -1.0, "capped");
    assert_eq!(out.map(|p| p.len()).ok(), Some(4096));
    assert!(moved > 1_000_000, "{moved}");
}

/// An S whose middle lies on its chord came back as that chord, two points. By hand, for the cubic through (0, 0) and (30, 0) with
/// (10, 20) and (20, -20) between: x = 30 t, y = 60 t (1 - t) (1 - 2 t), highest 10 / √3 = 5.7735, and 1800 / 32 = 56.25 mm2 under its
/// first half. The same as a rational curve, and as a polyline through (0, 0), (10, 5), (20, -5), (30, 0).
#[test]
fn an_s_shaped_edge_is_no_straight_line() {
    let s = [[0.0, 0.0, 0.0], [10.0, 20.0, 0.0], [20.0, -20.0, 0.0], [30.0, 0.0, 0.0]];
    let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    let rational = Curve::RationalSpline { knots, homogeneous: s.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect() };
    for (what, curve) in [("spline", spline(3, s.to_vec())), ("rational", rational)] {
        let points = crate::body::edge_points(&edge(curve, [0.0, 1.0]), 0.01).unwrap();
        let top = points.iter().map(|p| p.y).fold(0.0, f64::max);
        let under: f64 = points.windows(2).filter(|w| w[1].x < 15.0 + 1e-9).map(|w| (w[1].x - w[0].x) * (w[0].y + w[1].y) / 2.0).sum();
        // (each chord within 0.01 of the curve: 15 x 0.01 under the half)
        assert!((top - 10.0 / 3f64.sqrt()).abs() < 0.01 && (under - 56.25).abs() < 0.15, "{what}: {} points, {top} high, {under}", points.len());
    }
    let zigzag = Curve::Polyline { points: vec![[0.0; 3], [10.0, 5.0, 0.0], [20.0, -5.0, 0.0], [30.0, 0.0, 0.0]] };
    let points = crate::body::edge_points(&edge(zigzag, [0.0, 3.0]), 0.01).unwrap();
    let top = points.iter().map(|p| p.y).fold(0.0, f64::max);
    assert!((top - 5.0).abs() < 0.03, "polyline: {} points, {top} high", points.len());
}

#[test]
fn edge_points_evaluates_each_point_once_and_each_rejected_midpoint_once() {
    let (old, _, new, out) = same(&edge(circle(50.0), [0.0, std::f64::consts::TAU]), 0.01, "circle");
    let n = out.map(|p| p.len()).unwrap_or_default();
    assert!(n > 100, "{n}");
    // Old: three points a step over 2n - 3 steps, then the n points again.
    assert_eq!(old, 7 * n - 9);
    // New: both ends, then one midpoint a step (n - 2 kept, n - 1 rejected).
    assert_eq!(new, 2 * n - 1);
    assert!(old >= 3 * new, "{old} vs {new}");
}

/// The farthest the curve of `e` gets from `polyline`, over a dense grid of its interval.
fn farthest_from(e: &brep::Edge, polyline: &[Vec3]) -> f64 {
    let curve = solidcore_ops::eval_curve::ExactCurve::read(e.parameters()).unwrap();
    let [t0, t1] = e.interval;
    let off = |p: Vec3| {
        let to_segment = |w: &[Vec3]| {
            let along = w[1] - w[0];
            let length = along.dot(along);
            let t = if length > 0.0 { ((p - w[0]).dot(along) / length).clamp(0.0, 1.0) } else { 0.0 };
            p.dist(w[0].lerp(w[1], t))
        };
        polyline.windows(2).map(to_segment).fold(f64::INFINITY, f64::min)
    };
    (0..=4000).map(|i| off(curve.point(t0 + (t1 - t0) * f64::from(i) / 4000.0).unwrap())).fold(0.0, f64::max)
}

#[test]
fn edge_points_follow_an_s_shaped_spline_whose_middle_lies_on_its_chord() {
    // y = 3h·t(1-t)(1-2t): zero at the middle, 0.289h off at t = 0.21 and 0.79.
    let s = edge(spline(3, vec![[0.0; 3], [1.3, 0.043, 0.0], [2.6, -0.043, 0.0], [3.9, 0.0, 0.0]]), [0.0, 1.0]);
    // Two such spans end to end: the whole curve and each half of it cross their chords there.
    let two = edge(
        Curve::Spline {
            knots: vec![0.0, 0.0, 0.0, 0.0, 0.5, 0.5, 0.5, 1.0, 1.0, 1.0, 1.0],
            points: vec![
                [0.0, 0.0, 0.0],
                [0.13, 0.043, 0.0],
                [0.26, -0.043, 0.0],
                [0.39, 0.0, 0.0],
                [0.52, 0.043, 0.0],
                [0.65, -0.043, 0.0],
                [0.78, 0.0, 0.0],
            ],
        },
        [0.0, 1.0],
    );
    for (what, e) in [("one span", &s), ("two spans", &two)] {
        for chord in [0.002, 0.001] {
            let points = crate::body::edge_points(e, chord).unwrap();
            let off = farthest_from(e, &points);
            assert!(off <= chord, "{what}: {off} at chord {chord}, {} points", points.len());
        }
    }
    // What was already within the chord keeps its points: a straight line, a straight spline, a
    // flat arch, one whose control points (0.0025 off) are outside the chord while the curve
    // (0.0019 off) is inside it, and a quarter circle of radius 20, whose sagitta at 1/32 of it
    // is 0.006 and at 1/16 is 0.024.
    let arch = |h: f64| spline(3, vec![[0.0; 3], [1.3, h, 0.0], [2.6, h, 0.0], [3.9, 0.0, 0.0]]);
    let kept = [
        ("line", Curve::Line { start: [0.0; 3], end: [3.9, 0.0, 0.0] }, 0.002, 2),
        ("straight spline", arch(0.0), 0.002, 2),
        ("flat arch", arch(0.0011), 0.002, 2),
        ("arch inside, hull outside", arch(0.0025), 0.002, 2),
        ("quarter circle", quarter_circle(), 0.01, 33),
    ];
    for (what, curve, chord, count) in kept {
        let e = edge(curve, [0.0, 1.0]);
        let points = crate::body::edge_points(&e, chord).unwrap();
        assert_eq!(points.len(), count, "{what}");
        assert!(farthest_from(&e, &points) <= chord, "{what}");
    }
}

#[test]
#[ignore = "bench: prints the curve points evaluated before and after"]
fn bench_edge_points_counts() {
    let tau = std::f64::consts::TAU;
    let scenarios: Vec<(&str, Curve, [f64; 2], f64)> = vec![
        ("circle r50, chord 0.2 (100 mm part)", circle(50.0), [0.0, tau], 0.2),
        ("circle r50, chord 0.001", circle(50.0), [0.0, tau], 0.001),
        ("ellipse 80 x 20, chord 0.01", ellipse([80.0, 20.0]), [0.0, tau], 0.01),
        (
            "cubic spline, chord 0.001",
            spline(3, vec![[0.0; 3], [10.0, 30.0, 0.0], [40.0, -20.0, 5.0], [70.0, 10.0, 0.0], [100.0, 0.0, 0.0]]),
            [0.0, 1.0],
            0.001,
        ),
        ("capped (chord below 0)", circle(10.0), [0.0, tau], -1.0),
    ];
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    for (what, curve, interval, chord) in scenarios {
        let (old, moved, new, out) = same(&edge(curve, interval), chord, what);
        let n = out.map(|p| p.len()).unwrap_or_default();
        println!("| {what}: curve points ({n} kept) | {old} | {new} | {:.1}x |", old as f64 / new.max(1) as f64);
        println!("| {what}: entries moved by insert | {moved} | 0 | - |");
    }
}

/// #27978: cutting a blind cylinder through an extruded wall tilted ~2.7e-7 rad from the
/// cylinder axis produces a very eccentric plane-cylinder intersection ellipse (`rx ≈ 1.67e7`).
/// Re-importing the boolean result through `check_decoded` must pass `SmEllipse::Test #1`
/// rather than keeping stale affine-angle endpoints from the record.
#[test]
fn cylinder_cut_into_nearly_axial_extruded_wall_passes_decoded_check() {
    let p0 = Vec2::new(4.000_000_344_917_806, -15.0);
    let p1 = Vec2::new(4.0, -16.282_48);
    let p2 = Vec2::new(10.0, -16.282_48);
    let p3 = Vec2::new(10.0, -15.0);
    let region = Region2 {
        outer: Loop2 {
            segs: vec![Seg2::Line { a: p0, b: p1 }, Seg2::Line { a: p1, b: p2 }, Seg2::Line { a: p2, b: p3 }, Seg2::Line { a: p3, b: p0 }],
        },
        holes: vec![],
    };
    let slab = crate::build::extrude(&Plane::XY, &[region], -200.0, 200.0).unwrap().remove(0);
    let cyl = crate::build::cylinder(Vec3::new(0.01, -26.0, 174.99), Vec3::Y, 4.5, 15.0).unwrap();
    let body = crate::ops::boolean(&slab, &cyl, crate::BoolOp::Cut).unwrap().expect("non-empty cut");
    match crate::validation::check_decoded("SMLib boolean", body.record()).unwrap() {
        crate::validation::DecodedCheck::Valid => {}
        crate::validation::DecodedCheck::Refused(detail) => panic!("decoded check refused: {detail}"),
    }
    let dy = 16.282_48 - 15.0;
    let slab_vol = 400.0 * dy * (6.0 - 0.5 * (p0.x - p1.x));
    let r = 4.5_f64;
    let d = 3.99_f64;
    let seg_area = r * r * (d / r).det_acos() - d * (r * r - d * d).sqrt();
    let expected_vol = slab_vol - seg_area * dy;
    let vol = body.volume_at(1e-6).unwrap();
    assert!((vol - expected_vol).abs() < 1e-3, "volume {vol} vs expected {expected_vol}");
}

/// #28764: a half turn of a Bézier from a blunt nose on the axis (leaving it square) to a sharp tip on
/// it, stitched to its mirror image in the plane of the profile, closes into the whole body of
/// revolution, as it does with its copy turned half round the axis and with the profile run the
/// other way. The stitch measured the gap between the two halves' edges on the far side by
/// dropping points of one onto the other face, each drop starting where the last landed: the
/// first landed on the nose's pole, where the face's angle parameter can be anything, came
/// back at the angle of the near edge, and the drops along the far edge stayed at the pole,
/// a local minimum on a blunt nose, so a gap of 3.9 mm was measured between coincident edges
/// and they were left open. The volume is pi times the integral of r^2 dx along the Bézier:
/// 997.33100113962.
#[test]
fn stitch_a_half_turned_blunt_nose_to_its_mirror_image() {
    for pts in [
        [(-10.0, 0.0), (-10.0, 4.0), (-5.0, 6.0), (5.0, 6.0), (6.0, 4.0), (10.0, 0.0)],
        [(10.0, 0.0), (6.0, 4.0), (5.0, 6.0), (-5.0, 6.0), (-10.0, 4.0), (-10.0, 0.0)],
    ] {
        let mut p = [Vec2::ZERO; solidcore_record::MAX_BEZIER_CTRL];
        for (i, (x, y)) in pts.iter().enumerate() {
            p[i] = Vec2::new(*x, *y);
        }
        let chain = vec![vec![Seg2::Bezier { n: 5, p }]];
        let half = revolve_sheet(&Plane::XY, &chain, Vec2::ZERO, Vec2::new(1.0, 0.0), 0.0, PI).unwrap();
        let mirror = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, -1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let image = transform_matrix(&half, mirror).unwrap();
        let turned = transform(&half, Vec3::ZERO, Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), PI).unwrap();
        for (what, other) in [("mirror image", &image), ("turned copy", &turned)] {
            let s = stitch(&[&half, other], 0.0).unwrap();
            let m = measure(&s).unwrap();
            assert!(!s.is_surface(), "{pts:?} with its {what}: left open");
            assert_eq!((m.faces, m.edges, m.shells), (2, 2, 1), "{pts:?} with its {what}");
            assert!((m.volume - 997.33100113962).abs() < 1e-6, "{pts:?} with its {what}: volume {}", m.volume);
        }
    }
}

/// #28775: a Bézier turned past a quarter turn about an axis it does not reach, offset by Offset
/// Surface. The offset of the B-spline was fitted across the circles' full-multiplicity knots and
/// missed half the face tolerance, so the face was refused. The face offsets as a surface of
/// revolution, its profile offset and turned. Each offset lies its distance off the face: its
/// widest point (square to the axis, on +Z for every turn here) that much farther from the axis or
/// nearer to it.
#[test]
fn offset_a_spline_revolved_past_a_quarter_turn() {
    let pts = [(-10.0, 2.0), (-10.0, 4.0), (-5.0, 6.0), (5.0, 6.0), (10.0, 4.0), (10.0, 2.0)];
    let mut p = [Vec2::ZERO; solidcore_record::MAX_BEZIER_CTRL];
    for (i, (x, y)) in pts.iter().enumerate() {
        p[i] = Vec2::new(*x, *y);
    }
    let chain = vec![vec![Seg2::Bezier { n: 5, p }]];
    let angles = [2.0 * PI / 3.0, PI, 2.0 * PI];
    let sheets: Vec<(f64, Body, f64, f64)> = std::thread::scope(|scope| {
        let chain = &chain;
        let handles: Vec<_> = angles
            .into_iter()
            .map(|angle| {
                std::thread::Builder::new()
                    .stack_size(16 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        let sheet = revolve_sheet(&Plane::XY, chain, Vec2::ZERO, Vec2::new(1.0, 0.0), 0.0, angle).unwrap();
                        let widest = measure(&sheet).unwrap().bbox.max.z;
                        // the profile's middle (t = 1/2, at x = 0, 5.125 from the axis) turned a quarter, on +Z:
                        // the face's normal there is +Z or -Z, the side every offset of it moves to
                        let side = sheet.face_normal_at(0, Vec3::new(0.0, 0.0, 5.125)).unwrap().unwrap().z;
                        assert!((side.abs() - 1.0).abs() < 1e-9, "turned {angle}: normal {side} at the widest point");
                        (angle, sheet, widest, side)
                    })
                    .unwrap()
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let jobs: Vec<(usize, f64)> = (0..sheets.len()).flat_map(|i| [(i, 0.5_f64), (i, -0.5_f64)]).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(jobs.len());
    std::thread::scope(|scope| {
        let sheets = &sheets;
        let jobs = &jobs;
        let next = &next;
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                std::thread::Builder::new()
                    .stack_size(16 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            if idx >= jobs.len() {
                                break;
                            }
                            let (si, d) = jobs[idx];
                            let (angle, ref sheet, widest, side) = sheets[si];
                            let off =
                                crate::surfaces::offset_faces(sheet, &[0], d, 0.01).unwrap_or_else(|e| panic!("turned {angle}, offset {d}: {e}"));
                            let m = measure(&off).unwrap();
                            assert!(off.is_surface() && m.faces == 1, "turned {angle}, offset {d}: {} faces", m.faces);
                            // the widest point moves along the face's normal by the distance
                            let moved = m.bbox.max.z - widest;
                            assert!((moved - side * d).abs() < 1e-4, "turned {angle}, offset {d}: widest point moved {moved}");
                        }
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// #28776: a Bézier turned from a smooth pole on the axis (its first leg square to the axis, the
/// end on it), offset by Offset Surface. The offset of the B-spline was called collapsed at the
/// pole and the face left out, an empty body. The face offsets as a surface of revolution, its
/// profile offset: the offset starts on the axis too, and its widest point lies the distance off
/// the face's.
#[test]
fn offset_a_spline_revolved_from_a_smooth_pole() {
    let pts = [(-10.0, 0.0), (-10.0, 4.0), (-5.0, 6.0), (5.0, 6.0), (10.0, 4.0), (10.0, 2.0)];
    let mut p = [Vec2::ZERO; solidcore_record::MAX_BEZIER_CTRL];
    for (i, (x, y)) in pts.iter().enumerate() {
        p[i] = Vec2::new(*x, *y);
    }
    let chain = vec![vec![Seg2::Bezier { n: 5, p }]];
    let angles = [PI / 2.0, PI, 2.0 * PI];
    let sheets: Vec<(f64, Body, f64, f64)> = std::thread::scope(|scope| {
        let chain = &chain;
        let handles: Vec<_> = angles
            .into_iter()
            .map(|angle| {
                std::thread::Builder::new()
                    .stack_size(16 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        let sheet = revolve_sheet(&Plane::XY, chain, Vec2::ZERO, Vec2::new(1.0, 0.0), 0.0, angle).unwrap();
                        let widest = measure(&sheet).unwrap().bbox.max.z;
                        // the profile's middle (t = 1/2, at x = 0, 5.0625 from the axis) turned a quarter, on
                        // +Z: its tangent there is (6.25, 0.125), so the face's normal is within 0.02 of +Z or
                        // -Z, its sign the side every offset of it moves to (at the widest point too, where the
                        // normal is radial)
                        let normal = sheet.face_normal_at(0, Vec3::new(0.0, 0.0, 5.0625)).unwrap().unwrap().z;
                        assert!(normal.abs() > 0.999, "turned {angle}: normal {normal} at the middle");
                        let side = normal.signum();
                        (angle, sheet, widest, side)
                    })
                    .unwrap()
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let jobs: Vec<(usize, f64)> = (0..sheets.len()).flat_map(|i| [(i, 0.5_f64), (i, -0.5_f64)]).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(jobs.len());
    std::thread::scope(|scope| {
        let sheets = &sheets;
        let jobs = &jobs;
        let next = &next;
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                std::thread::Builder::new()
                    .stack_size(16 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            if idx >= jobs.len() {
                                break;
                            }
                            let (si, d) = jobs[idx];
                            let (angle, ref sheet, widest, side) = sheets[si];
                            let off =
                                crate::surfaces::offset_faces(sheet, &[0], d, 0.01).unwrap_or_else(|e| panic!("turned {angle}, offset {d}: {e}"));
                            let m = measure(&off).unwrap();
                            assert!(off.is_surface() && m.faces == 1, "turned {angle}, offset {d}: {} faces", m.faces);
                            // the pole stays on the axis, moved the distance along it: the normal there is the
                            // axis, out of the nose (-X) on the side the face's normal leaves it
                            assert!((m.bbox.min.x - (-10.0 - side * d)).abs() < 1e-4, "turned {angle}, offset {d}: starts at {}", m.bbox.min.x);
                            // and it is a point on the axis, not a rim about it at the same axial place: the
                            // boundary reaches the axis there (the meridians' ends), and every point of it
                            // within 1e-6 of the nose along the axis is within 5e-3 of it (a nose of radius of
                            // curvature at most 4.5 leaves the axis by sqrt(2 * 4.5 * 1e-6) = 3e-3 in that
                            // much)
                            let radial = |q: &Vec3| q.y.det_hypot(q.z);
                            let nose: Vec<Vec3> =
                                off.edge_polylines(0.01).unwrap().into_iter().flatten().filter(|q| q.x - m.bbox.min.x < 1e-6).collect();
                            assert!(
                                nose.iter().any(|q| radial(q) < 1e-6),
                                "turned {angle}, offset {d}: no boundary point on the axis at the nose: {nose:?}"
                            );
                            let widest_nose = nose.iter().map(radial).fold(0.0, f64::max);
                            assert!(widest_nose < 5e-3, "turned {angle}, offset {d}: a rim of radius {widest_nose} at the nose");
                            // the widest point moves along the face's normal by the distance
                            let moved = m.bbox.max.z - widest;
                            assert!((moved - side * d).abs() < 1e-4, "turned {angle}, offset {d}: widest point moved {moved}");
                        }
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// solidcore's refusal to move faces keeps its cause, whatever its words, for a caller that
/// advises by it (Parting Draft); another failure has none. (Crossing loops: the Parting Draft
/// engine tests, from a real draft.)
#[test]
fn a_refusal_to_move_faces_keeps_its_cause() {
    use solidcore_ops::error::{OffsetRefusal as Why, Unsoundness};
    use solidcraft_kernel_api::OffsetCause as Cause;
    let refused = |why| solidcraft_smlib::Error::Refused(solidcore_ops::Error::OffsetRefused { face: Some(4), why });
    let cause = |why| call_error(&refused(why)).offset;
    assert_eq!(cause(Why::FaceCloses { largest: 1.0 }), Some(Cause::FaceCloses));
    assert_eq!(cause(Why::EdgeVanishes { closes: None }), Some(Cause::EdgeVanishes));
    assert_eq!(cause(Why::LoopGapUncertified), Some(Cause::LoopGap));
    assert_eq!(cause(Why::Unsound { what: Unsoundness::Check { failures: 2, first: None } }), Some(Cause::FailsCheck));
    assert_eq!(cause(Why::Unsound { what: Unsoundness::NotManifoldSolid }), Some(Cause::NotManifold));
    assert_eq!(cause(Why::SeamOpened), None);
    let with_diagnostic = solidcraft_smlib::Error::RefusedWithDiagnostic {
        refusal: solidcore_ops::Error::OffsetRefused { face: None, why: Why::EdgeVanishes { closes: None } },
        diagnostic: "a diagnostic".into(),
    };
    assert_eq!(call_error(&with_diagnostic).offset, Some(Cause::EdgeVanishes));
    assert_eq!(call_error(&solidcraft_smlib::Error::Refused(solidcore_ops::Error::Argument)).offset, None);
    // The words are the library's own, as before.
    assert_eq!(call_error(&refused(Why::EdgeVanishes { closes: None })).words, refused(Why::EdgeVanishes { closes: None }).to_string());
}

/// A face SMLib's refusal names, by its index among the faces of the copy it was given, is told
/// as a face of the body's record: the same index for a copy in the record's own order, the
/// record face the copy's numbering gives otherwise, and none where the numbering isn't known or
/// the face isn't the record's. The error keeps its words and its failure code.
#[test]
fn a_refusal_names_its_face_in_the_record_s_numbering() {
    use crate::offset_backend::{on_face, record_face, refused_face};
    use solidcore_ops::error::OffsetRefusal as Why;
    use solidcraft_smlib::history::Order;
    let refused = |face| solidcraft_smlib::Error::Refused(solidcore_ops::Error::OffsetRefused { face, why: Why::EdgeVanishes { closes: None } });
    assert_eq!(refused_face(&refused(Some(4))), Some(4));
    assert_eq!(refused_face(&refused(None)), None);
    let diagnosed = solidcraft_smlib::Error::RefusedWithDiagnostic {
        refusal: solidcore_ops::Error::OffsetRefused { face: Some(2), why: Why::EdgeVanishes { closes: None } },
        diagnostic: "a diagnostic".into(),
    };
    assert_eq!(refused_face(&diagnosed), Some(2));
    assert_eq!(refused_face(&solidcraft_smlib::Error::Refused(solidcore_ops::Error::Argument)), None);
    // numbering: identity, mapped, unknown, past the record
    let identity = Order::default();
    let mapped = Order { faces: vec![5, 3, 0, 1, 2, 4], ..Order::default() };
    assert_eq!(record_face(Some(&identity), 4, 6), Some(4));
    assert_eq!(record_face(Some(&mapped), 0, 6), Some(5));
    assert_eq!(record_face(Some(&mapped), 1, 6), Some(3));
    assert_eq!(record_face(None, 1, 6), None);
    assert_eq!(record_face(Some(&identity), 6, 6), None);
    assert_eq!(record_face(Some(&mapped), 6, 6), None);
    assert_eq!(record_face(Some(&Order { faces: vec![9], ..Order::default() }), 0, 6), None);
    // the call's error names the face, in its own words and with its code
    let code = solidcraft_kernel_api::ErrorCode { call: "draft".into(), kind: 3, operation: "offset::draft".into(), class: "refusal".into() };
    let error = crate::failure::with_code(crate::smlib_error("SMLib draft: operation", refused(Some(1))), Some(code.clone()));
    let words = error.to_string();
    let named = on_face(error, Some(3));
    let KernelError::Wrapper { error: call, .. } = &named else { panic!("{named:?}") };
    assert_eq!(call.face, Some(3));
    assert_eq!(named.to_string(), words);
    assert_eq!(crate::failure::code_for(&named), Some(code));
    // no face, and any other error, as it was
    let plain = KernelError::Invalid("no".into());
    assert_eq!(on_face(plain.clone(), Some(3)), plain);
}

/// #28696: a body revolved from one Bézier that leaves the axis square to it (a smooth nose)
/// and comes back to it at a sharp tip, so its one face has a pole at each end, shelled closed.
/// The inward offset of the profile meets the axis short of the tip (at y = 173.494068 for
/// d = 2); the offset generator was cut at the axis only where it met it once, and this one
/// also meets it at the nose's offset, (0, d), so it ran on past the axis and the shell was
/// refused (status 1001). The same curve split in two at t = 1/2 (two faces, one pole
/// each) was shelled. The wall is the body less the cavity, each pi times the integral of
/// r^2 dy (r the radius, y along the axis): the body's along the Bézier, the cavity's along its
/// offset c + d n, whose derivative is c' + d n', from the nose's offset (0, d) to where it
/// meets the axis (y = 173.494068 for d = 2), by adaptive quadrature to 1e-13: 28161.2768401
/// for d = 2, 7487.5065305 for d = 0.5. The kernel's offset generator is a B-spline within its
/// approximation tolerance of the offset: within a millionth.
#[test]
fn shell_a_body_revolved_from_one_spline_from_the_axis_back_to_it() {
    let mut p = [Vec2::ZERO; solidcore_record::MAX_BEZIER_CTRL];
    let pts = [(0.0, 0.0), (10.0, 0.0), (24.0, 30.0), (26.0, 90.0), (10.0, 150.0), (0.0, 180.0)];
    for (i, (x, y)) in pts.iter().enumerate() {
        p[i] = Vec2::new(*x, *y);
    }
    let profile = Region2 {
        outer: Loop2 { segs: vec![Seg2::Bezier { n: 5, p }, Seg2::Line { a: Vec2::new(0.0, 180.0), b: Vec2::new(0.0, 0.0) }] },
        holes: vec![],
    };
    let b = revolve(&Plane::XZ, &[profile], Vec2::ZERO, Vec2::Y, 2.0 * PI).unwrap().pop().unwrap();
    let m = measure(&b).unwrap();
    assert_eq!(m.faces, 1);
    assert!(rel(m.volume, 114905.08514808142) < 1e-9, "{}", m.volume);
    std::thread::scope(|scope| {
        let handles: Vec<_> = [(2.0, 28161.276840144725), (0.5, 7487.506530504761)]
            .into_iter()
            .map(|(wall, want)| {
                let b = &b;
                std::thread::Builder::new()
                    .stack_size(16 << 20)
                    .spawn_scoped(scope, move || {
                        let s = shell(b, &[], wall).unwrap_or_else(|e| panic!("wall {wall}: {e}"));
                        let ms = measure(&s).unwrap();
                        assert!(rel(ms.volume, want) < 1e-6, "wall {wall}: {} vs {want}", ms.volume);
                        assert_eq!((ms.faces, ms.shells), (2, 2), "wall {wall}");
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// #30822: rounding all 12 outer edges of a hollowed block with a closed cavity far from the
/// origin (~230 m away) must preserve the cavity shell and its exact volume instead of dropping
/// it when `nest_shells` classifies the untouched cavity against the newly closed outer shell.
/// Expected volume for a 0.6 x 0.4 x 0.25 mm block with 0.03 mm wall and 0.05 mm round:
/// - rounded outer block: 0.6*0.4*0.25 - (4 - pi)*0.05^2*(0.5 + 0.3 + 0.15) - (8 - 4*pi/3)*0.05^3
///   = 0.0574848813278741 mm^3
/// - closed cavity: 0.54 * 0.34 * 0.19 = 0.034884 mm^3
/// - solid part: 0.0226008813278741 mm^3 (2 shells, 32 faces).
#[test]
fn fillet_all_outer_edges_of_hollow_block_far_from_origin_keeps_cavity() {
    let r = 0.05_f64;
    let wall = 0.03_f64;
    let (lx, ly, lz) = (0.6_f64, 0.4_f64, 0.25_f64);
    let expected_outer = lx * ly * lz - (4.0 - PI) * r * r * ((lx - 2.0 * r) + (ly - 2.0 * r) + (lz - 2.0 * r)) - (8.0 - 4.0 * PI / 3.0) * r * r * r;
    let expected_cavity = (lx - 2.0 * wall) * (ly - 2.0 * wall) * (lz - 2.0 * wall);
    let expected_vol = expected_outer - expected_cavity;

    for (name, c) in [("origin", Vec3::ZERO), ("far", Vec3::new(100_000.0, -200_000.0, 50_000.0))] {
        let b = box_solid(c, c + Vec3::new(lx, ly, lz)).unwrap();
        let s = shell(&b, &[], wall).unwrap();
        let ms = measure(&s).unwrap();
        assert_eq!((ms.shells, ms.faces), (2, 12), "{name} shell");
        let edges = [
            c + Vec3::new(0.5 * lx, 0.0, 0.0),
            c + Vec3::new(0.5 * lx, 0.0, lz),
            c + Vec3::new(0.5 * lx, ly, 0.0),
            c + Vec3::new(0.5 * lx, ly, lz),
            c + Vec3::new(0.0, 0.5 * ly, 0.0),
            c + Vec3::new(0.0, 0.5 * ly, lz),
            c + Vec3::new(lx, 0.5 * ly, 0.0),
            c + Vec3::new(lx, 0.5 * ly, lz),
            c + Vec3::new(0.0, 0.0, 0.5 * lz),
            c + Vec3::new(0.0, ly, 0.5 * lz),
            c + Vec3::new(lx, 0.0, 0.5 * lz),
            c + Vec3::new(lx, ly, 0.5 * lz),
        ];
        for (ov_name, ov) in [("KeepEdges", crate::blend::FilletOverflow::KeepEdges), ("RollPast", crate::blend::FilletOverflow::RollPast)] {
            let _g = crate::blend::fillet_overflow_scope(ov);
            let f = fillet(&s, &edges, r).unwrap_or_else(|e| panic!("{name} {ov_name}: {e}"));
            let mf = measure(&f).unwrap();
            assert_eq!((mf.shells, mf.faces), (2, 32), "{name} {ov_name}: shells/faces");
            assert!(rel(mf.volume, expected_vol) < 1e-6, "{name} {ov_name}: volume {} vs expected {expected_vol}", mf.volume);
            assert!(f.validity().is_empty(), "{name} {ov_name}: {:?}", f.validity());
        }
    }
}

/// #7961: the whole-edge table asks whether two faces lie on one surface at every end of every
/// piece, and for two free-form faces each answer compared their surfaces and recognised a
/// revolution in each (1.6 s of a ball screw's first hover). Each pair is now compared once: on
/// a slotted ball (pieces of one sphere joining across seams) the table asks more often than it
/// compares, and its answers are still [`whole_edge`]'s.
#[test]
fn the_running_on_table_compares_each_pair_of_faces_once() {
    for walls_x in [true, false] {
        let b = slotted_ball(walls_x);
        crate::topo::SAME_COUNTS.with(|c| c.set((0, 0)));
        let table = RunningOn::of(&b);
        let (asked, compared) = crate::topo::SAME_COUNTS.with(std::cell::Cell::get);
        assert!(compared > 0, "walls_x {walls_x}: the table compared faces");
        assert!(asked > compared, "walls_x {walls_x}: {asked} asks, {compared} comparisons");
        for e in 0..b.record().edges.len() {
            assert_eq!(table.whole_edge(e), whole_edge(&b, e), "walls_x {walls_x}: edge {e}");
        }
    }
}

/// The faces at many points, measured together, are those each point finds alone (#28832): on,
/// near and off a hole's wall and its rims, at a corner, repeated, past one pass's worth of
/// points. A point that is not finite fails the pass, as it fails its own call.
#[test]
fn faces_at_many_points_are_those_each_point_finds_alone() {
    let block = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
    let hole = cylinder(Vec3::new(20.0, 15.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 5.0, 12.0).unwrap();
    let b = crate::boolean(&block, &hole, crate::BoolOp::Cut).unwrap().unwrap();
    let mut pts: Vec<Vec3> = (0..150)
        .map(|k: i32| {
            let (t, d) = (f64::from(k) / 150.0 * 2.0 * PI, [0.0, 1e-9, 1e-4, 0.03, 0.5][k as usize % 5]);
            Vec3::new(20.0 + (5.0 + d) * t.det_cos(), 15.0 + (5.0 + d) * t.det_sin(), 10.0 * f64::from(k % 7) / 6.0)
        })
        .collect();
    pts.extend([Vec3::ZERO, Vec3::new(40.0, 15.0, 5.0), Vec3::new(40.0, 15.0, 5.0), Vec3::new(100.0, 0.0, 0.0)]);
    let tol = 0.04;
    let at: Vec<Option<usize>> = pts.iter().map(|p| b.face_at_point(*p).unwrap()).collect();
    let near: Vec<Option<(f64, usize)>> = pts.iter().map(|p| b.face_and_dist_at(*p, tol)).collect();
    assert_eq!(b.faces_at_points(&pts).unwrap(), at);
    assert_eq!(b.faces_and_dists_at(&pts, tol).unwrap(), near);
    let (on, within) = (at.iter().flatten().count(), near.iter().flatten().count());
    assert!(on > 30 && within > on && within < pts.len(), "{on} on a face, {within} within reach");
    // Not finite, mixed in with the others: `face_and_dist_at` answers no face, and so does the
    // pass, which goes on for the rest; `face_at_point` fails, and so does its pass.
    for (k, bad) in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY].into_iter().enumerate() {
        pts.insert(3 * k + 1, Vec3::new(bad, 15.0, 5.0));
        pts.push(Vec3::new(20.0, 15.0, bad));
    }
    let near: Vec<Option<(f64, usize)>> = pts.iter().map(|p| b.face_and_dist_at(*p, tol)).collect();
    assert_eq!(b.faces_and_dists_at(&pts, tol).unwrap(), near);
    assert_eq!(near.iter().flatten().count(), within);
    assert_eq!(b.faces_and_dists_at(&[Vec3::new(f64::NAN, 0.0, 0.0)], tol).unwrap(), [None]);
    assert!(b.face_at_point(Vec3::new(f64::NAN, 0.0, 0.0)).is_err() && b.faces_at_points(&pts).is_err());
}

/// Over a body of many faces (a plate with 25 holes), 300 points, five passes' worth, answer as
/// each point does alone (#28832): each pass is reduced to its points' answers before the next.
#[test]
fn faces_at_many_points_on_a_many_faced_body_are_those_each_point_finds_alone() {
    let mut b = box_solid(Vec3::ZERO, Vec3::new(100.0, 100.0, 10.0)).unwrap();
    for (i, j) in (0..5).flat_map(|i| (0..5).map(move |j| (f64::from(i), f64::from(j)))) {
        let hole = cylinder(Vec3::new(10.0 + 20.0 * i, 10.0 + 20.0 * j, -1.0), Vec3::new(0.0, 0.0, 1.0), 4.0, 12.0).unwrap();
        b = crate::boolean(&b, &hole, crate::BoolOp::Cut).unwrap().unwrap();
    }
    assert!(b.face_count() > 30, "{} faces", b.face_count());
    let pts: Vec<Vec3> = (0..300)
        .map(|k: i32| {
            let (i, j) = (f64::from(k % 5), f64::from(k / 5 % 5));
            let (t, d) = (f64::from(k) * 0.7, [0.0, 1e-9, 0.05, 0.5][k as usize % 4]);
            Vec3::new(10.0 + 20.0 * i + (4.0 + d) * t.det_cos(), 10.0 + 20.0 * j + (4.0 + d) * t.det_sin(), 10.0 * f64::from(k % 3) / 2.0)
        })
        .collect();
    let tol = 0.1;
    let at: Vec<Option<usize>> = pts.iter().map(|p| b.face_at_point(*p).unwrap()).collect();
    let near: Vec<Option<(f64, usize)>> = pts.iter().map(|p| b.face_and_dist_at(*p, tol)).collect();
    assert_eq!(b.faces_at_points(&pts).unwrap(), at);
    assert_eq!(b.faces_and_dists_at(&pts, tol).unwrap(), near);
    let faces: std::collections::BTreeSet<usize> = at.iter().flatten().copied().collect();
    assert!(faces.len() > 20, "{} faces found", faces.len());
}

/// A 4 x 3 x 2 box whose +x wall bulges out as the cubic (4,0) (5,0) (5,3) (4,3), cut into
/// `n` pieces at the bottom and the top and ruled between them (as `sew`'s own tests build it).
fn bulged_box_of(n: usize) -> Body {
    let p = Vec3::new;
    let bulge = |z: f64| {
        let b = [(4.0, 0.0), (5.0, 0.0), (5.0, 3.0), (4.0, 3.0)].map(|(x, y)| p(x, y, z));
        let blossom = |t: [f64; 3]| {
            let mut w = b.to_vec();
            for t in t {
                w = w.windows(2).map(|q| q[0] * (1.0 - t) + q[1] * t).collect();
            }
            w[0]
        };
        let mut ctrl = vec![b[0]];
        for i in 0..n {
            let (s, e) = (i as f64 / n as f64, (i + 1) as f64 / n as f64);
            ctrl.extend([blossom([s, s, e]), blossom([s, e, e]), blossom([e, e, e])]);
        }
        EdgeSpec::Chain { degree: 3, ctrl: ctrl.into() }
    };
    let (bottom, top) = (bulge(0.0), bulge(2.0));
    let (a, b, c, d) = (p(0., 0., 0.), p(4., 0., 0.), p(4., 3., 0.), p(0., 3., 0.));
    let (e, f, g, h) = (p(0., 0., 2.), p(4., 0., 2.), p(4., 3., 2.), p(0., 3., 2.));
    let line = |a: Vec3, b: Vec3| EdgeSpec::Line { a, b };
    let flat = |edges: Vec<EdgeSpec>| FaceSpec { loops: vec![edges], surface: SurfSpec::Plane, probe: None };
    let quad = |a, b, c, d| flat(vec![line(a, b), line(b, c), line(c, d), line(d, a)]);
    sew(&[
        flat(vec![line(a, d), line(d, c), bottom.reversed(), line(b, a)]),
        flat(vec![line(e, f), top.clone(), line(g, h), line(h, e)]),
        quad(a, b, f, e),
        quad(c, d, h, g),
        quad(d, a, e, h),
        FaceSpec {
            loops: vec![vec![bottom.clone(), line(c, g), top.reversed(), line(f, b)]],
            surface: SurfSpec::Ruled { a: bottom, b: top },
            probe: Some((p(4.75, 1.5, 1.0), Vec3::X)),
        },
    ])
    .unwrap()
}

/// The time NURBS-evaluation-heavy operations take: fillets (a box edge, a cylinder's rim, the
/// top edge of a spline wall), booleans (a cylinder through a filleted box and through a spline
/// wall) and the sew of a spline wall of 64 pieces, each run a few times (the best time kept).
/// Each result's record is written to `EVAL_BENCH_DUMP` (a directory) when that is set, to
/// compare builds byte for byte; `EVAL_BENCH_ONLY=<case>` runs one case (for `perf stat`).
#[test]
#[ignore = "timing harness; run with --profile profiling -- --ignored --nocapture"]
fn bench_nurbs_heavy_ops() {
    let dump = std::env::var_os("EVAL_BENCH_DUMP").map(std::path::PathBuf::from);
    let reps: usize = std::env::var("EVAL_BENCH_REPS").ok().and_then(|r| r.parse().ok()).unwrap_or(5);
    let only = std::env::var("EVAL_BENCH_ONLY").ok();
    let filleted_box = || fillet(&box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0)).unwrap(), &[Vec3::new(0.0, 0.0, 10.0)], 3.0).unwrap();
    let cases: Vec<(&str, Box<dyn Fn() -> Body>)> = vec![
        ("fillet_box_edge", Box::new(filleted_box)),
        ("fillet_cylinder_rim", Box::new(|| fillet(&cylinder(Vec3::ZERO, Vec3::Z, 10.0, 8.0).unwrap(), &[Vec3::new(10.0, 0.0, 8.0)], 2.0).unwrap())),
        ("fillet_spline_wall", Box::new(|| fillet(&bulged_box_of(16), &[Vec3::new(4.75, 1.5, 2.0)], 0.3).unwrap())),
        (
            "boolean_cylinder_through_filleted_box",
            Box::new(move || {
                boolean(&filleted_box(), &cylinder(Vec3::new(20.0, 15.0, -5.0), Vec3::Z, 5.0, 30.0).unwrap(), BoolOp::Cut).unwrap().unwrap()
            }),
        ),
        (
            "boolean_cylinder_through_spline_wall",
            Box::new(|| boolean(&bulged_box_of(16), &cylinder(Vec3::new(4.6, 1.5, -1.0), Vec3::Z, 0.5, 4.0).unwrap(), BoolOp::Cut).unwrap().unwrap()),
        ),
        ("sew_spline_wall_64", Box::new(|| bulged_box_of(64))),
    ];
    for (name, run) in cases {
        if only.as_deref().is_some_and(|o| o != name) {
            continue;
        }
        let body = run();
        assert!(body.validity().is_empty(), "{name}: {:?}", body.validity());
        let mut best = f64::INFINITY;
        for _ in 0..reps {
            let t = std::time::Instant::now();
            drop(run());
            best = best.min(t.elapsed().as_secs_f64() * 1e3);
        }
        println!("EVALBENCH {name} faces={} best_ms={best:.3}", body.face_count());
        if let Some(dir) = &dump {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join(format!("{name}.json")), serde_json::to_string(&brep_record(&body).unwrap()).unwrap()).unwrap();
        }
    }
}

/// #33132: a deterministic `ops_body_unkept_read` conversion refusal must settle the body's ops
/// cell and produce a `complete()` `RunningOn` table so callers cache it instead of repeating the
/// conversion on every hover, while a transient cancellation (`Stop`) still leaves the table
/// incomplete so a later hover retries.
#[test]
fn running_on_settles_a_deterministic_ops_conversion_refusal_and_keeps_cancellation_incomplete() {
    let ball = sphere(Vec3::ZERO, 12.0).unwrap();
    let rod = cylinder(Vec3::new(0.0, 0.0, -20.0), Vec3::Z, 5.0, 40.0).unwrap();
    let cut = boolean(&ball, &rod, BoolOp::Cut).unwrap().unwrap();

    // Deterministic conversion refusal (edge tolerance past solidcore-ops' limit): RunningOn::of
    // settles the refusal on the body's ops cell and returns a complete table.
    let mut rec = cut.try_record().unwrap().clone();
    rec.edges[0].tolerance = 2.0;
    let refused = Body::from_record(rec).unwrap();
    assert!(!refused.ops_settled(), "ops cell starts unsettled");
    let table = RunningOn::of(&refused);
    assert!(table.complete(), "a deterministic ops conversion refusal must produce a complete table");
    assert!(refused.ops_settled(), "the deterministic refusal must be remembered on the ops cell");

    // Transient cancellation during crease_closings leaves the table incomplete.
    let stop = solidcraft_smlib::stop::Stop::new();
    stop.stop();
    let cancelled = stop.within(|| RunningOn::of(&cut));
    assert!(!cancelled.complete(), "a cancelled crease query must leave RunningOn incomplete");
    assert!(RunningOn::of(&cut).complete(), "an uncancelled query on the same body is complete");
}

/// Two radius-5 balls with centre displacement (6, 8, 0) are tangent:
/// 6² + 8² = 100 = (5 + 5)². The exact contact answer is true.
/// Inscribed coarse reference meshes with no vertex along (3/5, 4/5, 0)
/// leave a gap at the tangent point; refining or rotating that tessellation
/// changes the triangle contact result, but must not change this answer.
#[test]
fn exact_tangent_balls_meet_without_reference_meshes() {
    let a = crate::sphere(Vec3::ZERO, 5.0).unwrap();
    let b = crate::sphere(Vec3::new(6.0, 8.0, 0.0), 5.0).unwrap();
    assert!(a.meets(&b).unwrap());
    assert_eq!(a.meets_each(&[b]).unwrap(), vec![true]);
}

/// #34473: a later round at a corner where earlier rounds meet in a mitre blends them again from
/// the body before them (`blend_corner::later_corners`, by the body's record of its rounds). A
/// plate with a 50° tip, its top edges rounded 5 mm, takes the 4.8 mm round of the tip's vertical
/// edge and its tangent chain (the mitre) that way. Moved by nothing, by 10 mm, or mirrored, the
/// plate is the same shape (a rigid motion or reflection keeps lengths, so the round's volume is
/// the original's), yet `transform_matrix` leaves the moved body no record of its rounds, so the
/// later round is made on the rounded body alone, which SMLib leaves open ("SMLib's result is not
/// a closed solid"). The record itself is unchanged by the move by nothing: the rounds are what
/// the move loses.
#[test]
fn a_moved_or_mirrored_rounded_tip_keeps_its_rounds_for_a_later_round() {
    let pts = [[-685.56, 952.4], [-535.56, 952.4], [-535.56, 1012.4], [-635.7117, 1012.4]];
    let outer = Loop2::polygon(&pts.iter().map(|p| Vec2::new(p[0], p[1])).collect::<Vec<_>>());
    let pad = extrude(&Plane::XY, &[Region2 { outer, holes: vec![] }], 0.0, 20.0).unwrap().pop().unwrap();
    let tops =
        [Vec3::new(-610.56, 952.4, 20.0), Vec3::new(-535.56, 982.4, 20.0), Vec3::new(-585.6358, 1012.4, 20.0), Vec3::new(-660.6358, 982.4, 20.0)];
    let rounded = fillet(&pad, &tops, 5.0).unwrap();
    let tip_round = |b: &Body, tip: Vec3| {
        let chain = tangent_chain(b, &[tip]).unwrap();
        measure(&fillet(b, &chain, 4.8).unwrap_or_else(|e| panic!("the tip round at {tip:?}: {e}"))).unwrap().volume
    };
    let want = tip_round(&rounded, Vec3::new(-685.56, 952.4, 7.5));
    let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let shifted = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [10.0, 0.0, 0.0, 1.0]];
    let mirror = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, -1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    for (what, m, tip) in [
        ("moved by nothing", identity, Vec3::new(-685.56, 952.4, 7.5)),
        ("moved by 10 mm", shifted, Vec3::new(-675.56, 952.4, 7.5)),
        ("mirrored", mirror, Vec3::new(-685.56, 952.4, -7.5)),
    ] {
        let moved = transform_matrix(&rounded, m).unwrap();
        assert!(moved.rounds.as_deref().and_then(crate::blend_corner::RoundsOf::get).is_some(), "{what}: the body keeps the rounds that made it");
        let got = tip_round(&moved, tip);
        assert!(rel(got, want) <= 1e-6, "{what}: {got} vs {want}");
    }
}

/// #11335: a 100 x 60 x 20 plate, its top rim rounded and then its bottom rim, 10 mm each. The
/// rounds use up the height, so at a corner only the two mitres are left to pick, one above the
/// other: with nothing running into that corner, they take a round of their own, as they do where
/// both rims were rounded at once or the plate was moved. At 9.9 mm the upright edge is left, and a
/// mitre picked without it is refused: the message names that edge.
///
/// What a ball of radius r takes off there, worked out apart from the kernel: its centre runs along
/// the quarter ellipse where the two rounds' cylinders, 10 - r in radius, meet. The area between
/// the mitre and the ball's envelope in horizontal sections, integrated over the height
/// (Gauss-Legendre, 60 and 120 points alike to 1e-13) and carried to ever finer sections, is
/// 10.942129 for r = 2 and 230.496000 for r = 9.
#[test]
fn mitres_of_rounds_that_use_up_the_height_take_a_round_of_their_own() {
    let block = box_solid(Vec3::ZERO, Vec3::new(100.0, 60.0, 20.0)).unwrap();
    let rim = |z: f64| [Vec3::new(50.0, 0.0, z), Vec3::new(100.0, 30.0, z), Vec3::new(50.0, 60.0, z), Vec3::new(0.0, 30.0, z)];
    let rims = |radius: f64| fillet(&fillet(&block, &rim(20.0), radius).unwrap(), &rim(0.0), radius).unwrap();
    // On the two mitres of the corner at the origin.
    let seams = |radius: f64| {
        let in_from_the_sides = radius * (1.0 - 0.5f64.sqrt());
        [20.0 - in_from_the_sides, in_from_the_sides].map(|z| Vec3::new(in_from_the_sides, in_from_the_sides, z))
    };
    let plate = rims(10.0);
    let volume = |b: &Body| measure(b).unwrap().volume;
    for (radius, want) in [(2.0, 10.942129), (9.0, 230.496000)] {
        let out = fillet(&plate, &seams(10.0), radius).unwrap_or_else(|e| panic!("{radius} mm: {e}"));
        assert!(out.validity().is_empty(), "{radius} mm: {:?}", out.validity());
        let taken = volume(&plate) - volume(&out);
        assert!((taken - want).abs() < 2e-5, "{radius} mm: {taken} vs {want}");
    }
    let left = rims(9.9);
    let refused = fillet(&left, &seams(9.9), 2.0).expect_err("the upright edge between the mitres is there to pick");
    assert!(refused.to_string().contains("where earlier rounds meet (a mitre)"), "{refused}");
}

/// #34474 review: two mirrored prisms with a 60° corner whose upright edge takes its round with the
/// copy's own rounds alone, where blending it again with the carried ones fails (the kernel's "Corner
/// Edge Computation Failure", and a result that is no closed solid). What a ball of radius r rolled
/// up the edge takes off, worked out by horizontal sections apart from the kernel:
/// - a section with a sharp corner of angle φ loses `K r²`, `K = cot(φ/2) − (π − φ)/2 = √3 − π/3`;
/// - over a rim rounded at the same r, the corner's radius falls with the sphere's sections, and the
///   rim's r of height loses `K · 2r³/3`;
/// - under a rim rounded R = 4 with r = 2, the ball's centre runs up the quarter ellipse where the
///   two rims' surfaces, offset by r, meet. The area between the rims' sharp corner and the balls,
///   integrated over the rim's height (Gauss-Legendre, 32 and 48 points alike to 1e-13):
///   6.912764154956.
///
/// So 24 mm of sharp corner, the 2 mm bottom rim and the 4 mm top rim take 76.311227467, and 17 mm
/// with the 3 mm top rim `K · 171` = 117.109906840. The copy's record names the round as made on the
/// copy, with the picks it was made of.
#[test]
fn a_mirrored_copy_whose_carried_rounds_do_not_blend_again_takes_the_round_with_its_own() {
    let k = 3f64.sqrt() - PI / 3.0;
    let slant = 34.64101615137754;
    let mirror = [[-1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [-120.0, 0.0, 0.0, 1.0]];
    for (what, right, height, top, bottom, radius, want) in [
        ("top 4, bottom 2, then 2", 50.0, 30.0, 4.0, Some(2.0), 2.0, k * (4.0 * 24.0 + 16.0 / 3.0) + 6.912764154956),
        ("top 3, then 3", 70.0, 20.0, 3.0, None, 3.0, k * 171.0),
    ] {
        let pts = [[0.0, 0.0], [50.0, 0.0], [right, slant], [20.000000000000004, slant]];
        let outer = Loop2::polygon(&pts.iter().map(|p| Vec2::new(p[0], p[1])).collect::<Vec<_>>());
        let prism = extrude(&Plane::XY, &[Region2 { outer, holes: vec![] }], 0.0, height).unwrap().pop().unwrap();
        let rim = |z: f64| {
            let next = pts.iter().cycle().skip(1);
            pts.iter().zip(next).map(|(a, b)| Vec3::new(0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1]), z)).collect::<Vec<_>>()
        };
        let mut rounded = fillet(&prism, &rim(height), top).unwrap();
        if let Some(bottom) = bottom {
            rounded = fillet(&rounded, &rim(0.0), bottom).unwrap();
        }
        let copy = transform_matrix(&rounded, mirror).unwrap();
        let chain = tangent_chain(&copy, &[Vec3::new(-120.0, 0.0, 0.45 * height)]).unwrap();
        let out = fillet(&copy, &chain, radius).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(out.validity().is_empty(), "{what}: {:?}", out.validity());
        let taken = measure(&copy).unwrap().volume - measure(&out).unwrap().volume;
        assert!((taken - want).abs() < 1e-6, "{what}: {taken} vs {want}");
        let (before, edges, _) = out.rounds().unwrap_or_else(|| panic!("{what}: the round is on record"));
        assert_eq!((before.face_count(), before.edge_count()), (copy.face_count(), copy.edge_count()), "{what}: made on the copy");
        assert!(!edges.is_empty() && edges.iter().all(|(_, r)| *r == radius), "{what}: {edges:?}");
    }
}

/// #34474 review: a third round that meets a mitre a mirror carried and a mitre made on the copy. A
/// 30 x 30 x 20 box, two top edges rounded 2 mm, is mirrored; the copy's two bottom edges below them
/// are rounded 2 mm, with the arc at the far end of a top round, an edge the box before the top
/// rounds does not have. So the upright edge between them, 2 mm without its tangent chain, cannot be
/// blended with every round on record, and is blended again with the copy's own, as on a copy without
/// carried rounds (0.72.0 takes 15.5261025 mm³). By hand, `K r²` of each section of the sharp 16 mm,
/// `K = 1 − π/4`; at the bottom the corner is a ball's, `K · 2r³/3`; at the top the round runs on up
/// into the mitre. There, at depth `2 − t` under the top, the section is a square of side `√(4 − t²)`
/// from the round's axis, and what lies outside the round's circle in it is
/// `4 − t² − t√(4 − t²) − π + 4 asin(t/2)` up to `t = √2`, none past it: `8√2 − 32/3` in all.
/// Together `K (64 + 16/3) + 8√2 − 32/3` = 15.526102503 mm³. A round made plainly runs on into both
/// mitres: `64 K + 2 (8√2 − 32/3)` = 15.028601207 mm³.
#[test]
fn a_round_between_a_carried_mitre_and_one_made_on_the_copy_blends_with_the_copys_own() {
    let block = box_solid(Vec3::ZERO, Vec3::new(30.0, 30.0, 20.0)).unwrap();
    let rounded = fillet(&block, &[Vec3::new(15.0, 0.0, 20.0), Vec3::new(30.0, 15.0, 20.0)], 2.0).unwrap();
    let mirror = [[-1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [-120.0, 0.0, 0.0, 1.0]];
    let copy = transform_matrix(&rounded, mirror).unwrap();
    // The arc's middle, 2 − √2 in from the box's sharp edge both ways.
    let inset = 2.0 - 2f64.sqrt();
    let arc = Vec3::new(-120.0, inset, 20.0 - inset);
    let own = fillet(&copy, &[Vec3::new(-135.0, 0.0, 0.0), Vec3::new(-150.0, 15.0, 0.0), arc], 2.0).unwrap();
    let out = fillet(&own, &[Vec3::new(-150.0, 0.0, 10.0)], 2.0).unwrap();
    assert!(out.validity().is_empty(), "{:?}", out.validity());
    let taken = measure(&own).unwrap().volume - measure(&out).unwrap().volume;
    let (k, into_mitre) = (1.0 - PI / 4.0, 8.0 * 2f64.sqrt() - 32.0 / 3.0);
    let want = k * (64.0 + 16.0 / 3.0) + into_mitre;
    let plain = 64.0 * k + 2.0 * into_mitre;
    assert!((taken - want).abs() < 1e-6, "{taken} vs {want} (made plainly: {plain})");
}

/// #34473 review: a saved moved copy's record of its rounds (`Body::with_rounds_moved_from`) is
/// refused when its history does not take each face and edge of the body moved to one of its own,
/// as a move's does. Such a history can pass `check_counts` (two faces from the same face of the
/// body moved), and the rounds, moved only when a later round asks for them, would then not be
/// carried: the copy opened without its rounds instead of the saved model being refused.
#[test]
fn a_saved_moved_copy_whose_history_is_not_one_to_one_is_refused() {
    let pts = [[-685.56, 952.4], [-535.56, 952.4], [-535.56, 1012.4], [-635.7117, 1012.4]];
    let outer = Loop2::polygon(&pts.iter().map(|p| Vec2::new(p[0], p[1])).collect::<Vec<_>>());
    let pad = extrude(&Plane::XY, &[Region2 { outer, holes: vec![] }], 0.0, 20.0).unwrap().pop().unwrap();
    let tops =
        [Vec3::new(-610.56, 952.4, 20.0), Vec3::new(-535.56, 982.4, 20.0), Vec3::new(-585.6358, 1012.4, 20.0), Vec3::new(-660.6358, 982.4, 20.0)];
    let rounded = fillet(&pad, &tops, 5.0).unwrap();
    let shifted = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [10.0, 0.0, 0.0, 1.0]];
    let mut copy = transform_matrix(&rounded, shifted).unwrap();
    copy.rounds = None;
    let read = copy.clone().with_rounds_moved_from(&rounded, shifted).unwrap();
    assert!(read.rounds.as_deref().and_then(crate::blend_corner::RoundsOf::get).is_some(), "a move's own history carries the rounds");
    let mut history = copy.history().unwrap().clone();
    let first = history.faces[0].origins.clone();
    history.faces[1].origins = first;
    let counts = (copy.face_count(), copy.edge_count());
    assert!(history.check_counts(counts, &[(rounded.face_count(), rounded.edge_count())]).is_ok(), "premise: the counts fit");
    copy.history = Some(std::sync::Arc::new(history));
    let refused = copy.with_rounds_moved_from(&rounded, shifted);
    assert!(refused.is_err(), "two faces from one face of the body moved: the record does not fit");
}

#[test]
fn issue_34643_holes_overlapping_by_2e_5_far_from_origin() {
    let lens_area = |r: f64, d: f64| -> f64 { 2.0 * r * r * cad_geom::det::acos(d / (2.0 * r)) - 0.5 * d * (4.0 * r * r - d * d).sqrt() };
    let (r_lin, h_lin, spacing) = (4.0, 10.0, 7.99998);
    let want_lin = 120.0 * 40.0 * h_lin - h_lin * (5.0 * std::f64::consts::PI * r_lin * r_lin - 4.0 * lens_area(r_lin, spacing));
    let (rc, hc, ring) = (0.05, 0.1, 0.09998);
    let want_circ = hc * (std::f64::consts::PI * 0.4 * 0.4 - 6.0 * std::f64::consts::PI * rc * rc + 6.0 * lens_area(rc, ring));
    enum Job {
        Linear(&'static str, Vec3),
        Circular(&'static str, Vec3),
        Split(&'static str, Vec3, f64, f64, f64),
    }
    let mut jobs = Vec::with_capacity(24);
    for (label, c) in [("origin", Vec3::ZERO), ("10k", Vec3::new(10_000.0, -20_000.0, 5_000.0)), ("100k", Vec3::new(100_000.0, -200_000.0, 50_000.0))]
    {
        jobs.push(Job::Linear(label, c));
    }
    for (label, c) in [("origin", Vec3::ZERO), ("1k", Vec3::new(1_000.0, -2_000.0, 500.0)), ("100k", Vec3::new(100_000.0, -200_000.0, 50_000.0))] {
        jobs.push(Job::Circular(label, c));
    }
    for (label, c) in [("origin", Vec3::ZERO), ("10k", Vec3::new(10_000.0, -20_000.0, 5_000.0))] {
        for (r, h) in [(4.0_f64, 10.0_f64), (0.05, 1.0), (50.0, 10.0)] {
            for overlap in [3.0e-5_f64, 2.2e-5, 1.5e-5] {
                jobs.push(Job::Split(label, c, r, h, overlap));
            }
        }
    }
    let failed = std::sync::Mutex::new(Vec::<String>::new());
    let workers = std::thread::available_parallelism().map_or(1, usize::from).min(jobs.len()).clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            handles.push(
                std::thread::Builder::new()
                    .stack_size(8 * 1024 * 1024)
                    .spawn_scoped(scope, || {
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(job) = jobs.get(idx) else { break };
                            let err: Option<String> = match *job {
                                Job::Linear(label, c) => {
                                    let mut body = box_solid(c, c + Vec3::new(120.0, 40.0, h_lin)).unwrap();
                                    let mut out = None;
                                    for i in 0u32..5 {
                                        let hole =
                                            cylinder(c + Vec3::new(44.00004 + f64::from(i) * spacing, 20.0, 0.0), Vec3::Z, r_lin, h_lin).unwrap();
                                        match boolean(&body, &hole, BoolOp::Cut) {
                                            Ok(Some(next)) => body = next,
                                            Ok(None) => {
                                                out = Some(format!("lin {label} i={i}: empty"));
                                                break;
                                            }
                                            Err(e) => {
                                                out = Some(format!("lin {label} i={i}: {e}"));
                                                break;
                                            }
                                        }
                                    }
                                    if out.is_none() {
                                        let m = crate::measure(&body).unwrap();
                                        let rel = (m.volume - want_lin).abs() / want_lin;
                                        if !body.validity().is_empty() || !rel.is_finite() || rel > 1e-5 {
                                            out = Some(format!("lin {label}: valid={} rel={rel:.3e}", body.validity().is_empty()));
                                        }
                                    }
                                    out
                                }
                                Job::Circular(label, c) => {
                                    let mut body = cylinder(c, Vec3::Z, 0.4, hc).unwrap();
                                    let mut out = None;
                                    for i in 0u32..6 {
                                        let ang = f64::from(i) * std::f64::consts::PI / 3.0;
                                        let hole =
                                            cylinder(c + Vec3::new(ring * cad_geom::det::cos(ang), ring * cad_geom::det::sin(ang), 0.0), Vec3::Z, rc, hc)
                                                .unwrap();
                                        match boolean(&body, &hole, BoolOp::Cut) {
                                            Ok(Some(next)) => body = next,
                                            Ok(None) => {
                                                out = Some(format!("circ {label} i={i}: empty"));
                                                break;
                                            }
                                            Err(e) => {
                                                out = Some(format!("circ {label} i={i}: {e}"));
                                                break;
                                            }
                                        }
                                    }
                                    if out.is_none() {
                                        let m = crate::measure(&body).unwrap();
                                        let rel = (m.volume - want_circ).abs() / want_circ;
                                        if !body.validity().is_empty() || !rel.is_finite() || rel > 1e-5 {
                                            out = Some(format!("circ {label}: valid={} rel={rel:.3e}", body.validity().is_empty()));
                                        }
                                    }
                                    out
                                }
                                Job::Split(label, c, r, h, overlap) => {
                                    let full_vol = std::f64::consts::PI * r * r * h;
                                    let d = 2.0 * r - overlap;
                                    let lens_vol = h * lens_area(r, d);
                                    let rest_vol = full_vol - lens_vol;
                                    let a = cylinder(c, Vec3::Z, r, h).unwrap();
                                    let b = cylinder(c + Vec3::new(d, 0.0, 0.0), Vec3::Z, r, h).unwrap();
                                    let side = b.faces(0.01).unwrap().iter().position(|f| f.plane_normal.is_none()).unwrap();
                                    match crate::split_body(&a, &crate::SplitTool::Face { body: &b, face: side }) {
                                        Ok(parts) if parts.len() == 2 => {
                                            let mut vols: Vec<f64> = parts.iter().map(|p| crate::measure(p).unwrap().volume).collect();
                                            vols.sort_by(f64::total_cmp);
                                            let valid = parts.iter().all(|p| p.validity().is_empty());
                                            let rel_lens = (vols[0] - lens_vol).abs() / lens_vol;
                                            let rel_rest = (vols[1] - rest_vol).abs() / rest_vol;
                                            if !valid || !rel_lens.is_finite() || rel_lens > 1e-2 || !rel_rest.is_finite() || rel_rest > 1e-5 {
                                                Some(format!(
                                                    "split {label} r={r} ov={overlap:e}: valid={valid} vols={vols:?} want=[{lens_vol:e}, {rest_vol:e}]"
                                                ))
                                            } else {
                                                None
                                            }
                                        }
                                        Ok(parts) => {
                                            if overlap >= 2.0e-5 {
                                                Some(format!("split {label} r={r} ov={overlap:e}: expected 2 parts, got {}", parts.len()))
                                            } else if parts.len() == 1 {
                                                let v = crate::measure(&parts[0]).unwrap().volume;
                                                let rel_full = (v - full_vol).abs() / full_vol;
                                                if !parts[0].validity().is_empty() || rel_full > 1e-5 {
                                                    Some(format!("split {label} r={r} ov={overlap:e}: 1-part wrong body v={v:e}"))
                                                } else {
                                                    None
                                                }
                                            } else {
                                                Some(format!("split {label} r={r} ov={overlap:e}: unexpected {} parts", parts.len()))
                                            }
                                        }
                                        Err(e) => {
                                            if overlap >= 2.0e-5 {
                                                Some(format!("split {label} r={r} ov={overlap:e}: refused: {e}"))
                                            } else {
                                                None
                                            }
                                        }
                                    }
                                }
                            };
                            if let Some(msg) = err {
                                failed.lock().unwrap().push(msg);
                            }
                        }
                    })
                    .unwrap(),
            );
        }
        for h in handles {
            h.join().unwrap();
        }
    });
    let failed = failed.into_inner().unwrap();
    assert!(failed.is_empty(), "#34643 failures ({}):\n{}", failed.len(), failed.join("\n"));
}

/// #34750 (#31835): a 30/8 torus at (100000, -200000, 50000), less a box from 7.99998 above its
/// centre up. The box's floor crosses the top of the tube in two circles 0.0179 either side of
/// the centre circle, and between them the tube's band lies within 2e-5 of the floor all round,
/// proved and merged as a ball's band on a cone's axis (solidcore's docs/booleans.md §6). The cut
/// was refused as not a closed solid; it is the torus less the cap, 2π² a b² − 2π a A, with A
/// the area of the tube's segment past d = 7.99998, b² (x − sin x) / 2 for x = 2 asin(w / b),
/// w = √(b² − d²).
#[test]
fn a_torus_cut_a_hair_below_its_top_keeps_the_rest() {
    let centre = Vec3::new(100000.0, -200000.0, 50000.0);
    let (a, b, floor) = (30.0, 8.0, 50007.99998);
    let corner = Vec3::new(99954.0, -200046.0, floor);
    let block = box_solid(corner, corner + Vec3::new(92.0, 92.0, 8.00002)).unwrap();
    let cut = boolean(&torus(centre, a, b).unwrap(), &block, BoolOp::Cut).unwrap_or_else(|e| panic!("{e}")).unwrap();
    assert!(cut.validity().is_empty(), "{:?}", cut.validity());
    assert_eq!(cut.record().shells.len(), 1);
    let d = floor - centre.z;
    let w = ((b - d) * (b + d)).sqrt();
    // x − sin x as its series: x is under 1e-2
    let x = 2.0 * (w / b).det_asin();
    let x2 = x * x;
    let x_less_sin = x * x2 * (1.0 / 6.0 - x2 / 120.0 + x2 * x2 / 5040.0);
    let want = 2.0 * PI * PI * a * b * b - PI * a * b * b * x_less_sin;
    let volume = measure(&cut).unwrap().volume;
    assert!((volume - want).abs() < 1e-10 * want, "{volume} vs {want}");
}

/// #32094: a block and its copy lifted to overlap it by 0.00002, turned and moved together. The
/// turn rounds the normals, so the slab's two faces are not parallel to the last digit; they
/// were taken for one face, and the slab was lost, or the boolean refused. The slab is the
/// block's face times the overlap, and the cut, the join and the two sides of a split at the
/// same height follow from it.
#[test]
fn turned_blocks_overlapping_by_a_hair_keep_the_slab() {
    let overlap = 2e-5;
    let far = Vec3::new(100000.0, -200000.0, 50000.0);
    let axis = Vec3::new(1.0, 2.0, 3.0).normalized().unwrap();
    for scale in [0.01, 1.0, 1000.0] {
        for by in [Vec3::ZERO, far] {
            let d = Vec3::new(60.0, 40.0, 25.0) * scale;
            let lift = Vec3::new(0.0, 0.0, d.z - overlap);
            let put = |b: Body| transform(&b, by, Vec3::ZERO, axis, 0.7).unwrap();
            let a = put(box_solid(Vec3::ZERO, d).unwrap());
            let b = put(box_solid(lift, lift + d).unwrap());
            let (block, slab) = (d.x * d.y * d.z, d.x * d.y * overlap);
            let built = |b: Option<Body>, want: f64, what: &str| {
                let b = b.unwrap_or_else(|| panic!("{what} at scale {scale}, moved by {by:?}: nothing left"));
                assert!(b.validity().is_empty(), "{what} at scale {scale}, moved by {by:?}: {:?}", b.validity());
                let volume = measure(&b).unwrap().volume;
                // Coordinates to 2.1e5 are held to 2.9e-11, which moves a face by a few 1e-6 of
                // the overlap. Measured against the slab for every body, so that a block with
                // the slab still on it, or without it where it belongs, doesn't pass.
                assert!((volume - want).abs() < 1e-4 * slab, "{what} at scale {scale}, moved by {by:?}: {volume} vs {want}");
            };
            for (op, want) in [(BoolOp::Intersect, slab), (BoolOp::Cut, block - slab), (BoolOp::Union, 2.0 * block - slab)] {
                let got = boolean(&a, &b, op).unwrap_or_else(|e| panic!("{op:?} at scale {scale}, moved by {by:?}: {e}"));
                built(got, want, &format!("{op:?}"));
            }
            let turned = |v: Vec3| v * 0.7f64.det_cos() + axis.cross(v) * 0.7f64.det_sin() + axis * (axis.dot(v) * (1.0 - 0.7f64.det_cos()));
            let plane = Plane::from_normal(turned(lift) + by, turned(Vec3::Z)).unwrap();
            for (side, want) in [(true, slab), (false, block - slab)] {
                let got = half_space(&a, &plane, side).unwrap_or_else(|e| panic!("split at scale {scale}, moved by {by:?}: {e}"));
                built(got.0, want, "a side of the split");
            }
        }
    }
}

/// (#34750) A torus 8.0005/8, its hole 0.0005 across, less a coaxial cylinder of radius 0.00052:
/// the band the cylinder crosses the tube's inner side in lies nearer the axis than a witness
/// step, so the band's witness would land past the axis. The band is left to the boundary
/// solve, which builds it: the torus less the sliver inside the cylinder, 2π² a b² − 2π x̄ A,
/// with A the tube's segment past d = a − r and x̄ its centre's distance from the axis.
#[test]
fn a_torus_less_a_cylinder_in_its_tiny_hole_keeps_the_rest() {
    let (a, b, r) = (8.0005, 8.0, 0.00052);
    let tube = torus(Vec3::ZERO, a, b).unwrap();
    let core = cylinder(Vec3::new(0.0, 0.0, -16.0), Vec3::Z, r, 32.0).unwrap();
    let cut = boolean(&tube, &core, BoolOp::Cut).unwrap_or_else(|e| panic!("{e}")).unwrap();
    assert!(cut.validity().is_empty(), "{:?}", cut.validity());
    assert_eq!(cut.record().shells.len(), 1);
    let d = a - r;
    let w = ((b - d) * (b + d)).sqrt();
    let area = b * b * (d / b).det_acos() - d * w;
    let centre = a - 2.0 / 3.0 * w * w * w / area;
    let want = 2.0 * PI * PI * a * b * b - 2.0 * PI * centre * area;
    let volume = measure(&cut).unwrap().volume;
    assert!((volume - want).abs() < 1e-10 * want, "{volume} vs {want}");
}

/// Two crossing rings, the lowest circle of one 0.0001 or 0.0003 µm below the middle plane of the
/// other. The trims of one face of the result start on its closed surface's start, and their
/// control points reach a little below it. The record had that face's outline a whole turn on, off
/// its surface, so their common volume measured 176 mm³ instead of 220, and the cut and union were
/// off too, without a message. At a height `z` each ring is a flat ring between two circles, so
/// their common volume is the integral of the common area of the two, four lenses of two circles.
#[test]
fn rings_crossing_a_hair_beside_a_middle_plane_keep_their_volume() {
    let lens = |a: f64, b: f64, d: f64| -> f64 {
        if d >= a + b {
            return 0.0;
        }
        if d <= (a - b).abs() {
            return PI * a.min(b) * a.min(b);
        }
        let segment = |r: f64, s: f64| {
            let angle = ((d * d + r * r - s * s) / (2.0 * d * r)).clamp(-1.0, 1.0).det_acos();
            let (sin, cos) = angle.det_sin_cos();
            r * r * (angle - sin * cos)
        };
        segment(a, b) + segment(b, a)
    };
    // The rings' main and tube radii, the distance of their axes, and the height of the second.
    let common = |(a, ra): (f64, f64), (b, rb): (f64, f64), d: f64, up: f64| -> f64 {
        let (low, high) = ((-ra).max(up - rb), ra.min(up + rb));
        let (middle, half) = (0.5 * (low + high), 0.5 * (high - low));
        let steps = 4000;
        let sum: f64 = (0..steps)
            .map(|k| {
                let (sin, cos) = (PI * (f64::from(k) + 0.5) / f64::from(steps)).det_sin_cos();
                let z = middle - half * cos;
                let u = (ra * ra - z * z).max(0.0).sqrt();
                let v = (rb * rb - (z - up) * (z - up)).max(0.0).sqrt();
                (lens(a + u, b + v, d) - lens(a - u, b + v, d) - lens(a + u, b - v, d) + lens(a - u, b - v, d)) * sin
            })
            .sum();
        sum * PI / f64::from(steps) * half
    };
    let turned = |body: &Body, by: Vec3, angle: f64| transform(body, by, Vec3::ZERO, Vec3::new(0.6, 0.0, 0.8), angle).unwrap();
    let mut wrong = Vec::new();
    for (scale, below, by, angle) in [
        (1.0, 1e-7, Vec3::ZERO, 0.0),
        (1.0, 3e-7, Vec3::ZERO, 0.0),
        (1.0, 1e-7, Vec3::ZERO, 0.7),
        (1.0, 1e-7, Vec3::new(100_000.0, -200_000.0, 50_000.0), 0.0),
        (0.01, 1e-7, Vec3::ZERO, 0.0),
        (1000.0, 1e-7, Vec3::ZERO, 0.0),
        // on the plane, and as far above it
        (1.0, 0.0, Vec3::ZERO, 0.0),
        (1.0, -1e-7, Vec3::ZERO, 0.0),
    ] {
        let (first, second) = ((9.0 * scale, 3.5 * scale), (15.0 * scale, 3.75 * scale));
        let (d, up) = (18.0 * scale, (3.75 - below) * scale);
        let a = turned(&torus(Vec3::ZERO, first.0, first.1).unwrap(), by, angle);
        let b = turned(&torus(Vec3::new(d, 0.0, up), second.0, second.1).unwrap(), by, angle);
        let whole = |(r, t): (f64, f64)| 2.0 * PI * PI * r * t * t;
        let shared = common(first, second, d, up);
        for (what, x, y, op, want) in [
            ("intersect", &a, &b, BoolOp::Intersect, shared),
            ("intersect, swapped", &b, &a, BoolOp::Intersect, shared),
            ("cut", &a, &b, BoolOp::Cut, whole(first) - shared),
            ("union", &a, &b, BoolOp::Union, whole(first) + whole(second) - shared),
        ] {
            let made = boolean(x, y, op).unwrap_or_else(|e| panic!("{what} x{scale} {below:e}: {e}")).unwrap();
            assert!(made.validity().is_empty(), "{what} x{scale} {below:e}: {:?}", made.validity());
            let volume = measure_mass(&made).unwrap().volume;
            if (volume - want).abs() > 1e-6 * whole(first) {
                wrong.push(format!("{what} x{scale} {below:e} at {by:?} turned {angle}: {volume}, not {want}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// #35263: two equal parallel cylinders overlapping by 2e-5 must join and intersect cleanly
/// across scales (r = 5, 50, 500, 5000), both at the origin and 100 km away, in either
/// operand order.
#[test]
fn issue_35263_parallel_cylinders_overlapping_by_2e_5() {
    const OVERLAP: f64 = 2.0e-5;
    let lens_area = |r: f64, delta: f64| -> f64 {
        let phi = 4.0 * cad_geom::det::asin((delta / (4.0 * r)).sqrt());
        let diff = if phi < 1.0e-3 {
            let p2 = phi * phi;
            phi * p2 * (1.0 / 6.0 - p2 * (1.0 / 120.0 - p2 / 5040.0))
        } else {
            phi - cad_geom::det::sin(phi)
        };
        r * r * diff
    };

    let jobs: Vec<(f64, f64, &str, Vec3)> = [(5.0, 20.0), (50.0, 200.0), (500.0, 2000.0), (5000.0, 20000.0)]
        .into_iter()
        .flat_map(|(r, h)| [("origin", Vec3::ZERO), ("far", Vec3::new(100_000.0, -200_000.0, 50_000.0))].into_iter().map(move |(p, b)| (r, h, p, b)))
        .collect();
    let workers = std::thread::available_parallelism().map_or(2, usize::from).min(jobs.len()).clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let failed = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                let jobs = &jobs;
                let next = &next;
                let failed = &failed;
                std::thread::Builder::new()
                    .stack_size(16 << 20)
                    .spawn_scoped(scope, move || {
                        let mut local = Vec::new();
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(&(r, h, place, base)) = jobs.get(idx) else { break };
                            let d = 2.0 * r - OVERLAP;
                            let lens = lens_area(r, OVERLAP) * h;
                            let cyl = std::f64::consts::PI * r * r * h;
                            let a = cylinder(base, Vec3::Z, r, h).unwrap();
                            let b = cylinder(Vec3::new(base.x + d, base.y, base.z), Vec3::Z, r, h).unwrap();
                            for (op_name, op, want) in [("union", BoolOp::Union, 2.0 * cyl - lens), ("intersect", BoolOp::Intersect, lens)] {
                                for (tag, lhs, rhs) in [("a,b", &a, &b), ("b,a", &b, &a)] {
                                    match boolean(lhs, rhs, op) {
                                        Err(e) => local.push(format!("r={r} {place} {op_name} ({tag}): {e}")),
                                        Ok(None) => local.push(format!("r={r} {place} {op_name} ({tag}): empty")),
                                        Ok(Some(out)) => {
                                            let m = crate::measure(&out).unwrap();
                                            let rel = (m.volume - want).abs() / want;
                                            if !out.validity().is_empty() {
                                                local.push(format!("r={r} {place} {op_name} ({tag}): invalid: {:?}", out.validity()));
                                            } else if rel.is_nan() || rel > 1.0e-5 {
                                                local.push(format!("r={r} {place} {op_name} ({tag}): vol={} vs {want} (rel={rel:.3e})", m.volume));
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        if !local.is_empty() {
                            failed.lock().unwrap().extend(local);
                        }
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
    let failed = failed.into_inner().unwrap();
    assert!(failed.is_empty(), "#35263 failures ({}):\n{}", failed.len(), failed.join("\n"));
}

/// A ring split by a coaxial cylinder's wall that stops 0.00002 or 0.00003 mm short of its outer
/// equator, by the wall alone and by the whole cylinder: the thin ring outside comes off (#31836).
/// Its section is the circle's segment of depth d, 4/3 d sqrt(2 r d) to a part in a million.
#[test]
fn a_ring_splits_at_a_coaxial_wall_a_hair_inside_its_equator() {
    let (major, minor) = (30.0, 8.0);
    let whole = 2.0 * PI * PI * major * minor * minor;
    for d in [2e-5, 3e-5] {
        let ring = torus(Vec3::ZERO, major, minor).unwrap();
        let tool = cylinder(Vec3::new(0.0, 0.0, -16.0), Vec3::Z, major + minor - d, 32.0).unwrap();
        let wall = tool.faces(0.01).unwrap().iter().position(|f| f.plane_normal.is_none()).unwrap();
        let thin = 2.0 * PI * (major + minor) * 4.0 / 3.0 * d * (2.0 * minor * d).sqrt();
        for (by, parts) in [
            ("the wall", split_body(&ring, &SplitTool::Face { body: &tool, face: wall }).unwrap()),
            ("the cylinder", split_body_by_faces(&ring, &tool, wall, &[wall]).unwrap()),
        ] {
            let mut volumes: Vec<f64> = parts.iter().map(|p| measure(p).unwrap().volume).collect();
            volumes.sort_by(f64::total_cmp);
            assert!(parts.iter().all(|p| p.validity().is_empty()), "{d} by {by}");
            let [small, large] = volumes[..] else { panic!("{d} by {by}: {volumes:?}") };
            assert!(rel(small, thin) < 1e-2 && (small + large - whole).abs() < 1e-7 * whole, "{d} by {by}: {volumes:?}, not {thin}");
        }
    }
}

/// A ball in a ring's hole that touches it all round within the tolerance has nothing in common
/// with it, and a ball inside a ring that comes a hair out of its top takes away its own volume at
/// most: the first came back as ring and ball joined, or the whole ring, the second as the ring
/// with the ball added to it (#31836). Refused, or right.
#[test]
fn a_ball_that_barely_touches_a_ring_adds_nothing_to_a_cut_or_an_intersection() {
    let turned = (Vec3::new(-0.6313696762399654, -0.6224841973312984, 0.13010688176145155), 134.148_f64.to_radians());
    for (major, minor, radius, x, turn) in [
        (84.065, 44.169, 39.89600118147891, 0.0000023539121783706815, None),
        (178.569, 86.735, 91.8340272332382, 0.00008715952607967293, Some(turned)),
    ] {
        let put = |b: Body| match turn {
            None => b,
            Some((axis, angle)) => transform(&b, Vec3::ZERO, Vec3::ZERO, axis, angle).unwrap(),
        };
        let (ring, ball) = (put(torus(Vec3::ZERO, major, minor).unwrap()), put(sphere(Vec3::new(x, 0.0, 0.0), radius).unwrap()));
        for (a, b) in [(&ring, &ball), (&ball, &ring)] {
            match boolean(a, b, BoolOp::Intersect) {
                Ok(Some(common)) => {
                    let v = measure(&common).unwrap().volume;
                    assert!(v < 1.0, "ring {major}: {v} mm3 in common");
                }
                Ok(None) => {}
                Err(e) => println!("ring {major}: refused: {e}"),
            }
        }
    }
    // the ball comes out of the ring's top by 0.0000028 and by 0.00000011 mm
    for (major, minor, radius, centre) in [
        (40.94822558495079, 26.94395671384723, 5.702205865014795, Vec3::new(35.070048570693295, -21.138800150558016, 21.2417536260801)),
        (4.211913192828581, 0.6380377728321607, 0.5231258681422802, Vec3::new(-1.6648977361336126, 3.8688923831169846, 0.11491201592245659)),
    ] {
        let (ring, ball) = (torus(Vec3::ZERO, major, minor).unwrap(), sphere(centre, radius).unwrap());
        let want = measure(&ring).unwrap().volume - 4.0 / 3.0 * PI * radius * radius * radius;
        match boolean(&ring, &ball, BoolOp::Cut) {
            Ok(Some(left)) => {
                let v = measure(&left).unwrap().volume;
                assert!(rel(v, want) < 1e-6, "ring {major}: {v}, not {want}");
            }
            Ok(None) => panic!("ring {major}: nothing left"),
            Err(e) => println!("ring {major}: refused: {e}"),
        }
    }
}

/// Half a ball that comes 0.000012 mm out of half a coaxial cone, both cut off in one plane through
/// the axis and turned together (#31836). A ray from a point just outside the cone passed the thin
/// band's edges and met nothing, so the band of the ball was taken as inside the cone and nothing
/// built. The band's section is the circle's segment of depth d, 4/3 d sqrt(2 r d), carried half
/// round at r cos(slope) from the axis.
#[test]
fn half_a_ball_a_hair_out_of_half_a_cone_joins_it_and_is_cut_from_it() {
    let (radius, depth, height) = (12.0, 1.2e-5, 24.0);
    let (sin, cos) = 24.23055512646399_f64.to_radians().det_sin_cos();
    let [low, high] = [-height, height].map(|z| (radius - depth - z * sin) / cos);
    let cone = revolve_about_axis(Vec3::ZERO, -Vec3::Z, &[[0.0, -height], [low, -height], [high, height], [0.0, height]]).pop().unwrap();
    let side = box_solid(Vec3::new(0.0, -100.0, -100.0), Vec3::new(100.0, 100.0, 100.0)).unwrap();
    let axis = Vec3::new(-0.45377875434305803, 0.7626961216648419, 0.46084646912423133);
    let put = |b: &Body| {
        let half = boolean(b, &side, BoolOp::Intersect).unwrap().unwrap();
        transform(&half, Vec3::ZERO, Vec3::ZERO, axis, 1.403775240480222).unwrap()
    };
    let (ball, cone) = (put(&sphere(Vec3::ZERO, radius).unwrap()), put(&cone));
    let (half_ball, half_cone) = (2.0 / 3.0 * PI * radius * radius * radius, PI * height / 3.0 * (low * low + low * high + high * high));
    let band = PI * radius * cos * 4.0 / 3.0 * depth * (2.0 * radius * depth).sqrt();
    let left = boolean(&ball, &cone, BoolOp::Cut).unwrap().unwrap();
    assert!(left.validity().is_empty() && rel(measure(&left).unwrap().volume, band) < 1e-3, "the band");
    for (what, made, want) in [
        ("common part", boolean(&ball, &cone, BoolOp::Intersect), half_ball),
        ("cut", boolean(&cone, &ball, BoolOp::Cut), half_cone - half_ball),
        ("join", boolean(&ball, &cone, BoolOp::Union), half_cone),
    ] {
        let made = made.unwrap_or_else(|e| panic!("{what}: {e}")).unwrap();
        assert!(made.validity().is_empty(), "{what}");
        let volume = measure(&made).unwrap().volume;
        assert!(rel(volume, want) < 1e-8, "{what}: {volume}, not {want}");
    }
}

/// A ring whose seam circle runs 0.1 degrees beside the middle of the thin band that a second ring,
/// of rectangular section and 0.000025 mm inside it there, leaves (#31836). Read by their proof, the
/// band's pieces met faces read another way: the cut was an open shell and nothing was in common.
/// Done once more as before, both build. What the rectangle, as wide as 2 w, leaves of its corners
/// outside the circle is 2 pi times the integral of the distance from the axis over that area.
#[test]
fn a_ring_with_its_seam_in_the_thin_band_of_a_square_ring_is_cut_by_it() {
    let (major, minor, inside, w, deep) = (14.0, 8.0, 2.5e-5, 2.0, 4.0);
    let (sin, cos) = (-PI / 6.0).det_sin_cos();
    let (n, t) = (Vec2::new(cos, sin), Vec2::new(-sin, cos));
    let q = Vec2::new(major, 0.0) + n * (minor - inside);
    let ring = |outer: Loop2| {
        let plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
        revolve(&plane, &[Region2 { outer, holes: vec![] }], Vec2::ZERO, Vec2::Y, 2.0 * PI).unwrap().pop().unwrap()
    };
    let round = ring(Loop2::circle_from(Vec2::new(major, 0.0), minor, (-30.1_f64).to_radians()));
    let square = ring(Loop2::polygon(&[q - t * w, q + t * w, q + t * w - n * deep, q - t * w - n * deep]));
    // over s along the rectangle's side, from where it leaves the circle to its corner, the area
    // lies between sqrt(minor^2 - s^2) and the side, both measured from the circle's centre
    let side = minor - inside;
    let half_chord = (minor * minor - side * side).sqrt();
    let under = |s: f64| 0.5 * (s * (minor * minor - s * s).sqrt() + minor * minor * (s / minor).det_asin());
    let area = side * (w - half_chord) - (under(w) - under(half_chord));
    let moment = 0.5 * ((side * side - minor * minor) * (w - half_chord) + (w * w * w - half_chord * half_chord * half_chord) / 3.0);
    let corners = 2.0 * PI * 2.0 * (major * area + cos * moment);
    let whole = 2.0 * PI * PI * major * minor * minor;
    let common = 2.0 * PI * (major + (side - deep / 2.0) * cos) * 2.0 * w * deep - corners;
    for (what, op, want) in [("cut", BoolOp::Cut, whole - common), ("common part", BoolOp::Intersect, common)] {
        let (made, _) = validating(Validation::EachFeature, || boolean(&round, &square, op));
        let made = made.unwrap_or_else(|e| panic!("{what}: {e}")).unwrap();
        assert!(made.validity().is_empty(), "{what}");
        let volume = measure(&made).unwrap().volume;
        assert!(rel(volume, want) < 1e-6, "{what}: {volume}, not {want}");
    }
}

/// Cuts of a ring by balls made ahead and judged together, as a pattern makes them: the first ball
/// comes 0.0000028 mm out of the ring's top, and its cut came back as the ring with the ball added
/// to it (#31836). No cut may hold more than the one before it.
#[test]
fn a_ball_that_barely_leaves_a_ring_adds_nothing_to_cuts_made_ahead() {
    let ring = torus(Vec3::ZERO, 40.94822558495079, 26.94395671384723).unwrap();
    let balls = [
        sphere(Vec3::new(35.070048570693295, -21.138800150558016, 21.2417536260801), 5.702205865014795).unwrap(),
        sphere(Vec3::new(-68.0, 0.0, 0.0), 4.0).unwrap(),
        sphere(Vec3::new(0.0, 68.0, 0.0), 4.0).unwrap(),
    ];
    let tools: Vec<&Body> = balls.iter().collect();
    let cut = |a: &Body, b: &Body| boolean(a, b, BoolOp::Cut);
    let (made, _) = validating(Validation::EachFeature, || cut_in_turn(&ring, &tools, &cut));
    let Ok(made) = made else { return };
    let mut before = measure(&ring).unwrap().volume;
    for (i, left) in made.iter().enumerate() {
        let volume = measure(left.as_ref().unwrap()).unwrap().volume;
        assert!(volume < before, "cut {i}: {volume} left of {before}");
        before = volume;
    }
}

/// #29806: two boxes whose edges cross just past the tolerance (1e-5) are joined, cut and
/// intersected in every quarter turn of the scene, through the application's boolean; and so are
/// two whose edges cross within 4e-5 of an end of one of them.
#[test]
fn boxes_whose_edges_cross_by_a_hair_combine_in_every_turn() {
    let (h, turned) = (0.5f64.sqrt(), |b: &Body, quarters: usize| {
        let quarter = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        (0..quarters).fold(b.clone(), |b, _| transform_matrix(&b, quarter).unwrap())
    });
    let (mid, a_ends, b_ends) = ([5.0, 10.0], [3.1470197683021396e-5, 10.0], [5.0, 2.279923057512323e-5]);
    for (depth, [on_a, on_b]) in [(1.01e-5, mid), (1.2e-5, mid), (1.4e-5, mid), (1.306e-5, a_ends), (1.192e-5, b_ends)] {
        let a = box_solid(Vec3::new(-on_a, -10.0, -10.0), Vec3::new(5.0, 0.0, 0.0)).unwrap();
        let b = box_solid(Vec3::new(0.0, 0.0, -on_b), Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let s = -depth * h;
        // turned 45 degrees about z, then about x: its edge runs along (0, -1, 1), `depth` inside a
        let b = transform_matrix(&b, [[h, 0.5, 0.5, 0.0], [-h, 0.5, 0.5, 0.0], [0.0, -h, h, 0.0], [0.0, s, s, 1.0]]).unwrap();
        let volumes = [100.0 * (5.0 + on_a), 100.0 * (10.0 + on_b)];
        for quarters in 0..4 {
            let (a, b) = (turned(&a, quarters), turned(&b, quarters));
            for (op, whole) in [(BoolOp::Union, volumes[0] + volumes[1]), (BoolOp::Cut, volumes[0]), (BoolOp::Intersect, 0.0)] {
                let row = format!("depth {depth:e}, ends {on_a:e} {on_b:e}, {quarters} quarter turns, {op:?}");
                let made = boolean(&a, &b, op).map_err(|e| format!("{row}: {e}")).unwrap();
                let v = made.map_or(0.0, |m| {
                    // (the intersection is a real sliver, 2/3 of the depth cubed: at 1.01e-5 that is
                    // 7e-16, which `validity` calls a volume of 0)
                    assert!(op == BoolOp::Intersect || m.validity().is_empty(), "{row}: {:?}", m.validity());
                    measure(&m).unwrap().volume
                });
                assert!((v - whole).abs() <= 1e-9 * 2000.0, "{row}: {v} for {whole}");
            }
        }
    }
}

/// #29806: two boxes whose edges cross deeper than the tolerance (1e-5) join to one body, whichever
/// way the scene is turned. From 1.16e-5 to 1.41e-5 the first reading, of the short lines between
/// the crossings as running along the edges, makes two valid bodies that touch at a point. Up to
/// the tolerance the edges do only touch.
#[test]
fn boxes_whose_edges_cross_by_a_hair_join_to_one_body() {
    let h = 0.5f64.sqrt();
    let quarter = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    for (depth, pieces) in [(9e-6, 2), (1.01e-5, 1), (1.1e-5, 1), (1.2e-5, 1), (1.3e-5, 1), (1.41e-5, 1), (1.45e-5, 1), (3e-5, 1)] {
        let mut a = box_solid(Vec3::new(-5.0, -10.0, -10.0), Vec3::new(5.0, 0.0, 0.0)).unwrap();
        let b = box_solid(Vec3::new(0.0, 0.0, -10.0), Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let s = -depth * h;
        // turned 45 degrees about z, then about x: its edge runs along (0, -1, 1), `depth` inside a
        let mut b = transform_matrix(&b, [[h, 0.5, 0.5, 0.0], [-h, 0.5, 0.5, 0.0], [0.0, -h, h, 0.0], [0.0, s, s, 1.0]]).unwrap();
        for quarters in 0..4 {
            let row = format!("depth {depth:e}, {quarters} quarter turns");
            for (way, made) in [("boolean", boolean(&a, &b, BoolOp::Union).map(Option::unwrap)), ("union_all", union_all(&[&a, &b]))] {
                let made = made.map_err(|e| format!("{row}, {way}: {e}")).unwrap();
                assert!(made.validity().is_empty(), "{row}, {way}: {:?}", made.validity());
                assert_eq!(made.material_region_count(), pieces, "{row}, {way}");
                assert!((measure(&made).unwrap().volume - 3000.0).abs() <= 3e-6, "{row}, {way}");
            }
            (a, b) = (transform_matrix(&a, quarter).unwrap(), transform_matrix(&b, quarter).unwrap());
        }
    }
}
