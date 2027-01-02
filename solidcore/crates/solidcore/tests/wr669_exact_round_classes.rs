//! WR-669 (`fixes.fillet_exact_round_classes`, the SolidCraft fork's tangency-labs/smlib@b5f2867
//! and 7ac037e): a constant round is exact by one classification of its spine from its
//! faces' kinds and placement, in place of upstream's try-chain (planes and cones only,
//! cylinder then torus, each gated on the edge's shape).
//!
//! - A sphere is a quadric now: the concave round where a coaxial cylinder leaves a ball
//!   is the ball's arc turned about the axis (a surface of revolution of the exact volume),
//!   where upstream traces and fits it.
//! - The point class (two cylinders as wide as the ball, their axes meeting) is the ball's
//!   piece, where upstream fails 1001.
//! - Rounds the try-chain already made exact (a box edge's cylinder, a plate's rim on a
//!   boss's torus) come out as before.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use solidcore::blend::fillet_executive::api::fillet_edges;
use solidcore::boolean::api_brep::boolean_union;
use solidcore::geom::attribute::{AttributeStore, ObjectKey};
use solidcore::mass::integrator::properties::{brep_volume, PropertyAttributes};
use solidcore::math::det;
use solidcore::math::{Point3, PI};
use solidcore::primitive::api_primitives::{
    create_box, create_cone, create_cylinder, create_sphere,
};
use solidcore::primitive::api_surface_ops::create_offset_surface;
use solidcore::surface::procedural_blend::convert::{exact_rebuild, exact_to_record};
use solidcore::surface::procedural_blend::exact::ExactClass;
use solidcore::surface::procedural_blend::record::SupportRecord;
use solidcore::surface::procedural_blend::BlendNet;
use solidcore::surface::surface::SurfaceKind;
use solidcore::topology::brep::validation::{check_brep, CheckLevel};
use solidcore::topology::face::p2 as face;
use solidcore::topology::{edge, EdgeId};
use solidcore::{Brep, Kernel};

fn volume(k: &Kernel, b: &mut Brep) -> f64 {
    volume_to(k, b, 1e-12)
}

fn volume_to(k: &Kernel, b: &mut Brep, accuracy: f64) -> f64 {
    let store = AttributeStore::default();
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &|_| ObjectKey(0),
    };
    brep_volume(k, b, accuracy, &attrs).unwrap()
}

fn midpoint(k: &Kernel, b: &Brep, e: EdgeId) -> Point3 {
    let ivl = edge::interval(b, e).unwrap();
    let curve = edge::curve(b, e).unwrap().unwrap();
    curve
        .evaluate(k, 0.5 * (ivl.min() + ivl.max()), 0, true, false)
        .unwrap()[0]
}

fn edges_where(k: &Kernel, b: &Brep, keep: impl Fn(Point3) -> bool) -> Vec<EdgeId> {
    let edges: Vec<EdgeId> = b.edges().ids().collect();
    edges
        .into_iter()
        .filter(|&e| keep(midpoint(k, b, e)))
        .collect()
}

/// The number of faces on a surface of revolution (or torus).
fn revolved_faces(b: &Brep) -> usize {
    b.faces()
        .ids()
        .filter(|&f| {
            matches!(
                face::surface(b, f)
                    .unwrap()
                    .map(solidcore::surface::surface::Surface::kind),
                Some(SurfaceKind::SurfOfRevolution(_) | SurfaceKind::Torus(_))
            )
        })
        .count()
}

/// The r5 ball about the origin with the r2 cylinder up the z axis from z = 0 to 10
/// standing out of it, the concave edge where they meet (z = sqrt 21) rounded r1.
fn ball_and_peg(exact: bool) -> (Kernel, Brep, f64, solidcore::Result<()>) {
    let mut k = Kernel::default();
    k.fixes.fillet_exact_round_classes = exact;
    let ball = create_sphere(&mut k, Point3::new(0.0, 0.0, 0.0), 5.0).unwrap();
    let peg = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 2.0, 10.0).unwrap();
    let mut b = boolean_union(&mut k, ball, peg).unwrap();
    let before = volume_to(&k, &mut b, 1e-7);
    let rim = edges_where(&k, &b, |m| (m.z - 21f64.sqrt()).abs() < 1e-6);
    assert_eq!(rim.len(), 1, "the rim edge");
    let r = fillet_edges(&mut k, &mut b, &rim, 1.0, 1, 1, 1.0);
    (k, b, before, r)
}

/// The volume the r1 round adds between the r2 cylinder and the r5 ball: the ball of
/// radius 1 centred 3 from the axis at height zc = sqrt 27 touches the cylinder at
/// rho = 2 and the ball at rho = 2.5; the region between the sphere and the ball's arc,
/// turned about the axis: `2 pi int_2^2.5 rho (zb(rho) - zs(rho)) drho`.
fn ball_and_peg_round_volume() -> f64 {
    let zc = 27f64.sqrt();
    // int rho (zc - sqrt(1 - (rho - 3)^2)) drho, u = rho - 3
    let arc = |u: f64| {
        let w = 1.0 - u * u;
        -(w * w.sqrt()) / 3.0 + 3.0 * (u * w.sqrt() + det::asin(u)) / 2.0
    };
    let ball_part = zc * (2.5f64 * 2.5 - 2.0 * 2.0) / 2.0 - (arc(-0.5) - arc(-1.0));
    // int rho sqrt(25 - rho^2) drho
    let sphere = |rho: f64| -det::powf(25.0 - rho * rho, 1.5) / 3.0;
    let sphere_part = sphere(2.5) - sphere(2.0);
    2.0 * PI * (ball_part - sphere_part)
}

/// The largest distance, over a 21 x 21 grid of each revolved face's natural domain,
/// between the ball's radius 1 and the distance from the spine (the circle rho = 3,
/// z = sqrt 27 the ball's centre runs on).
fn revolved_off_spine(k: &Kernel, b: &Brep) -> f64 {
    let zc = 27f64.sqrt();
    let mut worst = 0.0f64;
    for f in b.faces().ids() {
        let Some(s) = face::surface(b, f).unwrap() else {
            continue;
        };
        if !matches!(
            s.kind(),
            SurfaceKind::SurfOfRevolution(_) | SurfaceKind::Torus(_)
        ) {
            continue;
        }
        let d = s.natural_uv_domain_with_nurb(k).unwrap();
        for i in 0..=20 {
            for j in 0..=20 {
                let u = d.min().x + (d.max().x - d.min().x) * f64::from(i) / 20.0;
                let v = d.min().y + (d.max().y - d.min().y) * f64::from(j) / 20.0;
                let p = s
                    .evaluate_point(k, solidcore::geom::vector2d::Point2::new(u, v))
                    .unwrap();
                let rho = (p.x * p.x + p.y * p.y).sqrt();
                let off = (det::powi(rho - 3.0, 2) + det::powi(p.z - zc, 2)).sqrt() - 1.0;
                worst = worst.max(off.abs());
            }
        }
    }
    worst
}

#[test]
fn a_round_between_a_ball_and_a_coaxial_peg_is_revolved_and_exact() {
    let (k, mut b, before, r) = ball_and_peg(true);
    r.unwrap();
    assert_eq!(
        revolved_faces(&b),
        1,
        "the round is a surface of revolution"
    );
    let off = revolved_off_spine(&k, &b);
    assert!(off < 1e-12, "the round is off the ball by {off:e}");
    let after = volume_to(&k, &mut b, 1e-7);
    let added = ball_and_peg_round_volume();
    assert!(
        (after - (before + added)).abs() < 1e-6 * after,
        "{before} + {added} != {after} (off {:e})",
        after - before - added
    );
}

#[test]
fn upstream_traces_the_round_between_a_ball_and_a_peg() {
    let (_, b, _, r) = ball_and_peg(false);
    r.unwrap();
    assert_eq!(revolved_faces(&b), 0, "upstream fits the traced round");
}

/// A 25 x 25 x 10 tray, bottom edges R2, then the vertical edges R2 (the corner ball where
/// two bottom rounds meet: the point class) as in tangency-labs/solidcore#416.
fn tray(exact: bool) -> (f64, f64, solidcore::Result<()>) {
    let (rounded, after, r, _, _) = tray_body(exact);
    (rounded, after, r)
}

/// [`tray`], also the kernel and the tray.
fn tray_body(exact: bool) -> (f64, f64, solidcore::Result<()>, Kernel, Brep) {
    let mut k = Kernel::default();
    k.fixes.fillet_exact_round_classes = exact;
    let mut tray = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 25.0, 25.0, 10.0).unwrap();
    let bottom = edges_where(&k, &tray, |m| m.z.abs() < 1e-6);
    fillet_edges(&mut k, &mut tray, &bottom, 2.0, 1, 1, 1.0).unwrap();
    let rounded = volume(&k, &mut tray);
    let near_side = |v: f64, side: f64| (v.min(side - v) > 0.1) && (v.min(side - v) < 1.9);
    let vertical = edges_where(&k, &tray, |m| {
        (m.z - 6.0).abs() < 1e-6
            || (m.z > 0.1 && m.z < 1.9 && near_side(m.x, 25.0) && near_side(m.y, 25.0))
    });
    let r = fillet_edges(&mut k, &mut tray, &vertical, 2.0, 1, 1, 1.0);
    let after = volume(&k, &mut tray);
    (rounded, after, r, k, tray)
}

#[test]
fn the_point_class_makes_the_corner_ball() {
    // each vertical edge loses (1 - pi/4) 4 along 8, each corner the octant of the two
    // bottom rounds' crossing (16/3) less the corner ball's (4 pi / 3)
    let removed = 4.0 * (32.0 * (1.0 - PI / 4.0) + 16.0 / 3.0 - 4.0 * PI / 3.0);
    let (rounded, after, r) = tray(true);
    r.unwrap();
    assert!(
        (after - (rounded - removed)).abs() < 1e-7 * after,
        "{rounded} {after}"
    );
    // without the exact classes the corner goes through the ball patch (WR-420/541),
    // where upstream failed 1001: the same body
    let (rounded, after, r) = tray(false);
    r.unwrap();
    assert!(
        (after - (rounded - removed)).abs() < 1e-7 * after,
        "{rounded} {after}"
    );
}

/// A 20 x 20 x 4 plate with an r3 boss 6 high at its centre, the boss's foot (plane square
/// to the cylinder's axis: the circle class) and one plate edge (two planes: the line
/// class) rounded r1.
fn plate_and_boss(exact: bool) -> (f64, usize) {
    let (k, mut b) = plate_and_boss_body(exact);
    (volume(&k, &mut b), revolved_faces(&b))
}

/// [`plate_and_boss`]'s body.
fn plate_and_boss_body(exact: bool) -> (Kernel, Brep) {
    let mut k = Kernel::default();
    k.fixes.fillet_exact_round_classes = exact;
    let plate = create_box(&mut k, Point3::new(-10.0, -10.0, 0.0), 20.0, 20.0, 4.0).unwrap();
    let boss = create_cylinder(&mut k, Point3::new(0.0, 0.0, 2.0), 3.0, 8.0).unwrap();
    let mut b = boolean_union(&mut k, plate, boss).unwrap();
    let foot = edges_where(&k, &b, |m| {
        (m.z - 4.0).abs() < 1e-6 && ((m.x * m.x + m.y * m.y).sqrt() - 3.0).abs() < 1e-6
    });
    assert!(!foot.is_empty());
    fillet_edges(&mut k, &mut b, &foot, 1.0, 1, 1, 1.0).unwrap();
    let side = edges_where(&k, &b, |m| {
        (m.z - 4.0).abs() < 1e-6 && (m.x - 10.0).abs() < 1e-6
    });
    assert_eq!(side.len(), 1);
    fillet_edges(&mut k, &mut b, &side, 1.0, 1, 1, 1.0).unwrap();
    (k, b)
}

#[test]
fn line_and_circle_rounds_the_chain_made_exact_are_unchanged() {
    let (exact, n_exact) = plate_and_boss(true);
    let (chain, n_chain) = plate_and_boss(false);
    // plate 1600 + boss 36 pi 6; the foot's round adds 2 pi int_3^4 rho (1 - sqrt(1 -
    // (rho - 4)^2)) drho = 2 pi (7/2 - (4 pi / 4 - 1/3)); the plate edge's takes 20 (1 - pi/4)
    let foot = 2.0 * PI * (3.5 - (PI - 1.0 / 3.0));
    let expected = 1600.0 + 54.0 * PI + foot - 20.0 * (1.0 - PI / 4.0);
    assert!(
        (exact - expected).abs() < 1e-9 * expected,
        "{exact} != {expected}"
    );
    assert!((exact - chain).abs() < 1e-9 * exact, "{exact} != {chain}");
    assert_eq!((n_exact, n_chain), (1, 1));
}

// ---- #2485: an exact round is a blend by its definition, its net the exact surface ----

/// The faces of `b` that are exact rounds, with their classes.
fn exact_rounds(b: &Brep) -> Vec<(solidcore::topology::FaceId, ExactClass)> {
    b.faces()
        .ids()
        .filter_map(|f| {
            let s = face::surface(b, f).unwrap()?;
            let blend = s.procedural_blend()?;
            Some((f, blend.exact()?.class()))
        })
        .collect()
}

/// Every exact round of `b` is a blend by its definition with a bound of 0, re-certified;
/// the classes found.
fn assert_definitions(k: &Kernel, b: &Brep) -> Vec<ExactClass> {
    let mut classes = Vec::new();
    for (f, class) in exact_rounds(b) {
        let s = face::surface(b, f).unwrap().unwrap();
        let blend = s.procedural_blend().unwrap();
        assert!(matches!(blend.net(), BlendNet::Exact(_)));
        assert_eq!(blend.bound(), 0.0);
        assert_eq!(blend.order(), 1);
        assert!(blend.support(0).is_some() && blend.support(1).is_some());
        assert_eq!(blend.recertify(k).unwrap(), 0.0, "{class:?}");
        classes.push(class);
    }
    classes
}

/// Every exact round of `b` through its record and back: the record re-serialised from the
/// rebuilt round is the record; the round is re-certified and of its kind again.
fn assert_records_round_trip(k: &Kernel, b: &Brep) -> usize {
    let mut n = 0;
    for (f, _) in exact_rounds(b) {
        let s = face::surface(b, f).unwrap().unwrap();
        let rec = exact_to_record(k, s).unwrap();
        let json = serde_json::to_string(&rec).unwrap();
        let back = exact_rebuild(k, &serde_json::from_str(&json).unwrap()).unwrap();
        assert_eq!(exact_to_record(k, &back).unwrap(), rec);
        assert_eq!(
            std::mem::discriminant(back.kind()),
            std::mem::discriminant(s.kind())
        );
        assert_eq!(back.procedural_blend().unwrap().bound(), 0.0);
        // the rebuilt net and supports evaluate as the round's, to rounding at part scale
        let (round, again) = (
            s.procedural_blend().unwrap(),
            back.procedural_blend().unwrap(),
        );
        assert_same_points(k, s, &back, "the net");
        for i in 0..2 {
            assert_same_points(
                k,
                round.support(i).unwrap(),
                again.support(i).unwrap(),
                "a support",
            );
        }
        n += 1;
    }
    n
}

/// `a` and `b` evaluate alike over a 9 x 9 grid of `a`'s natural domain, to 64 ulps of the
/// larger point, and at least of a 25 mm part.
fn assert_same_points(
    k: &Kernel,
    a: &solidcore::surface::surface::Surface,
    b: &solidcore::surface::surface::Surface,
    what: &str,
) {
    assert_points_within(k, a, b, 0.0, what);
}

/// As [`assert_same_points`], and also within `allow` millimetres. A short sweep's
/// trigonometric point can sit about `R ε / θ²` off the original, which is past 64 ulps.
fn assert_points_within(
    k: &Kernel,
    a: &solidcore::surface::surface::Surface,
    b: &solidcore::surface::surface::Surface,
    allow: f64,
    what: &str,
) {
    let d = a.natural_uv_domain_with_nurb(k).unwrap();
    for i in 0..=8 {
        for j in 0..=8 {
            let uv = solidcore::geom::vector2d::Point2::new(
                d.min().x + (d.max().x - d.min().x) * f64::from(i) / 8.0,
                d.min().y + (d.max().y - d.min().y) * f64::from(j) / 8.0,
            );
            let pa = a.evaluate_point(k, uv).unwrap();
            let pb = b.evaluate_point(k, uv).unwrap();
            let size = pa.length().max(pb.length()).max(25.0);
            let off = (pa - pb).length();
            let bound = (64.0 * f64::EPSILON * size).max(allow);
            assert!(
                off <= bound,
                "{what} rebuilt from its record is {off:e} off at {uv:?}"
            );
        }
    }
}

#[test]
fn the_line_and_circle_rounds_are_their_definitions() {
    let (k, mut b) = plate_and_boss_body(true);
    let mut classes = assert_definitions(&k, &b);
    classes.sort_by_key(|c| c.name());
    assert_eq!(classes, vec![ExactClass::Circle, ExactClass::Line]);
    // the volume of the closed form
    let foot = 2.0 * PI * (3.5 - (PI - 1.0 / 3.0));
    let expected = 1600.0 + 54.0 * PI + foot - 20.0 * (1.0 - PI / 4.0);
    let v = volume(&k, &mut b);
    assert!((v - expected).abs() < 1e-9 * expected, "{v} != {expected}");
    assert_eq!(assert_records_round_trip(&k, &b), 2);
}

#[test]
fn the_revolved_round_on_a_ball_is_its_definition() {
    let (k, mut b, before, r) = ball_and_peg(true);
    r.unwrap();
    assert_eq!(assert_definitions(&k, &b), vec![ExactClass::Circle]);
    let after = volume_to(&k, &mut b, 1e-7);
    let added = ball_and_peg_round_volume();
    assert!((after - (before + added)).abs() < 1e-6 * after);
    assert_eq!(assert_records_round_trip(&k, &b), 1);
}

#[test]
fn the_corner_balls_are_their_definitions() {
    let removed = 4.0 * (32.0 * (1.0 - PI / 4.0) + 16.0 / 3.0 - 4.0 * PI / 3.0);
    let (rounded, after, r, k, b) = tray_body(true);
    r.unwrap();
    assert!((after - (rounded - removed)).abs() < 1e-7 * after);
    let classes = assert_definitions(&k, &b);
    assert!(classes.contains(&ExactClass::Point), "{classes:?}");
    assert_eq!(assert_records_round_trip(&k, &b), classes.len());
}

#[test]
fn the_offset_of_a_line_round_is_an_exact_cylinder() {
    let (k, b) = plate_and_boss_body(true);
    let (f, _) = exact_rounds(&b)
        .into_iter()
        .find(|(_, c)| *c == ExactClass::Line)
        .unwrap();
    let s = face::surface(&b, f).unwrap().unwrap();
    for d in [0.25, -0.25] {
        let off = create_offset_surface(&k, s, d).unwrap();
        let SurfaceKind::Cone(c) = off.kind() else {
            panic!("the offset is a {:?}", off.kind());
        };
        assert!(c.is_cylinder());
        // the round's radius 1 moved by d, to rounding
        assert!(
            ((c.base_radius() - 1.0).abs() - 0.25).abs() <= 1e-14,
            "the offset's radius {}",
            c.base_radius()
        );
    }
}

#[test]
fn a_moved_exact_round_is_certified_again() {
    let (k, b) = plate_and_boss_body(true);
    for (f, _) in exact_rounds(&b) {
        let mut s = face::surface(&b, f).unwrap().unwrap().copy(&k).unwrap();
        let mut place = solidcore::geom::axis2_placement::Axis2Placement::default();
        place.rotate_about_axis(
            0.3,
            solidcore::math::Vec3::new(1.0, 2.0, 3.0).unitize().unwrap(),
        );
        place.translate(solidcore::math::Vec3::new(1e3, -2e3, 5e2));
        s.transform(&k, &place, None).unwrap();
        assert_eq!(s.procedural_blend().unwrap().recertify(&k).unwrap(), 0.0);
        // a support moved apart from the net is refused
        let mut off = exact_to_record(&k, &s).unwrap();
        if let SupportRecord::Nurbs { form, .. } = &mut off.supports[0] {
            for p in &mut form.points {
                for x in p.iter_mut() {
                    *x += 1e-3;
                }
            }
        }
        assert!(exact_rebuild(&k, &off).is_err());
    }
}

/// T-4533: with "Certify geometry" off, an exact round is still proved where it is built
/// (`ExactRound::recertify`), so a net off its class's surface is refused as it is with the
/// setting on. Taken unproved, such a round was kept with a bound of 0 and no unchecked mark, and
/// the first reader that certifies refused the whole body ("the definition of face N does not
/// certify its net within 0"), so a fillet that built in 0.53 failed in 0.54.
#[test]
fn an_exact_round_off_its_surface_is_refused_with_certify_geometry_off() {
    let (mut k, b) = plate_and_boss_body(true);
    k.certify_geometry = false;
    let rounds = exact_rounds(&b);
    assert!(!rounds.is_empty(), "the plate and boss has no exact round");
    for (f, class) in rounds {
        let s = face::surface(&b, f).unwrap().unwrap();
        // a support moved apart from the net, as `a_moved_exact_round_is_certified_again` moves it
        let mut off = exact_to_record(&k, s).unwrap();
        if let SupportRecord::Nurbs { form, .. } = &mut off.supports[0] {
            for p in &mut form.points {
                for x in p.iter_mut() {
                    *x += 1e-3;
                }
            }
        }
        assert!(
            exact_rebuild(&k, &off).is_err(),
            "a {class:?} round off its surface was taken unproved with Certify Geometry off"
        );
    }
}

// ---- #2487: the offset of a round built from its definition -------------------------------

/// A 40 x 30 x 20 box, its top back edge (y = 30, z = 20) rounded r 2 (`xsect` 1) or
/// chamfered 2 (`xsect` 0), every fix on.
fn box_edge(xsect: u32) -> (Kernel, Brep) {
    let mut k = Kernel::new(&solidcore::kernel::KernelOptions::default());
    k.fixes = solidcore::kernel::UpstreamFixes::all();
    let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 30.0, 20.0).unwrap();
    let e = edges_where(&k, &b, |m| {
        (m.y - 30.0).abs() < 1e-9 && (m.z - 20.0).abs() < 1e-9
    });
    assert_eq!(e.len(), 1);
    fillet_edges(&mut k, &mut b, &e, 2.0, xsect, 1, 1.0).unwrap();
    (k, b)
}

/// `b` offset by `d` (outward for d > 0), its convex edges extended, merged.
fn offset_by(k: &mut Kernel, b: &Brep, d: f64) -> Brep {
    use solidcore::offset::offset_executive::p2::{offset_brep_simple, OffsetOptions};
    let mut b = solidcore::topology::brep::p3::brep_copy(k, b).unwrap();
    offset_brep_simple(
        k,
        &mut b,
        OffsetOptions {
            distance: d,
            extend_convex_edges: true,
            merge_results: true,
        },
    )
    .unwrap()
}

/// The point at the middle of a surface's natural domain.
fn middle_of(k: &Kernel, s: &solidcore::surface::surface::Surface) -> Point3 {
    let d = s.natural_uv_domain_with_nurb(k).unwrap();
    s.evaluate_point(k, d.evaluate(0.5, 0.5)).unwrap()
}

/// #2487: the box's r 2 round offset by d = +-0.5 is the exact cylinder of radius 2 + d,
/// and that cylinder is still the round by its definition: the line class, radius 2 + d,
/// on the box's faces y = 30 and z = 20 offset by d, re-certified (bound 0). The volume is
/// the closed form of the offset box with its round: `(40 + 2d)(30 + 2d)(20 + 2d) - (1 -
/// pi/4)(2 + d)^2 (40 + 2d)`.
#[test]
fn a_box_round_offsets_to_the_round_of_r_plus_d_on_the_offset_faces() {
    let (mut k, b) = box_edge(1);
    assert_eq!(assert_definitions(&k, &b), vec![ExactClass::Line]);
    for d in [0.5, -0.5] {
        let mut o = offset_by(&mut k, &b, d);
        let rounds = exact_rounds(&o);
        assert_eq!(
            rounds.len(),
            1,
            "d {d}: the round's offset by its definition"
        );
        let s = face::surface(&o, rounds[0].0).unwrap().unwrap();
        let SurfaceKind::Cone(c) = s.kind() else {
            panic!("d {d}: the offset is a {:?}", s.kind());
        };
        assert!(c.is_cylinder());
        // to rounding at part scale: the round's face is swapped (`SmFace::SwapUV`), and with
        // every fix on its offset cone's radius lands 2.5e-14 off
        assert!(
            (c.base_radius() - (2.0 + d)).abs() <= 1e-12,
            "d {d}: {}",
            c.base_radius()
        );
        let round = s.procedural_blend().unwrap();
        assert_eq!(round.recertify(&k).unwrap(), 0.0);
        let exact = round.exact().unwrap();
        assert_eq!(exact.class(), ExactClass::Line);
        assert!((exact.radius() - (2.0 + d)).abs() <= 1e-12);
        // the supports: the planes y = 30 + d and z = 20 + d
        let mut at: Vec<(f64, f64)> = (0..2)
            .map(|i| {
                let p = middle_of(&k, round.support(i).unwrap());
                (p.y, p.z)
            })
            .collect();
        at.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (low, high) = (at[0], at[1]);
        assert!((low.1 - (20.0 + d)).abs() <= 1e-12, "d {d}: {low:?}");
        assert!((high.0 - (30.0 + d)).abs() <= 1e-12, "d {d}: {high:?}");
        let r = 2.0 + d;
        let want = (40.0 + 2.0 * d) * (30.0 + 2.0 * d) * (20.0 + 2.0 * d)
            - (1.0 - PI / 4.0) * r * r * (40.0 + 2.0 * d);
        let v = volume_to(&k, &mut o, 1e-9);
        assert!((v - want).abs() <= 1e-9 * want, "d {d}: {v} != {want}");
    }
}

/// #2487: inward at d >= r the round collapses onto its spine (the cylinder of radius
/// `r - d <= 0` is no surface): the offset is the box `(40 - 2d)(30 - 2d)(20 - 2d)` with a
/// sharp edge, the faces beside the round meeting across it.
#[test]
fn a_box_round_collapses_inward_past_its_radius() {
    let (mut k, b) = box_edge(1);
    for d in [2.0, 2.5] {
        let mut o = offset_by(&mut k, &b, -d);
        assert!(exact_rounds(&o).is_empty(), "d {d}: no round");
        assert_eq!(o.faces().ids().count(), 6, "d {d}: a box's faces");
        let want = (40.0 - 2.0 * d) * (30.0 - 2.0 * d) * (20.0 - 2.0 * d);
        let v = volume_to(&k, &mut o, 1e-9);
        assert!((v - want).abs() <= 1e-9 * want, "d {d}: {v} != {want}");
    }
}

/// #2487: the box's 45 degree chamfer of legs 2 (the plane y + z = 48) offset by d is the
/// chamfer on the offset faces y = 30 + d and z = 20 + d: the plane y + z = 48 + d sqrt 2,
/// of legs `2 + d (2 - sqrt 2)`; the volume is the offset box less that prism.
#[test]
fn a_box_chamfer_offsets_to_the_chamfer_on_the_offset_faces() {
    let (mut k, b) = box_edge(0);
    for d in [0.5, -0.5, -2.5] {
        let mut o = offset_by(&mut k, &b, d);
        let mut chamfers = 0;
        for f in o.faces().ids().collect::<Vec<_>>() {
            let s = face::surface(&o, f).unwrap().unwrap();
            let SurfaceKind::Plane(_) = s.kind() else {
                continue;
            };
            let dom = s.natural_uv_domain_with_nurb(&k).unwrap();
            let e = s
                .evaluate(
                    &k,
                    dom.evaluate(0.5, 0.5),
                    1,
                    1,
                    solidcore::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags::default(),
                )
                .unwrap();
            let n = e[1][0].cross(e[0][1]).unitize().unwrap();
            if (n.y.abs() - 0.5_f64.sqrt()).abs() > 1e-12
                || (n.z.abs() - 0.5_f64.sqrt()).abs() > 1e-12
            {
                continue;
            }
            chamfers += 1;
            let p = e[0][0];
            assert!(
                (p.y + p.z - (48.0 + d * 2.0_f64.sqrt())).abs() <= 1e-12,
                "d {d}: the chamfer's plane at y + z = {}",
                p.y + p.z
            );
        }
        assert_eq!(chamfers, 1, "d {d}: the chamfer's offset");
        let legs = 2.0 + d * (2.0 - 2.0_f64.sqrt());
        let want = (40.0 + 2.0 * d) * (30.0 + 2.0 * d) * (20.0 + 2.0 * d)
            - legs * legs / 2.0 * (40.0 + 2.0 * d);
        let v = volume_to(&k, &mut o, 1e-9);
        assert!((v - want).abs() <= 1e-9 * want, "d {d}: {v} != {want}");
    }
}

/// #2487: the boss's foot round (the circle class, the ball's arc turned about the axis)
/// offset by +-0.25 keeps its definition, radius 1 +- 0.25 on the offset plate and boss,
/// re-certified: its offset surface lies on the class's surface of the offset supports.
#[test]
fn the_offset_of_a_circle_round_is_its_round_of_r_plus_minus_d() {
    let (k, b) = plate_and_boss_body(true);
    let (f, _) = exact_rounds(&b)
        .into_iter()
        .find(|(_, c)| *c == ExactClass::Circle)
        .unwrap();
    let s = face::surface(&b, f).unwrap().unwrap();
    let mut radii = Vec::new();
    for d in [0.25, -0.25] {
        let off = create_offset_surface(&k, s, d).unwrap();
        let round = off.procedural_blend().unwrap();
        assert_eq!(round.recertify(&k).unwrap(), 0.0, "d {d}");
        let exact = round.exact().unwrap();
        assert_eq!(exact.class(), ExactClass::Circle);
        radii.push(exact.radius());
    }
    radii.sort_by(f64::total_cmp);
    assert!(
        (radii[0] - 0.75).abs() <= 1e-14 && (radii[1] - 1.25).abs() <= 1e-14,
        "{radii:?}"
    );
}

/// The issue's frustum about x (radius 24 at x = 0, 36 at x = 48) with a rib of `sweep`
/// degrees centred on its seam, the rib's side leaving the cone at (18, 28.5) 15 degrees off
/// the cone's straight side; that edge (two edges, split by the seam) rounded 1 mm. The body,
/// and its volume and its faces', edges' and vertices' counts before the round.
fn short_rib_rounded(sweep: f64) -> (Kernel, Brep, f64, [usize; 3]) {
    use solidcore::curve::curve::Curve;
    use solidcore::geom::vector3d::Vec3;
    use solidcore::primitive::api_curves::create_line_segment;
    use solidcore::sweep::api_brep::create_rotational_sweep;
    fn revolved(k: &mut Kernel, pts: &[Vec3], sweep: f64) -> Brep {
        let cs: Vec<Curve> = pts
            .iter()
            .zip(pts.iter().cycle().skip(1))
            .map(|(a, b)| Curve::from(create_line_segment(*a, *b).unwrap()))
            .collect();
        let refs: Vec<Option<&Curve>> = cs.iter().map(Some).collect();
        create_rotational_sweep(
            k,
            &refs,
            Point3::ZERO,
            Vec3::new(1.0, 0.0, 0.0),
            sweep,
            true,
        )
        .unwrap()
    }
    let cone =
        [[0.0, 0.0], [0.0, 24.0], [48.0, 36.0], [48.0, 0.0]].map(|p| Vec3::new(p[0], p[1], 0.0));
    let turn = -sweep.to_radians() / 2.0;
    let rib: Vec<Vec3> = SHORT_RIB
        .iter()
        .map(|p| Vec3::new(p[0], p[1] * det::cos(turn), p[1] * det::sin(turn)))
        .collect();
    let mut k = Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        ..Kernel::default()
    };
    let body = revolved(&mut k, &cone, 360.0);
    let wedge = revolved(&mut k, &rib, sweep);
    let mut b = boolean_union(&mut k, body, wedge).unwrap();
    let before = volume_to(&k, &mut b, 1e-6);
    let counts = topology_counts(&b);
    let at = Point3::new(SHORT_RIB[0][0], SHORT_RIB[0][1], 0.0);
    let root = b
        .edges()
        .ids()
        .min_by(|&e, &f| {
            let gap = |e| midpoint(&k, &b, e).distance(at);
            gap(e).total_cmp(&gap(f))
        })
        .unwrap();
    fillet_edges(&mut k, &mut b, &[root], 1.0, 1, 1, 1.0).unwrap();
    (k, b, before, counts)
}

fn topology_counts(b: &Brep) -> [usize; 3] {
    [
        b.faces().ids().count(),
        b.edges().ids().count(),
        b.vertices().ids().count(),
    ]
}

/// The rib's meridian section (x, rho): its root on the cone's side, its outer and its back
/// corner.
const SHORT_RIB: [[f64; 2]; 3] = [
    [18.0, 28.5],
    [26.743_129, 33.353_628],
    [27.370_857, 30.842_714],
];

/// The 1 mm round in the 165 degree corner between the cone's side (slope 1/4, back towards
/// x = 0) and the rib's side at the root, per radian turned: the kite of the corner, the two
/// feet and the ball's centre, less the ball's sector between the feet, by Pappus.
fn short_rib_round_per_radian() -> f64 {
    let unit = |d: [f64; 2]| {
        let l = det::hypot(d[0], d[1]);
        [d[0] / l, d[1] / l]
    };
    let c = SHORT_RIB[0];
    let back = unit([-1.0, -0.25]);
    let up = unit([SHORT_RIB[1][0] - c[0], SHORT_RIB[1][1] - c[1]]);
    let phi = det::acos(back[0] * up[0] + back[1] * up[1]);
    let t = 1.0 / det::tan(phi / 2.0);
    let b = unit([back[0] + up[0], back[1] + up[1]]);
    let centre = c[1] + b[1] / det::sin(phi / 2.0);
    let foot = |d: [f64; 2]| c[1] + d[1] * t;
    let kite = t;
    let kite_rho = (2.0 * c[1] + foot(back) + foot(up) + 2.0 * centre) / 6.0;
    let half = (PI - phi) / 2.0;
    let sector = half;
    let sector_rho = centre - b[1] * 2.0 * det::sin(half) / (3.0 * half);
    kite * kite_rho - sector * sector_rho
}

/// #19724, on stabler's construction from #19859: a round between the frustum's cone and a
/// rib's cone a few degrees wide. The rib is one short rational arc. Rebuilding its centre
/// from that arc does not meet the evaluation bound, so the record keeps the cone the round
/// was built on, and a reader uses it only where the form lies on it. Both supports stay
/// cones, and both rounds read back as Circle rounds of radius 1. Placing the recognised
/// sweep on that axis leaves the recognised angular zero, so a trigonometric point moves by
/// about the radius times machine epsilon over the square of the sweep: about 8×10⁻¹² mm at
/// 1° and radius 30 mm. The round trip is the record and the re-certification.
#[test]
fn a_round_on_a_short_rib_s_cone_reads_back_from_its_record() {
    use solidcore::surface::procedural_blend::record::SupportKindRecord;
    for sweep in [6.0_f64, 3.0, 1.0] {
        let (mut k, mut b, before, counts) = short_rib_rounded(sweep);
        // two round faces; the two root edges become four rails, with an arc on each of the
        // rib's end planes and one across the seam; the three root vertices become six
        let [f, e, v] = counts;
        assert_eq!(
            topology_counts(&b),
            [f + 2, e + 5, v + 3],
            "{sweep} degrees"
        );
        let check = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
        assert!(check.is_valid(), "{sweep} degrees: {:?}", check.lines());
        // the round's closed form; a 0.8 mm round would add a third less
        let added = volume_to(&k, &mut b, 1e-6) - before;
        let want = short_rib_round_per_radian() * sweep.to_radians();
        assert!(
            (added - want).abs() <= 1e-3 * want,
            "{sweep} degrees: the round adds {added}, its closed form {want}"
        );
        // the seam splits the root in two edges, so two rounds
        assert_eq!(
            assert_definitions(&k, &b),
            vec![ExactClass::Circle; 2],
            "{sweep} degrees"
        );
        let mut rounds = 0;
        for (f, _) in exact_rounds(&b) {
            let s = face::surface(&b, f).unwrap().unwrap();
            let round = s.procedural_blend().unwrap().exact().unwrap();
            assert!((round.radius() - 1.0).abs() <= 1e-12, "{}", round.radius());
            let rec = exact_to_record(&k, s).unwrap();
            let json = serde_json::to_string(&rec).unwrap();
            let rebuilt = exact_rebuild(&k, &serde_json::from_str(&json).unwrap()).unwrap();
            assert_eq!(
                exact_to_record(&k, &rebuilt).unwrap(),
                rec,
                "{sweep} degrees"
            );
            // R ε / θ² at 1° and radius 30 mm is about 8×10⁻¹² mm. A hundred times that
            // still rejects a centre a micrometre off.
            let near = 1e-9;
            let (round, again) = (
                s.procedural_blend().unwrap(),
                rebuilt.procedural_blend().unwrap(),
            );
            assert_points_within(&k, s, &rebuilt, near, "the round");
            for i in 0..2 {
                assert_points_within(
                    &k,
                    round.support(i).unwrap(),
                    again.support(i).unwrap(),
                    near,
                    "a support",
                );
            }
            rounds += 1;
            for (i, support) in rec.supports.iter().enumerate() {
                let SupportRecord::Nurbs {
                    kind, revolution, ..
                } = support
                else {
                    panic!("{sweep} degrees: support {i} is a blend");
                };
                assert_eq!(
                    *kind,
                    SupportKindRecord::Cone,
                    "{sweep} degrees: support {i}"
                );
                assert!(
                    revolution.is_some(),
                    "{sweep} degrees: support {i} has no cone"
                );
            }
        }
        assert_eq!(rounds, 2, "{sweep} degrees");
    }
}

/// The r3 boss's r1 concave foot has a circular spine of radius 4. An inward
/// wall of 3 consumes the cylindrical support, but the foot's ball grows to r4:
/// its exact parallel surface still exists. At 3.25 the same holds past collapse.
/// At 2.75 the support survives and the round keeps its definition.
#[test]
fn an_analytic_round_offsets_when_its_support_collapses() {
    use solidcore::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
    let (k, b) = plate_and_boss_body(true);
    let (f, _) = exact_rounds(&b)
        .into_iter()
        .find(|(_, c)| *c == ExactClass::Circle)
        .unwrap();
    let s = face::surface(&b, f).unwrap().unwrap();
    let dom = s.natural_uv_domain_with_nurb(&k).unwrap();
    // The material's outward normal at a concave foot points towards its ball.
    for wall in [2.75, 3.0, 3.25] {
        let d = -wall;
        let off = create_offset_surface(&k, s, d).unwrap();
        assert_eq!(off.procedural_blend().is_some(), wall < 3.0);
        for i in 1..8 {
            for j in 1..8 {
                let uv = dom.evaluate(f64::from(i) / 8.0, f64::from(j) / 8.0);
                let e = s.evaluate(&k, uv, 1, 1, EvaluateFlags::default()).unwrap();
                let n = e[1][0].cross(e[0][1]).unitize().unwrap();
                let want = e[0][0] + n * d;
                let got = off.evaluate_point(&k, uv).unwrap();
                assert!(
                    got.distance(want) < 1e-11,
                    "wall {wall}: {got:?} != {want:?}"
                );
            }
        }
    }
}

// ---- Tickets #8049: a round about a circle is stored as the torus it is ----

/// The round faces of `b` stored as tori (their definition's net labelled one), with the
/// (major, minor) radii of the revolved arc.
fn tori(k: &Kernel, b: &Brep) -> Vec<(solidcore::topology::FaceId, f64, f64)> {
    use solidcore::surface::procedural_blend::convert::face_definition;
    use solidcore::surface::procedural_blend::exact::circle_round_torus;
    use solidcore::surface::procedural_blend::record::{ExactNetKindRecord, FaceDefinition};
    b.faces()
        .ids()
        .filter_map(|f| {
            let s = face::surface(b, f).unwrap()?;
            match face_definition(k, s).unwrap()? {
                FaceDefinition::ExactRound(d) if d.net_kind == ExactNetKindRecord::Torus => {
                    let (_, _, major, minor) = circle_round_torus(s).unwrap().unwrap();
                    Some((f, major, minor))
                }
                _ => None,
            }
        })
        .collect()
}

/// The area of the quarter tube of radius `r` about the circle of radius `big`, from the
/// tube's angle `from` to `to` (measured from the outward radial direction):
/// `int 2 pi (big + r cos a) r da`.
fn tube_area(big: f64, r: f64, from: f64, to: f64) -> f64 {
    2.0 * PI * r * (big * (to - from) + r * (det::sin(to) - det::sin(from)))
}

#[test]
fn a_boss_foot_round_is_a_torus_with_its_closed_form_area() {
    use solidcore::mass::integrator::properties::face_area;
    let (k, mut b) = plate_and_boss_body(true);
    // the r1 ball rolls round the r3 boss on the plate's top (z = 4): its centre circle is
    // rho = 4 at z = 5, so the round is the torus R 4, r 1, its tube from pi (in, on the
    // boss) to 3 pi / 2 (down, on the plate)
    let tori = tori(&k, &b);
    assert_eq!(tori.len(), 1, "the foot's round is a torus");
    let (f, major, minor) = tori[0];
    assert!(
        (major - 4.0).abs() < 1e-12 && (minor - 1.0).abs() < 1e-12,
        "{major} {minor}"
    );
    // it keeps its circle-class definition
    assert_eq!(
        exact_rounds(&b)
            .iter()
            .find(|(g, _)| *g == f)
            .map(|(_, c)| *c),
        Some(ExactClass::Circle)
    );
    let area = face_area(&k, &mut b, f, 1e-12).unwrap();
    let want = tube_area(4.0, 1.0, PI, 1.5 * PI);
    assert!((area - want).abs() < 1e-9 * want, "{area} != {want}");
    // the volume is the closed form's (as `the_line_and_circle_rounds_are_their_definitions`)
    let foot = 2.0 * PI * (3.5 - (PI - 1.0 / 3.0));
    let expected = 1600.0 + 54.0 * PI + foot - 20.0 * (1.0 - PI / 4.0);
    let v = volume(&k, &mut b);
    assert!((v - expected).abs() < 1e-9 * expected, "{v} != {expected}");
}

/// Rays meet a boss's foot round where the circle of its section says, and its crossings come in
/// closed form (`circle_round_crossings`), without a solve: the round of R 4, r 1 about z = 5 is
/// at `4 - sqrt(1 - (5 - z)^2)` from the axis at height `z`, and at height
/// `5 - sqrt(1 - (4 - x)^2)` at `x` from the axis.
#[test]
fn rays_meet_a_boss_foot_round_where_its_section_says() {
    use solidcore::math::Vec3;
    use solidcore::query::brep::{face_hits, Ray};
    use solidcore::surface::procedural_blend::exact::circle_round_crossings;
    let (k, mut b) = plate_and_boss_body(true);
    let round = tori(&k, &b)[0].0;
    let (across, down) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, -1.0));
    for i in 1..=8 {
        let step = 0.1 * f64::from(i);
        let from_axis = 4.0 - (1.0 - (1.0 - step) * (1.0 - step)).sqrt();
        let half = (from_axis * from_axis - 0.49).sqrt();
        let x = 4.0 - step;
        let height = 5.0 - (1.0 - step * step).sqrt();
        for (origin, direction, on_round) in [
            // across the foot, 0.7 beside the axis: in and out through the round
            (
                Point3::new(-30.0, 0.7, 4.0 + step),
                across,
                vec![30.0 - half, 30.0 + half],
            ),
            // down beside the boss: in through the round, out through the plate's bottom
            (Point3::new(0.0, x, 20.0), down, vec![20.0 - height]),
        ] {
            let surface = face::surface(&b, round).unwrap().unwrap();
            let crossings = circle_round_crossings(surface, origin, direction, 1e-3)
                .unwrap()
                .expect("no solve is needed");
            let hits = face_hits(&k, &mut b, Ray::new(origin, direction).unwrap()).unwrap();
            assert_eq!(hits.len(), 2, "{origin:?}: {hits:?}");
            let met: Vec<f64> = hits
                .iter()
                .filter(|h| h.face == round)
                .map(|h| h.distance)
                .collect();
            assert_eq!(met.len(), on_round.len(), "{origin:?}: {hits:?}");
            for (got, want) in met.iter().zip(&on_round) {
                assert!((got - want).abs() < 1e-9, "{origin:?}: {got} != {want}");
                assert!(crossings.iter().any(|c| (c - want).abs() < 1e-9));
            }
        }
    }
}

/// A little above the foot round of the boss, which ends at z = 5, its torus carried on is still
/// within a thousandth of the boss's side: `3 + h² / 2` from the axis at the height `h`. A level
/// ray there meets the side alone, at 3, and goes in and out through it. It runs 0.7 beside the
/// axis, clear of the seam of the side, where [`solidcore::query::brep::FaceHit::enters`] is not
/// told.
#[test]
fn a_ray_just_past_the_end_of_a_boss_foot_round_meets_the_boss_alone() {
    use solidcore::math::Vec3;
    use solidcore::query::brep::{face_hits, Ray};
    let (k, mut b) = plate_and_boss_body(true);
    let round = tori(&k, &b)[0].0;
    let half = (9.0_f64 - 0.49).sqrt();
    for height in [0.005, 0.01, 0.02, 0.04] {
        let from = Point3::new(-30.0, 0.7, 5.0 + height);
        let ray = Ray::new(from, Vec3::new(1.0, 0.0, 0.0)).unwrap();
        let hits = face_hits(&k, &mut b, ray).unwrap();
        assert_eq!(hits.len(), 2, "{height}: {hits:?}");
        for (hit, (want, enters)) in hits.iter().zip([(30.0 - half, true), (30.0 + half, false)]) {
            assert!(hit.face != round, "{height}: {hits:?}");
            assert!((hit.distance - want).abs() < 1e-9, "{height}: {hits:?}");
            assert_eq!(hit.enters, Some(enters), "{height}: {hits:?}");
        }
    }
}

/// A 20 x 20 x 4 plate with a hole of radius `hole` through its middle, tilted `tilt_deg`
/// about x, the hole's rim on the top rounded r1: the plate, its volume before the round and
/// the round's result.
fn plate_with_rounded_hole(tilt_deg: f64, hole: f64) -> (Kernel, Brep, f64, solidcore::Result<()>) {
    use solidcore::boolean::api_brep::boolean_difference;
    use solidcore::geom::axis2_placement::Axis2Placement;
    use solidcore::math::Vec3;
    let mut k = Kernel::default();
    k.fixes.fillet_exact_round_classes = true;
    let plate = create_box(&mut k, Point3::new(-10.0, -10.0, 0.0), 20.0, 20.0, 4.0).unwrap();
    let mut drill = create_cylinder(&mut k, Point3::new(0.0, 0.0, -10.0), hole, 20.0).unwrap();
    let tilt = tilt_deg.to_radians();
    let pl = Axis2Placement::new(
        Point3::new(0.0, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, det::cos(tilt), det::sin(tilt)),
    );
    solidcore::topology::brep::p5::transform(&mut k, &mut drill, &pl, None, false).unwrap();
    let mut b = boolean_difference(&mut k, plate, drill).unwrap();
    let before = volume(&k, &mut b);
    let rim = edges_where(&k, &b, |m| {
        (m.z - 4.0).abs() < 1e-6 && m.x.abs() < 9.0 && m.y.abs() < 9.0
    });
    // (one edge, or two where the drill's seam splits a leaning hole's rim)
    assert!(!rim.is_empty(), "the hole's top rim");
    let r = fillet_edges(&mut k, &mut b, &rim, 1.0, 1, 1, 1.0);
    (k, b, before, r)
}

#[test]
fn a_hole_rim_round_is_a_torus_with_its_closed_form_area_and_volume() {
    use solidcore::mass::integrator::properties::face_area;
    let (k, mut b, before, r) = plate_with_rounded_hole(0.0, 3.0);
    r.unwrap();
    // the r1 ball rolls round the r3 hole's rim inside the plate: its centre circle is rho =
    // 4 at z = 3, the round the torus R 4, r 1, its tube from pi / 2 (up, on the top) to pi
    // (in, on the hole's wall)
    let tori = tori(&k, &b);
    assert_eq!(tori.len(), 1, "the rim's round is a torus");
    let (f, major, minor) = tori[0];
    assert!(
        (major - 4.0).abs() < 1e-12 && (minor - 1.0).abs() < 1e-12,
        "{major} {minor}"
    );
    let area = face_area(&k, &mut b, f, 1e-12).unwrap();
    let want = tube_area(4.0, 1.0, 0.5 * PI, PI);
    assert!((area - want).abs() < 1e-9 * want, "{area} != {want}");
    // Pappus: the spandrel (1 - pi/4) r^2 turned about the axis at its centroid, which is
    // (5/6 - pi/4) / (1 - pi/4) out from the rim's corner (rho = 3)
    let spandrel = 1.0 - PI / 4.0;
    let centroid = 3.0 + (5.0 / 6.0 - PI / 4.0) / spandrel;
    let removed = 2.0 * PI * centroid * spandrel;
    let v = volume(&k, &mut b);
    assert!(
        (v - (before - removed)).abs() < 1e-9 * v,
        "{v} != {before} - {removed}"
    );
}

#[test]
fn a_leaning_hole_s_rim_round_is_no_torus() {
    // the hole leans 20 degrees: its rim on the top is an ellipse, the ball's centre runs on
    // no circle, and the round is a blend, not a torus
    let (k, b, _, r) = plate_with_rounded_hole(20.0, 3.0);
    r.unwrap();
    assert!(
        tori(&k, &b).is_empty(),
        "a leaning hole's rim round is not a torus"
    );
}

#[test]
fn a_cone_foot_round_is_a_torus_with_its_closed_form_area() {
    use solidcore::mass::integrator::properties::face_area;
    // a 20 x 20 x 4 plate with a cone from radius 6 at z = 0 to 3 at z = 10 standing on it,
    // the foot (z = 4) rounded r1: the cone's side is the line rho + 0.3 z = 6, its outward
    // normal (1, 0.3) / sqrt 1.09 at alpha = atan 0.3 above the radial direction
    let mut k = Kernel::default();
    k.fixes.fillet_exact_round_classes = true;
    let plate = create_box(&mut k, Point3::new(-10.0, -10.0, 0.0), 20.0, 20.0, 4.0).unwrap();
    let cone = create_cone(&mut k, Point3::new(0.0, 0.0, 0.0), 6.0, 3.0, 10.0).unwrap();
    let mut b = boolean_union(&mut k, plate, cone).unwrap();
    let foot = edges_where(&k, &b, |m| {
        (m.z - 4.0).abs() < 1e-6 && ((m.x * m.x + m.y * m.y).sqrt() - 4.8).abs() < 1e-6
    });
    assert!(!foot.is_empty(), "the cone's foot");
    fillet_edges(&mut k, &mut b, &foot, 1.0, 1, 1, 1.0).unwrap();
    // the ball's centre is 1 above the plate (z = 5) and 1 off the side:
    // (rho + 0.3 * 5 - 6) / sqrt 1.09 = 1, so rho = 4.5 + sqrt 1.09; its tube runs from
    // pi + alpha (on the cone) to 3 pi / 2 (down, on the plate)
    let major = 4.5 + 1.09f64.sqrt();
    let alpha = det::atan(0.3);
    let tori = tori(&k, &b);
    assert_eq!(tori.len(), 1, "the foot's round is a torus");
    let (f, got_major, minor) = tori[0];
    assert!(
        (got_major - major).abs() < 1e-12 && (minor - 1.0).abs() < 1e-12,
        "{got_major} {minor}"
    );
    let area = face_area(&k, &mut b, f, 1e-12).unwrap();
    let want = tube_area(major, 1.0, PI + alpha, 1.5 * PI);
    assert!((area - want).abs() < 1e-9 * want, "{area} != {want}");
}
