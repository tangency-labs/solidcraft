//! Weld beads on the generic blend (#15129, the welds epic #15132): the cross-section between the
//! rails is a circular arc of sagitta `h` over the chord (h > 0 a convex bead, h < 0 a concave
//! one, h = 0 the chord itself, a chamfer). The rails sit at the setbacks, as a chamfer's do.
//!
//! In an inside corner a blend adds material, so a bead's section area is the body's volume
//! gained per length of edge. In the plane square to the edge, faces meeting at the wedge angle
//! `alpha` (measured in the air between them) with setbacks `d` on both give
//!
//! - the chord `c = 2 d sin(alpha / 2)` and the triangle `d^2 sin(alpha) / 2` between the edge
//!   and the two feet,
//! - for `h != 0` the circle through both feet at height `|h|` over the chord's middle, of
//!   radius `R = (c^2 / 4 + h^2) / (2 |h|)`, and the circular segment between the arc and the
//!   chord, of area `R^2 phi - (c / 2)(R - |h|)` with `phi = asin(c / (2 R))` its half angle
//!   (`|h| <= c / 2`),
//! - the section: the triangle plus the segment (convex) or less it (concave).
//!
//! This first part checks the bodies and the closed forms on the chord (h = 0, an equal chamfer
//! today) and the segment's formula on its own. The bead's own cases follow with the section.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use solidcore::blend::fillet_executive::session::FilletSession;
use solidcore::blend::foot_blend::FootBlend;
use solidcore::blend::weld_bead::{
    bead_body as weld_bead_body, bead_body_with_notices, beads_apart, inside_corners, pair_angle,
    span_lengths, BeadEnd, BeadNotice, OutsideCorner,
};
use solidcore::boolean::api_brep::boolean_union;
use solidcore::curve::curve::Curve;
use solidcore::error::blend::{BlendFailure, WeldGap};
use solidcore::error::{Bound, Failure, FitMeasure, Remedy};
use solidcore::error::{ErrorKind, Reason, SolidError};
use solidcore::geom::attribute::{AttributeStore, ObjectKey};
use solidcore::geom::axis2_placement::Axis2Placement;
use solidcore::kernel::{Kernel, KernelOptions, UpstreamFixes};
use solidcore::mass::integrator::properties::{brep_volume, PropertyAttributes};
use solidcore::math::det;
use solidcore::math::{Point3, Vec3};
use solidcore::primitive::api_curves::{create_arc, create_line_segment};
use solidcore::primitive::api_primitives::{create_box, create_cylinder};
use solidcore::query::api_queries::edge_closest_point;
use solidcore::surface::procedural_blend::bead::sagitta_fit_at_throats;
use solidcore::surface::procedural_blend::bead::{
    equal_legs_for_throat, half_bound, half_rows, half_sagitta_bound, legs_for_throat,
    other_face_bound, sagitta_bound, section_area_of, throat_of, BeadArc, BeadDefinition, BeadFace,
    BeadSpan,
};
use solidcore::surface::procedural_blend::chamfer::{ChamferDefinition, ChamferSize};
use solidcore::surface::procedural_blend::convert::exact_to_record;
use solidcore::surface::procedural_blend::exact::ExactClass;
use solidcore::surface::procedural_blend::BlendRef;
use solidcore::sweep::api_brep::create_linear_sweep;
use solidcore::topology::api_files::{read_brep_from_file, write_brep_to_file};
use solidcore::topology::brep::mirror::transform_matrix;
use solidcore::topology::brep::p1 as bp1;
use solidcore::topology::brep::p10::TopologyEnv;
use solidcore::topology::brep::p2::ArenaNotifyState;
use solidcore::topology::brep::p7::copy_faces;
use solidcore::topology::brep::sheet::turn_over_sheet;
use solidcore::topology::brep_data_write::FromBrepEnv;
use solidcore::topology::edge;
use solidcore::topology::topology::NotifyRecords;
use solidcore::topology::{Brep, EdgeId, EdgeuseId, FaceId};
use solidcore::EntityRef;
use std::f64::consts::{FRAC_PI_2, FRAC_PI_3, PI};

/// Square ends at both ends of a span.
const SQUARE: [BeadEnd; 2] = [BeadEnd::Square; 2];

/// The setbacks of every case (mm).
const SETBACK: f64 = 5.0;

/// How far below the largest leg that fits a leg search may name its leg: the searches of
/// `blend::foot_blend` (`LEG_FIT_BRACKET`) and `blend::weld_bead` halve down from the leg
/// asked until their bracket is `1e-7 (1 + its upper end)` wide, and its upper end is at most
/// the leg asked.
fn leg_stop(asked: f64) -> f64 {
    1e-7 * (1.0 + asked)
}

/// How far the profiles are swept: the corner edge's length (mm).
const LENGTH: f64 = 100.0;
/// The arms' thickness (mm).
const ARM: f64 = 10.0;

/// Every fix on but `geometric_g2_continuity`, as ops runs.
fn kernel() -> Kernel {
    let mut k = Kernel::new(&KernelOptions::default());
    let mut f = UpstreamFixes::default();
    for &name in UpstreamFixes::NAMES {
        if name != "geometric_g2_continuity" {
            *f.flag_mut(name).unwrap() = true;
        }
    }
    k.fixes = f;
    k
}

/// The circular segment between a chord `c` and its arc at height `h` over the chord's middle.
fn segment_area(c: f64, h: f64) -> f64 {
    let h = h.abs();
    if h == 0.0 {
        return 0.0;
    }
    let r = (c * c / 4.0 + h * h) / (2.0 * h);
    let phi = det::asin(c / (2.0 * r));
    r * r * phi - c / 2.0 * (r - h)
}

/// The bead's section area for setbacks `d` at the wedge angle `alpha` with sagitta `h`.
fn section_area(d: f64, alpha: f64, h: f64) -> f64 {
    let c = 2.0 * d * det::sin(alpha / 2.0);
    let triangle = 0.5 * d * d * det::sin(alpha);
    triangle + h.signum() * segment_area(c, h)
}

/// An inside corner of `alpha` (radians, the air's angle between the faces) at the origin, swept
/// `LENGTH` along z: one arm's face runs along +x, the other's along the ray at `alpha` from it,
/// each arm `ARM` thick on the material's side. The body and a point on the corner's edge.
fn corner(k: &mut Kernel, alpha: f64) -> (Brep, [f64; 3]) {
    let (s, c) = det::sin_cos(alpha);
    let reach = 40.0;
    // The second face's direction u and the normal n on its material side.
    let u = (c, s);
    let n = (-s, c);
    // Where the two arms' outer faces meet: y = -ARM and the line ARM along n from the second
    // face, (x, y) = ARM n + t u.
    let t = (-ARM - ARM * n.1) / u.1;
    let outer = (ARM * n.0 + t * u.0, -ARM);
    // Counter-clockwise, as the other prisms here are swept.
    let corners = [
        (0.0, 0.0),
        (reach, 0.0),
        (reach, -ARM),
        outer,
        (reach * u.0 + ARM * n.0, reach * u.1 + ARM * n.1),
        (reach * u.0, reach * u.1),
    ];
    let corners: Vec<(f64, f64)> = corners.iter().rev().copied().collect();
    let line = |a: (f64, f64), b: (f64, f64)| {
        Curve::from(
            create_line_segment(Vec3::new(a.0, a.1, 0.0), Vec3::new(b.0, b.1, 0.0)).unwrap(),
        )
    };
    let curves: Vec<Curve> = (0..corners.len())
        .map(|i| line(corners[i], corners[(i + 1) % corners.len()]))
        .collect();
    let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
    let b = create_linear_sweep(k, &refs, Vec3::new(0.0, 0.0, 1.0), LENGTH, true).unwrap();
    (b, [0.0, 0.0, LENGTH / 2.0])
}

fn pick(k: &Kernel, b: &Brep, p: [f64; 3]) -> EdgeId {
    let q = Point3::new(p[0], p[1], p[2]);
    let mut best = (f64::INFINITY, None);
    for &e in b.edge_list() {
        if let Ok(c) = edge_closest_point(k, b, e, q) {
            if c.closest.distance < best.0 {
                best = (c.closest.distance, Some(e));
            }
        }
    }
    best.1.unwrap()
}

/// The pair of `face` and the other face of `e` of `b`, `face` first: the bead's first leg
/// along `face`.
fn pair_first(b: &Brep, e: EdgeId, face: FaceId) -> [FaceId; 2] {
    let faces = edge::faces(b, e, None).unwrap();
    let other = faces.into_iter().find(|&f| f != face).unwrap();
    [face, other]
}

fn volume(k: &Kernel, b: &mut Brep) -> f64 {
    volume_to(k, b, 1e-9)
}

/// The volume of `b` to the relative accuracy `accuracy`: coarser for the fitted beads round
/// tubes, whose integration at 1e-9 takes seconds each.
fn volume_to(k: &Kernel, b: &mut Brep, accuracy: f64) -> f64 {
    let store = AttributeStore::new();
    let key_of = |_| ObjectKey(0);
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &key_of,
    };
    brep_volume(k, b, accuracy, &attrs).unwrap()
}

/// The corner with an equal chamfer of `SETBACK` along its edge, and the volume it gained.
fn chord_corner(alpha: f64) -> (Kernel, Brep, f64) {
    let mut k = kernel();
    let (mut b, at) = corner(&mut k, alpha);
    let before = volume(&k, &mut b);
    let edge = pick(&k, &b, at);
    {
        let mut s = FilletSession::new(&mut k, &mut b).unwrap();
        s.prepare_chamfers_along(&k, &[edge], &[ChamferSize::Distances([SETBACK; 2])], &[])
            .unwrap();
        s.create_corners(&k, None).unwrap();
        s.do_filleting(&mut k, None).unwrap();
    }
    let gain = volume(&k, &mut b) - before;
    (k, b, gain)
}

/// The volume the corner gains from an equal chamfer of `SETBACK` along its edge.
fn chord_gain(alpha: f64) -> f64 {
    chord_corner(alpha).2
}

/// `b` as an ASCII `.smb` file, as `solidcore-diag` reads it.
fn smb(k: &Kernel, b: &Brep) -> Vec<u8> {
    let store = AttributeStore::new();
    let records = NotifyRecords::new();
    let env = FromBrepEnv {
        attributes: &store,
        key_of: &|e| b.owner_identity(e),
        records: &records,
        curve_key: &|_: EdgeId| ObjectKey(0),
        uv_curve_key: &|_: EdgeuseId| ObjectKey(0),
        surface_key: &|_: FaceId| ObjectKey(0),
    };
    write_brep_to_file(k, Some(b), &env, true).unwrap()
}

/// The chord (h = 0) in a square inside corner: the triangle `d^2 / 2` along the edge.
#[test]
fn the_chord_in_a_square_inside_corner_adds_its_triangle() {
    let alpha = FRAC_PI_2;
    let want = section_area(SETBACK, alpha, 0.0) * LENGTH;
    assert!((want - 1250.0).abs() < 1e-9, "{want}");
    let got = chord_gain(alpha);
    assert!(
        ((got - want) / want).abs() <= 1e-6,
        "volume gained {got} against {want}"
    );
}

/// The chord in a 60 degree inside corner: `d^2 sin(60°) / 2` along the edge.
#[test]
fn the_chord_in_a_sixty_degree_inside_corner_adds_its_triangle() {
    let alpha = FRAC_PI_3;
    let want = section_area(SETBACK, alpha, 0.0) * LENGTH;
    assert!((want - 1_082.531_754_730_548_3).abs() < 1e-9, "{want}");
    let got = chord_gain(alpha);
    assert!(
        ((got - want) / want).abs() <= 1e-6,
        "volume gained {got} against {want}"
    );
}

/// The segment's closed form against the arc integrated directly (Simpson, 2000 panels), and the
/// section areas the bead cases will be gated on.
#[test]
fn the_segment_and_section_closed_forms_hold() {
    // h = c / 2 is the half circle, pi (c / 2)^2 / 2 (where its ends stand upright the sum below
    // converges too slowly to check it).
    let half = segment_area(7.0, 3.5);
    let want = PI * 3.5 * 3.5 / 2.0;
    assert!(
        ((half - want) / want).abs() < 1e-12,
        "{half} against {want}"
    );
    for (c, h) in [(7.0, 1.0), (5.0, 1.0), (7.0, 2.5), (2.0, 0.1)] {
        let r = (c * c / 4.0 + h * h) / (2.0 * h);
        // The arc's height over the chord at x from its middle.
        let height = |x: f64| (r * r - x * x).sqrt() - (r - h);
        let n = 2000;
        let step = c / f64::from(n);
        let mut sum = height(-c / 2.0) + height(c / 2.0);
        for i in 1..n {
            let x = -c / 2.0 + step * f64::from(i);
            sum += if i % 2 == 1 { 4.0 } else { 2.0 } * height(x);
        }
        let integrated = sum * step / 3.0;
        let closed = segment_area(c, h);
        assert!(
            ((closed - integrated) / closed).abs() < 1e-9,
            "c {c} h {h}: {closed} against {integrated}"
        );
    }
    let (right, sixty) = (FRAC_PI_2, FRAC_PI_3);
    for (alpha, h, want) in [
        (right, 1.0, 17.2886),
        (right, -1.0, 7.7114),
        (sixty, 1.0, 14.2630),
        (sixty, -1.0, 7.3876),
    ] {
        let got = section_area(SETBACK, alpha, h);
        assert!(
            (got - want).abs() < 5e-5,
            "alpha {alpha} h {h}: {got} against {want}"
        );
    }
}

/// The built corners as `.smb` files in the test build's scratch folder (`bin/tmp`), for
/// pictures: `cargo test -p solidcore --test blend_bead_section -- --ignored`, then
/// `cargo run -p diagnostics --release -- bin/tmp/<name>.smb --out <dir>` for each.
#[test]
#[ignore = "writes the built corners as .smb files for pictures; checks nothing"]
fn write_the_corners_for_pictures() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    for (name, alpha) in [
        ("bead_corner_90_chord", FRAC_PI_2),
        ("bead_corner_60_chord", FRAC_PI_3),
    ] {
        let (k, b, _) = chord_corner(alpha);
        let path = dir.join(format!("{name}.smb"));
        std::fs::write(&path, smb(&k, &b)).unwrap();
        println!("wrote {}", path.display());
    }
}

// ---- the bead's section on its own (`surface::procedural_blend::bead`) ----

fn bead(d: [f64; 2], alpha: f64, h: f64) -> BeadDefinition {
    BeadDefinition {
        chamfer: ChamferDefinition::new(ChamferSize::Distances(d), alpha).unwrap(),
        sagitta: h,
    }
}

/// Equal setbacks of 5: the section areas the weld tests are gated on (closed forms
/// worked by hand above).
#[test]
fn section_areas_match_the_closed_forms() {
    for (alpha, h, want) in [
        (FRAC_PI_2, 1.0, 17.288_6),
        (FRAC_PI_2, -1.0, 7.711_4),
        (FRAC_PI_3, 1.0, 14.263_0),
        (FRAC_PI_3, -1.0, 7.387_6),
    ] {
        let got = bead([5.0; 2], alpha, h).section_area();
        assert!((got - want).abs() < 5e-5, "{alpha} {h}: {got}");
    }
}

/// Equal setbacks: the toes' angles are `(pi - alpha) / 2`, so the bounds are
/// `(c / 2) tan((pi -+ alpha) / 4)`; at 90 degrees and 5 mm, 1.4645 and 8.5355.
#[test]
fn equal_setbacks_bound_both_sides() {
    let b = bead([5.0; 2], FRAC_PI_2, 1.0);
    let half = 5.0 * det::sin(FRAC_PI_2 / 2.0);
    assert!((b.bound(-1.0) - half * det::tan(PI / 8.0)).abs() < 1e-12);
    assert!((b.bound(1.0) - half * det::tan(3.0 * PI / 8.0)).abs() < 1e-12);
    assert!((b.bound(-1.0) - 1.464_466).abs() < 1e-6);
    assert!((b.bound(1.0) - 8.535_534).abs() < 1e-6);
    assert!(bead([5.0; 2], FRAC_PI_2, -1.46).check().is_ok());
    assert_eq!(
        bead([5.0; 2], FRAC_PI_2, -1.47).check().unwrap_err().bound,
        b.bound(-1.0)
    );
    // past h = c / 2 the convex arc overhangs its toes, and still builds
    assert!(bead([5.0; 2], FRAC_PI_2, 5.0).check().is_ok());
    assert!(bead([5.0; 2], FRAC_PI_2, 8.6).check().is_err());
}

/// Unequal setbacks: the steeper toe bounds a concave bead, the flatter a convex one.
#[test]
fn unequal_setbacks_take_the_toes_that_bind() {
    let b = bead([3.0, 6.0], FRAC_PI_2, 1.0);
    let [b1, b2] = b.toe_angles();
    assert!((b1 + b2 - FRAC_PI_2).abs() < 1e-12);
    // the toe on support 1 (setback 3) sees the far foot 6 up: atan(6 / 3)
    assert!((b1 - det::atan(2.0_f64)).abs() < 1e-12);
    let half = 45.0_f64.sqrt() / 2.0;
    assert!((b.bound(-1.0) - half * det::tan(b2 / 2.0)).abs() < 1e-12);
    assert!((b.bound(1.0) - half * det::tan((PI - b1) / 2.0)).abs() < 1e-12);
}

#[test]
fn a_sagitta_not_finite_or_past_its_bound_is_refused() {
    let c = ChamferDefinition::new(ChamferSize::Distances([5.0; 2]), FRAC_PI_2).unwrap();
    for h in [f64::NAN, f64::INFINITY, -2.0, 9.0] {
        assert!(BeadDefinition::new(c, h).is_err(), "{h}");
    }
    // 0 is the flat bead, the chord itself
    for h in [0.0, 1.0] {
        assert!(BeadDefinition::new(c, h).is_ok(), "{h}");
    }
}

/// The arc runs from foot to foot through the apex at `h` over the chord's middle, on the
/// convex side for `h > 0` and the edge's side for `h < 0`, and every point is `R` from the
/// centre.
#[test]
fn the_arc_runs_from_foot_to_foot_through_its_apex() {
    let f1 = Point3::new(5.0, 0.0, 0.0);
    let f2 = Point3::new(0.0, 5.0, 0.0);
    let along = Vec3::new(0.0, 0.0, 1.0);
    let away = Vec3::new(1.0, 1.0, 0.0);
    for h in [1.0, -1.0, 3.535_533_905_932_737_6, 5.0] {
        let arc = BeadArc::new(f1, f2, along, away, h).unwrap();
        assert!(arc.point(0.0).distance(f1) < 1e-12, "{h}");
        assert!(arc.point(arc.turn).distance(f2) < 1e-12, "{h}");
        let apex = arc.point(arc.turn / 2.0);
        let want = Point3::new(2.5, 2.5, 0.0) + away * (h / 2.0_f64.sqrt());
        assert!(apex.distance(want) < 1e-12, "{h}: {apex:?}");
        for i in 0..=8 {
            let p = arc.point(arc.turn * f64::from(i) / 8.0);
            assert!((p.distance(arc.centre) - arc.radius).abs() < 1e-12);
            assert!(p.z.abs() < 1e-12);
        }
    }
}

// ---- the bead as a body of its own ----
//
// Between planes along a straight edge the bead is a prism: its section (the edge, the two
// feet and the arc between them) swept along the edge. It is a body of its own beside the
// part: the part is not changed.

/// The bead of setbacks `SETBACK` and sagitta `h` in the corner of `alpha` (`corner`'s): its
/// sizes and its section's outline at height `z0`, the edge first, counter-clockwise.
fn bead_section(alpha: f64, h: f64, z0: f64) -> (BeadDefinition, Vec<Curve>) {
    let bead = BeadDefinition::new(
        ChamferDefinition::new(ChamferSize::Distances([SETBACK; 2]), alpha).unwrap(),
        h,
    )
    .unwrap();
    let (s, c) = det::sin_cos(alpha);
    let edge = Point3::new(0.0, 0.0, z0);
    let f1 = Point3::new(SETBACK, 0.0, z0);
    let f2 = Point3::new(SETBACK * c, SETBACK * s, z0);
    let middle = Point3::new((f1.x + f2.x) / 2.0, (f1.y + f2.y) / 2.0, z0);
    let z = Vec3::new(0.0, 0.0, 1.0);
    let arc = BeadArc::new(f1, f2, z, middle - edge, h).unwrap();
    // `create_arc` turns counter-clockwise about z: from f1 where the arc does, else from f2
    let start = if arc.x.cross(arc.y).dot(z) > 0.0 {
        f1 - arc.centre
    } else {
        f2 - arc.centre
    };
    let from = det::atan2(start.y, start.x).to_degrees();
    let line = |a: Point3, b: Point3| Curve::from(create_line_segment(a, b).unwrap());
    let curves = vec![
        line(edge, f1),
        Curve::from(
            create_arc(arc.centre, arc.radius, from, from + arc.turn.to_degrees()).unwrap(),
        ),
        line(f2, edge),
    ];
    (bead, curves)
}

/// The bead's bodies, one per span: each its section swept along its share of the edge, from
/// the plane square to the edge at its start to the one at its end (its caps).
fn bead_bodies(
    k: &mut Kernel,
    alpha: f64,
    h: f64,
    spans: &[BeadSpan],
) -> (BeadDefinition, Vec<Brep>) {
    let mut bodies = Vec::new();
    let mut bead = None;
    for span in spans {
        let (b, curves) = bead_section(alpha, h, span.from * LENGTH);
        let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
        bodies.push(
            create_linear_sweep(
                k,
                &refs,
                Vec3::new(0.0, 0.0, 1.0),
                span.share() * LENGTH,
                true,
            )
            .unwrap(),
        );
        bead = Some(b);
    }
    (bead.unwrap(), bodies)
}

/// The whole edge as a span: a bead given it is the foot blend's, as one given any span is
/// (`bead_body` takes the planar bead only where no span is named).
const WHOLE: &[BeadSpan] = &[BeadSpan::WHOLE];

/// The bead's body along the whole edge.
fn bead_body(k: &mut Kernel, alpha: f64, h: f64) -> (BeadDefinition, Brep) {
    let (bead, mut bodies) = bead_bodies(k, alpha, h, &[BeadSpan::WHOLE]);
    (bead, bodies.remove(0))
}

/// The bead's body has the section's area along the whole edge: convex and concave beads at 90
/// and 60 degrees, against the closed forms (17.2886, 7.7114, 14.2630, 7.3876 mm^2).
#[test]
fn a_bead_body_is_its_section_along_the_edge() {
    for (alpha, h, area) in [
        (FRAC_PI_2, 1.0, 17.288_6),
        (FRAC_PI_2, -1.0, 7.711_4),
        (FRAC_PI_3, 1.0, 14.263_0),
        (FRAC_PI_3, -1.0, 7.387_6),
    ] {
        let mut k = kernel();
        let (bead, mut b) = bead_body(&mut k, alpha, h);
        let v = volume(&k, &mut b);
        let want = bead.section_area() * LENGTH;
        assert!(
            ((v - want) / want).abs() <= 1e-6,
            "alpha {alpha} h {h}: {v} against {want}"
        );
        assert!(
            (want - area * LENGTH).abs() < 5e-3,
            "alpha {alpha} h {h}: {want}"
        );
    }
}

/// The part with `bead`'s faces copied beside it, unstitched: one file, two bodies, for a
/// picture.
fn beside(k: &mut Kernel, part: &mut Brep, bead: &mut Brep) {
    let faces = bp1::faces(bead, None).unwrap();
    let mut state = ArenaNotifyState::new(part);
    state.seed(bead);
    let mut env = state.env(None);
    let key_of = env.key_of;
    let this_face = |f| key_of(EntityRef::Face(f));
    copy_faces(k, bead, &faces, part, false, &this_face, &mut env).unwrap();
}

/// The corners with their beads beside them as `.smb` files in the test build's scratch folder
/// (`bin/tmp`), for pictures: `cargo test -p solidcore --test blend_bead_section --
/// --ignored`, then `bin/release/solidcore-diag bin/tmp/<name>.smb --out <dir>`.
#[test]
#[ignore = "writes the corners and their beads as .smb files for pictures; checks nothing"]
fn write_the_beads_for_pictures() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    for (name, alpha, h) in [
        ("bead_90_convex", FRAC_PI_2, 1.0),
        ("bead_90_concave", FRAC_PI_2, -1.0),
        ("bead_60_convex", FRAC_PI_3, 1.0),
        ("bead_60_concave", FRAC_PI_3, -1.0),
    ] {
        let mut k = kernel();
        let (mut part, _) = corner(&mut k, alpha);
        let (_, mut bead) = bead_body(&mut k, alpha, h);
        beside(&mut k, &mut part, &mut bead);
        let path = dir.join(format!("{name}.smb"));
        std::fs::write(&path, smb(&k, &part)).unwrap();
        println!("wrote {}", path.display());
    }
}

// ---- spans: where along the edge the bead runs ----

/// A bead from 0.3 to 0.7 of the 100 mm edge is 40 mm long: its section's area times 40, and
/// its caps are the planes square to the edge at 30 and 70 mm.
#[test]
fn a_bead_over_part_of_the_edge_is_its_section_along_that_part() {
    let mut k = kernel();
    let span = BeadSpan::new(0.3, 0.7).unwrap();
    let (bead, mut bodies) = bead_bodies(&mut k, FRAC_PI_2, 1.0, &[span]);
    let v = volume(&k, &mut bodies[0]);
    let want = bead.section_area() * 40.0;
    assert!(((v - want) / want).abs() <= 1e-6, "{v} against {want}");
    assert!((want - 691.545).abs() < 1e-3, "{want}");
}

/// A bead broken into three pieces along the edge (an intermittent weld, 3 x 20 mm at a pitch of
/// 35 mm from 10 mm): three bodies of 20 mm each, 60 mm of bead in all.
#[test]
fn a_bead_broken_along_the_edge_is_one_body_per_span() {
    let mut k = kernel();
    let spans = BeadSpan::along(&[(0.10, 0.30), (0.45, 0.65), (0.80, 1.00)]).unwrap();
    let (bead, bodies) = bead_bodies(&mut k, FRAC_PI_3, -1.0, &spans);
    assert_eq!(bodies.len(), 3);
    let mut total = 0.0;
    for mut b in bodies {
        let v = volume(&k, &mut b);
        let want = bead.section_area() * 20.0;
        assert!(((v - want) / want).abs() <= 1e-6, "{v} against {want}");
        total += v;
    }
    let want = bead.section_area() * 60.0;
    assert!(
        ((total - want) / want).abs() <= 1e-6,
        "{total} against {want}"
    );
}

/// Spans outside the edge, of no length, out of order or overlapping are refused; spans that
/// meet end to start are one span.
#[test]
fn spans_off_the_edge_or_overlapping_are_refused() {
    for (from, to) in [
        (-0.1, 0.5),
        (0.5, 1.1),
        (0.5, 0.5),
        (0.7, 0.3),
        (f64::NAN, 0.5),
    ] {
        assert!(BeadSpan::new(from, to).is_err(), "{from} {to}");
    }
    assert!(BeadSpan::along(&[]).is_err());
    assert!(BeadSpan::along(&[(0.5, 0.8), (0.1, 0.3)]).is_err());
    assert!(BeadSpan::along(&[(0.1, 0.5), (0.4, 0.8)]).is_err());
    let met = BeadSpan::along(&[(0.1, 0.5), (0.5, 0.8), (0.9, 1.0)]).unwrap();
    assert_eq!(met.len(), 2);
    assert!(met[0].from == 0.1 && met[0].to == 0.8, "{met:?}");
    assert!((BeadSpan::new(0.3, 0.7).unwrap().share() - 0.4).abs() < 1e-15);
}

/// Two spans of a bead body that meet end to start build one bead, the whole edge's, not two
/// pieces capped on the same section (which closed into no manifold body).
#[test]
fn bead_spans_that_meet_end_to_start_build_one_bead() {
    let mut k = kernel();
    let (mut b, at) = corner(&mut k, FRAC_PI_2);
    let edge = pick(&k, &b, at);
    let before = smb(&k, &b);
    let size = ChamferSize::Distances([SETBACK; 2]);
    let halves = [
        BeadSpan::new(0.0, 0.5).unwrap(),
        BeadSpan::new(0.5, 1.0).unwrap(),
    ];
    let mut met =
        weld_bead_body(&mut k, &mut b, &[edge], &[size], 1.0, &[], &halves, SQUARE).unwrap();
    let mut whole =
        weld_bead_body(&mut k, &mut b, &[edge], &[size], 1.0, &[], &[], SQUARE).unwrap();
    let (v, want) = (volume(&k, &mut met), volume(&k, &mut whole));
    assert!(((v - want) / want).abs() <= 1e-9, "{v} against {want}");
    assert!(smb(&k, &b) == before, "the part changed");
}

/// The 90 degree corner with a bead over 0.3 to 0.7 and the 60 degree corner with the bead
/// broken in three, as `.smb` files for pictures (as `write_the_beads_for_pictures`).
#[test]
#[ignore = "writes the corners with spans of bead as .smb files for pictures; checks nothing"]
fn write_the_spans_for_pictures() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    for (name, alpha, h, spans) in [
        ("bead_span_90_convex", FRAC_PI_2, 1.0, vec![(0.3, 0.7)]),
        (
            "bead_spans_60_concave",
            FRAC_PI_3,
            -1.0,
            vec![(0.10, 0.30), (0.45, 0.65), (0.80, 1.00)],
        ),
    ] {
        let mut k = kernel();
        let (mut part, _) = corner(&mut k, alpha);
        let spans = BeadSpan::along(&spans).unwrap();
        let (_, bodies) = bead_bodies(&mut k, alpha, h, &spans);
        for mut b in bodies {
            beside(&mut k, &mut part, &mut b);
        }
        let path = dir.join(format!("{name}.smb"));
        std::fs::write(&path, smb(&k, &part)).unwrap();
        println!("wrote {}", path.display());
    }
}

/// Where a convex bead starts to overhang its toe: `(c / 2) tan((pi / 2 - beta) / 2)`, 0.6699 mm
/// at 60 degrees, 1.4645 mm at 90 and 2.5 mm at 120 (5 mm setbacks).
#[test]
fn the_overhang_bound_holds_its_closed_form() {
    for (adeg, want) in [
        (60.0_f64, 0.669_872_981),
        (90.0, 1.464_466_094),
        (120.0, 2.5),
    ] {
        let (bead, _) = bead_section(adeg.to_radians(), 0.1, 0.0);
        let got = bead.overhang_bound();
        assert!((got - want).abs() < 1e-9, "{adeg}: {got}");
    }
}

/// [`beads_apart`]: the bead is a body of its own and the corner is left as it was. The bead's
/// body is its face, the strips of the corner's faces under it and its two ends, with the
/// bead's section along the edge: convex, concave, overhanging its toe, at 60, 90 and 120
/// degrees.
#[test]
fn a_bead_apart_is_its_own_body_and_leaves_the_corner() {
    for (adeg, h) in [
        (90.0_f64, 1.0),
        (90.0, -1.0),
        (90.0, 3.0),
        (60.0, 1.0),
        (60.0, -1.0),
        (120.0, 2.6),
        // flat beads: the chord's triangle swept along the edge
        (90.0, 0.0),
        (60.0, 0.0),
    ] {
        let alpha = adeg.to_radians();
        let mut k = kernel();
        let (mut b, at) = corner(&mut k, alpha);
        let before = volume(&k, &mut b);
        let faces = b.face_list().len();
        let edge = pick(&k, &b, at);
        let mut apart = beads_apart(
            &mut k,
            &mut b,
            &[edge],
            &[ChamferSize::Distances([SETBACK; 2])],
            h,
            &[],
        )
        .unwrap()
        .remove(0);
        let bead = BeadDefinition::new(
            ChamferDefinition::new(ChamferSize::Distances([SETBACK; 2]), alpha).unwrap(),
            h,
        )
        .unwrap();
        let want = bead.section_area() * LENGTH;
        let got = volume(&k, &mut apart);
        assert!(
            ((got - want) / want).abs() <= 1e-6,
            "{adeg} {h}: {got} against {want}"
        );
        assert_eq!(apart.face_list().len(), 5, "{adeg} {h}");
        assert_eq!(b.face_list().len(), faces, "{adeg} {h}: the corner changed");
        assert!(
            (volume(&k, &mut b) - before).abs() <= 1e-9 * before,
            "{adeg} {h}: the corner's volume changed"
        );
    }
}

/// The one entry point (`bead_body`) builds a bead that meets no other, square at both ends
/// along its whole edge, straight between two planes, as the planar bead: exact, the same
/// body as [`beads_apart`]'s byte for byte, convex, concave, overhanging its toe and flat, at
/// 60, 90 and 120 degrees; the corner is left as it was.
#[test]
fn a_square_bead_straight_between_planes_is_the_planar_bead() {
    for (adeg, h) in [
        (90.0_f64, 1.0),
        (90.0, -1.0),
        (90.0, 3.0),
        (60.0, 0.0),
        (120.0, 2.6),
    ] {
        let mut k = kernel();
        let (mut b, at) = corner(&mut k, adeg.to_radians());
        let before = smb(&k, &b);
        let edge = pick(&k, &b, at);
        let size = ChamferSize::Distances([SETBACK; 2]);
        let apart = beads_apart(&mut k, &mut b, &[edge], &[size], h, &[])
            .unwrap()
            .remove(0);
        let body = weld_bead_body(&mut k, &mut b, &[edge], &[size], h, &[], &[], SQUARE)
            .unwrap_or_else(|e| panic!("{adeg} {h}: {e:?}"));
        assert!(
            smb(&k, &body) == smb(&k, &apart),
            "{adeg} {h}: not the planar bead"
        );
        assert!(smb(&k, &b) == before, "{adeg} {h}: the corner changed");
    }
}

/// A T-joint: a web 10 wide standing on a base 80 wide and 10 thick, swept `LENGTH` along z.
/// Its two inside corners are square, along the web's feet at x = -5 and x = 5 (y = 0).
fn tee(k: &mut Kernel) -> Brep {
    let corners = [
        (-40.0, -10.0),
        (40.0, -10.0),
        (40.0, 0.0),
        (5.0, 0.0),
        (5.0, 40.0),
        (-5.0, 40.0),
        (-5.0, 0.0),
        (-40.0, 0.0),
    ];
    let line = |a: (f64, f64), b: (f64, f64)| {
        Curve::from(
            create_line_segment(Vec3::new(a.0, a.1, 0.0), Vec3::new(b.0, b.1, 0.0)).unwrap(),
        )
    };
    let curves: Vec<Curve> = corners
        .iter()
        .zip(corners.iter().cycle().skip(1))
        .map(|(&a, &b)| line(a, b))
        .collect();
    let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
    create_linear_sweep(k, &refs, Vec3::new(0.0, 0.0, 1.0), LENGTH, true).unwrap()
}

/// Beads on both sides of a T-joint ([`beads_apart`] with both inside edges): one body per bead
/// (5 faces each, the section along the edge), and the T left as it was.
#[test]
fn beads_on_both_sides_of_a_tee_are_bodies_apart() {
    for h in [1.0, -1.0, 3.0] {
        let mut k = kernel();
        let mut t = tee(&mut k);
        let before = volume(&k, &mut t);
        let faces = t.face_list().len();
        let left = pick(&k, &t, [-5.0, 0.0, LENGTH / 2.0]);
        let right = pick(&k, &t, [5.0, 0.0, LENGTH / 2.0]);
        let beads = beads_apart(
            &mut k,
            &mut t,
            &[left, right],
            &[ChamferSize::Distances([SETBACK; 2]); 2],
            h,
            &[],
        )
        .unwrap();
        assert_eq!(beads.len(), 2);
        let (bead, _) = bead_section(FRAC_PI_2, h, 0.0);
        let want = bead.section_area() * LENGTH;
        for mut one in beads {
            let got = volume(&k, &mut one);
            assert!(
                ((got - want) / want).abs() <= 1e-6,
                "h {h}: {got} against {want}"
            );
            assert_eq!(one.face_list().len(), 5, "h {h}");
        }
        assert_eq!(t.face_list().len(), faces, "h {h}: the T changed");
        assert!((volume(&k, &mut t) - before).abs() <= 1e-9 * before);
    }
}

/// A staggered intermittent weld on both sides of a T-joint (ISO 2553's staggered: the spans of
/// one side sit in the gaps of the other's): [`span_lengths`] gives each span's length, a
/// fifth of the edge each, which add up to the edge's length welded once.
#[test]
fn a_staggered_weld_s_span_lengths_add_up_to_the_edge() {
    let left_spans = BeadSpan::along(&[(0.0, 0.2), (0.4, 0.6), (0.8, 1.0)]).unwrap();
    let right_spans = BeadSpan::along(&[(0.2, 0.4), (0.6, 0.8)]).unwrap();
    let mut k = kernel();
    let t = tee(&mut k);
    let mut total = 0.0;
    for (at, spans) in [(-5.0, &left_spans), (5.0, &right_spans)] {
        let edge = pick(&k, &t, [at, 0.0, LENGTH / 2.0]);
        let lengths = span_lengths(&k, &t, edge, spans).unwrap();
        assert_eq!(lengths.len(), spans.len());
        for length in lengths {
            assert!(
                (length - 0.2 * LENGTH).abs() <= 1e-9 * LENGTH,
                "{at}: {length}"
            );
            total += length;
        }
    }
    assert!((total - LENGTH).abs() <= 1e-9 * LENGTH, "{total}");
}

/// The bead face, if it is one face carrying an exact round.
fn bead_face(b: &Brep) -> solidcore::surface::surface::Surface {
    let mut found = Vec::new();
    for &f in b.face_list() {
        let Some(s) = b.face(f).unwrap().surface.as_ref() else {
            continue;
        };
        if matches!(s.procedural_blend(), Some(BlendRef::Exact { .. })) {
            found.push(s.clone());
        }
    }
    assert_eq!(found.len(), 1, "one bead face with a definition");
    found.remove(0)
}

/// The bead apart's face keeps its definition, the generic blend's chord (order 0, exact,
/// bound 0) of its sizes with its sagitta beside them, re-certified on the cylinder through the
/// feet's lines. No record holds a sagitta yet: writing the definition is refused
/// (`Unsupported`), never written as the flat chord, and the face still saves as its cylinder.
#[test]
fn the_bead_face_is_the_chord_with_its_sagitta() {
    for (alpha, h) in [
        (FRAC_PI_2, 1.0),
        (FRAC_PI_2, -1.0),
        (FRAC_PI_3, 0.5),
        (FRAC_PI_2, 3.0),
    ] {
        let mut k = kernel();
        let (mut corner_body, at) = corner(&mut k, alpha);
        let edge = pick(&k, &corner_body, at);
        let size = ChamferSize::Distances([SETBACK; 2]);
        let b = beads_apart(&mut k, &mut corner_body, &[edge], &[size], h, &[])
            .unwrap()
            .remove(0);
        let face = bead_face(&b);
        let blend = face.procedural_blend().unwrap();
        assert_eq!(blend.order(), 0, "{alpha} {h}");
        assert_eq!(blend.bound(), 0.0, "{alpha} {h}");
        let BlendRef::Exact { round, .. } = blend else {
            panic!("{alpha} {h}: the bead face is exact");
        };
        assert_eq!(round.class(), ExactClass::Chord, "{alpha} {h}");
        assert_eq!(round.sagitta(), h, "{alpha} {h}");
        let err = exact_to_record(&k, &face).unwrap_err();
        assert!(
            matches!(err, SolidError::Unsupported { .. }),
            "{alpha} {h}: {err:?}"
        );
        assert!(!smb(&k, &b).is_empty(), "{alpha} {h}: the bead saves");
    }
}

/// A point of a rational quadratic Bezier piece at `t`.
fn rational_quadratic(p: [Point3; 3], w: [f64; 3], t: f64) -> Point3 {
    let b = [(1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t), t * t];
    let d = b[0] * w[0] + b[1] * w[1] + b[2] * w[2];
    (p[0] * (b[0] * w[0]) + p[1] * (b[1] * w[1]) + p[2] * (b[2] * w[2])) * (1.0 / d)
}

/// [`BeadArc::rows`] is the arc: both rational quadratic pieces lie on its circle (checked at
/// 65 points each, a verification of the closed form, not a certificate), start and end at the
/// feet and meet at the apex, the sagitta from the chord's middle; concave, convex and
/// overhanging past a half turn.
#[test]
fn the_arc_rows_are_the_arc() {
    let f1 = Point3::new(5.0, 0.0, 0.0);
    let f2 = Point3::new(0.0, 5.0, 0.0);
    let along = Vec3::new(0.0, 0.0, 1.0);
    let away = Vec3::new(1.0, 1.0, 0.0);
    for h in [-1.0, 0.5, 2.0, 3.5, 6.0] {
        let arc = BeadArc::new(f1, f2, along, away, h).unwrap();
        let (p, w) = arc.rows();
        assert!((p[0] - f1).length() <= 1e-13, "{h}");
        assert!((p[4] - f2).length() <= 1e-13, "{h}");
        let middle = f1 + (f2 - f1) * 0.5;
        assert!(((p[2] - middle).length() - h.abs()).abs() <= 1e-13, "{h}");
        for piece in [[0, 1, 2], [2, 3, 4]] {
            for i in 0..=64 {
                let t = f64::from(i) / 64.0;
                let q = rational_quadratic(piece.map(|j| p[j]), piece.map(|j| w[j]), t);
                let off = ((q - arc.centre).length() - arc.radius).abs();
                assert!(
                    off <= 1e-12 * arc.radius,
                    "h {h} piece {piece:?} t {t}: {off}"
                );
                assert!(
                    (q - arc.centre).dot(along).abs() <= 1e-13,
                    "{h}: off the plane"
                );
            }
        }
    }
}

/// [`half_rows`]: two pieces meeting on the chord's middle, a 1 mm convex half (its apex 1 mm
/// over its half-chord's middle) and a flat one (the straight piece, weight 1).
#[test]
fn half_rows_meet_on_the_chord_middle() {
    let (p, w) = half_rows(
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(10.0, 0.0, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
        Vec3::new(0.0, 1.0, 0.0),
        [1.0, 0.0],
    )
    .unwrap();
    assert!(
        (p[2] - Point3::new(5.0, 0.0, 0.0)).length() <= 1e-15,
        "{p:?}"
    );
    assert!(
        (p[3] - Point3::new(7.5, 0.0, 0.0)).length() <= 1e-15,
        "{p:?}"
    );
    assert_eq!((w[0], w[2], w[3], w[4]), (1.0, 1.0, 1.0, 1.0));
    let apex = rational_quadratic([p[0], p[1], p[2]], [w[0], w[1], w[2]], 0.5);
    assert!(
        (apex - Point3::new(2.5, 1.0, 0.0)).length() <= 1e-12,
        "{apex:?}"
    );
    // the first piece lies on its half-arc's circle
    let arc = BeadArc::new(
        p[0],
        p[2],
        Vec3::new(0.0, 0.0, 1.0),
        Vec3::new(0.0, 1.0, 0.0),
        1.0,
    )
    .unwrap();
    for i in 0..=64 {
        let q = rational_quadratic([p[0], p[1], p[2]], [w[0], w[1], w[2]], f64::from(i) / 64.0);
        assert!(
            ((q - arc.centre).length() - arc.radius).abs() <= 1e-12,
            "{i}"
        );
    }
}

/// A concave half beside a convex one: each piece bulges its own way from the chord.
#[test]
fn half_rows_of_a_concave_and_a_convex_half_bulge_both_ways() {
    let (p, w) = half_rows(
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(10.0, 0.0, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
        Vec3::new(0.0, 1.0, 0.0),
        [-0.5, 0.8],
    )
    .unwrap();
    let one = rational_quadratic([p[0], p[1], p[2]], [w[0], w[1], w[2]], 0.5);
    let two = rational_quadratic([p[2], p[3], p[4]], [w[2], w[3], w[4]], 0.5);
    assert!(
        (one - Point3::new(2.5, -0.5, 0.0)).length() <= 1e-12,
        "{one:?}"
    );
    assert!(
        (two - Point3::new(7.5, 0.8, 0.0)).length() <= 1e-12,
        "{two:?}"
    );
    // the concave piece lies on its half-arc's circle
    let arc = BeadArc::new(
        p[0],
        p[2],
        Vec3::new(0.0, 0.0, 1.0),
        Vec3::new(0.0, 1.0, 0.0),
        -0.5,
    )
    .unwrap();
    for i in 0..=64 {
        let q = rational_quadratic([p[0], p[1], p[2]], [w[0], w[1], w[2]], f64::from(i) / 64.0);
        assert!(
            ((q - arc.centre).length() - arc.radius).abs() <= 1e-12,
            "{i}"
        );
    }
}

/// A shallow half away from the origin keeps its corner: read off its half-chord's middle, not
/// off a circle's centre billions of mm away, so `2 h / (1 - x^2)` off that middle to within
/// rounding of the feet (the centre's form missed it by about 1e-5 mm at a 1e-10 mm sagitta).
#[test]
fn a_shallow_half_far_from_the_origin_keeps_its_corner() {
    let f1 = Point3::new(1000.0, 2000.0, -500.0);
    let f2 = f1 + Vec3::new(10.0, 0.0, 0.0);
    for h in [1e-10, -1e-13, 1e-16] {
        let (p, w) = half_rows(
            f1,
            f2,
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(0.0, 1.0, 0.0),
            [h, 0.0],
        )
        .unwrap();
        let x = 2.0 * h / 5.0;
        let want = f1 + Vec3::new(2.5, 2.0 * h / (1.0 - x * x), 0.0);
        assert!((p[1] - want).length() <= 1e-12, "{h}: {:?} {want:?}", p[1]);
        assert!((w[1] - 1.0).abs() <= 1e-15, "{h}: {w:?}");
    }
}

/// A half stops short of a half circle: its piece's weight stays at least `MIN_HALF_WEIGHT`
/// (0.05), so its sagitta at most `half_circle_bound`, `(l / 2) sqrt(0.95 / 1.05)`. On a 5 mm
/// half-chord a half at the float below that bound is drawn, its weight at the floor; one a
/// thousandth past it, still under the half circle, is refused; `half_bound` takes the same
/// bound where the half's own toe and the other face allow more. Flat halves still need a
/// `convex` off the chord and the edge.
#[test]
fn a_half_stops_short_of_a_half_circle() {
    use solidcore::surface::procedural_blend::bead::{half_circle_bound, MIN_HALF_WEIGHT};
    let (f1, f2) = (Point3::new(0.0, 0.0, 0.0), Point3::new(10.0, 0.0, 0.0));
    let (along, convex) = (Vec3::new(0.0, 0.0, 1.0), Vec3::new(0.0, 1.0, 0.0));
    let bound = half_circle_bound(5.0);
    assert!(
        (bound - 2.5 * (0.95_f64 / 1.05).sqrt()).abs() <= 1e-15,
        "{bound}"
    );
    let fit = f64::from_bits(bound.to_bits() - 1);
    let (_, w) = half_rows(f1, f2, along, convex, [fit, 0.0]).unwrap();
    assert!((w[1] - MIN_HALF_WEIGHT).abs() <= 1e-9, "{w:?}");
    assert!(half_rows(f1, f2, along, convex, [1.001 * bound, 0.0]).is_err());
    assert!(half_rows(f1, f2, along, convex, [0.0, -1.001 * bound]).is_err());
    assert_eq!(half_bound(10.0, 5.0, FRAC_PI_2, 1.0), bound);
    // a flat face still reads its plane
    assert!(half_rows(f1, f2, along, Vec3::new(1.0, 0.0, 0.0), [0.0, 0.0]).is_err());
    assert!(half_rows(f1, f2, along, along, [0.0, 0.0]).is_err());
}

/// The throat `a` by hand: 5 mm legs at 90 degrees give 5 / sqrt 2 = 3.535534; the 1/4 x 1/2
/// inch unequal legs 0.25 x 0.5 / sqrt(0.3125) = 0.223607 (root to the line between the toes);
/// 4 and 6 mm at 60 degrees 24 sin 60 / sqrt 28 = 3.927922. Convexity does not count; a concave
/// face with equal legs dips its sagitta along the bisector (3.535534 - 1).
#[test]
fn the_throat_holds_its_hand_values() {
    let throat = |alpha: f64, d: [f64; 2], h: f64| {
        BeadDefinition::new(
            ChamferDefinition::new(ChamferSize::Distances(d), alpha).unwrap(),
            h,
        )
        .unwrap()
        .throat()
    };
    for (alpha, d, h, want) in [
        (FRAC_PI_2, [5.0, 5.0], 1.0, 3.535_533_906),
        (FRAC_PI_2, [5.0, 5.0], 3.0, 3.535_533_906),
        (FRAC_PI_2, [0.25, 0.5], 0.01, 0.223_606_798),
        (FRAC_PI_3, [4.0, 6.0], 0.5, 3.927_922_024),
        (FRAC_PI_2, [5.0, 5.0], -1.0, 2.535_533_906),
    ] {
        let got = throat(alpha, d, h);
        assert!(
            (got - want).abs() <= 1e-9,
            "{alpha} {d:?} {h}: {got} against {want}"
        );
    }
}

/// A concave throat with unequal legs is the root's distance to the arc: no point of the arc
/// is nearer (checked at 20001 points, a verification of the closed form, not a certificate),
/// and the nearest checked point is within the sampling's reach of it.
#[test]
fn a_concave_throat_is_the_nearest_point_of_the_arc() {
    for (alpha, d, h) in [
        (FRAC_PI_2, [4.0, 7.0], -0.8),
        (FRAC_PI_3, [5.0, 3.0], -0.3),
        (2.0 * FRAC_PI_3, [6.0, 4.0], -0.5),
        // an obtuse toe at the second foot (98.2 degrees): the arc's nearest point is that foot
        (FRAC_PI_3, [8.0, 3.0], -0.5),
    ] {
        let bead = BeadDefinition::new(
            ChamferDefinition::new(ChamferSize::Distances(d), alpha).unwrap(),
            h,
        )
        .unwrap();
        let (s, c) = det::sin_cos(alpha);
        let f1 = Point3::new(d[0], 0.0, 0.0);
        let f2 = Point3::new(d[1] * c, d[1] * s, 0.0);
        let root = Point3::new(0.0, 0.0, 0.0);
        let away = (f1 + (f2 - f1) * 0.5) - root;
        let arc = BeadArc::new(f1, f2, Vec3::new(0.0, 0.0, 1.0), away, h).unwrap();
        let nearest = (0..=20_000)
            .map(|i| (arc.point(arc.turn * f64::from(i) / 20_000.0) - root).length())
            .fold(f64::INFINITY, f64::min);
        let a = bead.throat();
        assert!(
            nearest >= a - 1e-12,
            "{alpha} {d:?} {h}: a point at {nearest} under {a}"
        );
        assert!(
            nearest - a <= 1e-6,
            "{alpha} {d:?} {h}: nearest {nearest} against {a}"
        );
    }
}

/// A shallow concave bead's throat keeps its digits: with equal legs the arc's nearest point
/// to the root is its apex, `|h|` nearer than the chord's height, at a sagitta whose radius
/// (6.25e9 mm here) would swallow it if the throat were the difference of two lengths.
#[test]
fn a_shallow_concave_throat_keeps_its_digits() {
    let h = -1e-9;
    let bead = BeadDefinition::new(
        ChamferDefinition::new(ChamferSize::Distances([5.0; 2]), FRAC_PI_2).unwrap(),
        h,
    )
    .unwrap();
    let want = 5.0 / 2.0_f64.sqrt() - h.abs();
    let got = bead.throat();
    assert!((got - want).abs() < 1e-12, "{got} {want}");
}

/// A bead apart whose toe runs past its face (the corner's arms reach 40 mm) is refused before
/// anything is built, naming the face and the largest leg whose toe stays on it, which
/// builds; the part's file is unchanged.
#[test]
fn a_bead_apart_whose_toe_runs_past_its_face_is_refused_with_the_leg_that_fits() {
    let mut k = kernel();
    let (mut b, at) = corner(&mut k, FRAC_PI_2);
    let edge = pick(&k, &b, at);
    let before = smb(&k, &b);
    let size = ChamferSize::Distances([50.0, SETBACK]);
    let err = beads_apart(&mut k, &mut b, &[edge], &[size], 1.0, &[]).unwrap_err();
    assert!(smb(&k, &b) == before, "the corner changed");
    assert_eq!(err.kind(), ErrorKind::FilletTooLarge, "{err}");
    let fit = err.fit().unwrap();
    assert_eq!(fit.measure, FitMeasure::Leg, "{err}");
    assert!(
        fit.size > 40.0 - leg_stop(50.0) && fit.size <= 40.0 + 1e-6,
        "{err}"
    );
    assert!(err.site().is_some_and(|s| s.face.is_some()), "{err:?}");
    let size = ChamferSize::Distances([fit.size, SETBACK]);
    assert!(
        beads_apart(&mut k, &mut b, &[edge], &[size], 1.0, &[]).is_ok(),
        "the leg that fits builds"
    );
    assert!(smb(&k, &b) == before, "the corner changed");
}

/// A bead apart past its sagitta's bound is refused as too large with the bound as its fit:
/// at 90 degrees with 5 mm legs the convex bound is (c / 2) tan(67.5 degrees) = 8.5355; a
/// sagitta a hair under it builds.
#[test]
fn a_bead_apart_past_its_sagitta_bound_is_refused_with_the_bound() {
    let mut k = kernel();
    let (mut b, at) = corner(&mut k, FRAC_PI_2);
    let edge = pick(&k, &b, at);
    let before = smb(&k, &b);
    let size = ChamferSize::Distances([5.0; 2]);
    let err = beads_apart(&mut k, &mut b, &[edge], &[size], 9.0, &[]).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::FilletTooLarge, "{err}");
    let fit = err.fit().unwrap();
    assert_eq!(fit.measure, FitMeasure::Sagitta, "{err}");
    // a smaller sagitta builds, and so does the fit itself (the retry below)
    assert_eq!((fit.bound, fit.inclusive), (Bound::AtMost, true), "{err}");
    let want = 50.0_f64.sqrt() / 2.0 * det::tan(3.0 * PI / 8.0);
    // the fit is the float below the planar bead's closed-form bound: never past the closed
    // form, and within rounding of it
    assert!(
        fit.size <= want && want - fit.size < 1e-9,
        "{} {want}",
        fit.size
    );
    assert!(
        beads_apart(&mut k, &mut b, &[edge], &[size], fit.size, &[]).is_ok(),
        "the sagitta that fits builds"
    );
    assert!(smb(&k, &b) == before, "the corner changed");
}

/// Equal legs back from a throat: 3.535534 at 90 degrees is 5 mm legs, at 60 degrees 4.330127
/// (5 cos 30) is 5 mm, and a concave throat adds its dip back; each round trip through
/// [`BeadDefinition::throat`] returns the throat.
#[test]
fn equal_legs_come_back_from_their_throat() {
    for (alpha, h) in [
        (FRAC_PI_2, 1.0),
        (FRAC_PI_3, 0.5),
        (FRAC_PI_2, -1.0),
        (2.0 * FRAC_PI_3, 0.4),
    ] {
        let bead = BeadDefinition::new(
            ChamferDefinition::new(ChamferSize::Distances([5.0; 2]), alpha).unwrap(),
            h,
        )
        .unwrap();
        let z = equal_legs_for_throat(bead.throat(), alpha, h);
        assert!((z - 5.0).abs() <= 1e-12, "{alpha} {h}: {z}");
    }
    assert!((equal_legs_for_throat(3.0, FRAC_PI_2, 0.5) - 3.0 * 2f64.sqrt()).abs() <= 1e-12);
}

/// A half-arc over a half-chord of 5 is an arc over a chord of 5: the same bound, on its toe.
#[test]
fn a_half_bound_is_the_arc_bound_on_its_half_chord() {
    for toe in [FRAC_PI_3, FRAC_PI_2] {
        for s in [-1.0, 1.0] {
            assert_eq!(
                half_sagitta_bound(5.0, toe, s),
                sagitta_bound(5.0, [toe, toe], s),
                "{toe} {s}"
            );
        }
        // by hand: (l / 2) tan(toe / 2) concave, (l / 2) tan((pi - toe) / 2) convex
        let concave = 2.5 * det::tan(toe / 2.0);
        let convex = 2.5 * det::tan((PI - toe) / 2.0);
        assert!(
            (half_sagitta_bound(5.0, toe, -1.0) - concave).abs() <= 1e-14,
            "{toe}"
        );
        assert!(
            (half_sagitta_bound(5.0, toe, 1.0) - convex).abs() <= 1e-14,
            "{toe}"
        );
    }
}

/// The other face's bound is where a half's arc first reaches the other face's line: the chord
/// along x (half-chord 2: foot 1 at -2, the middle at 0, foot 2 at 2), the line through foot 2
/// at `gamma` to the chord, towards the root above it. A concave first half (dipping towards
/// the root) at a thousandth under `other_face_bound` stays on the bead's side of the line and
/// at a thousandth over it crosses (sampled at 10001 points); so does a convex half (away from
/// the root) beside a very obtuse `gamma`, against the line's part beyond foot 2.
#[test]
fn the_other_face_bound_is_where_a_half_reaches_the_other_face_s_line() {
    let (f1, m, f2) = (
        Point3::new(-2.0, 0.0, 0.0),
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(2.0, 0.0, 0.0),
    );
    let along = Vec3::new(0.0, 0.0, 1.0);
    // away from the root, which lies above the chord
    let away = Vec3::new(0.0, -1.0, 0.0);
    for (deg, sign) in [
        (5.0_f64, -1.0),
        (10.0, -1.0),
        (15.0, -1.0),
        (165.0, 1.0),
        (170.0, 1.0),
    ] {
        let gamma = deg.to_radians();
        let into = Vec3::new(-det::sin(gamma), -det::cos(gamma), 0.0);
        let bound = other_face_bound(2.0, gamma, sign);
        assert!(bound < 1.0, "{deg}: {bound} not under the half circle");
        for (share, crosses) in [(0.999, false), (1.001, true)] {
            let arc = BeadArc::new(f1, m, along, away, sign * share * bound).unwrap();
            let least = (0..=10_000)
                .map(|i| (arc.point(arc.turn * f64::from(i) / 10_000.0) - f2).dot(into))
                .fold(f64::INFINITY, f64::min);
            assert_eq!(least < 0.0, crosses, "{deg} {share}: {least}");
        }
    }
}

/// The face's nearest point to `root` over both halves between `f1` and `f2`, sampled at
/// 10001 points a half (a verification of the closed form, not a certificate).
fn sampled_face_reach(root: Point3, f: [Point3; 2], sagittas: [f64; 2]) -> f64 {
    let m = f[0] + (f[1] - f[0]) * 0.5;
    let away = m - root;
    let along = Vec3::new(0.0, 0.0, 1.0);
    let mut nearest = f64::INFINITY;
    for (a, b, s) in [(f[0], m, sagittas[0]), (m, f[1], sagittas[1])] {
        for i in 0..=10_000 {
            let t = f64::from(i) / 10_000.0;
            let q = if s == 0.0 {
                a + (b - a) * t
            } else {
                let arc = BeadArc::new(a, b, along, away, s).unwrap();
                arc.point(arc.turn * t)
            };
            nearest = nearest.min((q - root).length());
        }
    }
    nearest
}

/// Two halves on a 90 degree wedge with 6 mm legs: flat halves are the chord (area 18, throat
/// 3 sqrt 2); a convex half adds its own segment over the half-chord 3 sqrt 2 and leaves the
/// throat; a concave half takes its segment and brings the face nearer the root, the throat
/// the root's distance to its nearest point. Equal legs come back from the throat.
#[test]
fn halves_area_and_throat_match_closed_forms() {
    let chamfer = ChamferDefinition::new(ChamferSize::Distances([6.0; 2]), FRAC_PI_2).unwrap();
    let half = 3.0 * 2f64.sqrt();
    let flat = BeadFace::Halves([0.0, 0.0]);
    assert!((section_area_of(&chamfer, flat) - 18.0).abs() <= 1e-12);
    assert!((throat_of(&chamfer, flat) - half).abs() <= 1e-12);
    let h = 0.8;
    let convex = BeadFace::Halves([h, 0.0]);
    let want = 18.0 + segment_area(half, h);
    assert!((section_area_of(&chamfer, convex) - want).abs() <= 1e-12);
    assert!((throat_of(&chamfer, convex) - half).abs() <= 1e-12);
    let both = BeadFace::Halves([h, -0.5]);
    let want = 18.0 + segment_area(half, h) - segment_area(half, 0.5);
    assert!((section_area_of(&chamfer, both) - want).abs() <= 1e-12);
    // an arc as a face is the bead's own
    let arc = BeadDefinition {
        chamfer,
        sagitta: -1.0,
    };
    assert_eq!(throat_of(&chamfer, BeadFace::Arc(-1.0)), arc.throat());
    assert_eq!(
        section_area_of(&chamfer, BeadFace::Arc(-1.0)),
        arc.section_area()
    );
    let root = Point3::new(0.0, 0.0, 0.0);
    for (alpha, d, s) in [
        (FRAC_PI_2, [6.0, 6.0], [-h, 0.0]),
        (FRAC_PI_2, [6.0, 6.0], [0.0, -h]),
        (FRAC_PI_2, [4.0, 7.0], [-0.3, -0.5]),
        (FRAC_PI_3, [5.0, 3.0], [-0.4, 0.0]),
        (FRAC_PI_3, [5.0, 3.0], [0.0, -0.4]),
        (2.0 * FRAC_PI_3, [6.0, 4.0], [-0.5, -0.2]),
        // the root over the chord near foot 1, far off the concave second half: that half's
        // circle is nearest the root off its arc, so its reach is its nearer end's (the middle)
        (FRAC_PI_2, [2.0, 8.0], [0.0, -0.5]),
    ] {
        let chamfer = ChamferDefinition::new(ChamferSize::Distances(d), alpha).unwrap();
        let (sn, cs) = det::sin_cos(alpha);
        let f = [
            Point3::new(d[0], 0.0, 0.0),
            Point3::new(d[1] * cs, d[1] * sn, 0.0),
        ];
        let nearest = sampled_face_reach(root, f, s);
        let a = throat_of(&chamfer, BeadFace::Halves(s));
        assert!(
            nearest >= a - 1e-12,
            "{alpha} {d:?} {s:?}: a point at {nearest} under {a}"
        );
        assert!(
            nearest - a <= 1e-6,
            "{alpha} {d:?} {s:?}: nearest {nearest} against {a}"
        );
        if d == [2.0, 8.0] {
            // the end the branch takes is no nearer than the chord: the throat is the height
            let height = d[0] * d[1] * sn / (d[0] * d[0] + d[1] * d[1]).sqrt();
            assert!((a - height).abs() <= 1e-12, "{a} against {height}");
        }
        if d[0] == d[1] {
            let z = legs_for_throat(a, alpha, BeadFace::Halves(s)).unwrap();
            assert!((z - d[0]).abs() <= 1e-9, "{alpha} {s:?}: legs {z}");
        }
    }
}

/// An arc's legs for a throat are the equal legs today's closed form gives, to the bit.
#[test]
fn legs_for_throat_of_an_arc_is_equal_legs_for_throat() {
    for (a, alpha, h) in [
        (3.0, FRAC_PI_2, 0.5),
        (3.0, FRAC_PI_2, -1.0),
        (2.5, FRAC_PI_3, 0.0),
        (4.0, 2.0 * FRAC_PI_3, -0.3),
    ] {
        assert_eq!(
            legs_for_throat(a, alpha, BeadFace::Arc(h)).unwrap(),
            equal_legs_for_throat(a, alpha, h),
            "{a} {alpha} {h}"
        );
    }
    assert!(legs_for_throat(f64::NAN, FRAC_PI_2, BeadFace::Halves([0.0, 1.0])).is_err());
    for (a, alpha, h) in [
        (f64::NAN, FRAC_PI_2, 0.5),
        (0.0, FRAC_PI_2, 0.5),
        (-1.0, FRAC_PI_2, 0.5),
        (3.0, 0.0, 0.5),
        (3.0, PI, 0.5),
        (3.0, f64::NAN, 0.5),
        (3.0, FRAC_PI_2, f64::NAN),
    ] {
        assert!(
            legs_for_throat(a, alpha, BeadFace::Arc(h)).is_err(),
            "{a} {alpha} {h}"
        );
    }
    assert!(legs_for_throat(3.0, FRAC_PI_2, BeadFace::Halves([0.0, f64::NAN])).is_err());
}

/// The deepest concave arc at a throat `a` is `a sin(alpha / 2)` (#31456): with `t = tan((pi -
/// alpha) / 4)` the legs for `a` bound the dip `h` by `(a + h) (1 - t^2) / 2`, met at
/// `a (1 - t^2) / (1 + t^2)`, the cosine of `(pi - alpha) / 2`. It comes out the same from any
/// deeper sagitta's refusal, and its bead is within its own bound; with two throats the smaller
/// one's is taken.
#[test]
fn the_fit_of_a_concave_arc_at_a_throat_is_its_closed_form() {
    let bead = |a: f64, alpha: f64, h: f64| {
        let z = legs_for_throat(a, alpha, BeadFace::Arc(-h)).unwrap();
        let chamfer = ChamferDefinition::new(ChamferSize::Distances([z; 2]), alpha).unwrap();
        BeadDefinition::new(chamfer, -h)
    };
    for alpha in [FRAC_PI_3, FRAC_PI_2, 2.0 * FRAC_PI_3] {
        for a in [0.5, 3.0] {
            let want = a * det::sin(alpha / 2.0);
            for asked in [1.01 * want, 2.0 * a, 20.0 * a] {
                let fit = bead(a, alpha, asked).unwrap_err().fit().unwrap().size;
                let face = BeadFace::Arc(-asked);
                for throats in [vec![(a, alpha)], vec![(2.0 * a, alpha), (a, alpha)]] {
                    let h = sagitta_fit_at_throats(face, 0, fit, &throats).unwrap();
                    assert!(
                        (h - want).abs() <= 1e-8 * want,
                        "{alpha} {a} {asked}: {h} against {want}"
                    );
                    assert!(bead(a, alpha, h).is_ok(), "{alpha} {a} {asked}: {h}");
                }
            }
        }
    }
}

// ---- the weld's bead body (`weld_bead::bead_body`, on the foot blend) ----
//
// `bead_body` builds the bead's own faces on the foot blend, on flat and curved faces alike,
// and closes them into a body of its own. The part is never changed: its file is the same byte
// for byte before and after, built or refused.

/// No failure of the whole-body check (`SmBrep::AssertValid`, level 2).
fn assert_sound(k: &mut Kernel, b: &mut Brep, what: &str) {
    use solidcore::topology::brep::validation::{check_brep, CheckLevel};
    let c = check_brep(k, b, CheckLevel::Level2).unwrap();
    let fails: Vec<String> = c.failures().map(|r| format!("{r:?}")).collect();
    assert!(fails.is_empty(), "{what}: {fails:?}");
}

/// Between planes the weld's bead body is the bead's section along the edge (the chamfer's
/// triangle at h = 0): convex, concave and overhanging its toe, at 60, 90 and 120 degrees. It
/// is a sound body of 5 faces that saves, and the corner's file is unchanged.
#[test]
fn a_weld_bead_body_is_its_section_along_the_edge() {
    for (adeg, h) in [
        (90.0_f64, 0.0),
        (90.0, 1.0),
        (90.0, -1.0),
        (90.0, 3.0),
        (60.0, 1.0),
        (60.0, -1.0),
        (120.0, 2.6),
    ] {
        let alpha = adeg.to_radians();
        let mut k = kernel();
        let (mut b, at) = corner(&mut k, alpha);
        let edge = pick(&k, &b, at);
        let before = smb(&k, &b);
        let size = ChamferSize::Distances([SETBACK; 2]);
        let mut body =
            weld_bead_body(&mut k, &mut b, &[edge], &[size], h, &[], &[], SQUARE).unwrap();
        assert!(smb(&k, &b) == before, "{adeg} {h}: the corner changed");
        let area = if h == 0.0 {
            0.5 * SETBACK * SETBACK * det::sin(alpha)
        } else {
            bead_section(alpha, h, 0.0).0.section_area()
        };
        let want = area * LENGTH;
        let got = volume(&k, &mut body);
        assert!(
            ((got - want) / want).abs() <= 1e-6,
            "{adeg} {h}: {got} against {want}"
        );
        assert_eq!(body.face_list().len(), 5, "{adeg} {h}");
        assert_sound(&mut k, &mut body, "the bead body");
        assert!(!smb(&k, &body).is_empty());
    }
}

/// A round tube: its base centre, unit axis, radius and length.
#[derive(Clone, Copy)]
struct Tube {
    o: Point3,
    d: Vec3,
    r: f64,
    len: f64,
}

impl Tube {
    /// How far `p` is from the tube's cylinder.
    fn off(&self, p: Point3) -> f64 {
        let v = p - self.o;
        ((v - self.d * v.dot(self.d)).length() - self.r).abs()
    }
}

/// The tube `t` as a solid round bar, turned about its own axis by `spin` (radians) first: the
/// same tube, its seam elsewhere.
fn tube_body(k: &mut Kernel, t: Tube, spin: f64) -> Brep {
    let mut c = create_cylinder(k, Point3::new(0.0, 0.0, 0.0), t.r, t.len).unwrap();
    let helper = if t.d.z.abs() < 0.9 {
        Vec3::new(0.0, 0.0, 1.0)
    } else {
        Vec3::new(1.0, 0.0, 0.0)
    };
    let x0 = helper.cross(t.d).unitize().unwrap();
    let (sin, cos) = det::sin_cos(spin);
    let x = x0 * cos + t.d.cross(x0) * sin;
    let pl = Axis2Placement::new(t.o, x, t.d.cross(x));
    solidcore::topology::brep::p5::transform(k, &mut c, &pl, None, false).unwrap();
    c
}

/// The tubes united, and their joint lines: the edges lying on two of them.
fn tubes(k: &mut Kernel, tubes: &[Tube]) -> (Brep, Vec<EdgeId>) {
    let spun: Vec<(Tube, f64)> = tubes.iter().map(|&t| (t, 0.0)).collect();
    spun_tubes(k, &spun)
}

/// [`tubes`], each turned about its own axis by its angle (radians) first: the same tubes,
/// their seams elsewhere.
fn spun_tubes(k: &mut Kernel, tubes: &[(Tube, f64)]) -> (Brep, Vec<EdgeId>) {
    let mut b = tube_body(k, tubes[0].0, tubes[0].1);
    for &(t, spin) in &tubes[1..] {
        let c = tube_body(k, t, spin);
        b = boolean_union(k, b, c).unwrap();
    }
    let joints = b
        .edge_list()
        .iter()
        .copied()
        .filter(|&e| {
            let ivl = edge::interval(&b, e).unwrap();
            let curve = edge::curve(&b, e).unwrap().unwrap();
            let m = curve
                .evaluate(k, 0.5 * (ivl.min() + ivl.max()), 0, true, false)
                .unwrap()[0];
            tubes.iter().filter(|(t, _)| t.off(m) < 1e-5).count() >= 2
        })
        .collect();
    (b, joints)
}

/// A main tube of diameter 40 along z, and a branch of diameter `2 r` from its axis along `d`.
fn branch_on_main(r: f64, d: Vec3) -> [Tube; 2] {
    [
        Tube {
            o: Point3::new(0.0, 0.0, -60.0),
            d: Vec3::new(0.0, 0.0, 1.0),
            r: 20.0,
            len: 120.0,
        },
        Tube {
            o: Point3::new(0.0, 0.0, 0.0),
            d,
            r,
            len: 60.0,
        },
    ]
}

/// Round a branch tube where it meets a main tube (a T-joint, diameter 20 on 40) the weld's
/// flat bead with 4 mm legs is a sound body of 12 faces (4 segments: the bead face and a strip
/// on each tube), of 526.83 mm3 (against 526.847 mm3 by independent slices of its true
/// section times the step of its centroid along the joint), and the tubes' file is unchanged.
#[test]
fn a_bead_body_runs_round_a_tube_joint() {
    let mut k = kernel();
    let (mut part, joints) = tubes(&mut k, &branch_on_main(10.0, Vec3::new(1.0, 0.0, 0.0)));
    assert_eq!(joints.len(), 1);
    let before = smb(&k, &part);
    let size = ChamferSize::Distances([4.0; 2]);
    let mut body =
        weld_bead_body(&mut k, &mut part, &joints, &[size], 0.0, &[], &[], SQUARE).unwrap();
    assert!(smb(&k, &part) == before, "the tubes changed");
    assert_eq!(body.face_list().len(), 12);
    assert_sound(&mut k, &mut body, "the bead round the joint");
    let got = volume_to(&k, &mut body, 1e-5);
    assert!((got - 526.83).abs() <= 0.05, "{got}");
}

/// Round a branch of diameter 20 square on a main tube of 40 the angle between the tubes'
/// faces changes all the way round (#24180 W20): 90 degrees where the plane of the two axes
/// cuts the joint (y = 0: the main's normal is x, the branch's z), and 120 at the sides (z = 0:
/// the normals `(sqrt 300, 10, 0) / 20` and `(0, 1, 0)` are `acos(10 / 20)` = 60 degrees apart,
/// so the faces open at 180 - 60).
#[test]
fn the_angle_round_a_tube_on_a_tube_runs_from_90_to_120_degrees() {
    let mut k = kernel();
    let (part, joints) = tubes(&mut k, &branch_on_main(10.0, Vec3::new(1.0, 0.0, 0.0)));
    assert_eq!(joints.len(), 1);
    let blend = FootBlend::of_edge(&k, &part, joints[0], None).unwrap();
    let [(least, at_least), (most, at_most)] = blend.angle_range(&k).unwrap();
    // 64 steps round the joint read each extreme short by under a thousandth of the swing
    assert!(
        (least.to_degrees() - 90.0).abs() < 0.05,
        "{}",
        least.to_degrees()
    );
    assert!(
        (most.to_degrees() - 120.0).abs() < 0.05,
        "{}",
        most.to_degrees()
    );
    assert!(at_least.y.abs() < 2.0, "{at_least:?}");
    assert!(at_most.z.abs() < 2.0, "{at_most:?}");
}

/// The parameter of `edge` of `part` at `share` of its length from the start of its interval
/// (as a span's ends are placed).
fn param_at_share(k: &Kernel, part: &Brep, edge: EdgeId, share: f64) -> f64 {
    let ivl = edge::interval(part, edge).unwrap();
    let curve = edge::evaluation_curve(part, edge).unwrap().unwrap();
    let length = curve.length(k, &ivl, 1e-12).unwrap();
    let found = curve
        .find_parameter_at_arc_length(k, ivl.min(), share * length)
        .unwrap();
    assert!(found.converged && !found.past_end, "{share}");
    found.end_param
}

/// The angle (radians) between the faces at `edge` of `part`, read with the bead's pair at
/// `share` of the edge's length from the start of its interval (as a span's ends are placed).
fn angle_at_share(k: &Kernel, part: &Brep, edge: EdgeId, share: f64) -> f64 {
    use solidcore::blend::foot_blend::bead_end::bead_pair;
    let t = param_at_share(k, part, edge, share);
    let [a, b] = bead_pair(k, part, edge, None, t).unwrap();
    det::atan2(a.into.cross(b.into).length(), a.into.dot(b.into))
}

/// Round a branch of diameter 40 square on a main tube of 40 (#24180 W20) the joint is two
/// half-ellipses (the cylinders `x^2 + y^2 = 20^2` and `y^2 + z^2 = 20^2` meet in the planes
/// `z = x` and `z = -x`), each from one point where the tubes touch, `(0, -20, 0)`, to the
/// other. The faces open at 90 degrees where the plane of the two axes cuts each (`y = 0`) and
/// at 180 where the tubes touch (both normals `(0, +-1, 0)`), so a fillet weld, which stops
/// past 135 degrees, has one stretch on each edge, inside both ends: the angle read back at
/// each of its ends is 135 degrees within 1e-6 rad. The crossing is placed to 1e-9 of the
/// interval (about 1e-9 rad), but reading it back goes through the arc-length solve, which
/// holds to about the edge's tolerance along it, and there the angle turns about 0.04 rad per
/// mm (a quarter turn over a quarter of the 77 mm half-ellipse): about 1e-7 rad. With the
/// toes checked at the bead's 2 mm legs, both stops are still the angle's (each toe lies 2 mm
/// up a tube 60 long), each telling the angle there, 135 degrees on the inside within 1e-9
/// rad. The flat bead with 2 mm legs built within those stretches stops short of both
/// vertices, so no corner is asked for there (before, refused as one not built yet, #17916),
/// and the tubes are unchanged.
#[test]
fn a_bead_round_a_tube_on_a_tube_of_its_diameter_stops_where_the_angle_passes_135_degrees() {
    use solidcore::blend::weld_bead::{bead_body_within, bead_stretches, StopCause};
    let mut k = kernel();
    let (mut part, joints) = tubes(&mut k, &branch_on_main(20.0, Vec3::new(1.0, 0.0, 0.0)));
    assert_eq!(joints.len(), 2);
    let limit = 135f64.to_radians();
    let mut within = Vec::new();
    for &e in &joints {
        let stretches = bead_stretches(&k, &part, e, None, limit, Some([2.0; 2])).unwrap();
        assert_eq!(stretches.len(), 1, "{stretches:?}");
        let [from, to] = stretches[0].span;
        assert!(0.0 < from && from < to && to < 1.0, "{stretches:?}");
        for (share, stop) in [from, to].into_iter().zip(stretches[0].stops) {
            let stop = stop.unwrap();
            assert_eq!(stop.cause, StopCause::Angle, "{share}");
            assert!(
                stop.angle <= limit && limit - stop.angle < 1e-9,
                "{share}: {}",
                stop.angle.to_degrees()
            );
            let angle = angle_at_share(&k, &part, e, share);
            assert!(
                (angle - limit).abs() < 1e-6,
                "{share}: {}",
                angle.to_degrees()
            );
        }
        within.push(Some(vec![[from, to]]));
    }
    let before = smb(&k, &part);
    let sizes = [ChamferSize::Distances([2.0; 2]); 2];
    let (mut body, _) = bead_body_within(
        &mut k,
        &mut part,
        &joints,
        &sizes,
        0.0,
        &[],
        &[],
        &within,
        SQUARE,
        OutsideCorner::default(),
    )
    .unwrap();
    assert!(smb(&k, &part) == before, "the tubes changed");
    assert_sound(&mut k, &mut body, "the beads round the saddle");
}

/// Round a branch of half the main's diameter the angle stays within 90 to 120 degrees
/// ([`the_angle_round_a_tube_on_a_tube_runs_from_90_to_120_degrees`]), never past 135, and
/// on a branch 60 long the toes at 3 or 4 mm legs stay on their faces (up the branch they
/// reach x = 23 at most, [`a_bead_round_a_short_branch_stops_where_its_toe_runs_off_it`]):
/// the stretch is the whole joint with no stop, and the bead built within it is the one built
/// without ([`a_bead_body_runs_round_a_tube_joint`]: 526.83 mm3 at 4 mm legs).
#[test]
fn a_bead_round_a_half_diameter_branch_runs_the_whole_joint_within_135_degrees() {
    use solidcore::blend::weld_bead::{bead_body_within, bead_stretches, BeadStretch};
    let mut k = kernel();
    let (mut part, joints) = tubes(&mut k, &branch_on_main(10.0, Vec3::new(1.0, 0.0, 0.0)));
    assert_eq!(joints.len(), 1);
    let limit = 135f64.to_radians();
    for leg in [3.0, 4.0] {
        let found = bead_stretches(&k, &part, joints[0], None, limit, Some([leg; 2])).unwrap();
        let whole = BeadStretch {
            span: [0.0, 1.0],
            stops: [None, None],
        };
        assert_eq!(found, vec![whole], "{leg}");
    }
    let stretches = vec![[0.0, 1.0]];
    let size = ChamferSize::Distances([4.0; 2]);
    let (mut body, _) = bead_body_within(
        &mut k,
        &mut part,
        &joints,
        &[size],
        0.0,
        &[],
        &[],
        &[Some(stretches)],
        SQUARE,
        OutsideCorner::default(),
    )
    .unwrap();
    let got = volume_to(&k, &mut body, 1e-5);
    assert!((got - 526.83).abs() <= 0.05, "{got}");
}

/// Round a branch of diameter 20 on a main of 40 whose end is 22 from the main's axis (#24180
/// W20), the joint runs `(sqrt(400 - 100 cos^2 th), 10 cos th, 10 sin th)`: x = sqrt 300 =
/// 17.32 at the sides (th = 0, 180 degrees) to 20 where the plane of the axes cuts it (th = 90,
/// 270). A toe up the branch at a 3 mm leg is the point of the branch 3 from the root in the
/// plane square to the joint: where the plane of the axes cuts it the joint runs round the
/// branch (its tangent has no x), so the toe is at x = 20 + 3 = 23, past the end cap at x = 22,
/// and at the sides it is at x = 20.32 (independently, a bisection on those two equations in
/// the angle round the branch). It passes 22 at th = 53.3907 degrees, and at the three
/// mirror places, where the faces open at `180 - acos(cos^2 th / 2)` = 100.2428 degrees (the
/// normals `(x, y, 0) / 20` and `(0, y, z) / 10` are both square to the joint), well inside
/// 135. So the bead's stretches stop four times, each where its leg runs off its face, each
/// telling that angle (to 1e-5 rad, read within 1e-6: the toe's x turns about 2.6 mm a
/// radian there and the faces' angle 0.5 radians a radian, so a toe held a few millionths of
/// a millimetre past the cap's edge by the classification's tolerance moves the angle about
/// 1e-6), read back at the stop's share as the faces' angle, and
/// the toe check flips across each: held a ten-thousandth of the interval inside, off that far
/// outside. The bead within those stretches builds sound and the part is unchanged.
#[test]
fn a_bead_round_a_short_branch_stops_where_its_toe_runs_off_it() {
    use solidcore::blend::weld_bead::{bead_body_within, bead_stretches, StopCause};
    let mut k = kernel();
    let [main, mut branch] = branch_on_main(10.0, Vec3::new(1.0, 0.0, 0.0));
    branch.len = 22.0;
    let (mut part, joints) = tubes(&mut k, &[main, branch]);
    assert_eq!(joints.len(), 1);
    let e = joints[0];
    let before = smb(&k, &part);
    let legs = [3.0; 2];
    let found = bead_stretches(&k, &part, e, None, 135f64.to_radians(), Some(legs)).unwrap();
    let want = 100.2428_f64.to_radians();
    let blend = FootBlend::of_edge(&k, &part, e, None).unwrap();
    let ivl = edge::interval(&part, e).unwrap();
    let step = 1e-4 * (ivl.max() - ivl.min());
    let mut stops = 0;
    for s in &found {
        for (end, (&share, stop)) in s.span.iter().zip(s.stops).enumerate() {
            let Some(stop) = stop else {
                assert!(share == 0.0 || share == 1.0, "{found:?}");
                continue;
            };
            stops += 1;
            assert_eq!(stop.cause, StopCause::LegOffFace, "{found:?}");
            assert!(
                (stop.angle - want).abs() < 1e-5,
                "{share}: {}",
                stop.angle.to_degrees()
            );
            let read = angle_at_share(&k, &part, e, share);
            assert!((read - stop.angle).abs() < 1e-6, "{share}: {read}");
            let t = param_at_share(&k, &part, e, share);
            let out = if end == 0 { -step } else { step };
            assert!(
                blend
                    .toes_on_faces_at(&k, &mut part, legs, t - out)
                    .unwrap(),
                "{share}"
            );
            assert!(
                !blend
                    .toes_on_faces_at(&k, &mut part, legs, t + out)
                    .unwrap(),
                "{share}"
            );
        }
    }
    assert_eq!(stops, 4, "{found:?}");
    assert!(
        smb(&k, &part) == before,
        "the toes' check changed the tubes"
    );
    let within = vec![Some(found.iter().map(|s| s.span).collect())];
    let (mut body, _) = bead_body_within(
        &mut k,
        &mut part,
        &joints,
        &[ChamferSize::Distances(legs)],
        0.0,
        &[],
        &[],
        &within,
        SQUARE,
        OutsideCorner::default(),
    )
    .unwrap();
    assert!(smb(&k, &part) == before, "the tubes changed");
    assert_sound(&mut k, &mut body, "the beads round the short branch");
}

/// A main tube and a branch as two bodies (#24180 W20, the usual weldment): `[main, branch]`,
/// the branch cut by the main so its end is the saddle on the main's side; each one's round
/// side face, `[main's, branch's]`; and the joints where the branch's side meets the main's
/// (`joints_between`), as the kernel's joints between the two (the branch's face first, part 1
/// of `[main, branch]`).
fn tubes_apart(
    k: &mut Kernel,
    [main, branch]: [Tube; 2],
) -> (
    [Brep; 2],
    [FaceId; 2],
    Vec<solidcore::blend::weld_bead::BeadJoint>,
) {
    use solidcore::blend::weld_bead::{joints_between, BeadJoint};
    use solidcore::boolean::api_brep::boolean_difference;
    use solidcore::query::api_queries::face_internal_point;
    let mut main_body = tube_body(k, main, 0.0);
    let bar = tube_body(k, branch, 0.0);
    let cut = tube_body(k, main, 0.0);
    let mut branch_body = boolean_difference(k, bar, cut).unwrap();
    // the face whose inner point lies on the tube's own round side
    let side = |k: &Kernel, b: &mut Brep, t: Tube| -> FaceId {
        let faces: Vec<FaceId> = b.face_list().to_vec();
        faces
            .into_iter()
            .find(|&f| t.off(face_internal_point(k, b, f).unwrap()) < 1e-6)
            .unwrap()
    };
    let m = side(k, &mut main_body, main);
    let b = side(k, &mut branch_body, branch);
    let joints = joints_between(k, &branch_body, b, &main_body, m)
        .unwrap()
        .into_iter()
        .map(|c| BeadJoint::Faces {
            bodies: [1, 0],
            faces: [b, m],
            joint: Box::new(c),
        })
        .collect();
    ([main_body, branch_body], [m, b], joints)
}

/// The angle (radians) between the supports of the joint `joint` between two of `parts`, read
/// with its foot blend at `share` of its length along the blend's leader from the start of its
/// interval (as a span's ends are placed on it).
fn joint_angle_at_share(
    k: &Kernel,
    parts: &[&mut Brep],
    joint: &solidcore::blend::weld_bead::BeadJoint,
    share: f64,
) -> f64 {
    use solidcore::blend::weld_bead::BeadJoint;
    let BeadJoint::Faces {
        bodies: [a, b],
        faces: [f, g],
        joint,
    } = joint
    else {
        panic!("a joint between two parts");
    };
    let blend = FootBlend::of_faces(k, &*parts[*a], *f, &*parts[*b], *g, joint).unwrap();
    let curve = Curve::from(blend.leader().clone());
    let ivl = blend.interval();
    let length = curve.length(k, ivl, 1e-12).unwrap();
    let found = curve
        .find_parameter_at_arc_length(k, ivl.min(), share * length)
        .unwrap();
    assert!(found.converged && !found.past_end, "{share}");
    blend.angle_at(k, found.end_param).unwrap()
}

/// The stretches of the joints between a main tube of diameter 40 and a branch of radius `r`
/// as two bodies ([`tubes_apart`]) at 2 mm legs, stopping past 135 degrees (#24180 W20): `n`
/// joints, each stop the angle's, telling 135 degrees on the inside within 1e-9 rad and read back
/// at the stop's share with the joint's foot blend within 1e-6 rad (the arc-length solve, as on
/// one body, [`a_bead_round_a_tube_on_a_tube_of_its_diameter_stops_where_the_angle_passes_135_degrees`]);
/// `stops` stops in all, the others at the joints' own ends. The beads built within those
/// stretches are sound, and neither tube changes.
fn branch_apart_stops_at_135_degrees(r: f64, n: usize, stops: usize) {
    use solidcore::blend::weld_bead::{beads_among_within, joint_stretches, StopCause};
    let mut k = kernel();
    let ([mut main, mut branch], _, joints) =
        tubes_apart(&mut k, branch_on_main(r, Vec3::new(1.0, 0.0, 0.0)));
    assert_eq!(joints.len(), n);
    let before = [smb(&k, &main), smb(&k, &branch)];
    let limit = 135f64.to_radians();
    let mut within = Vec::new();
    let mut seen = 0;
    {
        let refs: Vec<&mut Brep> = vec![&mut main, &mut branch];
        for j in &joints {
            let found = joint_stretches(&k, &refs, j, limit, Some([2.0; 2])).unwrap();
            assert!(!found.is_empty(), "{found:?}");
            for s in &found {
                for (&share, stop) in s.span.iter().zip(s.stops) {
                    let Some(stop) = stop else {
                        assert!(share == 0.0 || share == 1.0, "{found:?}");
                        continue;
                    };
                    seen += 1;
                    assert!(0.0 < share && share < 1.0, "{found:?}");
                    assert_eq!(stop.cause, StopCause::Angle, "{share}");
                    assert!(
                        stop.angle <= limit && limit - stop.angle < 1e-9,
                        "{share}: {}",
                        stop.angle.to_degrees()
                    );
                    let angle = joint_angle_at_share(&k, &refs, j, share);
                    assert!(
                        (angle - limit).abs() < 1e-6,
                        "{share}: {}",
                        angle.to_degrees()
                    );
                }
            }
            within.push(Some(found.iter().map(|s| s.span).collect()));
        }
    }
    assert_eq!(seen, stops, "{within:?}");
    assert!(
        [smb(&k, &main), smb(&k, &branch)] == before,
        "the stretches changed a tube"
    );
    let sizes = vec![ChamferSize::Distances([2.0; 2]); n];
    let (mut body, _) = {
        let mut refs: Vec<&mut Brep> = vec![&mut main, &mut branch];
        beads_among_within(
            &mut k,
            &mut refs,
            &joints,
            &sizes,
            0.0,
            &[],
            &within,
            SQUARE,
            OutsideCorner::default(),
        )
        .unwrap()
    };
    assert!(
        [smb(&k, &main), smb(&k, &branch)] == before,
        "the beads changed a tube"
    );
    assert_sound(&mut k, &mut body, "the beads round the saddle, two parts");
}

/// A branch of diameter 38 on a main of 40 as two bodies (#24180 W20): the faces open from 90
/// degrees where the plane of the axes cuts the joint to `180 - acos(19 / 20)` = 161.81 at the
/// sides (the normals `(sqrt(400 - 361), 19, 0) / 20` and `(0, 1, 0)`,
/// [`the_angle_round_a_tube_on_a_tube_runs_from_90_to_120_degrees`]), past 135 but never
/// tangent, so the one joint round the saddle stops four times, each where the faces pass 135
/// degrees ([`branch_apart_stops_at_135_degrees`]).
#[test]
fn a_bead_between_a_main_tube_and_a_branch_nearly_its_diameter_stops_where_the_angle_passes_135_degrees(
) {
    branch_apart_stops_at_135_degrees(19.0, 1, 4);
}

/// A branch of diameter 40 on a main of 40 as two bodies: as on one body, two half-ellipses each
/// stopping at both ends ([`branch_apart_stops_at_135_degrees`]).
#[test]
#[ignore = "#24180 W80: FootBlend::of_faces reads the inside corner at stations that include the joint's ends, and refuses a joint whose ends are tangent (the tubes touch there at 180 degrees), so joints_between finds no joint between two tubes of one diameter; one body (of_edge) takes it"]
fn a_bead_between_a_main_tube_and_a_branch_of_its_diameter_stops_where_the_angle_passes_135_degrees(
) {
    branch_apart_stops_at_135_degrees(20.0, 2, 4);
}

/// A branch of diameter 20 on a main of 40 as two bodies (#24180 W20): the angle stays within
/// 90 to 120 degrees and the toes at 4 mm legs stay on the branch 60 long, so the stretch is the
/// whole joint with no stop, as on one body
/// ([`a_bead_round_a_half_diameter_branch_runs_the_whole_joint_within_135_degrees`]). The bead
/// built within it is the one built without (`beads_among_with_notices`), to 1e-9 of its volume,
/// and that is the one body's bead, 526.83 mm3 ([`a_bead_body_runs_round_a_tube_joint`]).
#[test]
fn a_bead_between_a_main_tube_and_a_half_diameter_branch_runs_the_whole_joint() {
    use solidcore::blend::weld_bead::{
        beads_among_with_notices, beads_among_within, joint_stretches, BeadStretch,
    };
    let mut k = kernel();
    let ([mut main, mut branch], _, joints) =
        tubes_apart(&mut k, branch_on_main(10.0, Vec3::new(1.0, 0.0, 0.0)));
    assert_eq!(joints.len(), 1);
    let limit = 135f64.to_radians();
    let legs = [4.0; 2];
    let found = {
        let refs: Vec<&mut Brep> = vec![&mut main, &mut branch];
        joint_stretches(&k, &refs, &joints[0], limit, Some(legs)).unwrap()
    };
    let whole = BeadStretch {
        span: [0.0, 1.0],
        stops: [None, None],
    };
    assert_eq!(found, vec![whole]);
    let size = [ChamferSize::Distances(legs)];
    let mut refs: Vec<&mut Brep> = vec![&mut main, &mut branch];
    let within = [Some(vec![whole.span])];
    let (mut cut, _) = beads_among_within(
        &mut k,
        &mut refs,
        &joints,
        &size,
        0.0,
        &[],
        &within,
        SQUARE,
        OutsideCorner::default(),
    )
    .unwrap();
    let (mut plain, _) = beads_among_with_notices(
        &mut k,
        &mut refs,
        &joints,
        &size,
        0.0,
        &[],
        SQUARE,
        OutsideCorner::default(),
    )
    .unwrap();
    let got = volume_to(&k, &mut cut, 1e-5);
    let want = volume_to(&k, &mut plain, 1e-5);
    assert!((got - want).abs() <= 1e-9 * want, "{got} {want}");
    assert!((got - 526.83).abs() <= 0.05, "{got}");
}

/// A bead within stretches of its edge is the weld's spans cut to each: along the straight edge
/// of a square inside corner (100 long, legs 5: the triangle `5^2 / 2` along it), within
/// `[0.25, 0.75]` the bead is half the whole one, and with a span `[0, 0.5]` it runs
/// `[0.25, 0.5]`, a quarter; within `[0.1, 0.3]` and `[0.6, 0.8]` it is two pieces, 0.4 of
/// it. With no stretch it is the whole bead, as without `within`. Stretches that hold none of
/// the weld, or that overlap, are refused as invalid input.
#[test]
fn a_bead_within_a_stretch_is_its_spans_cut_to_the_stretch() {
    use solidcore::blend::weld_bead::bead_body_within;
    let whole = SETBACK * SETBACK / 2.0 * LENGTH;
    let size = ChamferSize::Distances([SETBACK; 2]);
    for (spans, within, share) in [
        (vec![], None, 1.0),
        (vec![], Some(vec![[0.25, 0.75]]), 0.5),
        (
            vec![BeadSpan::new(0.0, 0.5).unwrap()],
            Some(vec![[0.25, 0.75]]),
            0.25,
        ),
        (vec![], Some(vec![[0.1, 0.3], [0.6, 0.8]]), 0.4),
    ] {
        let mut k = kernel();
        let (mut part, at) = corner(&mut k, FRAC_PI_2);
        let edge = pick(&k, &part, at);
        let (mut body, _) = bead_body_within(
            &mut k,
            &mut part,
            &[edge],
            &[size],
            0.0,
            &[],
            &spans,
            std::slice::from_ref(&within),
            SQUARE,
            OutsideCorner::default(),
        )
        .unwrap();
        assert_sound(&mut k, &mut body, "the bead within its stretch");
        let got = volume(&k, &mut body);
        let want = share * whole;
        assert!((got - want).abs() < 1e-6 * want, "{within:?}: {got} {want}");
    }
    // a stretch that holds none of the weld leaves nothing to build: refused, not an empty
    // body; and stretches that overlap
    for within in [vec![[0.5, 0.5]], vec![[0.1, 0.5], [0.4, 0.8]]] {
        let mut k = kernel();
        let (mut part, at) = corner(&mut k, FRAC_PI_2);
        let edge = pick(&k, &part, at);
        let refused = bead_body_within(
            &mut k,
            &mut part,
            &[edge],
            &[size],
            0.0,
            &[],
            &[],
            &[Some(within)],
            SQUARE,
            OutsideCorner::default(),
        )
        .unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::InvalidInput, "{refused:?}");
    }
}

/// A rod of radius 15 standing on a plate (one body): the bead round its circular joint (the
/// leader a rational circle) is a sound body, flat and convex, and the part's file is
/// unchanged. Its section faces are fitted to the weld's fit tolerance, so their edges carry up
/// to it; the body's own tolerance covers them. Flat, its volume is the triangle swept round
/// the rod's axis: `L^2 / 2 * 2 pi (15 + L / 3)` (Pappus), to the fit.
#[test]
fn a_bead_round_a_rod_on_a_plate_is_sound() {
    let mut k = kernel();
    let plate = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 100.0, 100.0, 10.0).unwrap();
    let rod = create_cylinder(&mut k, Point3::new(50.0, 50.0, 10.0), 15.0, 40.0).unwrap();
    let mut part = boolean_union(&mut k, plate, rod).unwrap();
    let joint = pick(&k, &part, [65.0, 50.0, 10.0]);
    let before = smb(&k, &part);
    let l = 6.0;
    let size = ChamferSize::Distances([l; 2]);
    for h in [0.0, 1.0] {
        let mut body =
            weld_bead_body(&mut k, &mut part, &[joint], &[size], h, &[], &[], SQUARE).unwrap();
        assert!(smb(&k, &part) == before, "the part changed");
        assert_sound(&mut k, &mut body, "the bead round the rod");
        if h == 0.0 {
            let want = l * l / 2.0 * 2.0 * PI * (15.0 + l / 3.0);
            let got = volume_to(&k, &mut body, 1e-5);
            assert!((got - want).abs() < 1e-3 * want, "{got} {want}");
        }
    }
}

/// A bead's root edges are the joint's own curve: round the rod of radius 15 on its plate every
/// point of them lies on the circle of radius 15 about (50, 50) at z = 10 to rounding, and they
/// carry no more than the body's own tolerance. The whole ring has four (its quarters); a span
/// over half of it, tapered at its start and rounded at its end, has three (the two zones and
/// the rest between, which runs over a knot of the rational circle). A cubic through the
/// stations was up to 0.01 mm off, the weld's fit tolerance, and the edge's tolerance grew with
/// it, so the union with a bead that ends on the exact circle there failed.
#[test]
fn a_bead_s_root_edges_lie_on_the_joint_itself() {
    let half = BeadSpan::along(&[(0.1, 0.6)]).unwrap();
    for (spans, ends, count) in [
        (vec![], SQUARE, 4),
        (half, [BeadEnd::Taper, BeadEnd::Round], 3),
    ] {
        let mut k = kernel();
        let plate = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 100.0, 100.0, 10.0).unwrap();
        let rod = create_cylinder(&mut k, Point3::new(50.0, 50.0, 10.0), 15.0, 40.0).unwrap();
        let mut part = boolean_union(&mut k, plate, rod).unwrap();
        let joint = pick(&k, &part, [65.0, 50.0, 10.0]);
        let size = ChamferSize::Distances([6.0; 2]);
        let mut body =
            weld_bead_body(&mut k, &mut part, &[joint], &[size], 0.0, &[], &spans, ends).unwrap();
        assert_sound(&mut k, &mut body, &format!("{count} root edges"));
        // how far a point is from the circle
        let off = |p: Point3| det::hypot(det::hypot(p.x - 50.0, p.y - 50.0) - 15.0, p.z - 10.0);
        let mut roots = 0;
        for &e in body.edge_list() {
            let curve = edge::curve(&body, e).unwrap().unwrap();
            let over = edge::interval(&body, e).unwrap();
            let at = |f: f64| off(curve.evaluate_point(&k, over.evaluate(f)).unwrap());
            // any other edge has its middle about half a leg, 3 mm, from the circle or more
            if at(0.5) > 1.0 {
                continue;
            }
            roots += 1;
            for i in 0..=16 {
                let gap = at(f64::from(i) / 16.0);
                assert!(gap <= 1e-9, "{count}: {gap} off the circle at {i}/16");
            }
            let (own, whole) = (edge::tolerance(&body, e).unwrap(), body.tolerance());
            assert!(
                own <= whole,
                "{count}: a root edge of {own}, the body's {whole}"
            );
        }
        assert_eq!(roots, count);
    }
}

/// A stud of radius 5 and a pipe 60 x 4 (outer radius 30, bore 26) standing on a plate: the
/// bead round each foot, at throats 3 and 4 (legs `a sqrt 2`), is a sound body of 12 faces,
/// both as one body and with the plate and the round part as two bodies apart. As one body, flat,
/// its volume is the triangle swept round the axis (Pappus, to the fit). The pipe's beads took
/// 5 to 23 s each in a release build, a second for each of their new trims' distance proofs,
/// before those proofs closed at the largest gap (T349).
#[test]
fn beads_round_a_stud_and_a_pipe_on_a_plate_are_sound() {
    use solidcore::blend::weld_bead::{beads_among, BeadJoint};
    use solidcore::boolean::api_brep::boolean_difference;
    // the face of `b` the edges nearest `p` and `q` share
    let face = |k: &Kernel, b: &Brep, p: [f64; 3], q: [f64; 3]| -> FaceId {
        let a = edge::faces(b, pick(k, b, p), None).unwrap();
        let c = edge::faces(b, pick(k, b, q), None).unwrap();
        a.into_iter().find(|f| c.contains(f)).unwrap()
    };
    // a plate 100 square, its top at z = 0, and a round part of outer radius `r` standing on it
    // (hollow to `inner` when given), 30 high
    let parts = |k: &mut Kernel, r: f64, inner: Option<f64>| -> [Brep; 2] {
        let plate = create_box(k, Point3::new(-50.0, -50.0, -10.0), 100.0, 100.0, 10.0).unwrap();
        let mut round = create_cylinder(k, Point3::ZERO, r, 30.0).unwrap();
        if let Some(i) = inner {
            let bore = create_cylinder(k, Point3::new(0.0, 0.0, -1.0), i, 32.0).unwrap();
            round = boolean_difference(k, round, bore).unwrap();
        }
        [plate, round]
    };
    for (r, inner) in [(5.0, None), (30.0, Some(26.0))] {
        for throat in [3.0, 4.0] {
            let l = throat * std::f64::consts::SQRT_2;
            let size = ChamferSize::Distances([l; 2]);
            let what = format!("radius {r}, throat {throat}");
            // one body
            let mut k = kernel();
            let [plate, round] = parts(&mut k, r, inner);
            let mut part = boolean_union(&mut k, plate, round).unwrap();
            let joint = pick(&k, &part, [r, 0.0, 0.0]);
            let mut body =
                weld_bead_body(&mut k, &mut part, &[joint], &[size], 0.0, &[], &[], SQUARE)
                    .unwrap_or_else(|e| panic!("{what}, one body: {e}"));
            assert_eq!(body.face_list().len(), 12, "{what}, one body");
            assert_sound(&mut k, &mut body, &format!("{what}, one body"));
            let want = l * l / 2.0 * 2.0 * PI * (r + l / 3.0);
            let got = volume_to(&k, &mut body, 1e-5);
            assert!((got - want).abs() < 1e-3 * want, "{what}: {got} {want}");
            // two parts apart
            let mut k = kernel();
            let [mut plate, mut round] = parts(&mut k, r, inner);
            let top = face(&k, &plate, [0.0, -50.0, 0.0], [0.0, 50.0, 0.0]);
            let side = face(&k, &round, [r, 0.0, 0.0], [r, 0.0, 30.0]);
            let joints = [BeadJoint::Faces {
                bodies: [1, 0],
                faces: [side, top],
                joint: Box::new(Curve::from(
                    create_arc(Point3::ZERO, r, -180.0, 180.0).unwrap(),
                )),
            }];
            let mut body = {
                let mut refs: Vec<&mut Brep> = vec![&mut plate, &mut round];
                beads_among(&mut k, &mut refs, &joints, &[size], 0.0, &[], SQUARE)
                    .unwrap_or_else(|e| panic!("{what}, two parts: {e}"))
            };
            assert_eq!(body.face_list().len(), 12, "{what}, two parts");
            assert_sound(&mut k, &mut body, &format!("{what}, two parts"));
        }
    }
}

/// T348: the stud (radius 5, throat 3) and the pipe (60 x 4, throat 4) of
/// [`beads_round_a_stud_and_a_pipe_on_a_plate_are_sound`], two parts apart, standing at
/// (650, -550) as in a design laid out away from the origin: each bead is the same sound body of
/// 12 faces, its volume the triangle swept round the axis (Pappus, to the fit). The feet's proof
/// enclosed the joint and the supports about the origin, so its boxes widened with the distance
/// and past about 100 mm it ran out of halvings: "the blend could not be certified within its
/// tolerance in the work allowed".
#[test]
fn beads_round_a_stud_and_a_pipe_away_from_the_origin_are_sound() {
    use solidcore::blend::weld_bead::{beads_among, BeadJoint};
    use solidcore::boolean::api_brep::boolean_difference;
    let [cx, cy] = [650.0, -550.0];
    let face = |k: &Kernel, b: &Brep, p: [f64; 3], q: [f64; 3]| -> FaceId {
        let a = edge::faces(b, pick(k, b, p), None).unwrap();
        let c = edge::faces(b, pick(k, b, q), None).unwrap();
        a.into_iter().find(|f| c.contains(f)).unwrap()
    };
    for (r, inner, throat) in [(5.0, None, 3.0), (30.0, Some(26.0), 4.0)] {
        let what = format!("radius {r}, throat {throat} at ({cx}, {cy})");
        let l = throat * std::f64::consts::SQRT_2;
        let size = ChamferSize::Distances([l; 2]);
        let mut k = kernel();
        let mut plate = create_box(
            &mut k,
            Point3::new(cx - 50.0, cy - 50.0, -10.0),
            100.0,
            100.0,
            10.0,
        )
        .unwrap();
        let mut round = create_cylinder(&mut k, Point3::new(cx, cy, 0.0), r, 30.0).unwrap();
        if let Some(i) = inner {
            let bore = create_cylinder(&mut k, Point3::new(cx, cy, -1.0), i, 32.0).unwrap();
            round = boolean_difference(&mut k, round, bore).unwrap();
        }
        let top = face(&k, &plate, [cx, cy - 50.0, 0.0], [cx, cy + 50.0, 0.0]);
        let side = face(&k, &round, [cx + r, cy, 0.0], [cx + r, cy, 30.0]);
        let joints = [BeadJoint::Faces {
            bodies: [1, 0],
            faces: [side, top],
            joint: Box::new(Curve::from(
                create_arc(Point3::new(cx, cy, 0.0), r, -180.0, 180.0).unwrap(),
            )),
        }];
        let mut body = {
            let mut refs: Vec<&mut Brep> = vec![&mut plate, &mut round];
            beads_among(&mut k, &mut refs, &joints, &[size], 0.0, &[], SQUARE)
                .unwrap_or_else(|e| panic!("{what}: {e}"))
        };
        assert_eq!(body.face_list().len(), 12, "{what}");
        assert_sound(&mut k, &mut body, &what);
        let want = l * l / 2.0 * 2.0 * PI * (r + l / 3.0);
        let got = volume_to(&k, &mut body, 1e-5);
        assert!((got - want).abs() < 1e-3 * want, "{what}: {got} {want}");
    }
}

/// The bead round one rounded corner (radius 6) of a post on a plate, legs 5, the part turned 37
/// degrees about (1, 2, 3): the same sound body where it stands and moved by (1000, -1000, 500).
/// Its volume is the triangle swept a quarter turn round the corner's axis (Pappus):
/// `5^2 / 2 * pi / 2 * (6 + 5 / 3)` = 150.53. The proof that the toes stay on the faces enclosed
/// the joint's speed about the origin, over a hundred times too high there, so the margin at the
/// joint's ends shrank by as much and the corner face's two upright edges, which rise from those
/// ends, used up its pairs: the leg was refused as not proved. A whole ring has no ends, and
/// upright the edges are exactly square to the joint; neither shows it.
#[test]
fn a_bead_round_a_rounded_corner_is_the_same_far_from_the_origin() {
    let (r, l) = (6.0, 5.0);
    let line = |a: [f64; 2], b: [f64; 2]| {
        Curve::from(
            create_line_segment(Vec3::new(a[0], a[1], 0.0), Vec3::new(b[0], b[1], 0.0)).unwrap(),
        )
    };
    let (s, c) = det::sin_cos(37.0_f64.to_radians());
    let n = 14.0_f64.sqrt();
    let (x, y, z, v) = (1.0 / n, 2.0 / n, 3.0 / n, 1.0 - c);
    let want = l * l / 2.0 * FRAC_PI_2 * (r + l / 3.0);
    for to in [[0.0; 3], [1000.0, -1000.0, 500.0]] {
        let mut k = kernel();
        let sides = [
            line([0.0, 0.0], [40.0 - r, 0.0]),
            Curve::from(create_arc(Point3::new(40.0 - r, r, 0.0), r, -90.0, 0.0).unwrap()),
            line([40.0, r], [40.0, 40.0]),
            line([40.0, 40.0], [0.0, 40.0]),
            line([0.0, 40.0], [0.0, 0.0]),
        ];
        let sides: Vec<Option<&Curve>> = sides.iter().map(Some).collect();
        let post =
            create_linear_sweep(&mut k, &sides, Vec3::new(0.0, 0.0, 1.0), 30.0, true).unwrap();
        let plate =
            create_box(&mut k, Point3::new(-30.0, -30.0, -10.0), 100.0, 100.0, 10.0).unwrap();
        let mut part = boolean_union(&mut k, plate, post).unwrap();
        // the rows are the images of x, y and z, then the move
        let m = [
            [c + v * x * x, v * x * y + s * z, v * x * z - s * y, 0.0],
            [v * x * y - s * z, c + v * y * y, v * y * z + s * x, 0.0],
            [v * x * z + s * y, v * y * z - s * x, c + v * z * z, 0.0],
            [to[0], to[1], to[2], 1.0],
        ];
        transform_matrix(&mut k, &mut part, &m, true).unwrap();
        // the middle of the corner's foot, at z = 0
        let (px, py) = (
            40.0 - r + r * std::f64::consts::FRAC_1_SQRT_2,
            r - r * std::f64::consts::FRAC_1_SQRT_2,
        );
        let at = [0, 1, 2].map(|j| px * m[0][j] + py * m[1][j] + m[3][j]);
        let joint = pick(&k, &part, at);
        let size = ChamferSize::Distances([l; 2]);
        let mut body = weld_bead_body(&mut k, &mut part, &[joint], &[size], 0.0, &[], &[], SQUARE)
            .unwrap_or_else(|e| panic!("moved by {to:?}: {e}"));
        assert_sound(&mut k, &mut body, &format!("moved by {to:?}"));
        let got = volume_to(&k, &mut body, 1e-5);
        assert!(
            (got - want).abs() < 1e-3 * want,
            "moved by {to:?}: {got} {want}"
        );
    }
}

/// The build is chosen per bead: in one call a straight joint between two planes (a block's
/// foot on the plate) is the planar bead's while a curved one (the rod's foot) is the foot
/// blend's, as each is built alone. The body is both beads, flat, legs 6: the block's foot
/// faces as many as the rod's bead alone has (the planar bead's face is no foot blend's), the
/// volume the block's triangle along its 20 plus the rod's ring. The part does not change.
#[test]
fn a_planar_and_a_curved_bead_in_one_call_are_each_built_as_alone() {
    let mut k = kernel();
    let plate = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 100.0, 100.0, 10.0).unwrap();
    let rod = create_cylinder(&mut k, Point3::new(50.0, 50.0, 10.0), 15.0, 40.0).unwrap();
    let block = create_box(&mut k, Point3::new(10.0, 10.0, 10.0), 20.0, 20.0, 20.0).unwrap();
    let part = boolean_union(&mut k, plate, rod).unwrap();
    let mut part = boolean_union(&mut k, part, block).unwrap();
    let round = pick(&k, &part, [65.0, 50.0, 10.0]);
    let straight = pick(&k, &part, [20.0, 10.0, 10.0]);
    let before = smb(&k, &part);
    let l = 6.0;
    let size = ChamferSize::Distances([l; 2]);
    let alone =
        weld_bead_body(&mut k, &mut part, &[round], &[size], 0.0, &[], &[], SQUARE).unwrap();
    let mut both = weld_bead_body(
        &mut k,
        &mut part,
        &[straight, round],
        &[size; 2],
        0.0,
        &[],
        &[],
        SQUARE,
    )
    .unwrap();
    assert_eq!(
        foot_faces(&both).len(),
        foot_faces(&alone).len(),
        "the straight joint's bead is the planar bead's"
    );
    assert_sound(&mut k, &mut both, "the two beads");
    let want = l * l / 2.0 * 20.0 + l * l / 2.0 * 2.0 * PI * (15.0 + l / 3.0);
    let got = volume_to(&k, &mut both, 1e-5);
    assert!((got - want).abs() < 1e-3 * want, "{got} {want}");
    assert!(smb(&k, &part) == before, "the part changed");
}

/// On a joint that is not straight between two planes a convex bead's sagitta is bounded by
/// the overhang bound, below which the arc does not lean back over a face past its toe. Round
/// the rod on its plate with legs 4 both toes stand at 45 degrees and the bound is `(c / 2)
/// tan(22.5 degrees)`, 1.1716 (the planar bead's convex bound at these toes is 6.8284). A
/// sagitta of 3 is refused with the sagitta that fits, the lower end enclosed over the joint:
/// never above the closed form and within two ten-thousandths of it. At it the bead builds,
/// and the part's file is unchanged.
#[test]
fn a_convex_bead_round_a_rod_stops_at_its_overhang_bound() {
    let mut k = kernel();
    let plate = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 100.0, 100.0, 10.0).unwrap();
    let rod = create_cylinder(&mut k, Point3::new(50.0, 50.0, 10.0), 15.0, 40.0).unwrap();
    let mut part = boolean_union(&mut k, plate, rod).unwrap();
    let joint = pick(&k, &part, [65.0, 50.0, 10.0]);
    let before = smb(&k, &part);
    let size = ChamferSize::Distances([4.0; 2]);
    let err = weld_bead_body(&mut k, &mut part, &[joint], &[size], 3.0, &[], &[], SQUARE)
        .err()
        .unwrap();
    assert_eq!(err.kind(), ErrorKind::FilletTooLarge, "{err}");
    let fit = err.fit().unwrap();
    assert_eq!(fit.measure, FitMeasure::Sagitta, "{err}");
    let want = 4.0 * 2f64.sqrt() / 2.0 * det::tan(PI / 8.0);
    assert!(
        fit.size <= want && fit.size >= want * (1.0 - 2e-4),
        "{} against {want}",
        fit.size
    );
    println!(
        "the rod's convex fit at legs 4: {} (closed form {want})",
        fit.size
    );
    let mut body = weld_bead_body(
        &mut k,
        &mut part,
        &[joint],
        &[size],
        fit.size,
        &[],
        &[],
        SQUARE,
    )
    .unwrap();
    assert_sound(&mut k, &mut body, "the bead at its overhang bound");
    assert!(smb(&k, &part) == before, "the part changed");
}

/// A leg past the end of a curved face has no toe on it, and is refused with the leg that
/// fits: round the rod on its plate (the rod 40 high, the plate reaching 35 beyond it) a leg
/// of 45 along either face is refused as `NoToeAtLeg`, naming that face and its leg: the
/// rod's height on the rod's cylinder, the plate's reach on the plate, each from below and
/// within the leg search's stop ([`leg_stop`] of 45). At the leg named along the rod the bead
/// builds, and the part's file is unchanged.
#[test]
fn a_leg_past_the_end_of_a_rod_is_refused_with_the_leg_that_fits() {
    use solidcore::blend::fillet_executive::NoRoomReason;
    let mut k = kernel();
    let plate = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 100.0, 100.0, 10.0).unwrap();
    let rod = create_cylinder(&mut k, Point3::new(50.0, 50.0, 10.0), 15.0, 40.0).unwrap();
    let mut part = boolean_union(&mut k, plate, rod).unwrap();
    let joint = pick(&k, &part, [65.0, 50.0, 10.0]);
    let before = smb(&k, &part);
    let mut fits = Vec::new();
    for face in edge::faces(&part, joint, None).unwrap() {
        let size = ChamferSize::Distances([45.0, 4.0]);
        let along = [Some(pair_first(&part, joint, face))];
        let err = weld_bead_body(
            &mut k,
            &mut part,
            &[joint],
            &[size],
            0.0,
            &along,
            &[],
            SQUARE,
        )
        .err()
        .unwrap();
        assert_eq!(err.kind(), ErrorKind::FilletTooLarge, "{err}");
        assert!(
            matches!(
                err.blend_failure(),
                Some(BlendFailure::NoRoom(NoRoomReason::NoToeAtLeg))
            ),
            "{err:?}"
        );
        let named = err
            .site()
            .and_then(|s| s.face)
            .map(solidcore::error::TargetFace::id);
        assert_eq!(named, Some(face), "{err:?}");
        let fit = err.fit().unwrap();
        assert_eq!(fit.measure, FitMeasure::Leg, "{err:?}");
        println!("a leg of 45 along {face:?}: {} fits", fit.size);
        fits.push((fit.size, face));
    }
    fits.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(fits.len(), 2, "the joint has two faces: {fits:?}");
    let (Some(&(on_plate, _)), Some(&(on_rod, rod_face))) = (fits.first(), fits.last()) else {
        panic!("the joint has two faces: {fits:?}");
    };
    assert!(
        on_plate > 35.0 - leg_stop(45.0) && on_plate <= 35.0 + 1e-6,
        "{on_plate}"
    );
    assert!(
        on_rod > 40.0 - leg_stop(45.0) && on_rod <= 40.0 + 1e-6,
        "{on_rod}"
    );
    let size = ChamferSize::Distances([on_rod, 4.0]);
    let along = [Some(pair_first(&part, joint, rod_face))];
    if let Err(refused) = weld_bead_body(
        &mut k,
        &mut part,
        &[joint],
        &[size],
        0.0,
        &along,
        &[],
        SQUARE,
    ) {
        panic!("refused at the leg named, {on_rod}: {refused:?}");
    }
    assert!(smb(&k, &part) == before, "the part changed");
}

/// Two branches on a main tube that also run into each other: their joint lines meet three at
/// a time where the three tubes meet, each pair of beads sharing one tube (a corner of three
/// beads on curved walls, not a crossing), so they are refused there, and the tubes' file is
/// unchanged.
#[test]
fn beads_on_crossing_joint_lines_are_refused_and_leave_the_tubes() {
    let mut k = kernel();
    let [main, x] = branch_on_main(15.0, Vec3::new(1.0, 0.0, 0.0));
    let [_, y] = branch_on_main(15.0, Vec3::new(0.0, 1.0, 0.0));
    let (mut part, joints) = tubes(&mut k, &[main, x, y]);
    assert!(joints.len() > 2);
    let before = smb(&k, &part);
    let sizes = vec![ChamferSize::Distances([4.0; 2]); joints.len()];
    let err = weld_bead_body(&mut k, &mut part, &joints, &sizes, 0.0, &[], &[], SQUARE)
        .err()
        .unwrap();
    assert!(err.site().is_some_and(|s| s.vertex.is_some()), "{err:?}");
    assert!(smb(&k, &part) == before, "the tubes changed");
}

/// One flat bar lapped across another (one body): the four beads round the lap, two above
/// the joint (the top bar's sides on the lower bar's face) and two below (the lower bar's
/// sides on the top bar's face), meet two at each corner of the lap sharing no face. They
/// cross there (T27, decided 17 Nov): each runs through whole and they are joined as they
/// are, so the weld is the four prisms, `4 L^2 / 2 * 20` (they touch only at the corners),
/// and the bars' file is unchanged.
#[test]
fn beads_round_lapped_bars_cross_at_the_corners_and_run_through() {
    let mut k = kernel();
    let low = create_box(&mut k, Point3::new(-50.0, -10.0, 0.0), 100.0, 20.0, 10.0).unwrap();
    let top = create_box(&mut k, Point3::new(-10.0, -50.0, 10.0), 20.0, 100.0, 10.0).unwrap();
    let mut bars = boolean_union(&mut k, low, top).unwrap();
    let edges: Vec<EdgeId> = [
        [10.0, 0.0, 10.0],
        [-10.0, 0.0, 10.0],
        [0.0, 10.0, 10.0],
        [0.0, -10.0, 10.0],
    ]
    .iter()
    .map(|&p| pick(&k, &bars, p))
    .collect();
    let before = smb(&k, &bars);
    let leg = 4.0;
    let sizes = vec![ChamferSize::Distances([leg; 2]); edges.len()];
    let mut body =
        weld_bead_body(&mut k, &mut bars, &edges, &sizes, 0.0, &[], &[], SQUARE).unwrap();
    assert!(smb(&k, &bars) == before, "the bars changed");
    assert_eq!(body.face_list().len(), 20, "four beads of five faces");
    let want = 4.0 * leg * leg / 2.0 * 20.0;
    let got = volume(&k, &mut body);
    assert!((got - want).abs() <= 1e-6 * want, "{got} against {want}");
}

/// Round the same T-joint a convex and a concave bead are sound bodies of 12 faces, the
/// convex one larger and the concave one smaller than the chord's, and the tubes' file is
/// unchanged. Each of the 4 bead faces' sections is the arc: along the joint, also between the
/// net's stations, its middle stands the sagitta off the middle of the chord between its toes.
#[test]
fn a_convex_and_a_concave_bead_run_round_a_tube_joint() {
    let size = ChamferSize::Distances([4.0; 2]);
    let build = |k: &mut Kernel, h: f64| {
        let (mut part, joints) = tubes(k, &branch_on_main(10.0, Vec3::new(1.0, 0.0, 0.0)));
        let before = smb(k, &part);
        let body = weld_bead_body(k, &mut part, &joints, &[size], h, &[], &[], SQUARE).unwrap();
        assert!(smb(k, &part) == before, "h {h}: the tubes changed");
        body
    };
    let mut k = kernel();
    let mut flat = build(&mut k, 0.0);
    let chord = volume_to(&k, &mut flat, 1e-5);
    for h in [1.0_f64, -0.2] {
        let mut body = build(&mut k, h);
        assert_eq!(body.face_list().len(), 12, "h {h}");
        assert_sound(&mut k, &mut body, "the bead round the joint");
        let got = volume_to(&k, &mut body, 1e-5);
        assert!(
            (got - chord) * h > 0.0,
            "h {h}: {got} against the chord's {chord}"
        );
        // the bead face: the one on neither tube
        let on_tube = |p: Point3| {
            branch_on_main(10.0, Vec3::new(1.0, 0.0, 0.0))
                .iter()
                .any(|t| t.off(p) < 1e-3)
        };
        let mut checked = 0;
        for &f in body.face_list() {
            let surface = solidcore::topology::face::p2::surface(&body, f)
                .unwrap()
                .unwrap();
            let dom = solidcore::topology::face::p2::uv_domain(&body, f).unwrap();
            let raw = |x: f64, y: f64| {
                let uv = solidcore::math::Point2::new(
                    dom.min().x + x * (dom.max().x - dom.min().x),
                    dom.min().y + y * (dom.max().y - dom.min().y),
                );
                surface.evaluate_point(&k, uv).unwrap()
            };
            if on_tube(raw(0.37, 0.5)) {
                continue;
            }
            // across the bead: the parameter whose ends lie on the tubes (orienting the solid
            // may have swapped the face's parameters)
            let swapped = !(on_tube(raw(0.37, 0.0)) && on_tube(raw(0.37, 1.0)));
            let at = |u: f64, v: f64| if swapped { raw(v, u) } else { raw(u, v) };
            for i in 0..40 {
                let u = (f64::from(i) + 0.37) / 40.0;
                let (a, m, b) = (at(u, 0.0), at(u, 0.5), at(u, 1.0));
                let rise = m.distance(a + (b - a) * 0.5);
                let tol = solidcore::blend::foot_blend::WELD_FIT_TOLERANCE;
                assert!((rise - h.abs()).abs() <= tol, "h {h} u {u}: rise {rise}");
            }
            checked += 1;
        }
        assert_eq!(checked, 4, "h {h}: four bead faces");
    }
}

/// A face of two halves round the tube T-joint: at three stations the section is two pieces
/// meeting on the chord's middle, the first rising 0.4 off its half-chord away from the root
/// (convex) and the second dipping 0.3 towards it (concave), each to rounding; the section
/// face holds that section (its feet, the chord's middle and each half's middle) within the
/// fit tolerance along the joint, between its stations; the body is sound (a face per half,
/// the ridge an edge between them), more than the chord's (the convex half adds more than the
/// concave one takes), and the tubes' file is unchanged. (The convex half is 0.4, not 0.8: with
/// 4 mm legs round this joint a convex half's overhang bound, `(l / 2) tan((90 - beta) / 2)` at
/// toes near 45 degrees, is about 0.586, so 0.8 is refused.)
#[test]
fn a_two_half_bead_runs_round_a_tube_joint() {
    use solidcore::blend::foot_blend::WELD_FIT_TOLERANCE;
    let tol = WELD_FIT_TOLERANCE;
    let (face, legs) = (BeadFace::Halves([0.4, -0.3]), [4.0; 2]);
    let mut k = kernel();
    let (part, joints) = tubes(&mut k, &branch_on_main(10.0, Vec3::new(1.0, 0.0, 0.0)));
    let before = smb(&k, &part);
    let blend = FootBlend::of_edge(&k, &part, joints[0], None).unwrap();
    let (lo, hi) = (blend.interval().min(), blend.interval().max());
    for f in [0.13, 0.5, 0.87] {
        let t = lo + f * (hi - lo);
        let s = blend.station(&k, t, legs, None).unwrap();
        let section = blend.end_section(&k, t, legs, face).unwrap();
        let p = |v: f64| section.evaluate_point(v).unwrap();
        let m = s.feet[0] + (s.feet[1] - s.feet[0]) * 0.5;
        assert!(p(0.5).distance(m) <= 1e-9, "f {f}: {}", p(0.5).distance(m));
        for (v, (a, b), h) in [(0.25, (s.feet[0], m), 0.4), (0.75, (m, s.feet[1]), -0.3)] {
            let rise = p(v) - (a + (b - a) * 0.5);
            assert!(
                (rise.length() - f64::abs(h)).abs() <= 1e-9,
                "f {f} v {v}: {}",
                rise.length()
            );
            assert!(
                rise.dot(m - s.root) * h > 0.0,
                "f {f} v {v}: the wrong side"
            );
        }
    }
    let net = blend.section_face(&k, legs, face, tol).unwrap();
    // the net holds each station's row (exact at its stations, certified or sampled between
    // them), and every knot of the leader inside the joint is a station, as are its ends: at the
    // ends and at an inner knot the net's middle column lies on the chord, at its middle
    let (leader_knots, _) = blend.leader().knots(None).unwrap();
    let inner: Vec<f64> = leader_knots
        .into_iter()
        .filter(|&x| x > lo + 1e-9 * (hi - lo) && x < hi - 1e-9 * (hi - lo))
        .collect();
    assert!(!inner.is_empty(), "the tube joint's leader has inner knots");
    let knots = [lo, inner[inner.len() / 2], hi];
    for t in knots {
        let p = |v: f64| {
            net.evaluate_point(&k, solidcore::math::Point2::new(t, v))
                .unwrap()
        };
        let chord_middle = p(0.0) + (p(1.0) - p(0.0)) * 0.5;
        assert!(
            p(0.5).distance(chord_middle) <= 1e-9,
            "t {t}: {}",
            p(0.5).distance(chord_middle)
        );
    }
    for i in 0..61 {
        let t = lo + (hi - lo) * (f64::from(i) + 0.37) / 61.0;
        let section = blend.end_section(&k, t, legs, face).unwrap();
        let p = |v: f64| {
            net.evaluate_point(&k, solidcore::math::Point2::new(t, v))
                .unwrap()
        };
        for v in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let want = section.evaluate_point(v).unwrap();
            assert!(
                p(v).distance(want) <= tol,
                "t {t} v {v}: {}",
                p(v).distance(want)
            );
        }
    }
    let mut flat = blend.body(&mut k, legs, 0.0, tol).unwrap();
    let mut body = blend.body(&mut k, legs, face, tol).unwrap();
    assert_sound(&mut k, &mut body, "the two-half bead round the joint");
    // a face per half: the ring's four section faces are eight, every other face as the chord's
    assert_eq!(foot_faces(&body).len(), 8);
    assert_eq!(body.face_list().len(), flat.face_list().len() + 4);
    let (chord, got) = (
        volume_to(&k, &mut flat, 1e-5),
        volume_to(&k, &mut body, 1e-5),
    );
    assert!(got > chord, "{got} against the chord's {chord}");
    assert!(smb(&k, &part) == before, "the tubes changed");
}

/// A concave bead whose arc would cut into a tube somewhere along the joint is refused, and
/// the tubes' file is unchanged.
#[test]
fn a_concave_bead_that_cuts_into_a_tube_is_refused() {
    let mut k = kernel();
    let (mut part, joints) = tubes(&mut k, &branch_on_main(10.0, Vec3::new(1.0, 0.0, 0.0)));
    let before = smb(&k, &part);
    let size = ChamferSize::Distances([4.0; 2]);
    let r = weld_bead_body(&mut k, &mut part, &joints, &[size], -1.3, &[], &[], SQUARE);
    assert!(r.is_err());
    assert!(smb(&k, &part) == before, "the tubes changed");
}

// ---- the foot blend: feet at the legs' distances (jyviko's definition) ----
//
// At each station of the joint edge each foot lies on its face, in the plane square to the
// edge through the root, at its leg's distance from the root: what a leg gauge measures.

/// Between planes at 60, 90 and 120 degrees, equal and unequal legs: at each station each
/// foot is at its leg from the root, square to the edge, and the two legs open at the planes'
/// angle (each foot on its own face's side). The corner's file is unchanged.
#[test]
fn a_foot_blend_puts_each_foot_at_its_leg_between_planes() {
    for adeg in [60.0_f64, 90.0, 120.0] {
        for legs in [[5.0, 5.0], [4.0, 8.0]] {
            let alpha = adeg.to_radians();
            let mut k = kernel();
            let (b, at) = corner(&mut k, alpha);
            let edge = pick(&k, &b, at);
            let before = smb(&k, &b);
            let blend = FootBlend::of_edge(&k, &b, edge, None).unwrap();
            let (lo, hi) = (blend.interval().min(), blend.interval().max());
            for f in [0.0, 0.3, 1.0] {
                let s = blend.station(&k, lo + f * (hi - lo), legs, None).unwrap();
                let w = [s.feet[0] - s.root, s.feet[1] - s.root];
                for (i, w) in w.iter().enumerate() {
                    assert!(
                        (w.length() - legs[i]).abs() <= 1e-9,
                        "{adeg} {legs:?}: leg {i} {}",
                        w.length()
                    );
                    assert!(
                        w.dot(s.tangent).abs() <= 1e-9,
                        "{adeg}: not square to the edge"
                    );
                }
                let opening = det::atan2(w[0].cross(w[1]).length(), w[0].dot(w[1]));
                assert!(
                    (opening - alpha).abs() <= 1e-9,
                    "{adeg}: legs open at {}",
                    opening.to_degrees()
                );
            }
            assert!(smb(&k, &b) == before, "{adeg}: the corner changed");
        }
    }
}

/// Round a branch tube on a main tube (T, diameter 20 on 40) the legs hold at every station:
/// each foot at 4 mm from the root to rounding, square to the joint, on its own tube (the two
/// feet on different tubes). A chamfer's constant offsets give legs from 3.1 to 6.9 mm here.
#[test]
fn a_foot_blend_keeps_its_legs_round_a_tube_joint() {
    let joint = branch_on_main(10.0, Vec3::new(1.0, 0.0, 0.0));
    let mut k = kernel();
    let (part, joints) = tubes(&mut k, &joint);
    let before = smb(&k, &part);
    let blend = FootBlend::of_edge(&k, &part, joints[0], None).unwrap();
    let (lo, hi) = (blend.interval().min(), blend.interval().max());
    let mut worst = 0.0_f64;
    for i in 0..200 {
        let t = lo + (hi - lo) * (f64::from(i) + 0.5) / 200.0;
        let s = blend.station(&k, t, [4.0, 4.0], None).unwrap();
        let mut on = Vec::new();
        for foot in s.feet {
            let w = foot - s.root;
            worst = worst.max((w.length() - 4.0).abs());
            assert!(
                w.dot(s.tangent).abs() <= 1e-9,
                "t {t}: not square to the joint"
            );
            let tube = joint.iter().position(|tb| tb.off(foot) <= 1e-9);
            assert!(tube.is_some(), "t {t}: a foot off both tubes");
            on.push(tube);
        }
        assert_ne!(on[0], on[1], "t {t}: both feet on one tube");
    }
    assert!(worst <= 1e-9, "a leg off by {worst}");
    assert!(smb(&k, &part) == before, "the tubes changed");
}

/// Round the tee at legs of 20 every station is found from the root's direction into the face
/// alone (a foot's first start), and walking the joint up as a build walks it, each station
/// from the one before, finds the same feet. Each foot is at its leg from the root, square to
/// the joint, on its own tube. Before the foot's Newton wrapped a step past a tube's seam
/// (#24180 W80), 14 of these 400 stations missed from the root's direction, where a foot lay
/// past the seam, and were found only from their neighbour's foot.
#[test]
fn every_station_round_the_tee_is_found_from_the_root_s_direction() {
    let joint = branch_on_main(10.0, Vec3::new(1.0, 0.0, 0.0));
    let mut k = kernel();
    let (part, joints) = tubes(&mut k, &joint);
    let blend = FootBlend::of_edge(&k, &part, joints[0], None).unwrap();
    let (lo, hi) = (blend.interval().min(), blend.interval().max());
    let legs = [20.0, 20.0];
    let mut near = None;
    for i in 0..400 {
        let t = lo + (hi - lo) * f64::from(i) / 400.0;
        let alone = blend
            .station(&k, t, legs, None)
            .unwrap_or_else(|e| panic!("t {t}: {e}"));
        let walked = blend.station(&k, t, legs, near.as_ref()).unwrap();
        let mut on = Vec::new();
        for (foot, other) in alone.feet.into_iter().zip(walked.feet) {
            assert!(foot.distance(other) <= 1e-9, "t {t}: {foot:?} {other:?}");
            let w = foot - alone.root;
            assert!(
                (w.length() - 20.0).abs() <= 1e-6,
                "t {t}: a leg of {}",
                w.length()
            );
            assert!(
                w.dot(alone.tangent).abs() <= 1e-6,
                "t {t}: not square to the joint"
            );
            let tube = joint.iter().position(|tb| tb.off(foot) <= 1e-6);
            assert!(tube.is_some(), "t {t}: a foot off both tubes");
            on.push(tube);
        }
        assert_ne!(on[0], on[1], "t {t}: both feet on one tube");
        near = Some(walked);
    }
}

/// The foot blend's section face between planes (equal and unequal legs, chord, convex and
/// concave): along the edge its sides are the feet and its middle stands the sagitta off the
/// chord's middle, to the weld's fit tolerance (0.01 mm); between planes at 90 degrees with 5 mm legs a
/// concave bead past 1.4645 mm is refused.
#[test]
fn a_foot_blend_section_face_runs_from_foot_to_foot_between_planes() {
    use solidcore::blend::foot_blend::WELD_FIT_TOLERANCE;
    let tol = WELD_FIT_TOLERANCE;
    for (legs, h) in [
        ([5.0, 5.0], 0.0),
        ([5.0, 5.0], 1.0),
        ([4.0, 8.0], 1.5),
        ([5.0, 5.0], -1.0),
    ] {
        let mut k = kernel();
        let (b, at) = corner(&mut k, FRAC_PI_2);
        let edge = pick(&k, &b, at);
        let blend = FootBlend::of_edge(&k, &b, edge, None).unwrap();
        let face = blend.section_face(&k, legs, h, tol).unwrap();
        let (lo, hi) = (blend.interval().min(), blend.interval().max());
        for i in 0..23 {
            let t = lo + (hi - lo) * (f64::from(i) + 0.37) / 23.0;
            let s = blend.station(&k, t, legs, None).unwrap();
            let p = |v: f64| {
                face.evaluate_point(&k, solidcore::math::Point2::new(t, v))
                    .unwrap()
            };
            assert!(
                p(0.0).distance(s.feet[0]) <= tol && p(1.0).distance(s.feet[1]) <= tol,
                "{legs:?} {h}: feet"
            );
            let rise = p(0.5).distance(s.feet[0] + (s.feet[1] - s.feet[0]) * 0.5);
            assert!((rise - h.abs()).abs() <= tol, "{legs:?} {h}: rise {rise}");
        }
    }
    let mut k = kernel();
    let (b, at) = corner(&mut k, FRAC_PI_2);
    let edge = pick(&k, &b, at);
    let blend = FootBlend::of_edge(&k, &b, edge, None).unwrap();
    assert!(blend.section_face(&k, [5.0, 5.0], -1.46, tol).is_ok());
    assert!(blend.section_face(&k, [5.0, 5.0], -1.47, tol).is_err());
}

/// Round the tube T-joint the foot blend's section face holds its legs: along the joint its
/// sides are the feet at 4 mm from the root and its middle stands the sagitta off the chord,
/// convex and concave, to the weld's fit tolerance (0.01 mm).
#[test]
fn a_foot_blend_section_face_runs_round_a_tube_joint() {
    use solidcore::blend::foot_blend::WELD_FIT_TOLERANCE;
    let tol = WELD_FIT_TOLERANCE;
    let mut k = kernel();
    let (part, joints) = tubes(&mut k, &branch_on_main(10.0, Vec3::new(1.0, 0.0, 0.0)));
    let before = smb(&k, &part);
    let blend = FootBlend::of_edge(&k, &part, joints[0], None).unwrap();
    for h in [0.0, 1.0, -0.2] {
        let face = blend.section_face(&k, [4.0, 4.0], h, tol).unwrap();
        let (lo, hi) = (blend.interval().min(), blend.interval().max());
        for i in 0..61 {
            let t = lo + (hi - lo) * (f64::from(i) + 0.37) / 61.0;
            let s = blend.station(&k, t, [4.0, 4.0], None).unwrap();
            let p = |v: f64| {
                face.evaluate_point(&k, solidcore::math::Point2::new(t, v))
                    .unwrap()
            };
            for (v, foot) in [(0.0, s.feet[0]), (1.0, s.feet[1])] {
                assert!(
                    p(v).distance(foot) <= tol,
                    "h {h} t {t}: foot off by {}",
                    p(v).distance(foot)
                );
                assert!(
                    ((p(v) - s.root).length() - 4.0).abs() <= tol,
                    "h {h} t {t}: leg"
                );
            }
            let rise = p(0.5).distance(s.feet[0] + (s.feet[1] - s.feet[0]) * 0.5);
            assert!((rise - h.abs()).abs() <= tol, "h {h} t {t}: rise {rise}");
        }
    }
    assert!(smb(&k, &part) == before, "the tubes changed");
}

/// The foot blend's bead body between planes: the bead's section along the edge (chord,
/// convex, concave; equal and unequal legs; 60, 90 and 120 degrees), a sound solid of 5 faces
/// that saves, and the corner's file unchanged.
#[test]
fn a_foot_blend_body_is_its_section_along_the_edge() {
    use solidcore::blend::foot_blend::WELD_FIT_TOLERANCE;
    for (adeg, legs, h) in [
        (90.0_f64, [5.0, 5.0], 0.0),
        (90.0, [5.0, 5.0], 1.0),
        (90.0, [5.0, 5.0], -1.0),
        (90.0, [4.0, 8.0], 0.0),
        (60.0, [5.0, 5.0], 1.0),
        (120.0, [5.0, 5.0], -1.0),
    ] {
        let alpha = adeg.to_radians();
        let mut k = kernel();
        let (b, at) = corner(&mut k, alpha);
        let edge = pick(&k, &b, at);
        let before = smb(&k, &b);
        let blend = FootBlend::of_edge(&k, &b, edge, None).unwrap();
        let mut body = blend.body(&mut k, legs, h, WELD_FIT_TOLERANCE).unwrap();
        assert!(
            smb(&k, &b) == before,
            "{adeg} {legs:?} {h}: the corner changed"
        );
        // the chord's triangle, plus or minus the circular segment over the chord
        let triangle = 0.5 * legs[0] * legs[1] * det::sin(alpha);
        let chord = (legs[0] * legs[0] + legs[1] * legs[1]
            - 2.0 * legs[0] * legs[1] * det::cos(alpha))
        .sqrt();
        let segment = if h == 0.0 {
            0.0
        } else {
            let r = (chord * chord / 4.0 + h * h) / (2.0 * h.abs());
            let half = det::asin(chord / (2.0 * r));
            r * r * (half - det::sin(half) * det::cos(half))
        };
        let want = (triangle + h.signum() * segment) * LENGTH;
        let got = volume(&k, &mut body);
        assert!(
            ((got - want) / want).abs() <= 1e-6,
            "{adeg} {legs:?} {h}: {got} against {want}"
        );
        assert_eq!(body.face_list().len(), 5, "{adeg} {legs:?} {h}");
        assert_sound(&mut k, &mut body, "the foot blend's bead");
        assert!(!smb(&k, &body).is_empty());
    }
}

/// Round the tube T-joint the foot blend's bead body (chord, convex, concave) is a sound
/// solid with its legs at 4 mm, the convex one larger and the concave one smaller than the
/// chord's, and the tubes' file is unchanged.
#[test]
fn a_foot_blend_body_runs_round_a_tube_joint() {
    use solidcore::blend::foot_blend::WELD_FIT_TOLERANCE;
    let mut k = kernel();
    let (part, joints) = tubes(&mut k, &branch_on_main(10.0, Vec3::new(1.0, 0.0, 0.0)));
    let before = smb(&k, &part);
    let blend = FootBlend::of_edge(&k, &part, joints[0], None).unwrap();
    let mut volumes = Vec::new();
    for h in [0.0, 1.0, -0.2] {
        let mut body = blend
            .body(&mut k, [4.0, 4.0], h, WELD_FIT_TOLERANCE)
            .unwrap();
        assert_sound(&mut k, &mut body, "the bead round the joint");
        volumes.push(volume_to(&k, &mut body, 1e-5));
    }
    assert!(smb(&k, &part) == before, "the tubes changed");
    assert!(
        volumes[1] > volumes[0] && volumes[2] < volumes[0],
        "{volumes:?}"
    );
    // the chord's body, against slices of its true section (root, along each tube to its
    // foot, the chord) times the step of their centroid along the joint: 526.83 mm3
    assert!((volumes[0] - 526.83).abs() <= 0.05, "{volumes:?}");
}

// ---- the foot blend's definition and record (#15129, the stacked record PR) ----

/// The section faces of `body` that keep a foot blend's definition, with their surfaces.
fn foot_faces(body: &Brep) -> Vec<(FaceId, solidcore::surface::surface::Surface)> {
    body.face_list()
        .iter()
        .filter_map(|&f| {
            let s = body.face(f).ok()?.surface.clone()?;
            matches!(s.procedural_blend(), Some(BlendRef::FootBlend { .. })).then_some((f, s))
        })
        .collect()
}

/// Each section face of a weld bead keeps the foot blend's definition: its legs, sagitta,
/// spans and ends as asked, its bound the fit tolerance, and it re-checks against its net.
/// Between planes (chord, convex, concave) and round the T-joint (four faces). Written as its
/// record, read back and rebuilt, it is the same face; the rebuild reads no part (the part is
/// dropped first).
#[test]
fn a_bead_face_keeps_the_foot_blend_and_rebuilds_from_its_record() {
    use solidcore::blend::foot_blend::WELD_FIT_TOLERANCE;
    use solidcore::surface::procedural_blend::convert::{foot_blend_rebuild, foot_blend_to_record};
    use solidcore::surface::procedural_blend::record::FootBlendRecord;
    let mut cases: Vec<(String, Brep, usize, f64, [f64; 2])> = Vec::new();
    for h in [0.0, 1.0, -1.0] {
        let mut k = kernel();
        let (mut b, at) = corner(&mut k, FRAC_PI_2);
        let edge = pick(&k, &b, at);
        let size = ChamferSize::Distances([4.0, 6.0]);
        // a span named (the whole edge) is the foot blend's: with none, a square bead straight
        // between two planes is the planar bead
        let body = weld_bead_body(&mut k, &mut b, &[edge], &[size], h, &[], WHOLE, SQUARE).unwrap();
        drop(b);
        cases.push((format!("plates h {h}"), body, 1, h, [4.0, 6.0]));
    }
    {
        let mut k = kernel();
        let (mut part, joints) = tubes(&mut k, &branch_on_main(10.0, Vec3::new(1.0, 0.0, 0.0)));
        let size = ChamferSize::Distances([4.0; 2]);
        let body =
            weld_bead_body(&mut k, &mut part, &joints, &[size], 1.0, &[], &[], SQUARE).unwrap();
        drop(part);
        cases.push(("tubes h 1".into(), body, 4, 1.0, [4.0; 2]));
    }
    let k = kernel();
    for (what, body, faces, h, legs) in cases {
        let found = foot_faces(&body);
        assert_eq!(found.len(), faces, "{what}");
        for (_, s) in found {
            let blend = s.procedural_blend().unwrap();
            assert_eq!(blend.order(), 0, "{what}");
            assert_eq!(blend.bound(), WELD_FIT_TOLERANCE, "{what}");
            // (the face names no support: a foot blend's stay where the bead was made)
            assert!(blend.support(0).is_none() && blend.support(1).is_none());
            let def = blend.foot_blend().unwrap();
            assert!(def.support(0).is_some() && def.support(1).is_some());
            assert_eq!(def.legs(), legs, "{what}");
            assert_eq!(def.sagitta(), h, "{what}");
            assert_eq!(def.spans().len(), 1, "{what}");
            assert_eq!(def.ends(), SQUARE, "{what}");
            assert_eq!(blend.recertify(&k).unwrap(), WELD_FIT_TOLERANCE, "{what}");
            let rec = foot_blend_to_record(&k, &s).unwrap();
            let json = serde_json::to_string(&rec).unwrap();
            let back: FootBlendRecord = serde_json::from_str(&json).unwrap();
            assert_eq!(back, rec, "{what}");
            let rebuilt = foot_blend_rebuild(&k, &back).unwrap();
            let again = rebuilt.procedural_blend().unwrap().foot_blend().unwrap();
            assert_eq!(again.legs(), legs, "{what}");
            assert_eq!(again.sagitta(), h, "{what}");
        }
    }
}

/// A bead of two halves is a face per half, meeting on an edge along the chord's middle (the
/// ridge): between planes it has exactly one face more than the same bead as one arc, and an
/// edge of the body lies between its two section faces. Each face keeps the two halves and
/// which half it is in its definition and record: the record holds the first half as its
/// `sagitta`, the second as `second_half` and the face's half as `half`, reads back equal, and
/// rebuilds the same half; a single arc's record has neither key (its JSON is as it was). A
/// face whose own half's sagitta changed is not the net's, nor is the other half (a face's net
/// is its own half's only); a second half that is not finite, a half without a second half
/// (and the other way round) and a half past 1 are refused.
#[test]
fn a_two_half_bead_rebuilds_from_its_record() {
    use solidcore::blend::foot_blend::WELD_FIT_TOLERANCE;
    use solidcore::surface::procedural_blend::convert::{foot_blend_rebuild, foot_blend_to_record};
    use solidcore::surface::procedural_blend::record::FootBlendRecord;
    let face = BeadFace::Halves([0.5, -0.4]);
    let mut k = kernel();
    let (b, at) = corner(&mut k, FRAC_PI_2);
    let edge = pick(&k, &b, at);
    let blend = FootBlend::of_edge(&k, &b, edge, None).unwrap();
    let legs = [4.0, 6.0];
    let mut halves = blend.body(&mut k, legs, face, WELD_FIT_TOLERANCE).unwrap();
    let arc = blend.body(&mut k, legs, 1.0, WELD_FIT_TOLERANCE).unwrap();
    // the halves' net is certified (each half's rows enclosed as series), within the tolerance
    let bound = blend
        .section_bound(&k, legs, face, WELD_FIT_TOLERANCE)
        .unwrap();
    assert!(bound.is_some_and(|b| b <= WELD_FIT_TOLERANCE), "{bound:?}");
    drop(b);
    assert_sound(&mut k, &mut halves, "the two-half bead between planes");
    assert_eq!(halves.face_list().len(), arc.face_list().len() + 1);
    let section: Vec<FaceId> = foot_faces(&halves).into_iter().map(|(f, _)| f).collect();
    let ridge = halves.edge_list().iter().any(|&e| {
        let faces = edge::faces(&halves, e, None).unwrap();
        faces.len() == 2 && faces.iter().all(|f| section.contains(f))
    });
    assert!(ridge, "no edge between the two halves' faces");
    for (body, want, halves_of) in [(halves, face, 2), (arc, BeadFace::Arc(1.0), 1)] {
        let found = foot_faces(&body);
        assert_eq!(found.len(), halves_of, "{want:?}");
        let mut named = Vec::new();
        for (_, s) in found {
            let blend = s.procedural_blend().unwrap();
            let def = blend.foot_blend().unwrap();
            assert_eq!(def.face(), want);
            named.push(def.half());
            assert_eq!(blend.recertify(&k).unwrap(), WELD_FIT_TOLERANCE, "{want:?}");
            let rec = foot_blend_to_record(&k, &s).unwrap();
            let json = serde_json::to_string(&rec).unwrap();
            match want {
                BeadFace::Halves([first, second]) => {
                    assert_eq!((rec.sagitta, rec.second_half), (first, Some(second)));
                    assert_eq!(rec.half.map(usize::from), def.half());
                    assert!(json.contains("\"second_half\""), "{json}");
                    assert!(json.contains("\"half\""), "{json}");
                }
                BeadFace::Arc(h) => {
                    assert_eq!((rec.sagitta, rec.second_half, rec.half), (h, None, None));
                    assert!(!json.contains("half"), "{json}");
                }
            }
            let back: FootBlendRecord = serde_json::from_str(&json).unwrap();
            assert_eq!(back, rec, "{want:?}");
            let rebuilt = foot_blend_rebuild(&k, &back).unwrap();
            let again = rebuilt.procedural_blend().unwrap().foot_blend().unwrap();
            assert_eq!((again.face(), again.half()), (want, def.half()));
            if let (Some(second), Some(half)) = (rec.second_half, rec.half) {
                // a face's net is its own half's: its own sagitta changed is not its net
                let mut off = rec.clone();
                if half == 0 {
                    off.sagitta *= 1.1;
                } else {
                    off.second_half = Some(second * 1.1);
                }
                assert!(foot_blend_rebuild(&k, &off).is_err(), "its half changed");
                off = rec.clone();
                let mut other = rec.clone();
                other.half = Some(1 - half);
                assert!(
                    foot_blend_rebuild(&k, &other).is_err(),
                    "the other half's net"
                );
                off.second_half = Some(f64::NAN);
                assert!(off.validate().is_err(), "a second half that is not finite");
                let err = foot_blend_rebuild(&k, &off).err().unwrap();
                assert_eq!(err.kind(), ErrorKind::InvalidInput, "{err:?}");
                for (second_half, half) in [
                    (None, Some(half)),
                    (Some(second), None),
                    (Some(second), Some(2)),
                ] {
                    let mut bad = rec.clone();
                    (bad.second_half, bad.half) = (second_half, half);
                    assert!(bad.validate().is_err(), "{second_half:?} {half:?}");
                }
            }
        }
        named.sort();
        let want_named = if halves_of == 2 {
            vec![Some(0), Some(1)]
        } else {
            vec![None]
        };
        assert_eq!(named, want_named);
    }
}

/// A flat bead's section face that a boolean copies keeps its record. A flat bead (legs 4 and
/// 6) on the straight joint of a square corner between two planes is united with a block over
/// its end, the bead as either operand. The union copies the bead's face as a plane, and
/// only because the definition's net is proved to lie in it; the face still re-checks against
/// its definition, writes its record, reads back equal and rebuilds as that plane with the
/// same legs. (While the plane was taken on samples and the record held a B-spline only, the
/// face kept its definition and could neither write a record nor pass its re-check.)
#[test]
fn a_flat_bead_united_with_a_block_keeps_its_record() {
    use solidcore::blend::foot_blend::WELD_FIT_TOLERANCE;
    use solidcore::surface::procedural_blend::convert::{foot_blend_rebuild, foot_blend_to_record};
    use solidcore::surface::procedural_blend::record::{FootBlendRecord, SupportKindRecord};
    use solidcore::surface::surface::SurfaceKind;
    for first in ["bead", "block"] {
        let mut k = kernel();
        let (mut b, at) = corner(&mut k, FRAC_PI_2);
        let edge = pick(&k, &b, at);
        let size = ChamferSize::Distances([4.0, 6.0]);
        // the whole edge named: the foot blend's bead (none named: the planar bead's)
        let bead =
            weld_bead_body(&mut k, &mut b, &[edge], &[size], 0.0, &[], WHOLE, SQUARE).unwrap();
        drop(b);
        let block = create_box(
            &mut k,
            Point3::new(-1.0, -1.0, LENGTH - 5.0),
            12.0,
            12.0,
            10.0,
        )
        .unwrap();
        let body = if first == "bead" {
            boolean_union(&mut k, bead, block)
        } else {
            boolean_union(&mut k, block, bead)
        }
        .unwrap();
        let found = foot_faces(&body);
        assert_eq!(found.len(), 1, "{first} first");
        for (_, s) in found {
            assert!(
                matches!(s.kind(), SurfaceKind::Plane(_)),
                "{first} first: the copy is a plane"
            );
            let blend = s.procedural_blend().unwrap();
            assert_eq!(
                blend.recertify(&k).unwrap(),
                WELD_FIT_TOLERANCE,
                "{first} first"
            );
            let rec = foot_blend_to_record(&k, &s).unwrap();
            assert_eq!(rec.net_kind, SupportKindRecord::Plane, "{first} first");
            let json = serde_json::to_string(&rec).unwrap();
            let back: FootBlendRecord = serde_json::from_str(&json).unwrap();
            assert_eq!(back, rec, "{first} first");
            let rebuilt = foot_blend_rebuild(&k, &back).unwrap();
            assert!(
                matches!(rebuilt.kind(), SurfaceKind::Plane(_)),
                "{first} first: the record reads back as a plane"
            );
            let again = rebuilt.procedural_blend().unwrap().foot_blend().unwrap();
            assert_eq!(again.legs(), [4.0, 6.0], "{first} first");
            assert_eq!(again.sagitta(), 0.0, "{first} first");
            // the plane is checked to a rounding of 1e-8 (1 + the net's size): a record whose
            // tolerance is below that rounding is refused, not passed at a tolerance the
            // check does not reach
            let mut fine = rec.clone();
            fine.tol = 1e-9;
            let err = foot_blend_rebuild(&k, &fine).err().unwrap();
            assert_eq!(
                err.kind(),
                ErrorKind::InvalidInput,
                "{first} first: {err:?}"
            );
            assert!(
                format!("{err:?}").contains("a rounding larger than its tolerance"),
                "{first} first: {err:?}"
            );
        }
    }
}

/// A foot blend's record whose numbers were changed is refused when rebuilt: a leg, the
/// sagitta, a side, the face's piece of the leader (its net is not the definition's then);
/// and records the structural check refuses: a side that is not +1 or -1, a leg that is not
/// positive, a piece outside the spans, a tolerance that is not positive.
#[test]
fn a_changed_foot_blend_record_is_refused() {
    use solidcore::surface::procedural_blend::convert::{foot_blend_rebuild, foot_blend_to_record};
    use solidcore::surface::procedural_blend::record::FootBlendRecord;
    type Change = (&'static str, fn(&mut FootBlendRecord));
    let mut k = kernel();
    let (mut b, at) = corner(&mut k, FRAC_PI_2);
    let edge = pick(&k, &b, at);
    let size = ChamferSize::Distances([5.0; 2]);
    // the whole edge named: the foot blend's bead (none named: the planar bead's)
    let body = weld_bead_body(&mut k, &mut b, &[edge], &[size], 1.0, &[], WHOLE, SQUARE).unwrap();
    let (_, s) = foot_faces(&body).remove(0);
    let rec = foot_blend_to_record(&k, &s).unwrap();
    assert!(foot_blend_rebuild(&k, &rec).is_ok());
    let changes: [Change; 8] = [
        ("a leg", |r| r.legs[0] *= 1.01),
        ("the sagitta", |r| r.sagitta *= 1.1),
        ("a side", |r| r.sides[1] = -r.sides[1]),
        ("the piece", |r| {
            let [a, b] = r.interval;
            r.interval = [a, a + 0.5 * (b - a)];
        }),
        ("a side not a sign", |r| r.sides[0] = 0.5),
        ("a leg not positive", |r| r.legs[1] = -1.0),
        ("a piece outside the spans", |r| {
            r.spans = vec![[-3.0, -2.0]];
        }),
        ("the tolerance", |r| r.tol = 0.0),
    ];
    for (what, change) in changes {
        let mut off = rec.clone();
        change(&mut off);
        assert!(foot_blend_rebuild(&k, &off).is_err(), "{what} rebuilt");
    }
}

/// A toe past its face is refused before anything is built, naming the face, with the
/// largest leg on that side whose toe stays on it (each face here runs 40 mm from the
/// corner's edge); that leg builds. The corner's file is unchanged.
#[test]
fn a_toe_past_its_face_is_refused_with_the_leg_that_fits() {
    let mut k = kernel();
    let (mut b, at) = corner(&mut k, FRAC_PI_2);
    let edge = pick(&k, &b, at);
    let before = smb(&k, &b);
    let size = ChamferSize::Distances([45.0, 5.0]);
    let err = weld_bead_body(&mut k, &mut b, &[edge], &[size], 0.0, &[], &[], SQUARE)
        .err()
        .unwrap();
    assert!(smb(&k, &b) == before, "the corner changed");
    assert_eq!(err.kind(), ErrorKind::FilletTooLarge, "{err}");
    let fit = err.fit().unwrap();
    assert_eq!(fit.measure, FitMeasure::Leg, "{err}");
    assert!(
        fit.size > 40.0 - leg_stop(45.0) && fit.size <= 40.0 + 1e-6,
        "{err}"
    );
    assert!(err.site().is_some_and(|s| s.face.is_some()), "{err:?}");
    let size = ChamferSize::Distances([fit.size, 5.0]);
    assert!(
        weld_bead_body(&mut k, &mut b, &[edge], &[size], 0.0, &[], &[], SQUARE).is_ok(),
        "the leg that fits builds"
    );
    assert!(smb(&k, &b) == before, "the corner changed");
}

/// A sagitta past its bound is refused with the bound: between planes at 90 degrees with 5 mm
/// legs the concave bound is (c / 2) tan(22.5 degrees) = 1.4645, the sagitta that fits a hair
/// below it, which builds. Round the T-joint a concave bead too deep names a depth that fits,
/// and a bead a tenth shallower than it builds. Neither part changes. The fit is the refusal's
/// remedy.
#[test]
fn a_sagitta_past_its_bound_is_refused_with_the_sagitta_that_fits() {
    let mut k = kernel();
    let (mut b, at) = corner(&mut k, FRAC_PI_2);
    let edge = pick(&k, &b, at);
    let before = smb(&k, &b);
    let size = ChamferSize::Distances([5.0; 2]);
    let err = weld_bead_body(&mut k, &mut b, &[edge], &[size], -1.47, &[], &[], SQUARE)
        .err()
        .unwrap();
    assert_eq!(err.kind(), ErrorKind::FilletTooLarge, "{err}");
    let fit = err.fit().unwrap();
    assert_eq!(fit.measure, FitMeasure::Sagitta, "{err}");
    assert_eq!(
        err.failure().and_then(Failure::remedy),
        Some(Remedy::Resize { fit: Some(fit) }),
        "{err}"
    );
    let bound = 5.0 * 2f64.sqrt() / 2.0 * det::tan(PI / 8.0);
    assert!((fit.size - bound).abs() <= 1e-6, "{err}: against {bound}");
    assert!(weld_bead_body(
        &mut k,
        &mut b,
        &[edge],
        &[size],
        -fit.size,
        &[],
        &[],
        SQUARE
    )
    .is_ok());
    assert!(smb(&k, &b) == before, "the corner changed");

    let (mut part, joints) = tubes(&mut k, &branch_on_main(10.0, Vec3::new(1.0, 0.0, 0.0)));
    let before = smb(&k, &part);
    let size = ChamferSize::Distances([4.0; 2]);
    let err = weld_bead_body(&mut k, &mut part, &joints, &[size], -1.3, &[], &[], SQUARE)
        .err()
        .unwrap();
    assert_eq!(err.kind(), ErrorKind::FilletTooLarge, "{err}");
    let fit = err.fit().unwrap();
    assert_eq!(fit.measure, FitMeasure::Sagitta, "{err}");
    assert!(fit.size > 0.2 && fit.size < 1.3, "{err}");
    assert!(weld_bead_body(
        &mut k,
        &mut part,
        &joints,
        &[size],
        -0.9 * fit.size,
        &[],
        &[],
        SQUARE
    )
    .is_ok());
    assert!(smb(&k, &part) == before, "the tubes changed");
}

/// A half past its bound is refused with that half's fit. Between planes at 90 degrees with 5
/// mm legs (half-chords of `5 / sqrt 2`): a concave second half past its own toe's bound,
/// `(l / 2) tan(22.5 degrees)`, names the second half and the float below that bound, at which
/// it builds; a convex first half past what one piece can turn (`half_circle_bound`, a little
/// under the half circle `l / 2`; its own toe would allow `(l / 2) tan(67.5 degrees)`) names
/// the first half and the float below that bound, never a bare invalid input, and builds at
/// it. The fit is the refusal's remedy. The corner does not change.
#[test]
fn a_half_past_its_bound_is_refused_with_that_half_s_fit() {
    use solidcore::blend::foot_blend::WELD_FIT_TOLERANCE;
    let tol = WELD_FIT_TOLERANCE;
    let mut k = kernel();
    let (b, at) = corner(&mut k, FRAC_PI_2);
    let edge = pick(&k, &b, at);
    let before = smb(&k, &b);
    let blend = FootBlend::of_edge(&k, &b, edge, None).unwrap();
    let legs = [5.0; 2];
    let half = 5.0 * 2f64.sqrt() / 2.0;
    let err = blend
        .body(&mut k, legs, BeadFace::Halves([0.2, -1.0]), tol)
        .err()
        .unwrap();
    assert_eq!(err.kind(), ErrorKind::FilletTooLarge, "{err}");
    let fit = err.fit().unwrap();
    assert_eq!(fit.measure, FitMeasure::SagittaSecondHalf, "{err}");
    assert_eq!(
        err.failure().and_then(Failure::remedy),
        Some(Remedy::Resize { fit: Some(fit) }),
        "{err}"
    );
    let bound = half_sagitta_bound(half, PI / 4.0, -1.0);
    assert!(
        fit.size < bound && bound - fit.size <= 1e-6,
        "{err}: against {bound}"
    );
    assert!(blend
        .body(&mut k, legs, BeadFace::Halves([0.2, -fit.size]), tol)
        .is_ok());

    let err = blend
        .body(&mut k, legs, BeadFace::Halves([2.0, 0.0]), tol)
        .err()
        .unwrap();
    assert_eq!(err.kind(), ErrorKind::FilletTooLarge, "{err}");
    let fit = err.fit().unwrap();
    assert_eq!(fit.measure, FitMeasure::SagittaFirstHalf, "{err}");
    let circle = solidcore::surface::procedural_blend::bead::half_circle_bound(half);
    assert!(
        fit.size < circle && circle - fit.size <= 1e-6,
        "{err}: against the half circle's floor {circle}"
    );
    assert!(blend
        .body(&mut k, legs, BeadFace::Halves([fit.size, 0.0]), tol)
        .is_ok());
    assert!(smb(&k, &b) == before, "the corner changed");
}

/// A half's bound keeps it inside the bead's triangle, not only off its own face: between
/// planes at 90 degrees with legs 1 and `tan(80 degrees)` (toes of 80 and 10 degrees) a concave
/// first half is bounded at its own toe (80 degrees) by `(l / 2) tan(40 degrees)`, but dips
/// past the other face's line (through the root and foot 2, 10 degrees off the chord) above
/// `other_face_bound`, which is lower. A first half between the two is refused with the first
/// half's fit, the float below the other face's bound, at which it builds.
#[test]
fn a_concave_half_past_the_other_face_s_line_is_refused_with_that_line_s_fit() {
    use solidcore::blend::foot_blend::WELD_FIT_TOLERANCE;
    let legs = [1.0, det::tan(80f64.to_radians())];
    let chamfer = ChamferDefinition::new(ChamferSize::Distances(legs), FRAC_PI_2).unwrap();
    let flat = BeadDefinition {
        chamfer,
        sagitta: 0.0,
    };
    let [b1, b2] = flat.toe_angles();
    assert!((b1.to_degrees() - 80.0).abs() < 1e-9 && (b2.to_degrees() - 10.0).abs() < 1e-9);
    let half = flat.chord() / 2.0;
    let own = half_sagitta_bound(half, b1, -1.0);
    let other = other_face_bound(half, b2, -1.0);
    assert!(other < own && other < half / 2.0, "{other} {own} {half}");
    assert_eq!(half_bound(own, half, b2, -1.0), other);

    let mut k = kernel();
    let (b, at) = corner(&mut k, FRAC_PI_2);
    let edge = pick(&k, &b, at);
    let blend = FootBlend::of_edge(&k, &b, edge, None).unwrap();
    let asked = 0.5 * (own + other);
    let err = blend
        .body(
            &mut k,
            legs,
            BeadFace::Halves([-asked, 0.0]),
            WELD_FIT_TOLERANCE,
        )
        .err()
        .unwrap();
    assert_eq!(err.kind(), ErrorKind::FilletTooLarge, "{err}");
    let fit = err.fit().unwrap();
    assert_eq!(fit.measure, FitMeasure::SagittaFirstHalf, "{err}");
    assert!(
        fit.size < other && other - fit.size <= 1e-6,
        "{err}: against {other}"
    );
    assert!(blend
        .body(
            &mut k,
            legs,
            BeadFace::Halves([-fit.size, 0.0]),
            WELD_FIT_TOLERANCE
        )
        .is_ok());
}

/// Between two planes the bead takes every sagitta the planar bead takes, and no other: at
/// 90, 60 and 120 degrees, with 4 mm legs and with legs of 3 and 5 mm, the first along each
/// face in turn, concave and convex, a bead too deep or too high is refused with the planar
/// bead's own fit (`beads_apart`: the exact bead's frame, the float below its closed-form
/// bound), to the bit; at that fit it builds, and at the next float up, the bound itself, it
/// is refused. The part does not change.
#[test]
fn a_bead_between_planes_takes_the_planar_bead_s_sagittas() {
    for alpha in [FRAC_PI_2, FRAC_PI_3, 2.0 * FRAC_PI_3] {
        let mut k = kernel();
        let (mut b, at) = corner(&mut k, alpha);
        let edge = pick(&k, &b, at);
        let before = smb(&k, &b);
        let mut cases = vec![([4.0; 2], None)];
        for face in edge::faces(&b, edge, None).unwrap() {
            cases.push(([3.0, 5.0], Some(face)));
        }
        for (legs, first) in cases {
            let (size, along) = (
                ChamferSize::Distances(legs),
                [first.map(|f| pair_first(&b, edge, f))],
            );
            for sign in [-1.0, 1.0] {
                let planar = beads_apart(&mut k, &mut b, &[edge], &[size], sign * 100.0, &along)
                    .unwrap_err()
                    .fit()
                    .unwrap();
                assert_eq!(planar.measure, FitMeasure::Sagitta);
                let mut bead = |h: f64| {
                    weld_bead_body(&mut k, &mut b, &[edge], &[size], h, &along, &[], SQUARE)
                };
                let err = bead(sign * 100.0).err().unwrap();
                let fit = err.fit().unwrap();
                println!(
                    "{} degrees, legs {legs:?} along {first:?}, side {sign}: the planar bead's fit {}, the weld's {}",
                    alpha.to_degrees(),
                    planar.size,
                    fit.size
                );
                assert_eq!(fit.measure, FitMeasure::Sagitta, "{err}");
                assert!(
                    fit.size.to_bits() == planar.size.to_bits(),
                    "{} against the planar bead's {}",
                    fit.size,
                    planar.size
                );
                let built = bead(sign * planar.size);
                assert!(
                    built.is_ok(),
                    "at the planar bead's fit {}: {:?}",
                    planar.size,
                    built.err()
                );
                let bound = f64::from_bits(planar.size.to_bits() + 1);
                assert!(bead(sign * bound).is_err(), "built at the bound {bound}");
            }
        }
        assert!(smb(&k, &b) == before, "the corner changed");
    }
}

/// A refusal's size is searched over the whole weld, not the failed piece's alone: round the
/// T-joint the concave bound changes along the joint, and a stitch of three short spans that
/// is too deep names the least depth any of its spans names alone (each span's size is
/// enclosed over that span alone, for the fit as for the build), and at exactly that depth
/// the stitch builds. Both ways round the joint, so that in one the first span is not the
/// tightest.
#[test]
fn a_stitch_too_deep_names_the_least_depth_of_its_spans() {
    let mut k = kernel();
    let (mut part, joints) = tubes(&mut k, &branch_on_main(10.0, Vec3::new(1.0, 0.0, 0.0)));
    let size = ChamferSize::Distances([4.0; 2]);
    let mut bead = |spans: &[(f64, f64)], h: f64| {
        let spans = BeadSpan::along(spans).unwrap();
        weld_bead_body(&mut k, &mut part, &joints, &[size], h, &[], &spans, SQUARE)
    };
    for stitch in [
        [(0.02, 0.08), (0.10, 0.16), (0.18, 0.24)],
        [(0.76, 0.82), (0.84, 0.90), (0.92, 0.98)],
    ] {
        // a depth of 1.3 is too deep for every span here: each call has to be refused, and
        // with a depth
        let mut depth = |spans: &[(f64, f64)]| {
            let Err(refused) = bead(spans, -1.3) else {
                panic!("{spans:?} was built at a depth of 1.3");
            };
            match refused.fit() {
                Some(fit) if fit.measure == FitMeasure::Sagitta => fit.size,
                _ => panic!("{spans:?} refused without a depth: {refused}"),
            }
        };
        let alone: Vec<f64> = stitch.iter().map(|&s| depth(&[s])).collect();
        let least = alone.iter().copied().fold(f64::INFINITY, f64::min);
        let together = depth(&stitch);
        println!("spans alone {alone:?}, together {together}");
        assert!(
            together.to_bits() == least.to_bits(),
            "{together} against {alone:?}"
        );
        assert!(bead(&stitch, -together).is_ok(), "{together}");
    }
}

/// A tolerance the net cannot hold is refused once its stations have been doubled as often as
/// they are (`SkinPastStationCap`), naming the tolerance asked, the bound reached and the
/// stations made. The chord's certified net between planes carries its rounding in its bound,
/// about 1e-10 of the part's size, so a tolerance of 1e-13 is out of its reach; the weld's own
/// tolerance holds on the same joint.
#[test]
fn a_tolerance_the_net_cannot_hold_is_refused_at_the_station_cap() {
    use solidcore::blend::foot_blend::WELD_FIT_TOLERANCE;
    let mut k = kernel();
    let (b, at) = corner(&mut k, FRAC_PI_2);
    let edge = pick(&k, &b, at);
    let blend = FootBlend::of_edge(&k, &b, edge, None).unwrap();
    let legs = [5.0; 2];
    assert!(blend
        .section_face(&k, legs, 0.0, WELD_FIT_TOLERANCE)
        .is_ok());
    let err = blend.section_face(&k, legs, 0.0, 1e-13).err().unwrap();
    match err.blend_failure() {
        Some(&BlendFailure::SkinPastStationCap {
            asked,
            reached,
            stations,
            rounds,
        }) => {
            println!("asked {asked}, reached {reached}, {stations} stations, {rounds} rounds");
            assert!(
                asked == 1e-13 && reached > asked && reached.is_finite(),
                "{err}"
            );
            assert!(stations > 4 && rounds > 1, "{err}");
        }
        _ => panic!("{err:?}"),
    }
}

/// A sagitta too large is refused with a sagitta that builds, where the feet are proved: on a
/// branch off the main tube's axis (main r 20, branch r 10 from (0, 6, 0) along (1, 0, 0.3))
/// the feet at legs of 4 are proved, and a bead with a sagitta past what the faces allow is
/// refused as `BeadCutsFace` (`FilletTooLarge`), naming a sagitta (a magnitude, smaller than
/// the one asked for) at which the bead, with the sign asked for, builds, concave and convex.
/// The part does not change, and the bead at the sagitta named is sound (its strip across the
/// branch's seam is #29434's).
///
/// The joint is #22763's. Its feet were not proved before the chain's steps were halved up the
/// leg (#24180 W80), and the bead was refused as `NotCertified` with no size; its foot's
/// Newton that did not converge at a check station was the one past the branch's seam.
#[test]
fn a_sagitta_too_large_is_refused_with_a_sagitta_that_builds() {
    use solidcore::blend::fillet_executive::NoRoomReason;
    let mut k = kernel();
    let offset = [
        Tube {
            o: Point3::new(0.0, 0.0, -60.0),
            d: Vec3::new(0.0, 0.0, 1.0),
            r: 20.0,
            len: 120.0,
        },
        Tube {
            o: Point3::new(0.0, 6.0, 0.0),
            d: Vec3::new(1.0, 0.0, 0.3).unitize().unwrap(),
            r: 10.0,
            len: 60.0,
        },
    ];
    let (mut part, joints) = tubes(&mut k, &offset);
    let before = smb(&k, &part);
    let size = ChamferSize::Distances([4.0; 2]);
    for h in [-0.5, 1.0] {
        let err = weld_bead_body(&mut k, &mut part, &joints, &[size], h, &[], &[], SQUARE)
            .err()
            .unwrap_or_else(|| panic!("sagitta {h} builds"));
        println!("sagitta {h}: {err}");
        assert!(
            matches!(
                err.blend_failure(),
                Some(BlendFailure::NoRoom(NoRoomReason::BeadCutsFace))
            ),
            "{err:?}"
        );
        assert_eq!(err.kind(), ErrorKind::FilletTooLarge, "{err}");
        let fit = err
            .fit()
            .unwrap_or_else(|| panic!("no size named: {err:?}"));
        assert_eq!(fit.measure, FitMeasure::Sagitta, "{err:?}");
        assert!(
            fit.size > 0.0 && fit.size < h.abs(),
            "sagitta {h}: {}",
            fit.size
        );
        let named = fit.size.copysign(h);
        match weld_bead_body(&mut k, &mut part, &joints, &[size], named, &[], &[], SQUARE) {
            Ok(mut body) => assert_sound(
                &mut k,
                &mut body,
                &format!("the bead at the sagitta named, {named}"),
            ),
            Err(e) => panic!("the bead at the sagitta named, {named}: {e}"),
        }
    }
    assert!(smb(&k, &part) == before, "the tubes changed");
}

/// The section of the trough of [`trough`], a cubic Bezier's control points from the root:
/// flat at the root (its first three points in line) and tighter towards its end.
const TROUGH: [(f64, f64); 4] = [(0.0, 0.0), (4.0, 0.0), (8.0, 0.0), (8.0, 4.0)];

/// A plate standing in a trough, swept `LENGTH` along z: the plate's face is the plane x = 0
/// above the root at the origin, the trough's the section `TROUGH` swept, curving up towards
/// the bead. The body and a point on the joint's edge.
fn trough(k: &mut Kernel) -> (Brep, [f64; 3]) {
    use solidcore::primitive::api_curves::create_curve;
    let p = |(x, y): (f64, f64)| Point3::new(x, y, 0.0);
    let line = |a, b| Curve::from(create_line_segment(p(a), p(b)).unwrap());
    let [root, c1, c2, end] = TROUGH;
    let curves = [
        line(root, (0.0, 40.0)),
        line((0.0, 40.0), (-ARM, 40.0)),
        line((-ARM, 40.0), (-ARM, -ARM)),
        line((-ARM, -ARM), (18.0, -ARM)),
        line((18.0, -ARM), (18.0, end.1)),
        line((18.0, end.1), end),
        Curve::from(create_curve(&[p(end), p(c2), p(c1), p(root)]).unwrap()),
    ];
    let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
    let b = create_linear_sweep(k, &refs, Vec3::new(0.0, 0.0, 1.0), LENGTH, true).unwrap();
    (b, [0.0, 0.0, LENGTH / 2.0])
}

/// A concave arc is built only where the bound at its toes is proved to keep it off the
/// faces: on a plane and on the outside of a cylinder, a cone or a sphere, and on another face
/// whose section turns little round the toe ([`arcs_build_on_walls_that_bend_both_ways`]). Else
/// the arc tangent to the face at the toe can come back into it between the toe and the
/// edge, as in the trough (a free-form face, flat at the root and tighter towards the toe of
/// a leg of 8). There a concave bead is refused as not built yet, naming the edge and the
/// same face whichever face the first leg runs along and however shallow the arc; the trough
/// does not change. In a blind hole (the inside of a cylinder, against its flat bottom square
/// to the axis) the bound is proved (SM14: each station cuts the bore in two rulings, the
/// arc clear of the near one as of a plane and short of the far one) and the bead builds.
#[test]
fn a_concave_bead_is_refused_where_its_bound_is_not_proved() {
    use solidcore::boolean::api_brep::boolean_difference;
    let mut k = kernel();
    let (mut b, at) = trough(&mut k);
    let joint = pick(&k, &b, at);
    let before = smb(&k, &b);
    let size = ChamferSize::Distances([1.5, 8.0]);
    let mut named = Vec::new();
    for face in edge::faces(&b, joint, None).unwrap() {
        for h in [-1.0, -1e-3] {
            let along = [Some(pair_first(&b, joint, face))];
            let err = weld_bead_body(&mut k, &mut b, &[joint], &[size], h, &along, &[], SQUARE)
                .err()
                .unwrap();
            assert_not_built(&err, WeldGap::ConcaveNotProved);
            assert_eq!(named_edge(&err), Some(joint), "{err:?}");
            named.push(err.site().and_then(|s| s.face));
        }
    }
    assert!(
        named[0].is_some() && named.iter().all(|f| *f == named[0]),
        "{named:?}"
    );
    assert!(smb(&k, &b) == before, "the trough changed");
    // a blind hole of radius 15, its flat bottom 10 above the cup's base
    let cup = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 40.0).unwrap();
    let hole = create_cylinder(&mut k, Point3::new(0.0, 0.0, 10.0), 15.0, 40.0).unwrap();
    let mut cup = boolean_difference(&mut k, cup, hole).unwrap();
    let joint = pick(&k, &cup, [0.0, 15.0, 10.0]);
    let size = ChamferSize::Distances([3.0; 2]);
    if let Err(err) = weld_bead_body(&mut k, &mut cup, &[joint], &[size], -0.5, &[], &[], SQUARE) {
        panic!("a concave bead in the blind hole's corner builds: {err:?}");
    }
}

/// A face of two halves with a concave half builds where the concave bound is proved, whichever
/// half is the concave one: in a blind hole (the inside of a cylinder, against its flat bottom
/// square to the axis, SM14), as a concave arc does. It was refused there as not proved. A half
/// deeper than its toe allows is refused as too large with that half's fit (SM15: -0.5 on legs
/// of 3 cuts the bore, the fit 0.439), never as not proved, and builds at the fit.
#[test]
fn a_concave_half_in_a_blind_hole_s_corner_builds() {
    use solidcore::blend::foot_blend::WELD_FIT_TOLERANCE;
    use solidcore::boolean::api_brep::boolean_difference;
    let mut k = kernel();
    let cup = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 40.0).unwrap();
    let hole = create_cylinder(&mut k, Point3::new(0.0, 0.0, 10.0), 15.0, 40.0).unwrap();
    let cup = boolean_difference(&mut k, cup, hole).unwrap();
    let joint = pick(&k, &cup, [0.0, 15.0, 10.0]);
    let blend = FootBlend::of_edge(&k, &cup, joint, None).unwrap();
    let tol = WELD_FIT_TOLERANCE;
    for halves in [[0.5, -0.5], [-0.5, 0.5]] {
        // each half refused at most once, then at its fit
        let mut at = halves;
        for _ in 0..3 {
            let Err(err) = blend.body(&mut k, [3.0; 2], BeadFace::Halves(at), tol) else {
                break;
            };
            assert_eq!(err.kind(), ErrorKind::FilletTooLarge, "{at:?}: {err:?}");
            let fit = err.fit().unwrap();
            let i = match fit.measure {
                FitMeasure::SagittaFirstHalf => 0,
                FitMeasure::SagittaSecondHalf => 1,
                _ => panic!("{at:?}: a fit of one half: {err:?}"),
            };
            assert!(fit.size > 0.0 && fit.size < at[i].abs(), "{at:?}: {err:?}");
            at[i] = fit.size.copysign(at[i]);
        }
        assert!(
            blend
                .body(&mut k, [3.0; 2], BeadFace::Halves(at), tol)
                .is_ok(),
            "{at:?} from {halves:?} builds"
        );
    }
}

/// A convex arc, on a joint that is not straight between two planes, is built only where the
/// overhang bound at its toes is proved to keep it off the faces, as a concave arc is. On a
/// face that turns more than a little round the toe the face's
/// section can rise on the bead's side beyond the toe and come back across the toe's normal
/// into the arc: in the trough, whose end stands 0.099 inside the arc of the sagitta that
/// used to fit legs of 8 (3.857), a convex bead is refused as not built yet, naming the edge
/// and the same face whichever face the first leg runs along and however low the arc; the
/// trough does not change. In a blind hole (the inside of a cylinder, against its flat bottom
/// square to the axis) the bound is proved (SM14, B3 SM33's bulkhead in a bent channel) and
/// the bead builds.
#[test]
fn a_convex_bead_is_refused_where_its_bound_is_not_proved() {
    use solidcore::boolean::api_brep::boolean_difference;
    let mut k = kernel();
    let (mut b, at) = trough(&mut k);
    let joint = pick(&k, &b, at);
    let before = smb(&k, &b);
    let mut named = Vec::new();
    for legs in [[8.0, 8.0], [1.5, 8.0]] {
        let size = ChamferSize::Distances(legs);
        for face in edge::faces(&b, joint, None).unwrap() {
            for h in [3.857, 1e-3] {
                let along = [Some(pair_first(&b, joint, face))];
                let err = weld_bead_body(&mut k, &mut b, &[joint], &[size], h, &along, &[], SQUARE)
                    .err()
                    .unwrap();
                assert_not_built(&err, WeldGap::ConvexNotProved);
                assert_eq!(named_edge(&err), Some(joint), "{err:?}");
                named.push(err.site().and_then(|s| s.face));
            }
        }
    }
    assert!(
        named[0].is_some() && named.iter().all(|f| *f == named[0]),
        "{named:?}"
    );
    assert!(smb(&k, &b) == before, "the trough changed");
    // a blind hole of radius 15, its flat bottom 10 above the cup's base
    let cup = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 40.0).unwrap();
    let hole = create_cylinder(&mut k, Point3::new(0.0, 0.0, 10.0), 15.0, 40.0).unwrap();
    let mut cup = boolean_difference(&mut k, cup, hole).unwrap();
    let joint = pick(&k, &cup, [0.0, 15.0, 10.0]);
    let size = ChamferSize::Distances([3.0; 2]);
    if let Err(err) = weld_bead_body(&mut k, &mut cup, &[joint], &[size], 0.5, &[], &[], SQUARE) {
        panic!("a convex bead in the blind hole's corner builds: {err:?}");
    }
}

/// One polynomial patch over the unit square, its control points row by row, as a B-spline
/// surface of the degrees `[p, q]`.
fn patch(net: &[Point3], [p, q]: [usize; 2]) -> solidcore::surface::surface::Surface {
    use solidcore::nurbs::b_spline_curve::KnotType;
    use solidcore::nurbs::b_spline_surface::{
        BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData,
    };
    solidcore::surface::surface::Surface::from(
        BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: p,
            v_degree: q,
            control_points: net,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[p + 1, p + 1],
            v_multiplicities: &[q + 1, q + 1],
            u_knots: &[0.0, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            uv_domain: None,
        })
        .unwrap(),
    )
}

/// The foot blend of a web, the plane x = 0, standing on `wall` along the cubic `joint` (its
/// control points, running along +y), on the side of +x: the wall the first support, `at` a
/// place of the joint on it. No part.
fn web_on(
    k: &Kernel,
    wall: solidcore::surface::surface::Surface,
    at: solidcore::math::Point2,
    joint: &[Point3; 4],
) -> FootBlend {
    use solidcore::blend::foot_blend::{normal_at, FootBlendDefinition, FootBlendParts};
    use solidcore::surface::surface::Surface;
    let web = Surface::from(solidcore::surface::plane::Plane::from_normal(
        Point3::ZERO,
        Vec3::new(1.0, 0.0, 0.0),
    ));
    // the side along which each leaves the joint
    let side = |s: &Surface, uv: solidcore::math::Point2, into: Vec3| {
        let n = normal_at(k, s, uv).unwrap().unwrap();
        if n.cross(Vec3::new(0.0, 1.0, 0.0)).dot(into) < 0.0 {
            -1.0
        } else {
            1.0
        }
    };
    let sides = [
        side(&wall, at, Vec3::new(1.0, 0.0, 0.0)),
        side(
            &web,
            solidcore::math::Point2::new(0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        ),
    ];
    FootBlendDefinition::from_parts(FootBlendParts {
        supports: [wall, web],
        sides,
        leader: solidcore::primitive::api_curves::create_curve(joint).unwrap(),
        interval: [0.0, 1.0],
        legs: [6.0; 2],
        face: BeadFace::Arc(0.0),
        spans: vec![[0.0, 1.0]],
        ends: SQUARE,
        ramp: None,
        half: None,
        tol: solidcore::blend::foot_blend::WELD_FIT_TOLERANCE,
        motions: Vec::new(),
    })
    .blend()
    .unwrap()
}

/// [`web_on`] the wall `z = a x^2 + b y^2 + c x^2 y`, exact as a patch over x from -40 to 40
/// and y from 10 before `y0` to 10 past `y1`, along the joint `(0, y, b y^2)`, y from `y0` to
/// `y1`.
fn web_on_a_bent_wall(k: &Kernel, [a, b, c]: [f64; 3], [y0, y1]: [f64; 2]) -> FootBlend {
    // the control values of x and x^2, of y and y^2
    let xs = [(-40.0, 1600.0), (0.0, -1600.0), (40.0, 1600.0)];
    let (v0, v1) = (y0 - 10.0, y1 + 10.0);
    let ys = [(v0, v0 * v0), (0.5 * (v0 + v1), v0 * v1), (v1, v1 * v1)];
    let net: Vec<Point3> = xs
        .iter()
        .flat_map(|&(x, xx)| ys.map(|(y, yy)| Point3::new(x, y, a * xx + b * yy + c * xx * y)))
        .collect();
    let cross = 2.0 * y0 * y1;
    let joint = [
        (y0, y0 * y0),
        ((2.0 * y0 + y1) / 3.0, (y0 * y0 + cross) / 3.0),
        ((y0 + 2.0 * y1) / 3.0, (cross + y1 * y1) / 3.0),
        (y1, y1 * y1),
    ]
    .map(|(y, yy)| Point3::new(0.0, y, b * yy));
    let at = solidcore::math::Point2::new(0.5, 0.5);
    web_on(k, patch(&net, [2, 2]), at, &joint)
}

/// Convex and concave beads on walls that bend both ways, legs 6, 0.6 high and 0.6 deep. A web
/// stands on a saddle (`z = (x^2 - y^2) / 160`: it curves towards the bead across the joint
/// and away along it), inside a dished head and on the outside of one (`z = +-(x^2 + y^2) /
/// 160`), and on the loft from `z = x^2 / 80` to `z = -x^2 / 80` over 60, whose section turns
/// from hollow to humped. They were refused as not proved.
///
/// The numbers are worked out apart from the kernel, section by section in the planes square
/// to the joint: the toe solved at 6 from the root, the area between the wall, the web and the
/// arc, and the volume `integral of (A - kappa M) ds` along the joint (`kappa` its curvature,
/// `M` the section's first moment about the root towards its centre), by Simpson's rule, the
/// same in 100 and 200 steps to 0.003. The largest sagittas are the ones at which the arc
/// would run along the line from the toe to some point of the wall's section (concave) or
/// lean square to the wall (convex) on some section. The bound proved is below them, and
/// within a tenth. Every point of the built arc stands over the wall and off the web.
///
/// The bound is proved too over two pieces 0.002 to 0.003 long about the middle station, as a
/// joint traced between two faces can have: far shorter than the smallest cell the rest of the
/// wall is searched in (0.0195: a 4096th of the wall's 80).
#[test]
fn arcs_build_on_walls_that_bend_both_ways() {
    use solidcore::blend::foot_blend::WELD_FIT_TOLERANCE;
    let r = 1.0 / 160.0;
    let walls = [
        (
            "a saddle",
            [r, -r, 0.0],
            [-20.0, 20.0],
            [894.740, 614.231],
            [1.5889, 1.7696],
            342.0,
        ),
        (
            "inside a dished head",
            [r, r, 0.0],
            [-20.0, 20.0],
            [847.398, 587.281],
            [1.5889, 1.7696],
            342.0,
        ),
        (
            "on a dished head",
            [-r, -r, 0.0],
            [-20.0, 20.0],
            [880.348, 590.083],
            [1.8352, 1.6496],
            354.0,
        ),
        (
            "a loft",
            [2.0 * r, 0.0, -1.0 / 2400.0],
            [0.0, 60.0],
            [1283.405, 874.581],
            [1.4305, 1.5415],
            516.0,
        ),
    ];
    let legs = [6.0; 2];
    for (what, wall, ends, volumes, limits, area) in walls {
        let mut k = kernel();
        let blend = web_on_a_bent_wall(&k, wall, ends);
        let [a, b, c] = wall;
        for ((h, want), limit) in [0.6, -0.6].into_iter().zip(volumes).zip(limits) {
            let (lower, _) = blend
                .bound_over(&k, legs, h, [0.0, 1.0])
                .unwrap_or_else(|e| panic!("{what} {h}: {e}"))
                .unwrap_or_else(|why| panic!("{what} {h}: {why}"));
            assert!(
                lower <= limit && lower >= 0.9 * limit,
                "{what} {h}: {lower} against {limit}"
            );
            let (short, _) = blend
                .bound_over(&k, legs, h, [0.5 - 5e-5, 0.5 + 5e-5])
                .unwrap_or_else(|e| panic!("{what} {h}, short pieces: {e}"))
                .unwrap_or_else(|why| panic!("{what} {h}, short pieces: {why}"));
            assert!(short >= 0.9 * limit, "{what} {h}, short pieces: {short}");
            let net = blend.section_face(&k, legs, h, WELD_FIT_TOLERANCE).unwrap();
            for (i, j) in (0..=20).flat_map(|i| (1..20).map(move |j| (i, j))) {
                let at = solidcore::math::Point2::new(f64::from(i) / 20.0, f64::from(j) / 20.0);
                let p = net.evaluate_point(&k, at).unwrap();
                let over = p.z - (a * p.x * p.x + b * p.y * p.y + c * p.x * p.x * p.y);
                assert!(over > 0.0 && p.x > 0.0, "{what} {h} at {at:?}: {p:?}");
            }
            let mut body = blend
                .body(&mut k, legs, h, WELD_FIT_TOLERANCE)
                .unwrap_or_else(|e| panic!("{what} {h}: {e}"));
            assert_sound(&mut k, &mut body, &format!("{what} {h}"));
            let got = volume_to(&k, &mut body, 1e-6);
            assert!(
                (got - want).abs() <= WELD_FIT_TOLERANCE * area + 0.01,
                "{what} {h}: {got} against {want}"
            );
        }
        // past the bound the sagitta that fits is named, as on any other face
        let err = blend
            .body(&mut k, legs, -2.5, WELD_FIT_TOLERANCE)
            .err()
            .unwrap();
        assert_eq!(err.kind(), ErrorKind::FilletTooLarge, "{what}: {err:?}");
        let fit = err.fit().unwrap().size;
        assert!(fit <= limits[1] && fit >= 0.9 * limits[1], "{what}: {fit}");
    }
}

/// A face in two halves on those walls, legs 6, each half 0.6 high or deep over its own half of the
/// chord. First a flat square corner written as B-splines, 10 long: the triangle's 18 mm2 and a
/// segment of 1.72391 mm2 for each half of 0.6, 0.85191 for each of 0.3. Then the saddle and the
/// inside of the dished head of `arcs_build_on_walls_that_bend_both_ways`, the volumes worked out
/// the same way, apart from the kernel. Every point of the face stands over the wall and off the
/// web.
///
/// On the saddle a concave first half may be 0.8848 deep before it runs along a line from the toe
/// to the wall (half of the whole arc's 1.7696), and 1.0 stands 0.004 in the wall: refused, with a
/// size within a tenth below that, which builds.
#[test]
fn half_faces_build_on_walls_that_bend_both_ways() {
    use solidcore::blend::foot_blend::WELD_FIT_TOLERANCE;
    let r = 1.0 / 160.0;
    let legs = [6.0; 2];
    let (flat, saddle, head) = ([0.0; 3], [r, -r, 0.0], [r, r, 0.0]);
    for (what, wall, ends, halves, want) in [
        ("flat", flat, [0.0, 10.0], [0.6, 0.6], 214.478),
        ("flat", flat, [0.0, 10.0], [-0.3, -0.3], 162.962),
        ("flat", flat, [0.0, 10.0], [0.3, -0.3], 180.0),
        ("saddle", saddle, [-20.0, 20.0], [0.6, 0.6], 896.461),
        ("saddle", saddle, [-20.0, 20.0], [-0.6, -0.6], 612.520),
        ("saddle", saddle, [-20.0, 20.0], [0.6, -0.6], 752.095),
        ("head", head, [-20.0, 20.0], [0.6, 0.6], 848.985),
        ("head", head, [-20.0, 20.0], [-0.6, -0.6], 585.685),
        ("head", head, [-20.0, 20.0], [0.6, -0.6], 719.731),
    ] {
        let mut k = kernel();
        let blend = web_on_a_bent_wall(&k, wall, ends);
        let [a, b, _] = wall;
        // the face is less than 9 wide
        let area = 9.0 * (ends[1] - ends[0]);
        let face = BeadFace::Halves(halves);
        let net = blend
            .section_face(&k, legs, face, WELD_FIT_TOLERANCE)
            .unwrap_or_else(|e| panic!("{what} {halves:?}: {e}"));
        for (i, j) in (0..=20).flat_map(|i| (1..20).map(move |j| (i, j))) {
            let at = solidcore::math::Point2::new(f64::from(i) / 20.0, f64::from(j) / 20.0);
            let p = net.evaluate_point(&k, at).unwrap();
            let over = p.z - (a * p.x * p.x + b * p.y * p.y);
            assert!(
                over > 0.0 && p.x > 0.0,
                "{what} {halves:?} at {at:?}: {p:?}"
            );
        }
        let mut body = blend.body(&mut k, legs, face, WELD_FIT_TOLERANCE).unwrap();
        assert_sound(&mut k, &mut body, &format!("{what} {halves:?}"));
        let got = volume_to(&k, &mut body, 1e-6);
        assert!(
            (got - want).abs() <= WELD_FIT_TOLERANCE * area + 0.01,
            "{what} {halves:?}: {got} against {want}"
        );
    }

    let mut k = kernel();
    let blend = web_on_a_bent_wall(&k, saddle, [-20.0, 20.0]);
    let deep = BeadFace::Halves([-1.0, 0.0]);
    let err = blend
        .body(&mut k, legs, deep, WELD_FIT_TOLERANCE)
        .err()
        .unwrap();
    assert_eq!(err.kind(), ErrorKind::FilletTooLarge, "{err:?}");
    let fit = err.fit().unwrap();
    assert_eq!(fit.measure, FitMeasure::SagittaFirstHalf, "{err}");
    assert!((0.9 * 0.8848..=0.8848).contains(&fit.size), "{err}");
    let fits = BeadFace::Halves([-fit.size, 0.0]);
    assert!(blend.body(&mut k, legs, fits, WELD_FIT_TOLERANCE).is_ok());
}

/// The same on a part: a rod of radius 10 standing in a dished head and on one (`z = +-rho^2 /
/// 200` turned round the axis), united, legs 5, 0.5 high and 0.5 deep. The joint is a circle
/// and every section the same, so the volume is Pappus': 2 pi times the section's first moment
/// about the axis, the toe solved at 5 from the root.
#[test]
fn arcs_build_round_a_rod_on_a_dished_head() {
    use solidcore::blend::foot_blend::WELD_FIT_TOLERANCE;
    use solidcore::primitive::api_curves::create_curve;
    use solidcore::sweep::api_brep::create_rotational_sweep;
    let cases = [
        (
            "in the head",
            1.0,
            -10.0,
            [(0.5, 1091.871, 537.0), (-0.5, 744.273, 518.0)],
        ),
        (
            "on the head",
            -1.0,
            -30.0,
            [(0.5, 1099.270, 607.0), (-0.5, 705.986, 583.0)],
        ),
    ];
    for (what, s, low, beads) in cases {
        let mut k = kernel();
        let p = |x: f64, z: f64| Point3::new(x, 0.0, z);
        let line = |a, b| Curve::from(create_line_segment(a, b).unwrap());
        // z = s rho^2 / 200 out to 60 as a cubic, and the block below it
        let top = [
            p(0.0, 0.0),
            p(20.0, 0.0),
            p(40.0, 6.0 * s),
            p(60.0, 18.0 * s),
        ];
        let sides = [
            Curve::from(create_curve(&top).unwrap()),
            line(p(60.0, 18.0 * s), p(60.0, low)),
            line(p(60.0, low), p(0.0, low)),
            line(p(0.0, low), p(0.0, 0.0)),
        ];
        let refs: Vec<Option<&Curve>> = sides.iter().map(Some).collect();
        let axis = Vec3::new(0.0, 0.0, 1.0);
        let head =
            create_rotational_sweep(&mut k, &refs, Point3::ZERO, axis, 360.0, false).unwrap();
        let rod = create_cylinder(&mut k, Point3::new(0.0, 0.0, -5.0), 10.0, 45.0).unwrap();
        let mut part = boolean_union(&mut k, head, rod).unwrap();
        let joint = pick(&k, &part, [0.0, 10.0, 0.5 * s]);
        let size = ChamferSize::Distances([5.0; 2]);
        for (h, want, area) in beads {
            let mut body =
                weld_bead_body(&mut k, &mut part, &[joint], &[size], h, &[], &[], SQUARE)
                    .unwrap_or_else(|e| panic!("{what} {h}: {e}"));
            assert_sound(&mut k, &mut body, &format!("{what} {h}"));
            let got = volume_to(&k, &mut body, 1e-6);
            assert!(
                (got - want).abs() <= WELD_FIT_TOLERANCE * area + 0.01,
                "{what} {h}: {got} against {want}"
            );
        }
    }
}

/// A wall that folds back over the bead is still refused: the web stands on the lower leaf of
/// the fold `x = -10 + 150 u - 150 u^2`, `z = h (3 u^2 - 2 u^3)`, at x = 0, where the upper leaf
/// stands `h` less twice 0.0147 `h` over the root. For `h` = 4 that is 3.88, nearer than the
/// legs of 4, so it could cut the bead though the section round the toe is nearly straight:
/// convex and concave are refused as not built yet, however low the arc. For `h` = 12 it is
/// 11.65 and out of reach, and both are proved, to a little under the flat corner's 1.17.
#[test]
fn an_arc_under_a_wall_that_folds_back_over_it_is_refused() {
    let u = 0.5 * (1.0 - (11.0_f64 / 15.0).sqrt());
    for (h, clear) in [(4.0, false), (12.0, true)] {
        let k = kernel();
        let net: Vec<Point3> = [(-10.0, 0.0), (40.0, 0.0), (40.0, h), (-10.0, h)]
            .iter()
            .flat_map(|&(x, z)| [-5.0, 15.0].map(|y| Point3::new(x, y, z)))
            .collect();
        let z = h * (3.0 * u * u - 2.0 * u * u * u);
        let joint = [0.0, 10.0 / 3.0, 20.0 / 3.0, 10.0].map(|y| Point3::new(0.0, y, z));
        let at = solidcore::math::Point2::new(u, 0.5);
        let blend = web_on(&k, patch(&net, [3, 1]), at, &joint);
        for (sagitta, gap) in [
            (-1e-3, WeldGap::ConcaveNotProved),
            (1e-3, WeldGap::ConvexNotProved),
        ] {
            let got = blend.bound_over(&k, [4.0; 2], sagitta, [0.0, 1.0]);
            if clear {
                let (lower, _) = got.unwrap().unwrap();
                assert!(lower > 1.0 && lower < 1.18, "{sagitta}: {lower}");
            } else {
                assert_not_built(&got.unwrap_err(), gap);
            }
        }
    }
}

/// A wall that humps up beyond the toe and stands over the bead's chord: a concave arc there is
/// refused. The web stands 20 degrees off the wall's line, legs 2.5 on the wall and 12 on the
/// web, the joint 5 long. The wall is a cubic B-spline over s from -2 to 13 along that line, flat
/// to s = 1, its control heights `hump` at s = 3 to 11. Worked out apart: the toe's angle is 167.5
/// degrees; beyond the toe the wall stands up to 0.234 over the chord and 0.249 short of the web,
/// and its section turns towards the bead by up to 41 degrees there, past a half turn together.
/// The other toe's angle, 4.47, alone would let 0.188 through, and round the toe the wall stays 64.9
/// at most off its tangent, so only that half turn refuses 0.1. With no hump the same net is flat
/// and 0.1 builds (the most there is `4.844 tan 2.53` = 0.214): the triangle `15 sin 20` = 5.1303
/// less the arc's segment on the chord 9.6886, 0.6460, is 4.4843, over 5 long 22.4217.
#[test]
fn an_arc_under_a_wall_that_humps_over_its_chord_is_refused() {
    use solidcore::blend::foot_blend::WELD_FIT_TOLERANCE;
    use solidcore::nurbs::b_spline_curve::KnotType;
    use solidcore::nurbs::b_spline_surface::{
        BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData,
    };
    let hump = [0.2, 0.7, 1.4, 2.0, 2.2, 1.8, 1.2, 0.6, 0.2];
    let lean = 20.0_f64.to_radians();
    let (sin, cos) = (det::sin(lean), det::cos(lean));
    // the control points' places along the wall: x is then linear in the parameter
    let mut places = vec![-2.0, -5.0 / 3.0];
    places.extend((-1..=12).map(f64::from));
    places.extend([38.0 / 3.0, 13.0]);
    let knots: Vec<f64> = (-2..=13).map(f64::from).collect();
    let mut repeats = vec![1; knots.len()];
    repeats[0] = 4;
    repeats[knots.len() - 1] = 4;
    for high in [1.0, 0.0] {
        let mut k = kernel();
        // (the first height, at s = 3, is the seventh control point's)
        let net: Vec<Point3> = places
            .iter()
            .enumerate()
            .flat_map(|(i, &s)| {
                let up = i.checked_sub(6).and_then(|j| hump.get(j)).unwrap_or(&0.0) * high;
                [-5.0, 10.0].map(|y| Point3::new(s * sin - up * cos, y, s * cos + up * sin))
            })
            .collect();
        let wall = solidcore::surface::surface::Surface::from(
            BSplineSurface::create_canonical(&CanonicalSurfaceData {
                u_degree: 3,
                v_degree: 1,
                control_points: &net,
                form: BSplineSurfaceForm::Unspecified,
                u_multiplicities: &repeats,
                v_multiplicities: &[2, 2],
                u_knots: &knots,
                v_knots: &[0.0, 1.0],
                knot_type: KnotType::Unspecified,
                weights: None,
                uv_domain: None,
            })
            .unwrap(),
        );
        let joint = [0.0, 5.0 / 3.0, 10.0 / 3.0, 5.0].map(|y| Point3::new(0.0, y, 0.0));
        let blend = web_on(&k, wall, solidcore::math::Point2::new(0.0, 0.5), &joint);
        let made = blend.body(&mut k, [2.5, 12.0], -0.1, WELD_FIT_TOLERANCE);
        if high > 0.0 {
            let err = made.expect_err("the bead under the hump was built");
            assert_not_built(&err, WeldGap::ConcaveNotProved);
        } else {
            let mut body = made.unwrap_or_else(|e| panic!("beside the flat wall: {e}"));
            assert_sound(&mut k, &mut body, "beside the flat wall");
            let got = volume_to(&k, &mut body, 1e-6);
            // the arc's face, 9.7 by 5, within the fit tolerance
            assert!(
                (got - 22.4217).abs() <= WELD_FIT_TOLERANCE * 48.5 + 0.01,
                "{got}"
            );
        }
    }
}

/// A convex bead is not built where another face of the part stands over it beyond a toe.
/// Round the rod on its plate a hook stands on the plate 8 beyond the rod and reaches back
/// over the plate's toes of legs 4, to 3 from the rod and 2.2 above the plate: above the
/// chord there (1 above the plate) and below the arc of a sagitta of 1 (2.38), which would
/// cut it. The convex bead is refused as not built yet, naming the joint and a face that is
/// not one of its two supports; a flat bead, which lies under the chord, builds; the part's
/// file is unchanged.
#[test]
fn a_convex_bead_under_a_face_beyond_its_toe_is_refused() {
    let mut k = kernel();
    let plate = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 100.0, 100.0, 10.0).unwrap();
    let rod = create_cylinder(&mut k, Point3::new(50.0, 50.0, 10.0), 15.0, 40.0).unwrap();
    let mut part = boolean_union(&mut k, plate, rod).unwrap();
    // the hook: a post on the plate, and on it a lip back towards the rod
    for (corner, size) in [
        ([73.0, 42.0, 10.0], [3.0, 16.0, 2.2]),
        ([68.0, 40.0, 12.2], [9.0, 20.0, 2.0]),
    ] {
        let ([x, y, z], [dx, dy, dz]) = (corner, size);
        let block = create_box(&mut k, Point3::new(x, y, z), dx, dy, dz).unwrap();
        part = boolean_union(&mut k, part, block).unwrap();
    }
    let joint = pick(&k, &part, [35.0, 50.0, 10.0]);
    let supports = edge::faces(&part, joint, None).unwrap();
    let before = smb(&k, &part);
    let size = ChamferSize::Distances([4.0; 2]);
    let err = weld_bead_body(&mut k, &mut part, &[joint], &[size], 1.0, &[], &[], SQUARE)
        .err()
        .unwrap();
    assert_not_built(&err, WeldGap::FaceBeyondToe);
    assert_eq!(named_edge(&err), Some(joint), "{err:?}");
    let met = err
        .site()
        .and_then(|s| s.face)
        .map(solidcore::error::TargetFace::id);
    assert!(met.is_some_and(|f| !supports.contains(&f)), "{met:?}");
    let mut flat =
        weld_bead_body(&mut k, &mut part, &[joint], &[size], 0.0, &[], &[], SQUARE).unwrap();
    assert_sound(&mut k, &mut flat, "the flat bead under the hook");
    assert!(smb(&k, &part) == before, "the part changed");
}

/// #26921 review: a face excused from the toe check (where the bead is cut afterwards) passes
/// over only that hit, not the rest of the toe's normal. Round the rod on its plate a shelf 1
/// thick stands out from the rod 1 above the plate, over the plate's toes of legs 4: the toe's
/// normal meets its underside 1 above the toe and its top 2 above, both within the 4 it is
/// read to. Nothing excused, the underside refuses; the underside excused, the top still
/// refuses, named at z 12; the whole shelf excused, the toes are clear.
#[test]
fn a_face_past_an_excused_one_on_a_toe_s_normal_is_still_beyond_the_toe() {
    let mut k = kernel();
    let plate = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 100.0, 100.0, 10.0).unwrap();
    let rod = create_cylinder(&mut k, Point3::new(50.0, 50.0, 10.0), 15.0, 40.0).unwrap();
    let shelf = create_box(&mut k, Point3::new(28.0, 44.0, 11.0), 9.0, 12.0, 1.0).unwrap();
    let part = boolean_union(&mut k, plate, rod).unwrap();
    let mut part = boolean_union(&mut k, part, shelf).unwrap();
    let joint = pick(&k, &part, [35.0, 50.0, 10.0]);
    let blend = FootBlend::of_edge(&k, &part, joint, None).unwrap();
    let legs = [4.0; 2];
    let err = blend
        .toe_normals_clear(&k, &mut part, legs, &[])
        .unwrap_err();
    assert_not_built(&err, WeldGap::FaceBeyondToe);
    let err = blend
        .toe_normals_clear_except(&k, &mut part, legs, &[], &|p: Point3| p.z < 11.5)
        .unwrap_err();
    assert_not_built(&err, WeldGap::FaceBeyondToe);
    let met = err.site().and_then(|s| s.at).unwrap();
    assert!((met.z - 12.0).abs() < 1e-6, "{met:?}");
    blend
        .toe_normals_clear_except(&k, &mut part, legs, &[], &|p: Point3| p.z < 12.5)
        .unwrap();
}

/// The bound on a sagitta enclosed over a whole joint (`FootBlend::bound_over`) is no more
/// than the bound read at any parameter of it, and within a ten-thousandth of their least:
/// round the T-joint and a rod on a plate, concave and convex, against the least of 2001
/// parameters. On a branch off the main tube's axis a check station is not made at these
/// legs, and no bound is proved. Prints the lower end, that least and the time.
#[test]
fn the_bound_enclosed_over_a_joint_is_below_the_bound_at_every_parameter() {
    let offset = [
        Tube {
            o: Point3::new(0.0, 0.0, -60.0),
            d: Vec3::new(0.0, 0.0, 1.0),
            r: 20.0,
            len: 120.0,
        },
        Tube {
            o: Point3::new(0.0, 6.0, 0.0),
            d: Vec3::new(1.0, 0.0, 0.3).unitize().unwrap(),
            r: 10.0,
            len: 60.0,
        },
    ];
    let mut parts: Vec<(&str, Kernel, Brep, EdgeId)> = Vec::new();
    for (what, pair) in [
        ("tee", branch_on_main(10.0, Vec3::new(1.0, 0.0, 0.0))),
        ("offset branch", offset),
    ] {
        let mut k = kernel();
        let (part, joints) = tubes(&mut k, &pair);
        parts.push((what, k, part, joints[0]));
    }
    {
        let mut k = kernel();
        let plate = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 100.0, 100.0, 10.0).unwrap();
        let rod = create_cylinder(&mut k, Point3::new(50.0, 50.0, 10.0), 15.0, 40.0).unwrap();
        let part = boolean_union(&mut k, plate, rod).unwrap();
        let joint = pick(&k, &part, [65.0, 50.0, 10.0]);
        parts.push(("rod", k, part, joint));
    }
    let legs = [4.0; 2];
    for (what, k, part, joint) in parts {
        let blend = FootBlend::of_edge(&k, &part, joint, None).unwrap();
        let (lo, hi) = (blend.interval().min(), blend.interval().max());
        for h in [-1.0, 1.0] {
            let started = std::time::Instant::now();
            let enclosed = blend.bound_over(&k, legs, h, [lo, hi]).unwrap();
            let took = started.elapsed();
            let least = (0..=2000)
                .filter_map(|i| {
                    let t = lo + (hi - lo) * f64::from(i) / 2000.0;
                    blend.bound_at(&k, t, legs, h).unwrap()
                })
                .fold(f64::INFINITY, f64::min);
            println!("{what}, sagitta {h}: enclosed {enclosed:?}, least of 2001 parameters {least}, {took:?}");
            if let Ok((lower, _)) = enclosed {
                // the lower end is below the bound at every parameter; the reference is
                // `bound_at` in floats at 2001 of them, a few last places off the bound
                // there either way, so the comparison leaves it 1e-12 of itself
                assert!(
                    lower <= least * (1.0 + 1e-12),
                    "{what} {h}: {lower} above {least}"
                );
                // (within a ten-thousandth of the least bound; the 2001 parameters' least is
                // itself a little above it)
                assert!(
                    lower >= least * (1.0 - 2e-4),
                    "{what} {h}: {lower} far below {least}"
                );
            }
            assert!(
                enclosed.is_ok() || what == "offset branch",
                "{what}: {enclosed:?}"
            );
        }
    }
}

/// A sagitta too large for several joints of one call is refused with the smallest sagitta
/// that fits over all of them, whichever joint comes first: two branches of different size on
/// one main tube, each joint alone naming its own depth, both together the least of the two,
/// and at exactly that depth both beads build, in either order.
#[test]
fn a_sagitta_too_large_for_several_joints_is_refused_with_the_smallest_fit() {
    let mut k = kernel();
    let [main, _] = branch_on_main(10.0, Vec3::new(1.0, 0.0, 0.0));
    let x = Tube {
        o: Point3::new(0.0, 0.0, -30.0),
        d: Vec3::new(1.0, 0.0, 0.0),
        r: 10.0,
        len: 60.0,
    };
    let y = Tube {
        o: Point3::new(0.0, 0.0, 25.0),
        d: Vec3::new(0.0, 1.0, 0.0),
        r: 8.0,
        len: 60.0,
    };
    let (mut part, joints) = tubes(&mut k, &[main, x, y]);
    assert_eq!(joints.len(), 2);
    let size = ChamferSize::Distances([4.0; 2]);
    let mut bead = |edges: &[EdgeId], h: f64| {
        let sizes = vec![size; edges.len()];
        weld_bead_body(&mut k, &mut part, edges, &sizes, h, &[], &[], SQUARE)
    };
    // a depth of 1.3 is too deep for every joint here: each call has to be refused, and with
    // a depth
    let depth = |edges: &[EdgeId], made: Result<Brep, SolidError>| {
        let Err(refused) = made else {
            panic!("{edges:?} was built at a depth of 1.3");
        };
        match refused.fit() {
            Some(fit) if fit.measure == FitMeasure::Sagitta => fit.size,
            _ => panic!("{edges:?} refused without a depth: {refused}"),
        }
    };
    let alone: Vec<f64> = joints
        .iter()
        .map(|&e| depth(&[e], bead(&[e], -1.3)))
        .collect();
    let least = alone.iter().copied().fold(f64::INFINITY, f64::min);
    let back = [joints[1], joints[0]];
    for edges in [&joints[..], &back[..]] {
        let together = depth(edges, bead(edges, -1.3));
        println!("joints alone {alone:?}, together {together}");
        assert!(
            (together - least).abs() <= 1e-9 * least,
            "{together} against {alone:?}"
        );
        if let Err(refused) = bead(edges, -together) {
            panic!("refused at the depth named, {together}: {refused:?}");
        }
    }
}

/// Two spans round the T-joint (a stitch): one body of two lumps, each span its section face,
/// a strip on each tube and two square end caps (10 faces), sound; each section face keeps
/// both spans and the square ends in its definition; the tubes are unchanged.
#[test]
fn spans_round_a_tube_joint_are_one_body_of_lumps() {
    let mut k = kernel();
    let (mut part, joints) = tubes(&mut k, &branch_on_main(10.0, Vec3::new(1.0, 0.0, 0.0)));
    let before = smb(&k, &part);
    let size = ChamferSize::Distances([4.0; 2]);
    let spans = BeadSpan::along(&[(0.1, 0.4), (0.6, 0.9)]).unwrap();
    let mut body = weld_bead_body(
        &mut k,
        &mut part,
        &joints,
        &[size],
        1.0,
        &[],
        &spans,
        SQUARE,
    )
    .unwrap();
    assert!(smb(&k, &part) == before, "the tubes changed");
    assert_eq!(body.face_list().len(), 10);
    assert_sound(&mut k, &mut body, "two spans round the joint");
    let found = foot_faces(&body);
    assert_eq!(found.len(), 2);
    for (_, s) in found {
        let def = s.procedural_blend().unwrap().foot_blend().unwrap();
        assert_eq!(def.spans().len(), 2);
        let [a, b] = def.interval();
        assert!(def.spans().iter().any(|[s, t]| *s <= a && b <= *t));
    }
    // the stitch is less than the whole bead, and more than the spans' share of it
    let mut whole =
        weld_bead_body(&mut k, &mut part, &joints, &[size], 1.0, &[], &[], SQUARE).unwrap();
    let (got, all) = (
        volume_to(&k, &mut body, 1e-5),
        volume_to(&k, &mut whole, 1e-5),
    );
    assert!(got < all && got > 0.4 * all, "{got} of {all}");
}

/// Spans that meet at a closed joint's seam are one piece: round the rod on its plate, the
/// span from the joint's start to 0.25 and the span from 0.75 to its end are a half turn
/// across the seam, with a cap at 0.25 and at 0.75 and none at the seam (8 faces: two section
/// faces, a strip on each support under each, two caps; with caps at the seam they were two
/// lumps of 5 faces that met cap to cap). Two spans that do not reach the seam stay two lumps
/// (10 faces). Either way the body is sound and has the half turn's volume, each section face
/// keeps both spans, and the part's file is unchanged.
#[test]
fn spans_that_meet_at_a_closed_joint_s_seam_are_one_piece() {
    let mut k = kernel();
    let plate = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 100.0, 100.0, 10.0).unwrap();
    let rod = create_cylinder(&mut k, Point3::new(50.0, 50.0, 10.0), 15.0, 40.0).unwrap();
    let mut part = boolean_union(&mut k, plate, rod).unwrap();
    let joint = pick(&k, &part, [65.0, 50.0, 10.0]);
    let before = smb(&k, &part);
    let l = 6.0;
    let size = ChamferSize::Distances([l; 2]);
    // the leg triangle turned half way round the rod's axis, its centroid a third of a leg out
    let half = l * l / 2.0 * PI * (15.0 + l / 3.0);
    for (shares, faces) in [
        ([(0.0, 0.25), (0.75, 1.0)], 8_usize),
        ([(0.0, 0.25), (0.7, 0.95)], 10),
    ] {
        let spans = BeadSpan::along(&shares).unwrap();
        let mut body = weld_bead_body(
            &mut k,
            &mut part,
            &[joint],
            &[size],
            0.0,
            &[],
            &spans,
            SQUARE,
        )
        .unwrap();
        assert!(smb(&k, &part) == before, "{shares:?}: the part changed");
        assert_eq!(body.face_list().len(), faces, "{shares:?}");
        assert_sound(&mut k, &mut body, "two spans round the rod");
        let found = foot_faces(&body);
        assert_eq!(found.len(), 2, "{shares:?}");
        for (_, s) in found {
            let def = s.procedural_blend().unwrap().foot_blend().unwrap();
            assert_eq!(def.spans().len(), 2, "{shares:?}");
        }
        let got = volume_to(&k, &mut body, 1e-5);
        assert!((got - half).abs() < 1e-3 * half, "{shares:?}: {got} {half}");
    }
}

/// The weld's bead with `ends` over the span `(0.1, 0.6)` of the plates' 90-degree corner,
/// legs `SETBACK`, sagitta `h`: the body, after the part is checked unchanged.
fn plate_ends(k: &mut Kernel, h: f64, ends: [BeadEnd; 2]) -> Brep {
    let (mut b, at) = corner(k, FRAC_PI_2);
    let edge = pick(k, &b, at);
    let before = smb(k, &b);
    let size = ChamferSize::Distances([SETBACK; 2]);
    let spans = BeadSpan::along(&[(0.1, 0.6)]).unwrap();
    let body = weld_bead_body(k, &mut b, &[edge], &[size], h, &[], &spans, ends).unwrap();
    assert!(smb(k, &b) == before, "the corner changed");
    body
}

/// The bead's height over the 90-degree corner's edge, along the direction to the chord's
/// middle, and its reach from the edge, legs `SETBACK`, sagitta `h`: the chord's middle is
/// `SETBACK / sqrt 2` up, the apex `h` more; a concave arc's highest points are its feet; the
/// farthest points from the edge are the feet (here `|h|` stays under `SETBACK (1 - 1/sqrt
/// 2)`).
fn plate_height_reach(h: f64) -> (f64, f64) {
    let middle = SETBACK * std::f64::consts::FRAC_1_SQRT_2;
    (middle + h.max(0.0), SETBACK)
}

/// The length of a shaped end's zone along the leader, from its tip to where the whole section
/// stands (the plates' edge is straight).
fn zone_length(
    def: &solidcore::blend::foot_blend::FootBlendDefinition,
    r: solidcore::blend::foot_blend::FootRamp,
) -> f64 {
    let leader = def.blend().unwrap().leader().clone();
    let at = |t: f64| leader.evaluate_point(t).unwrap();
    at(r.full).distance(at(r.tip))
}

/// A tapered end is a leg law: over a zone as long as the bead is high the legs and the
/// sagitta fall in a straight line to nothing at the tip, so the section is the whole one
/// scaled by `x` (its area by `x^2`) and the zone holds a third of its prism, `A L / 3`. Two
/// tapers on a 50 mm span keep `A (50 - 4 L / 3)` (to 1e-11 measured: the feet run straight,
/// which the net's cubics hold exactly): chord, convex and concave, on the plates.
/// The body is sound, the corner unchanged, and every section face keeps its definition (the
/// zones with their leg law). A zone's net is sampled, not proved: its definition says so
/// (uncertified); the middle face's is certified.
#[test]
fn a_tapered_end_shrinks_the_section_to_the_tip_over_the_bead_height() {
    use solidcore::blend::foot_blend::FootRamp;
    for h in [0.0, 1.0, -1.0] {
        let mut k = kernel();
        let mut body = plate_ends(&mut k, h, [BeadEnd::Taper; 2]);
        assert_sound(&mut k, &mut body, &format!("tapered h {h}"));
        let area = section_area(SETBACK, FRAC_PI_2, h);
        let (height, _) = plate_height_reach(h);
        let want = area * (0.5 * LENGTH - 4.0 * height / 3.0);
        let got = volume_to(&k, &mut body, 1e-8);
        assert!(
            ((got - want) / want).abs() <= 1e-5,
            "h {h}: {got} against {want}"
        );
        let found = foot_faces(&body);
        assert_eq!(found.len(), 3, "h {h}: two zones and the middle");
        let mut zones = 0;
        for (_, s) in &found {
            let def = s.procedural_blend().unwrap().foot_blend().unwrap();
            let Some(r): Option<FootRamp> = def.ramp() else {
                assert!(!def.is_uncertified(), "h {h}: the middle face");
                continue;
            };
            zones += 1;
            assert!(def.is_uncertified(), "h {h}: a zone's face");
            assert_eq!(r.shape, BeadEnd::Taper, "h {h}");
            let long = zone_length(def, r);
            assert!(
                (long - height).abs() <= 1e-6,
                "h {h}: a zone of {long} not {height}"
            );
        }
        assert_eq!(zones, 2, "h {h}");
    }
}

/// On unequal legs the bead's height is square to its face, not along the line to the face's
/// middle: legs 6 and 10 on a right angle stand 60 / sqrt(6^2 + 10^2) high, so two tapers on a
/// 50 mm span keep `30 (50 - 4 L / 3)` with that `L`, whichever face has the longer leg.
#[test]
fn a_taper_on_unequal_legs_is_as_long_as_the_bead_is_high() {
    let height = 60.0 / 136.0_f64.sqrt();
    let want = 30.0 * (0.5 * LENGTH - 4.0 * height / 3.0);
    for legs in [[6.0, 10.0], [10.0, 6.0]] {
        let mut k = kernel();
        let (mut b, at) = corner(&mut k, FRAC_PI_2);
        let edge = pick(&k, &b, at);
        let size = ChamferSize::Distances(legs);
        let spans = BeadSpan::along(&[(0.1, 0.6)]).unwrap();
        let ends = [BeadEnd::Taper; 2];
        let mut body =
            weld_bead_body(&mut k, &mut b, &[edge], &[size], 0.0, &[], &spans, ends).unwrap();
        assert_sound(&mut k, &mut body, &format!("tapered legs {legs:?}"));
        let got = volume_to(&k, &mut body, 1e-8);
        assert!(
            ((got - want) / want).abs() <= 1e-5,
            "legs {legs:?}: {got} against {want}"
        );
        let mut zones = 0;
        for (_, s) in foot_faces(&body) {
            let def = s.procedural_blend().unwrap().foot_blend().unwrap();
            if let Some(r) = def.ramp() {
                zones += 1;
                let long = zone_length(def, r);
                assert!(
                    (long - height).abs() <= 1e-6,
                    "legs {legs:?}: a zone of {long} not {height}"
                );
            }
        }
        assert_eq!(zones, 2, "legs {legs:?}");
    }
}

/// A tapered end of a face of two halves shrinks both halves with the legs, by one share: the
/// section stays the whole one scaled about the root (no half flips its side), so two tapers on
/// a 50 mm span keep `A (50 - 4 L / 3)` as an arc's do, `A` the two halves' section area and `L`
/// the bead's height (the chord's middle, plus the convex half's rise over its half-chord).
/// The body is sound (a face per half, six section faces), and each section face keeps the two
/// halves and which it is (the zones with their leg law, each as long as the bead is high).
#[test]
fn a_tapered_two_half_bead_shrinks_both_halves() {
    use solidcore::blend::foot_blend::{close_bead_body, BeadWeld, WELD_FIT_TOLERANCE};
    let face = BeadFace::Halves([0.6, -0.4]);
    let tol = WELD_FIT_TOLERANCE;
    let mut k = kernel();
    let (b, at) = corner(&mut k, FRAC_PI_2);
    let edge = pick(&k, &b, at);
    let before = smb(&k, &b);
    let blend = FootBlend::of_edge(&k, &b, edge, None).unwrap();
    let (lo, hi) = (blend.interval().min(), blend.interval().max());
    let span = [lo + 0.1 * (hi - lo), lo + 0.6 * (hi - lo)];
    let (legs, ends) = ([SETBACK; 2], [BeadEnd::Taper; 2]);
    let mut body = Brep::new_with_infinite_region().unwrap();
    body.set_editing_enabled(true);
    let made = blend
        .add_span(&mut k, &mut body, legs, face, tol, span, ends)
        .unwrap();
    close_bead_body(&mut k, &mut body, tol).unwrap();
    let weld = BeadWeld {
        legs,
        face,
        spans: vec![span],
        ends,
        tol,
    };
    blend.define_faces(&mut body, &made, &weld).unwrap();
    assert!(smb(&k, &b) == before, "the corner changed");
    assert_sound(&mut k, &mut body, "the tapered two-half bead");
    let chamfer = ChamferDefinition::new(ChamferSize::Distances(legs), FRAC_PI_2).unwrap();
    let area = section_area_of(&chamfer, face);
    let height = SETBACK * std::f64::consts::FRAC_1_SQRT_2 + 0.6;
    let want = area * (0.5 * LENGTH - 4.0 * height / 3.0);
    let got = volume_to(&k, &mut body, 1e-8);
    assert!(((got - want) / want).abs() <= 1e-5, "{got} against {want}");
    let found = foot_faces(&body);
    assert_eq!(found.len(), 6, "two zones and the middle, a face per half");
    let mut zones = 0;
    for (_, s) in &found {
        let def = s.procedural_blend().unwrap().foot_blend().unwrap();
        assert_eq!(def.face(), face);
        assert!(def.half().is_some());
        if let Some(r) = def.ramp() {
            zones += 1;
            let long = zone_length(def, r);
            assert!(
                (long - height).abs() <= 1e-6,
                "a zone of {long} not {height}"
            );
        }
    }
    assert_eq!(zones, 4, "two zones, a face per half");
}

/// A rounded end of a face of two halves shrinks both halves with the legs, as a tapered one
/// does: a round over the bead's reach `R` (the feet, `SETBACK` from the edge: each half's
/// farthest point is nearer), so two rounds on a 50 mm span keep `A (50 - 2 R / 3)`, `A` the two
/// halves' section area. The body is sound (a face per half, six section faces), and each
/// section face keeps the two halves and which it is (the zones with their leg law, each as long
/// as the reach).
#[test]
fn a_rounded_two_half_bead_shrinks_both_halves() {
    use solidcore::blend::foot_blend::{close_bead_body, BeadWeld, WELD_FIT_TOLERANCE};
    let face = BeadFace::Halves([0.6, -0.4]);
    let tol = WELD_FIT_TOLERANCE;
    let mut k = kernel();
    let (b, at) = corner(&mut k, FRAC_PI_2);
    let edge = pick(&k, &b, at);
    let before = smb(&k, &b);
    let blend = FootBlend::of_edge(&k, &b, edge, None).unwrap();
    let (lo, hi) = (blend.interval().min(), blend.interval().max());
    let span = [lo + 0.1 * (hi - lo), lo + 0.6 * (hi - lo)];
    let (legs, ends) = ([SETBACK; 2], [BeadEnd::Round; 2]);
    let mut body = Brep::new_with_infinite_region().unwrap();
    body.set_editing_enabled(true);
    let made = blend
        .add_span(&mut k, &mut body, legs, face, tol, span, ends)
        .unwrap();
    close_bead_body(&mut k, &mut body, tol).unwrap();
    let weld = BeadWeld {
        legs,
        face,
        spans: vec![span],
        ends,
        tol,
    };
    blend.define_faces(&mut body, &made, &weld).unwrap();
    assert!(smb(&k, &b) == before, "the corner changed");
    assert_sound(&mut k, &mut body, "the rounded two-half bead");
    let chamfer = ChamferDefinition::new(ChamferSize::Distances(legs), FRAC_PI_2).unwrap();
    let area = section_area_of(&chamfer, face);
    let reach = SETBACK;
    let want = area * (0.5 * LENGTH - 2.0 * reach / 3.0);
    let got = volume_to(&k, &mut body, 1e-8);
    assert!(((got - want) / want).abs() <= 1e-4, "{got} against {want}");
    let found = foot_faces(&body);
    assert_eq!(found.len(), 6, "two zones and the middle, a face per half");
    let mut zones = 0;
    for (_, s) in &found {
        let def = s.procedural_blend().unwrap().foot_blend().unwrap();
        assert_eq!(def.face(), face);
        assert!(def.half().is_some());
        if let Some(r) = def.ramp() {
            zones += 1;
            assert_eq!(r.shape, BeadEnd::Round);
            let long = zone_length(def, r);
            assert!((long - reach).abs() <= 1e-6, "a zone of {long} not {reach}");
        }
    }
    assert_eq!(zones, 4, "two zones, a face per half");
}

/// Unequal legs (4 and 6) under a face of two halves: each foot at its own leg from the root,
/// and the halves meet on the chord's middle, at the section's middle point and, at the joint's
/// ends (stations) and between them, on the section face's middle column.
#[test]
fn unequal_legs_with_two_halves_meet_on_the_chord_middle() {
    use solidcore::blend::foot_blend::WELD_FIT_TOLERANCE;
    let (face, legs) = (BeadFace::Halves([0.4, -0.3]), [4.0, 6.0]);
    let mut k = kernel();
    let (b, at) = corner(&mut k, FRAC_PI_2);
    let edge = pick(&k, &b, at);
    let blend = FootBlend::of_edge(&k, &b, edge, None).unwrap();
    let (lo, hi) = (blend.interval().min(), blend.interval().max());
    let net = blend
        .section_face(&k, legs, face, WELD_FIT_TOLERANCE)
        .unwrap();
    for (f, within) in [(0.0, 1e-9), (0.37, WELD_FIT_TOLERANCE), (1.0, 1e-9)] {
        let t = lo + f * (hi - lo);
        let s = blend.station(&k, t, legs, None).unwrap();
        for (foot, leg) in s.feet.iter().zip(legs) {
            assert!(
                (foot.distance(s.root) - leg).abs() <= 1e-9,
                "f {f}: a foot {} from the root, not {leg}",
                foot.distance(s.root)
            );
        }
        let m = s.feet[0] + (s.feet[1] - s.feet[0]) * 0.5;
        let section = blend.end_section(&k, t, legs, face).unwrap();
        let off = section.evaluate_point(0.5).unwrap().distance(m);
        assert!(off <= 1e-9, "f {f}: the section's middle {off} off");
        let p = net
            .evaluate_point(&k, solidcore::math::Point2::new(t, 0.5))
            .unwrap();
        assert!(
            p.distance(m) <= within,
            "f {f}: the face's middle column {} off",
            p.distance(m)
        );
    }
}

/// A rounded end is a leg law over one bead reach `R`: the share `sin(theta)` with the zone's
/// fraction from the tip `x = 1 - cos(theta)`, so on the plates each toe at its distance `d`
/// from the edge, `(1 - x) R` back from where the zone starts, keeps `d^2 + ((1 - x) R)^2 =
/// R^2` (legs `R`: the toes' outline is a round of the reach). Checked on the section face's
/// sides at 11 points of each zone, to the fit tolerance (sampled, the net's fit). The zone
/// holds `2 A R / 3`, so two rounds on a 50 mm span keep `A (50 - 2 R / 3)`, to the fit's
/// share of the section (within 0.01 %; 0.005 % measured).
#[test]
fn a_rounded_end_shrinks_the_section_to_the_tip_in_a_round() {
    use solidcore::blend::foot_blend::WELD_FIT_TOLERANCE;
    for h in [0.0, 1.0] {
        let mut k = kernel();
        let mut body = plate_ends(&mut k, h, [BeadEnd::Round; 2]);
        assert_sound(&mut k, &mut body, &format!("rounded h {h}"));
        let (_, reach) = plate_height_reach(h);
        let mut zones = 0;
        for (_, s) in foot_faces(&body) {
            let def = s.procedural_blend().unwrap().foot_blend().unwrap();
            let Some(r) = def.ramp() else { continue };
            zones += 1;
            assert_eq!(r.shape, BeadEnd::Round, "h {h}");
            assert!((zone_length(def, r) - reach).abs() <= 1e-6, "h {h}");
            let full = def
                .blend()
                .unwrap()
                .leader()
                .evaluate_point(r.full)
                .unwrap();
            let net = def.rebuild(&k).unwrap();
            for i in 0..=10 {
                let t = r.tip + (r.full - r.tip) * f64::from(i) / 10.0;
                for v in [0.0, 1.0] {
                    let toe = net.evaluate_point(solidcore::geom::vector2d::Point2::new(t, v));
                    let toe = toe.unwrap();
                    let d = det::hypot(toe.x, toe.y);
                    let back = (full.z - toe.z).abs();
                    assert!(
                        ((d * d + back * back).sqrt() - reach).abs() <= 2.0 * WELD_FIT_TOLERANCE,
                        "h {h} t {t} v {v}: toe {d} at {back} back, not on the round"
                    );
                }
            }
        }
        assert_eq!(zones, 2, "h {h}");
        let area = section_area(SETBACK, FRAC_PI_2, h);
        let want = area * (0.5 * LENGTH - 2.0 * reach / 3.0);
        let got = volume_to(&k, &mut body, 1e-8);
        assert!(
            ((got - want) / want).abs() <= 1e-4,
            "h {h}: {got} against {want}"
        );
    }
}

/// A shaped end's face is written as its record with its leg law (absent from the other
/// faces' records), read back and rebuilt; a changed leg law is refused: the shape swapped or
/// dropped (the net is not that law's), the tip moved off the face's piece (the structural
/// check). At a sagitta of 1, and at `0.35 SETBACK`: between the plates that is above the
/// overhang bound a curved joint would take (`0.29 SETBACK`) and below the planar bead's
/// (`1.7 SETBACK`), so the rebuild has to know the joint as the build did.
#[test]
fn a_shaped_end_rebuilds_from_its_record_and_a_changed_leg_law_is_refused() {
    for h in [1.0, 0.35 * SETBACK] {
        a_shaped_end_rebuilds_at(h);
    }
}

/// [`a_shaped_end_rebuilds_from_its_record_and_a_changed_leg_law_is_refused`] at sagitta `h`.
fn a_shaped_end_rebuilds_at(h: f64) {
    use solidcore::surface::procedural_blend::convert::{foot_blend_rebuild, foot_blend_to_record};
    use solidcore::surface::procedural_blend::record::{BeadEndRecord, FootBlendRecord};
    let mut k = kernel();
    let body = plate_ends(&mut k, h, [BeadEnd::Taper, BeadEnd::Round]);
    drop(k);
    let k = kernel();
    let mut shaped = 0;
    for (_, s) in foot_faces(&body) {
        let rec = foot_blend_to_record(&k, &s).unwrap();
        let json = serde_json::to_string(&rec).unwrap();
        assert_eq!(json.contains("\"ramp\""), rec.ramp.is_some());
        let back: FootBlendRecord = serde_json::from_str(&json).unwrap();
        assert_eq!(back, rec);
        let rebuilt = foot_blend_rebuild(&k, &back)
            .unwrap_or_else(|e| panic!("h {h}: the record did not rebuild: {e:?}"));
        let def = rebuilt.procedural_blend().unwrap().foot_blend().unwrap();
        let Some(ramp) = rec.ramp else { continue };
        shaped += 1;
        assert!(def.ramp().is_some());
        let mut swapped = rec.clone();
        swapped.ramp = Some(
            solidcore::surface::procedural_blend::record::FootRampRecord {
                end: if ramp.end == BeadEndRecord::Taper {
                    BeadEndRecord::Round
                } else {
                    BeadEndRecord::Taper
                },
                ..ramp
            },
        );
        assert!(
            foot_blend_rebuild(&k, &swapped).is_err(),
            "h {h}: the shape swapped"
        );
        let mut dropped = rec.clone();
        dropped.ramp = None;
        assert!(
            foot_blend_rebuild(&k, &dropped).is_err(),
            "h {h}: the law dropped"
        );
        let mut moved = rec.clone();
        moved.ramp = Some(
            solidcore::surface::procedural_blend::record::FootRampRecord {
                tip: ramp.tip + 0.5 * (ramp.full - ramp.tip),
                ..ramp
            },
        );
        assert!(
            foot_blend_rebuild(&k, &moved).is_err(),
            "h {h}: the tip moved"
        );
    }
    assert_eq!(shaped, 2, "h {h}");
}

/// The refusal of a span too short for its two shaped ends: invalid input, with that reason
/// (not a station or a stitch that failed later).
fn assert_span_too_short(err: &SolidError, what: &str) {
    assert_eq!(err.kind(), ErrorKind::InvalidInput, "{what}: {err:?}");
    assert!(
        format!("{err:?}").contains("a span shorter than its two ends need"),
        "{what}: {err:?}"
    );
}

/// A sagitta too large on a span with shaped ends names a fit only where the span is long
/// enough for its ends at that fit (#23931): a taper's zone is the bead's height, which the
/// sagitta sets. Between the plates (square corner, legs 5: the chord 3.54 from the root, the
/// convex bound 3.54 tan 67.5 deg = 8.54, so the bead 12.07 high at its fit and two tapers
/// 24.1 long): on a span 15 long a convex sagitta of 20 is refused for the span's length,
/// not for a sagitta whose retry the span would refuse; on a span 40 long it is refused for
/// its sagitta, with the fit, and the retry at the fit builds. The plates do not change.
#[test]
fn a_sagitta_fit_is_named_only_where_the_span_holds_its_ends_at_it() {
    let mut k = kernel();
    let (mut b, at) = corner(&mut k, FRAC_PI_2);
    let before = smb(&k, &b);
    let edge = pick(&k, &b, at);
    let size = ChamferSize::Distances([SETBACK; 2]);
    let ends = [BeadEnd::Taper; 2];
    let short = BeadSpan::along(&[(0.4, 0.55)]).unwrap();
    let err = weld_bead_body(&mut k, &mut b, &[edge], &[size], 20.0, &[], &short, ends)
        .err()
        .unwrap_or_else(|| panic!("a sagitta of 20 was built on a span 15 long"));
    assert_span_too_short(&err, "a span 15 long, a sagitta of 20");
    let long = BeadSpan::along(&[(0.3, 0.7)]).unwrap();
    let err = weld_bead_body(&mut k, &mut b, &[edge], &[size], 20.0, &[], &long, ends)
        .err()
        .unwrap_or_else(|| panic!("a sagitta of 20 was built on a span 40 long"));
    let fit = err
        .fit()
        .filter(|f| matches!(f.measure, FitMeasure::Sagitta))
        .unwrap_or_else(|| panic!("a span 40 long: {err:?}"));
    assert!(fit.size < 20.0, "{fit:?}");
    weld_bead_body(&mut k, &mut b, &[edge], &[size], fit.size, &[], &long, ends)
        .unwrap_or_else(|e| panic!("the retry at {}: {e:?}", fit.size));
    assert!(smb(&k, &b) == before, "the plates changed");
}

/// Shaped ends on any joint, one entry point: round the T-joint, two spans each with a taper
/// at its start and a round at its end make one sound body (three section faces a span, the
/// zones with their leg laws), less than the square-ended spans and more than half of them;
/// chord and convex. A span too short for its ends is refused, on the tubes and the plates.
/// Neither part changes.
#[test]
fn shaped_ends_are_built_round_a_tube_and_short_spans_are_refused() {
    let ends = [BeadEnd::Taper, BeadEnd::Round];
    let spans = BeadSpan::along(&[(0.1, 0.4), (0.6, 0.9)]).unwrap();
    for h in [0.0, 1.0] {
        let mut k = kernel();
        let (mut part, joints) = tubes(&mut k, &branch_on_main(10.0, Vec3::new(1.0, 0.0, 0.0)));
        let before = smb(&k, &part);
        let size = ChamferSize::Distances([4.0; 2]);
        let mut body =
            weld_bead_body(&mut k, &mut part, &joints, &[size], h, &[], &spans, ends).unwrap();
        assert!(smb(&k, &part) == before, "h {h}: the tubes changed");
        assert_sound(
            &mut k,
            &mut body,
            &format!("shaped spans round the tube, h {h}"),
        );
        let found = foot_faces(&body);
        assert_eq!(found.len(), 6, "h {h}");
        let shaped = found
            .iter()
            .filter(|(_, s)| {
                s.procedural_blend()
                    .and_then(|b| b.foot_blend())
                    .is_some_and(|d| d.ramp().is_some())
            })
            .count();
        assert_eq!(shaped, 4, "h {h}");
        let mut square =
            weld_bead_body(&mut k, &mut part, &joints, &[size], h, &[], &spans, SQUARE).unwrap();
        let (got, full) = (
            volume_to(&k, &mut body, 1e-5),
            volume_to(&k, &mut square, 1e-5),
        );
        assert!(got < full && got > 0.5 * full, "h {h}: {got} of {full}");
        let short = BeadSpan::along(&[(0.5, 0.52)]).unwrap();
        let err = weld_bead_body(&mut k, &mut part, &joints, &[size], h, &[], &short, ends)
            .err()
            .unwrap_or_else(|| panic!("h {h}: a short span round the tube was built"));
        assert_span_too_short(&err, &format!("round the tube, h {h}"));
        assert!(smb(&k, &part) == before, "h {h}: the tubes changed");
    }
    let mut k = kernel();
    let (mut b, at) = corner(&mut k, FRAC_PI_2);
    let edge = pick(&k, &b, at);
    let size = ChamferSize::Distances([SETBACK; 2]);
    let short = BeadSpan::along(&[(0.5, 0.52)]).unwrap();
    for e in [BeadEnd::Taper, BeadEnd::Round] {
        let err = weld_bead_body(&mut k, &mut b, &[edge], &[size], 1.0, &[], &short, [e; 2])
            .err()
            .unwrap_or_else(|| panic!("{e:?}: a 2 mm span was built"));
        assert_span_too_short(&err, &format!("between the plates, {e:?}"));
    }
}

/// A moved bead keeps its motion: each section face's surface turned and moved still
/// re-checks against its definition (the motion replayed on the rebuilt net), and names no
/// support (its supports stay where the bead was made, as a section blend's has none). A
/// scale, uniform or not, and a mirror move the face without its definition: its legs,
/// sagitta and bound are not the moved net's (a mirrored part with a bead still moves). A
/// scale of 1 within rounding (1e-12; 1 + 1e-11 is a scale) is no scale: `transform_matrix`
/// passes the lengths of a rotation's rows, 1 to the last digit or so, and the bead's body
/// turned and moved by it keeps its foot faces, each still its definition's.
#[test]
fn a_moved_bead_keeps_its_motion_and_a_scale_or_mirror_leaves_its_definition() {
    let mut k = kernel();
    let (mut b, at) = corner(&mut k, FRAC_PI_2);
    let edge = pick(&k, &b, at);
    let size = ChamferSize::Distances([SETBACK; 2]);
    // the whole edge named: the foot blend's bead (none named: the planar bead's)
    let body = weld_bead_body(&mut k, &mut b, &[edge], &[size], 1.0, &[], WHOLE, SQUARE).unwrap();
    let mut turn = Axis2Placement::IDENTITY;
    turn.rotate_about_axis(0.7, Vec3::new(1.0, 2.0, 2.0) * (1.0 / 3.0));
    turn.translate(Vec3::new(5.0, -3.0, 7.0));
    let found = foot_faces(&body);
    let count = found.len();
    assert!(!found.is_empty());
    for (_, made) in found {
        for rigid in [
            None,
            Some(Vec3::new(1.0, 1.0, 1.0)),
            Some(Vec3::new(1.0, 1.0, 0.9999999999999999)),
        ] {
            let mut moved = made.clone();
            moved.transform(&k, &turn, rigid).unwrap();
            let def = moved.procedural_blend().unwrap();
            assert!(def.support(0).is_none() && def.support(1).is_none());
            assert!(def.foot_blend().is_some_and(|d| d.support(0).is_some()));
            assert!(
                def.recertify(&k).is_ok(),
                "a moved face is no longer its definition's"
            );
        }
        for scale in [
            Vec3::new(2.0, 2.0, 2.0),
            Vec3::new(1.0, 2.0, 1.0),
            Vec3::new(-1.0, 1.0, 1.0),
            Vec3::new(1.0, 1.0, 1.0 + 1e-11),
        ] {
            let mut left = made.clone();
            left.transform(&k, &turn, Some(scale)).unwrap();
            assert!(
                left.procedural_blend().is_none(),
                "{scale:?} kept the definition"
            );
        }
    }
    // the body, by a turn of 0.01 about (1, 2, 2) / 3 and a move: the matrix's rows are the
    // images of x, y and z, and their lengths, which the transform takes as the scale, are 1
    // to rounding only
    let (s, c) = det::sin_cos(0.01_f64);
    let (x, y, z, v) = (1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0, 1.0 - c);
    let matrix = [
        [c + v * x * x, v * x * y + s * z, v * x * z - s * y, 0.0],
        [v * x * y - s * z, c + v * y * y, v * y * z + s * x, 0.0],
        [v * x * z + s * y, v * y * z - s * x, c + v * z * z, 0.0],
        [5.0, -3.0, 7.0, 1.0],
    ];
    let mut body = body;
    transform_matrix(&mut k, &mut body, &matrix, true).unwrap();
    let kept = foot_faces(&body);
    assert_eq!(kept.len(), count, "a turned bead lost a definition");
    for (_, face) in kept {
        let def = face.procedural_blend().unwrap();
        assert!(
            def.recertify(&k).is_ok(),
            "a turned face is no longer its definition's"
        );
    }
}

/// An opening under a toe keeps the legs asked, wherever it lies and however long it is (#24180,
/// 24 Dec 2026): the arm cut back from 40 to 30 mm over a length of the edge, legs 35. A notch 1
/// wide between two of the stations (every 3.125 mm) and one with the station at z 50 in it give
/// the same body, as one 60 long and one that runs out at the edge's end do: the triangle
/// 35 x 35 / 2 along the 100, 61250 mm3. Each is told once, with a point of its rim. Cut back all
/// along, the toe is off its face at every place: refused before anything is built, naming the
/// face, with the leg that fits, 30 mm, which builds and tells of nothing. A weld over a span
/// inside the long opening is off all along too. The part is unchanged.
#[test]
fn an_opening_under_a_toe_keeps_the_legs_asked() {
    use solidcore::boolean::api_brep::boolean_difference;
    let mut k = kernel();
    let size = ChamferSize::Distances([35.0, 35.0]);
    let cut_back = |k: &mut Kernel, from: f64, to: f64| {
        let (b, at) = corner(k, FRAC_PI_2);
        let cut = create_box(k, Point3::new(30.0, -12.0, from), 15.0, 13.0, to - from).unwrap();
        let b = boolean_difference(k, b, cut).unwrap();
        let edge = pick(k, &b, at);
        (b, edge)
    };
    for (from, to) in [(51.0, 52.0), (49.5, 50.5), (20.0, 80.0), (60.0, 101.0)] {
        let (mut b, edge) = cut_back(&mut k, from, to);
        let before = smb(&k, &b);
        let (mut bead, notices) = bead_body_with_notices(
            &mut k,
            &mut b,
            &[edge],
            &[size],
            0.0,
            &[],
            &[],
            SQUARE,
            OutsideCorner::Wrap,
        )
        .unwrap_or_else(|e| panic!("z {from} to {to}: {e:?}"));
        assert!(smb(&k, &b) == before, "the part changed");
        let got = volume(&k, &mut bead);
        assert!(
            (got - 61_250.0).abs() <= 1e-9 * 61_250.0,
            "z {from} to {to}: {got}"
        );
        let [BeadNotice::ToeNotProved {
            joint: 0,
            at: Some(at),
        }] = notices[..]
        else {
            panic!("z {from} to {to}: {notices:?}");
        };
        assert!(
            (30.0 - 1e-6..=35.0).contains(&at.x) && (from - 1e-6..=to + 1e-6).contains(&at.z),
            "{at:?}"
        );
    }
    let (mut b, edge) = cut_back(&mut k, -1.0, 101.0);
    // 0.01 past the arm all along, where the proof's line lies on the arm's edge, and a hair more
    for leg in [30.01, 30.015] {
        let past = ChamferSize::Distances([leg, leg]);
        let err = weld_bead_body(&mut k, &mut b, &[edge], &[past], 0.0, &[], &[], SQUARE)
            .err()
            .unwrap();
        assert!(err.fit().unwrap().size <= 30.0 + 1e-3, "{leg}: {err}");
    }
    let (mut opened, inside) = cut_back(&mut k, 20.0, 80.0);
    let within = [BeadSpan::new(0.4, 0.6).unwrap()];
    for (b, edge, spans) in [(&mut b, edge, &[][..]), (&mut opened, inside, &within[..])] {
        let err = weld_bead_body(&mut k, b, &[edge], &[size], 0.0, &[], spans, SQUARE)
            .err()
            .unwrap();
        assert_eq!(err.kind(), ErrorKind::FilletTooLarge, "{err}");
        let fit = err.fit().unwrap();
        assert_eq!(fit.measure, FitMeasure::Leg, "{err}");
        assert!(fit.size > 29.9 && fit.size <= 30.0 + 1e-3, "{err}");
        assert!(err.site().is_some_and(|s| s.face.is_some()), "{err:?}");
        assert!(format!("{err:?}").contains("LegPastFace"), "{err:?}");
        let fits = ChamferSize::Distances([fit.size, fit.size]);
        let (_, notices) = bead_body_with_notices(
            &mut k,
            b,
            &[edge],
            &[fits],
            0.0,
            &[],
            spans,
            SQUARE,
            OutsideCorner::Wrap,
        )
        .unwrap();
        assert!(notices.is_empty(), "{notices:?}");
    }
}

/// The arm's own outer edge at a slant to the joint against a corner cut off it (#24180, 24 Dec 2026).
/// From 10 mm wide at one end to 38 at the other, legs 35: the toe is on the arm only inside that one
/// edge, so refused with the largest leg that fits along all of the weld, 10, from legs of 30 as well;
/// it builds and tells of nothing. With tapered ends the toe is on its way back to the joint at the narrow end:
/// the leg L that fits is 10 + 0.28 h at the taper's length h = 35 L / sqrt(L^2 + 35^2), 13.535.
/// The arm 40 wide with its corner cut off at 45 degrees, from 40 at z 90 to 30 at z 100: over most of
/// the weld the arm ends at 40, clear of the toe, so the cut is an opening. The legs of 35 stay, 61250
/// mm3, told once where the toe is past the cut, z 95 up.
#[test]
fn an_outer_edge_at_a_slant_gets_the_leg_that_fits_and_a_cut_corner_keeps_it() {
    use solidcore::boolean::api_brep::boolean_difference;
    let mut k = kernel();
    // the arm less the prism over the corners (z, x) given, 13 thick from y -12
    let cut = |k: &mut Kernel, corners: [[f64; 2]; 4]| {
        let (b, at) = corner(k, FRAC_PI_2);
        let point = |j: usize| Vec3::new(corners[j % 4][1], -12.0, corners[j % 4][0]);
        let sides =
            [0, 1, 2, 3].map(|j| Curve::from(create_line_segment(point(j), point(j + 1)).unwrap()));
        let sides: Vec<Option<&Curve>> = sides.iter().map(Some).collect();
        let off = create_linear_sweep(k, &sides, Vec3::new(0.0, 1.0, 0.0), 13.0, true).unwrap();
        let b = boolean_difference(k, b, off).unwrap();
        let edge = pick(k, &b, at);
        (b, edge)
    };
    let slant = [[-5.0, 8.6], [105.0, 39.4], [105.0, 60.0], [-5.0, 60.0]];
    let (mut b, edge) = cut(&mut k, slant);
    let both = [ChamferSize::Distances([35.0; 2])];
    let err = weld_bead_body(&mut k, &mut b, &[edge], &both, 0.0, &[], &[], SQUARE)
        .err()
        .unwrap();
    // the first leg along the slanted arm, the face the refusal names
    let arm = err.site().and_then(|s| s.face).unwrap().id();
    let along = [Some(pair_first(&b, edge, arm))];
    for (leg, ends, fits) in [
        (35.0, SQUARE, 10.0),
        (30.0, SQUARE, 10.0),
        (35.0, [BeadEnd::Taper; 2], 13.5346),
    ] {
        let size = ChamferSize::Distances([leg, 35.0]);
        let err = weld_bead_body(&mut k, &mut b, &[edge], &[size], 0.0, &along, &[], ends)
            .err()
            .unwrap();
        let fit = err.fit().unwrap().size;
        assert!((fit - fits).abs() < 1e-3, "legs of {leg}, {ends:?}: {err}");
        let (_, notices) = bead_body_with_notices(
            &mut k,
            &mut b,
            &[edge],
            &[ChamferSize::Distances([fit, 35.0])],
            0.0,
            &along,
            &[],
            ends,
            OutsideCorner::Wrap,
        )
        .unwrap_or_else(|e| panic!("refused at the leg named, {fit}: {e:?}"));
        assert!(notices.is_empty(), "{notices:?}");
    }
    let (mut b, edge) = cut(
        &mut k,
        [[85.0, 45.0], [105.0, 25.0], [105.0, 60.0], [85.0, 60.0]],
    );
    let (mut bead, notices) = bead_body_with_notices(
        &mut k,
        &mut b,
        &[edge],
        &both,
        0.0,
        &[],
        &[],
        SQUARE,
        OutsideCorner::Wrap,
    )
    .unwrap();
    let got = volume(&k, &mut bead);
    assert!((got - 61_250.0).abs() <= 1e-9 * 61_250.0, "{got}");
    let [BeadNotice::ToeNotProved { at: Some(at), .. }] = notices[..] else {
        panic!("{notices:?}");
    };
    assert!(at.z > 94.9 && at.x > 29.9 && at.x < 35.1, "{at:?}");
}

/// The bead over an opening unites with its part afterwards: the notch at z 49.5 to 50.5 of
/// [`an_opening_under_a_toe_keeps_the_legs_asked`]. Its foot lies on the arm but over the notch,
/// where it hangs free, so nothing is shared: one sound body of the part's volume and the bead's,
/// 35 x 35 / 2 along the 100 = 61250 mm3, with no edge left where the joint was.
#[test]
fn a_bead_over_an_opening_unites_with_its_part() {
    use solidcore::boolean::api_brep::boolean_difference;
    let mut k = kernel();
    let (b, at) = corner(&mut k, FRAC_PI_2);
    let notch = create_box(&mut k, Point3::new(30.0, -12.0, 49.5), 15.0, 13.0, 1.0).unwrap();
    let mut b = boolean_difference(&mut k, b, notch).unwrap();
    let edge = pick(&k, &b, at);
    let size = ChamferSize::Distances([35.0, 35.0]);
    let bead = weld_bead_body(&mut k, &mut b, &[edge], &[size], 0.0, &[], &[], SQUARE).unwrap();
    let want = volume(&k, &mut b) + 61_250.0;
    let mut both = boolean_union(&mut k, b, bead).unwrap();
    assert_sound(&mut k, &mut both, "the part and its bead");
    let got = volume(&k, &mut both);
    assert!((got - want).abs() <= 1e-6 * want, "{got} not {want}");
    let root = Point3::new(0.0, 0.0, 25.0);
    for &e in both.edge_list() {
        let far = edge_closest_point(&k, &both, e, root)
            .unwrap()
            .closest
            .distance;
        assert!(far > 1.0, "{e:?} still runs along the joint, {far} from it");
    }
}

/// A span clear of a notch under the toe (x from 30 mm, z from 40 to 60 mm) builds at the legs of
/// 35, with square ends and with a tapered one.
#[test]
fn a_span_clear_of_a_notch_builds_at_the_full_legs() {
    use solidcore::boolean::api_brep::boolean_difference;
    let mut k = kernel();
    let (b, at) = corner(&mut k, FRAC_PI_2);
    let notch = create_box(&mut k, Point3::new(30.0, -12.0, 40.0), 15.0, 13.0, 20.0).unwrap();
    let mut b = boolean_difference(&mut k, b, notch).unwrap();
    let edge = pick(&k, &b, at);
    let before = smb(&k, &b);
    let size = ChamferSize::Distances([35.0, 35.0]);
    // a span clear of the notch (z 0 to 25 or 75 to 100, either way along the edge) builds at
    // the full legs: only the toes the bead covers are checked
    let clear = [BeadSpan::new(0.0, 0.25).unwrap()];
    assert!(weld_bead_body(&mut k, &mut b, &[edge], &[size], 0.0, &[], &clear, SQUARE).is_ok());
    assert!(smb(&k, &b) == before, "the part changed");
    // the same with a tapered end and a sagitta (z 0 to 39 or 61 to 100: clear of the notch,
    // long enough for the taper): a shaped end's toes are checked over the span too, not
    // over the whole edge
    let clear = [BeadSpan::new(0.0, 0.39).unwrap()];
    let ends = [BeadEnd::Taper, BeadEnd::Square];
    if let Err(e) = weld_bead_body(&mut k, &mut b, &[edge], &[size], 1.0, &[], &clear, ends) {
        panic!("the tapered span clear of the notch: {e:?}");
    }
    assert!(smb(&k, &b) == before, "the part changed");
}

/// What stands under a toe between the stations is told for what it is: a rib 1 wide (z 20.5 to
/// 21.5, stations at 18.75 and 21.875) 3 high across the toe of legs 35, and a boss wholly between
/// the root and the toe, which no station of the toe meets, are proved to run into the bead, each
/// with a point of its foot; a rib with the station at 21.875 in it is no different:
/// the bead keeps its size. The bead is built whole, 61250 mm3, and the part is unchanged; legs
/// that stay short of them tell of nothing.
#[test]
fn a_rib_or_a_boss_under_a_bead_is_told_as_run_into() {
    use solidcore::boolean::api_brep::boolean_union;
    let size = |leg: f64| ChamferSize::Distances([leg; 2]);
    for (what, x, long, z) in [
        ("rib", 30.0, 8.0, 20.5),
        ("rib on a station", 30.0, 8.0, 21.375),
        ("boss", 15.0, 10.0, 20.5),
    ] {
        let mut k = kernel();
        let (b, at) = corner(&mut k, FRAC_PI_2);
        let stands = create_box(&mut k, Point3::new(x, -1.0, z), long, 4.0, 1.0).unwrap();
        let mut b = boolean_union(&mut k, b, stands).unwrap();
        let edge = pick(&k, &b, at);
        let before = smb(&k, &b);
        for (leg, want) in [(35.0, 1), (x - 1.0, 0)] {
            let (mut body, notices) = bead_body_with_notices(
                &mut k,
                &mut b,
                &[edge],
                &[size(leg)],
                0.0,
                &[],
                &[],
                SQUARE,
                OutsideCorner::Wrap,
            )
            .unwrap_or_else(|e| panic!("{what}, legs {leg}: {e:?}"));
            let (got, full) = (volume(&k, &mut body), 50.0 * leg * leg);
            assert!(
                (got - full).abs() <= 1e-5 * full,
                "{what}: {got} for {full}"
            );
            assert_eq!(notices.len(), want, "{what}, legs {leg}: {notices:?}");
            for notice in &notices {
                let BeadNotice::RunsInto { joint: 0, at } = notice else {
                    panic!("{what}: {notice:?}");
                };
                assert!(
                    (x - 1e-6..=(x + long).min(35.0) + 1e-6).contains(&at.x)
                        && at.y.abs() < 1e-6
                        && (z - 1e-6..=z + 1.0 + 1e-6).contains(&at.z),
                    "{what}: {at:?}"
                );
            }
        }
        assert!(smb(&k, &b) == before, "the part changed");
    }
}

/// The sides of a notch 1 wide between the stations leave the face in rounds of 0.2: nothing rises
/// there, so the toe over it is told as not proved on its face, not as running into the part.
#[test]
fn a_notch_with_rounded_sides_is_not_told_as_run_into() {
    use solidcore::blend::fillet_executive::api::fillet_edges;
    use solidcore::boolean::api_brep::boolean_difference;
    let mut k = kernel();
    let (b, at) = corner(&mut k, FRAC_PI_2);
    let notch = create_box(&mut k, Point3::new(30.0, -12.0, 20.5), 15.0, 13.0, 1.0).unwrap();
    let mut b = boolean_difference(&mut k, b, notch).unwrap();
    let sides = [20.5, 21.5].map(|z| pick(&k, &b, [35.0, 0.0, z]));
    fillet_edges(&mut k, &mut b, &sides, 0.2, 1, 1, 1.0).unwrap();
    let edge = pick(&k, &b, at);
    let size = ChamferSize::Distances([35.0; 2]);
    let (joints, sizes, wrap) = ([edge], [size], OutsideCorner::Wrap);
    let (mut body, notices) =
        bead_body_with_notices(&mut k, &mut b, &joints, &sizes, 0.0, &[], &[], SQUARE, wrap)
            .unwrap();
    let got = volume(&k, &mut body);
    assert!((got - 61_250.0).abs() <= 1e-5 * 61_250.0, "{got}");
    let unproved = |n: &BeadNotice| matches!(n, BeadNotice::ToeNotProved { joint: 0, .. });
    assert!(
        !notices.is_empty() && notices.iter().all(unproved),
        "{notices:?}"
    );
}

/// A toe in a notch of its face narrower than the stations' step (3.125 mm: 32 pieces of the
/// 100 mm edge) is missed by the stations: two notches 1 wide, from z 20.5 (stations at 18.75 and
/// 21.875) and from z 51 (50 and 53.125), each from 30 mm off the root out through the arm's end.
/// Legs of 35 are built as they always were, the triangle 35 x 35 / 2 along 100 mm = 61250 mm3, and
/// both places are told, each with a point of its notch: by the planar bead, and the second by the
/// foot blend over a span (z 40 to 60, 12250 mm3; its own stations, 3.125 mm apart, miss it too).
/// Nothing is told of legs of 29, nor of a span clear of the notches. The part is unchanged.
#[test]
fn a_toe_over_a_notch_between_the_stations_is_built_and_told() {
    use solidcore::boolean::api_brep::boolean_difference;
    let mut k = kernel();
    let (mut b, at) = corner(&mut k, FRAC_PI_2);
    for z in [20.5, 51.0] {
        let notch = create_box(&mut k, Point3::new(30.0, -12.0, z), 15.0, 13.0, 1.0).unwrap();
        b = boolean_difference(&mut k, b, notch).unwrap();
    }
    let edge = pick(&k, &b, at);
    let before = smb(&k, &b);
    let mut build = |leg: f64, spans: &[BeadSpan]| {
        let size = ChamferSize::Distances([leg; 2]);
        let (mut body, notices) = bead_body_with_notices(
            &mut k,
            &mut b,
            &[edge],
            &[size],
            0.0,
            &[],
            spans,
            SQUARE,
            OutsideCorner::Wrap,
        )
        .unwrap_or_else(|e| panic!("legs {leg}: {e:?}"));
        assert!(smb(&k, &b) == before, "the part changed");
        (volume(&k, &mut body), notices)
    };
    let over = [BeadSpan::new(0.4, 0.6).unwrap()];
    for (spans, want, from) in [
        (&[][..], 61_250.0, &[20.5, 51.0][..]),
        (&over[..], 12_250.0, &[51.0][..]),
    ] {
        let (got, notices) = build(35.0, spans);
        assert!((got - want).abs() <= 1e-5 * want, "{got} against {want}");
        assert_eq!(notices.len(), from.len(), "{notices:?}");
        // the edge may run either way along z: each notch has its one notice
        for z in from {
            let here = |n: &&BeadNotice| match n {
                BeadNotice::ToeNotProved {
                    joint: 0,
                    at: Some(p),
                } => {
                    (30.0 - 1e-6..=35.0).contains(&p.x)
                        && p.y.abs() < 1e-6
                        && (z - 1e-6..=z + 1.0 + 1e-6).contains(&p.z)
                }
                _ => false,
            };
            assert_eq!(notices.iter().filter(here).count(), 1, "{z}: {notices:?}");
        }
    }
    // z 30 to 47, or 53 to 70 where the edge runs the other way: clear of both notches
    let clear = [BeadSpan::new(0.3, 0.47).unwrap()];
    for (leg, spans) in [(29.0, &[][..]), (35.0, &clear[..])] {
        let (_, notices) = build(leg, spans);
        assert!(notices.is_empty(), "legs {leg}: {notices:?}");
    }
}

/// A toe the proof can show neither on its face nor off it is told, with its place: the arm's end
/// has a V cut into it whose tip, at z 51.5 between two stations, stands 34.99 from the root, just
/// where the proof of legs of 35 stops asking (0.01 mm short of the toe). The toe runs over the tip
/// by that 0.01. Built at 61250 mm3.
#[test]
fn a_toe_not_decided_at_the_tip_of_a_v_is_built_and_told() {
    let mut k = kernel();
    // the notched arm swept through its 10 mm thickness, up to y = 0
    let rim = [
        (0.0, 0.0),
        (0.0, 100.0),
        (40.0, 100.0),
        (40.0, 52.0),
        (34.99, 51.5),
        (40.0, 51.0),
        (40.0, 0.0),
    ];
    let sides: Vec<Curve> = (0..rim.len())
        .map(|i| {
            let (a, b) = (rim[i], rim[(i + 1) % rim.len()]);
            let at = |(x, z): (f64, f64)| Vec3::new(x, -10.0, z);
            Curve::from(create_line_segment(at(a), at(b)).unwrap())
        })
        .collect();
    let refs: Vec<Option<&Curve>> = sides.iter().map(Some).collect();
    let arm = create_linear_sweep(&mut k, &refs, Vec3::new(0.0, 1.0, 0.0), 10.0, true).unwrap();
    let wall = create_box(&mut k, Point3::new(-10.0, -10.0, 0.0), 10.0, 50.0, 100.0).unwrap();
    let mut part = boolean_union(&mut k, arm, wall).unwrap();
    let edge = pick(&k, &part, [0.0, 0.0, 50.0]);
    let (mut body, notices) = bead_body_with_notices(
        &mut k,
        &mut part,
        &[edge],
        &[ChamferSize::Distances([35.0; 2])],
        0.0,
        &[],
        &[],
        SQUARE,
        OutsideCorner::Wrap,
    )
    .unwrap();
    let got = volume(&k, &mut body);
    assert!((got - 61_250.0).abs() <= 1e-5 * 61_250.0, "{got}");
    let [BeadNotice::ToeNotProved {
        joint: 0,
        at: Some(at),
    }] = notices[..]
    else {
        panic!("{notices:?}");
    };
    let tip = Point3::new(34.99, 0.0, 51.5);
    assert!(at.distance(tip) < 1e-6, "{at:?}");
}

/// Edges of a toe's face that run beside the root from the joint's one end to its other say
/// nothing where they are no fault. A web 3 thick and 60 long stands inside a plate: at legs of 5
/// its far foot runs 3 mm behind the root, nearer than the toe, on the other side. In the corner
/// with arms of 40, legs of 40 end on the arms' own edges. Both are built, the triangles 5 x 5 / 2
/// along 60 mm = 750 mm3 and 40 x 40 / 2 along 100 mm = 80000 mm3, with nothing told.
#[test]
fn an_edge_beside_the_root_all_along_is_not_told_of_a_toe_on_its_face() {
    let mut k = kernel();
    let plate = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 100.0, 100.0, 10.0).unwrap();
    let web = create_box(&mut k, Point3::new(48.0, 20.0, 10.0), 3.0, 60.0, 40.0).unwrap();
    let thin = boolean_union(&mut k, plate, web).unwrap();
    let foot = [48.0, 50.0, 10.0];
    let (arms, root) = corner(&mut k, FRAC_PI_2);
    for (mut part, at, leg, want) in [(thin, foot, 5.0, 750.0), (arms, root, 40.0, 80_000.0)] {
        told_of_nothing(&mut k, &mut part, at, leg, want, 1e-6);
    }
}

/// The bead of legs `leg` along the edge of `part` nearest `at` is built, its volume `want` within
/// the share `within`, with nothing told.
fn told_of_nothing(
    k: &mut Kernel,
    part: &mut Brep,
    at: [f64; 3],
    leg: f64,
    want: f64,
    within: f64,
) {
    let edge = pick(k, part, at);
    let (mut body, notices) = bead_body_with_notices(
        k,
        part,
        &[edge],
        &[ChamferSize::Distances([leg; 2])],
        0.0,
        &[],
        &[],
        SQUARE,
        OutsideCorner::Wrap,
    )
    .unwrap_or_else(|e| panic!("legs {leg}: {e:?}"));
    let got = volume_to(k, &mut body, 1e-6);
    assert!((got - want).abs() <= within * want, "{got} against {want}");
    assert!(notices.is_empty(), "legs {leg}: {notices:?}");
}

/// A bent web on a plate, one part: the far foot runs beside the joint round the same axis, 3 or 4
/// behind the root and nearer than the toe, and both circles are cut at the same angles. The bend
/// of a U web (outside radius 20, wall 3, straight 30 on both sides, legs 5) and a half pipe
/// (radius 30, wall 4, legs 6) are built with nothing told. Pappus: the triangle's area times half
/// a turn at a third of the leg outside the wall, 12.5 x pi x (20 + 5 / 3) = 850.85 mm3 and
/// 18 x pi x 32 = 1809.56 mm3, to a thousandth (the fit's 0.01 mm).
#[test]
fn a_bent_web_s_far_foot_is_not_told_of_its_toe() {
    let mut k = kernel();
    for (r, wall, straight, leg) in [(20.0, 3.0, 30.0, 5.0), (30.0, 4.0, 0.0, 6.0)] {
        let inside = r - wall;
        let line = |a: [f64; 2], b: [f64; 2]| {
            Curve::from(
                create_line_segment(Vec3::new(a[0], a[1], 10.0), Vec3::new(b[0], b[1], 10.0))
                    .unwrap(),
            )
        };
        let arc =
            |r: f64| Curve::from(create_arc(Point3::new(0.0, 0.0, 10.0), r, 0.0, 180.0).unwrap());
        let mut sides = vec![arc(r)];
        if straight > 0.0 {
            sides.push(line([-r, 0.0], [-r, -straight]));
        }
        sides.push(line([-r, -straight], [-inside, -straight]));
        if straight > 0.0 {
            sides.push(line([-inside, -straight], [-inside, 0.0]));
        }
        sides.push(arc(inside));
        if straight > 0.0 {
            sides.push(line([inside, 0.0], [inside, -straight]));
        }
        sides.push(line([inside, -straight], [r, -straight]));
        if straight > 0.0 {
            sides.push(line([r, -straight], [r, 0.0]));
        }
        let refs: Vec<Option<&Curve>> = sides.iter().map(Some).collect();
        let web = create_linear_sweep(&mut k, &refs, Vec3::new(0.0, 0.0, 1.0), 40.0, true).unwrap();
        let plate = create_box(&mut k, Point3::new(-60.0, -60.0, 0.0), 120.0, 120.0, 10.0).unwrap();
        let mut part = boolean_union(&mut k, plate, web).unwrap();
        let want = leg * leg / 2.0 * PI * (r + leg / 3.0);
        told_of_nothing(&mut k, &mut part, [0.0, r, 10.0], leg, want, 1e-3);
    }
}

/// A ring whose toe lies right on the rim: a rod of radius 20 on a disc of radius 25, one part,
/// legs 5. The rim runs beside the joint from the same seam, at the toe itself, and the bead is
/// built with nothing told: 12.5 x 2 pi x (20 + 5 / 3) = 1701.70 mm3 (Pappus), to a thousandth.
#[test]
fn a_ring_with_its_toe_on_the_rim_is_told_of_nothing() {
    let mut k = kernel();
    let disc = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 25.0, 10.0).unwrap();
    let rod = create_cylinder(&mut k, Point3::new(0.0, 0.0, 10.0), 20.0, 30.0).unwrap();
    let mut part = boolean_union(&mut k, disc, rod).unwrap();
    let want = 12.5 * 2.0 * PI * (20.0 + 5.0 / 3.0);
    told_of_nothing(&mut k, &mut part, [0.0, 20.0, 10.0], 5.0, want, 1e-3);
}

/// A shaped end's toes are checked under its leg law (#18495's review, finding 3), over their whole
/// length and not at the stations (every 3.125 mm) only, and an opening under them keeps the legs
/// asked (#24180, 24 Dec 2026). The square corner's +x arm, 40 wide, is cut back over a length of the
/// edge, and a bead of legs 35 runs the whole edge, flat. Its taper is as long as the bead is high,
/// h = 35 / sqrt(2) = 24.75 mm, so its toe at z is (100 - z) sqrt(2) there: 28.28 mm at z 80, less
/// beyond. The body is always the same, 612.5 (100 - 4 h / 3) = 41038.5 mm3.
///
/// - The arm cut back to 30 mm: with square ends the toe runs over the cut, an opening that runs
///   out at the edge's end, and the bead is built at its legs; with both ends tapered
///   every toe in the cut is below 28.3 mm, so the bead builds and nothing is told.
/// - Cut back to 24 mm from z 81.2 up: the toe is over the cut from 26.59 mm at z 81.2 until it is
///   down to 24 mm, at z = 100 - 24 / sqrt(2) = 83.03; the station at z 81.25 is in it. Told once.
/// - Cut back to 27 mm from z 80 up: over it until z = 100 - 27 / sqrt(2) = 80.91, between the
///   stations at 78.125 and 81.25. Told once.
/// - Rounded ends, a zone 35 long with the toe at 35 sqrt(x (2 - x)), x = (100 - z) / 35; cut back
///   to 24 mm from z 88 up: over it from 26.38 mm at z 88 to z 90.47, between the stations at 87.5 and
///   90.625. Told once; 612.5 (100 - 2 x 35 / 3) = 46958.3 mm3.
/// - A tapered span 51.1 long (z 20 to 71.1, or 28.9 to 80 where the edge runs the other way): its
///   whole legs' part, 1.6 long, holds no station, and is on the face; a slot at z 50 to 52, 24 mm
///   from the root, is over 21.1 mm or less from one tip, the toe past 27 mm there. Built, told once:
///   612.5 (51.1 - 4 h / 3) = 11087.3 mm3. The same with a slot at z 44 to 56, which takes in all of
///   the whole legs' part (z 44.75 to 46.35, or 53.65 to 55.25): the legs of 35 would have their toe on
///   the face at both tips, so it is an opening and the body is the same.
/// - The arm 30 wide all along: the toe is off its face wherever the legs are whole, though it is
///   back on it in the tapers. Refused `LegPastFace`, naming the face, with the leg that fits, 30 mm;
///   a retry at it along that face builds, with nothing told.
///
/// The part is unchanged.
#[test]
fn a_tapered_end_s_toes_are_checked_under_its_leg_law() {
    use solidcore::blend::fillet_executive::NoRoomReason;
    use solidcore::boolean::api_brep::boolean_difference;
    let tapers = [BeadEnd::Taper, BeadEnd::Taper];
    let size = ChamferSize::Distances([35.0, 35.0]);
    let refused_past_face = |err: &SolidError| {
        assert_eq!(err.kind(), ErrorKind::FilletTooLarge, "{err}");
        assert!(
            matches!(
                err.blend_failure(),
                Some(BlendFailure::NoRoom(NoRoomReason::LegPastFace))
            ),
            "{err:?}"
        );
        let fit = err.fit().unwrap();
        assert_eq!(fit.measure, FitMeasure::Leg, "{err:?}");
        let face = err
            .site()
            .and_then(|s| s.face)
            .map(solidcore::error::TargetFace::id);
        (fit.size, face.unwrap())
    };
    // the arm cut back to 30 mm: built with square ends and with tapered ones
    let mut k = kernel();
    let (b, at) = corner(&mut k, FRAC_PI_2);
    let cut = create_box(&mut k, Point3::new(30.0, -12.0, 80.0), 15.0, 13.0, 25.0).unwrap();
    let mut b = boolean_difference(&mut k, b, cut).unwrap();
    let edge = pick(&k, &b, at);
    let before = smb(&k, &b);
    if let Err(e) = weld_bead_body(&mut k, &mut b, &[edge], &[size], 0.0, &[], &[], SQUARE) {
        panic!("the bead with square ends over the cut: {e:?}");
    }
    if let Err(e) = weld_bead_body(&mut k, &mut b, &[edge], &[size], 0.0, &[], &[], tapers) {
        panic!("the tapered bead, its toes in the cut below 28.3 mm: {e:?}");
    }
    assert!(smb(&k, &b) == before, "the part changed");
    // an opening under an end's toe keeps the legs: the cut's x and its z from and to, the spans and
    // ends, and the most the toe's x and the cut's z are where it is over the opening
    let rounds = [BeadEnd::Round, BeadEnd::Round];
    let span = [BeadSpan::new(0.2, 0.711).unwrap()];
    let (all, part): (&[BeadSpan], &[BeadSpan]) = (&[], &span);
    for (x, from, to, spans, ends, over) in [
        (30.0, 80.0, 105.0, all, tapers, None),
        (24.0, 81.2, 105.0, all, tapers, Some((26.6, 83.04))),
        (27.0, 80.0, 105.0, all, tapers, Some((28.3, 80.92))),
        (24.0, 88.0, 105.0, all, rounds, Some((26.4, 90.49))),
        (24.0, 50.0, 52.0, part, tapers, Some((32.7, 52.01))),
        (24.0, 44.0, 56.0, part, tapers, Some((35.01, 56.01))),
    ] {
        let mut k = kernel();
        let (b, at) = corner(&mut k, FRAC_PI_2);
        let cut = create_box(&mut k, Point3::new(x, -12.0, from), 25.0, 13.0, to - from).unwrap();
        let mut b = boolean_difference(&mut k, b, cut).unwrap();
        let edge = pick(&k, &b, at);
        let before = smb(&k, &b);
        let what = format!("cut back to {x} from z {from}, {ends:?}");
        let (mut bead, notices) = bead_body_with_notices(
            &mut k,
            &mut b,
            &[edge],
            &[size],
            0.0,
            &[],
            spans,
            ends,
            OutsideCorner::Wrap,
        )
        .unwrap_or_else(|e| panic!("{what}: {e:?}"));
        assert!(smb(&k, &b) == before, "{what}: the part changed");
        // the ends' two zones hold a third of their prism each tapered, two thirds rounded
        let long = if spans.is_empty() { 100.0 } else { 51.1 };
        let (less, within) = if ends == rounds {
            (2.0 * 35.0 / 3.0, 1e-4)
        } else {
            (4.0 * 35.0 / 2.0_f64.sqrt() / 3.0, 1e-5)
        };
        let want = 612.5 * (long - less);
        let got = volume_to(&k, &mut bead, 1e-8);
        assert!((got - want).abs() <= within * want, "{what}: {got}, {want}");
        assert_eq!(
            notices.len(),
            usize::from(over.is_some()),
            "{what}: {notices:?}"
        );
        for (notice, (toe, last)) in notices.iter().zip(over) {
            let BeadNotice::ToeNotProved {
                joint: 0,
                at: Some(p),
            } = notice
            else {
                panic!("{what}: {notice:?}");
            };
            assert!(
                (x - 1e-6..=toe).contains(&p.x) && (from - 1e-6..=last).contains(&p.z),
                "{what}: {p:?}"
            );
        }
    }
    // the arm 30 wide all along: refused with the leg that fits, which builds
    let mut k = kernel();
    let (b, at) = corner(&mut k, FRAC_PI_2);
    let cut = create_box(&mut k, Point3::new(30.0, -12.0, -1.0), 15.0, 13.0, 102.0).unwrap();
    let mut b = boolean_difference(&mut k, b, cut).unwrap();
    let edge = pick(&k, &b, at);
    let before = smb(&k, &b);
    let err = weld_bead_body(&mut k, &mut b, &[edge], &[size], 0.0, &[], &[], tapers)
        .err()
        .unwrap();
    let (fit, face) = refused_past_face(&err);
    assert!(fit > 29.9 && fit <= 30.0 + 1e-3, "{err:?}");
    let along = [Some(pair_first(&b, edge, face))];
    let fits = ChamferSize::Distances([fit, 35.0]);
    let (_, notices) = bead_body_with_notices(
        &mut k,
        &mut b,
        &[edge],
        &[fits],
        0.0,
        &along,
        &[],
        tapers,
        OutsideCorner::Wrap,
    )
    .unwrap_or_else(|e| panic!("refused at the leg named, {fit}: {e:?}"));
    assert!(notices.is_empty(), "{notices:?}");
    assert!(smb(&k, &b) == before, "the part changed");
}

/// A notch over all of a short tapered piece's whole legs keeps them: legs 10, the piece 30 long (z 35
/// to 65), each taper h = 10 / sqrt(2) = 7.071 long, so whole from z 42.07 to 57.93; the notch from z 40
/// to 60, its floor 3 mm from the joint. Built, told once: 50 (30 - 4 h / 3) = 1028.60 mm3. The arm cut
/// back to 8 mm all along as well, the toe is on it nowhere: refused with the leg that fits, 8 mm, not
/// one that clears the notch; a retry at it is told of the notch, once.
#[test]
fn a_notch_over_all_the_whole_legs_of_a_tapered_piece_keeps_them() {
    use solidcore::boolean::api_brep::boolean_difference;
    let (tapers, span) = ([BeadEnd::Taper; 2], [BeadSpan::new(0.35, 0.65).unwrap()]);
    let size = |leg: f64| ChamferSize::Distances([leg, 10.0]);
    let mut k = kernel();
    let (b, at) = corner(&mut k, FRAC_PI_2);
    let notch = create_box(&mut k, Point3::new(3.0, -12.0, 40.0), 40.0, 13.0, 20.0).unwrap();
    let mut b = boolean_difference(&mut k, b, notch).unwrap();
    let edge = pick(&k, &b, at);
    let (sizes, wrap) = ([size(10.0)], OutsideCorner::Wrap);
    let (mut bead, notices) = bead_body_with_notices(
        &mut k,
        &mut b,
        &[edge],
        &sizes,
        0.0,
        &[],
        &span,
        tapers,
        wrap,
    )
    .unwrap();
    let want = 50.0 * (30.0 - 4.0 * 10.0 / 2.0_f64.sqrt() / 3.0);
    let got = volume_to(&k, &mut bead, 1e-8);
    assert!((got - want).abs() <= 1e-5 * want, "{got} not {want}");
    assert_eq!(notices.len(), 1, "{notices:?}");
    let narrow = create_box(&mut k, Point3::new(8.0, -12.0, -1.0), 40.0, 13.0, 102.0).unwrap();
    let mut b = boolean_difference(&mut k, b, narrow).unwrap();
    let edge = pick(&k, &b, at);
    let err = weld_bead_body(&mut k, &mut b, &[edge], &sizes, 0.0, &[], &span, tapers)
        .err()
        .unwrap();
    let fit = err.fit().unwrap().size;
    let face = err.site().and_then(|s| s.face).unwrap().id();
    assert!(fit > 7.9 && fit <= 8.0 + 1e-3, "{err:?}");
    let along = [Some(pair_first(&b, edge, face))];
    let (_, notices) = bead_body_with_notices(
        &mut k,
        &mut b,
        &[edge],
        &[size(fit)],
        0.0,
        &along,
        &span,
        tapers,
        wrap,
    )
    .unwrap_or_else(|e| panic!("refused at the leg named, {fit}: {e:?}"));
    assert_eq!(notices.len(), 1, "{notices:?}");
}

// ---- the feet proved over a segment (the certificate, step 1) ----

/// Between planes at 60, 90 and 120 degrees (equal and unequal legs) and round the tube
/// T-joint, the feet are proved over the whole joint: for each support on its own, one foot
/// in a box about its pieces' end feet for every point of each piece (Krawczyk), and joined
/// to the root by a chain of boxes over the leg on the face's branch (one chain per piece).
/// Each side's pieces are counted, at least three a side (a segment's proof starts from four
/// stations); the T-joint's count is printed.
#[test]
fn the_feet_are_proved_between_the_stations() {
    use solidcore::blend::foot_blend::WELD_FIT_TOLERANCE;
    for adeg in [60.0_f64, 90.0, 120.0] {
        for legs in [[5.0, 5.0], [4.0, 8.0]] {
            let mut k = kernel();
            let (b, at) = corner(&mut k, adeg.to_radians());
            let edge = pick(&k, &b, at);
            let blend = FootBlend::of_edge(&k, &b, edge, None).unwrap();
            for h in [0.0, 1.0] {
                let proof = blend
                    .prove_section(&k, legs, h, WELD_FIT_TOLERANCE)
                    .unwrap();
                assert!(proof.pieces >= 6, "{adeg} {legs:?} {h}: {proof:?}");
                assert_eq!(proof.chains, proof.pieces, "{adeg} {legs:?} {h}: {proof:?}");
            }
        }
    }
    let mut k = kernel();
    let (part, joints) = tubes(&mut k, &branch_on_main(10.0, Vec3::new(1.0, 0.0, 0.0)));
    let blend = FootBlend::of_edge(&k, &part, joints[0], None).unwrap();
    let started = std::time::Instant::now();
    let proof = blend
        .prove_section(&k, [4.0, 4.0], 1.0, WELD_FIT_TOLERANCE)
        .unwrap();
    println!(
        "T-joint, legs 4, h 1: {} pieces, {} halvings, section face and proof {:?}",
        proof.pieces,
        proof.halvings,
        started.elapsed()
    );
    assert!(proof.pieces >= 94, "{proof:?}");
    assert_eq!(proof.chains, proof.pieces, "{proof:?}");
}

/// The feet's Taylor series (the certificate's fourth derivatives) in a square corner: the
/// leader is a line and each foot runs parallel to it, so past the first every coefficient
/// holds 0 and is tiny, and the first holds the leader's rate.
#[test]
fn the_feet_series_in_a_corner_are_the_leader_s() {
    use solidcore::blend::fillet_section::certificate::{curve_derivs_over, NurbsCurve};
    use solidcore::blend::fillet_section::interval::Ivl;
    use solidcore::blend::foot_blend::{FootBlend, FEET_SERIES_ORDER};
    let mut k = kernel();
    let (b, at) = corner(&mut k, FRAC_PI_2);
    let edge = pick(&k, &b, at);
    let blend = FootBlend::of_edge(&k, &b, edge, None).unwrap();
    let (lo, hi) = (blend.interval().min(), blend.interval().max());
    let (ta, tb) = (lo + 0.3 * (hi - lo), lo + 0.4 * (hi - lo));
    let series = blend
        .feet_series(&k, [SETBACK, 3.0], ta, tb)
        .unwrap()
        .expect("the piece is proved");
    let cn = NurbsCurve::of(blend.leader()).unwrap();
    let d = curve_derivs_over(&cn, Ivl::new(ta, tb), 1, None).unwrap();
    for foot in &series {
        for (got, want) in [
            (foot[1].x, d[1].x),
            (foot[1].y, d[1].y),
            (foot[1].z, d[1].z),
        ] {
            assert!(
                got.lo <= want.hi + 1e-9 && want.lo <= got.hi + 1e-9,
                "{got:?} {want:?}"
            );
        }
        for a in &foot[2..=FEET_SERIES_ORDER] {
            for c in [a.x, a.y, a.z] {
                assert!(c.lo <= 0.0 && c.hi >= 0.0 && c.mag() < 1e-6, "{a:?}");
            }
        }
    }
}

/// Over the whole square corner, tried as one piece, the feet's series are still the leader's:
/// its rate, and 0 past it.
#[test]
fn the_feet_series_over_a_whole_corner_are_the_leader_s() {
    use solidcore::blend::fillet_section::certificate::{curve_derivs_over, NurbsCurve};
    use solidcore::blend::fillet_section::interval::Ivl;
    use solidcore::blend::foot_blend::{FootBlend, FEET_SERIES_ORDER};
    let mut k = kernel();
    let (b, at) = corner(&mut k, FRAC_PI_2);
    let edge = pick(&k, &b, at);
    let blend = FootBlend::of_edge(&k, &b, edge, None).unwrap();
    let (lo, hi) = (blend.interval().min(), blend.interval().max());
    let series = blend
        .feet_series(&k, [SETBACK, 3.0], lo, hi)
        .unwrap()
        .expect("the corner is proved");
    let cn = NurbsCurve::of(blend.leader()).unwrap();
    let d = curve_derivs_over(&cn, Ivl::new(lo, hi), 1, None).unwrap();
    for foot in &series {
        for (got, want) in [
            (foot[1].x, d[1].x),
            (foot[1].y, d[1].y),
            (foot[1].z, d[1].z),
        ] {
            assert!(
                got.lo <= want.hi + 1e-9 && want.lo <= got.hi + 1e-9,
                "{got:?} {want:?}"
            );
        }
        for a in &foot[2..=FEET_SERIES_ORDER] {
            for c in [a.x, a.y, a.z] {
                assert!(c.lo <= 0.0 && c.hi >= 0.0 && c.mag() < 1e-6, "{a:?}");
            }
        }
    }
}

/// Round a rod of radius `R` = 15 on a plate (the leader a rational circle, legs `L` = 6) the
/// feet's Taylor series hold their closed forms in any parameter: the foot up the rod is the
/// root moved up by the leg, so its coefficients past the first are the leader's; the foot on
/// the plate is the root moved out along the radius, so its are the leader's times
/// `(R + L) / R`. Over a tenth of the leader's first span each enclosure meets its closed
/// form's; their widths are printed.
#[test]
fn the_feet_series_round_a_rod_hold_their_closed_forms() {
    use solidcore::blend::fillet_section::certificate::{curve_derivs_over, NurbsCurve};
    use solidcore::blend::fillet_section::interval::Ivl;
    use solidcore::blend::foot_blend::{FootBlend, FEET_SERIES_ORDER};
    let mut k = kernel();
    let plate = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 100.0, 100.0, 10.0).unwrap();
    let rod = create_cylinder(&mut k, Point3::new(50.0, 50.0, 10.0), 15.0, 40.0).unwrap();
    let part = boolean_union(&mut k, plate, rod).unwrap();
    let joint = pick(&k, &part, [65.0, 50.0, 10.0]);
    let (r, l) = (15.0, 6.0);
    let blend = FootBlend::of_edge(&k, &part, joint, None).unwrap();
    let lo = blend.interval().min();
    let (knots, _) = blend.leader().knots(None).unwrap();
    let next = knots
        .iter()
        .copied()
        .find(|&x| x > lo + 1e-9)
        .expect("the leader's first span ends");
    let (ta, tb) = (lo + 0.45 * (next - lo), lo + 0.55 * (next - lo));
    let series = blend
        .feet_series(&k, [l; 2], ta, tb)
        .unwrap()
        .expect("the piece is proved");
    let cn = NurbsCurve::of(blend.leader()).unwrap();
    let d = curve_derivs_over(&cn, Ivl::new(ta, tb), FEET_SERIES_ORDER, None).unwrap();
    let s = blend.station(&k, 0.5 * (ta + tb), [l; 2], None).unwrap();
    let mut fact = 1.0;
    for kk in 1..=FEET_SERIES_ORDER {
        fact *= kk as f64;
        for (i, foot) in s.feet.iter().enumerate() {
            // up the rod (above the plate's top, z = 10) or out on the plate
            let scale = if foot.z > 11.0 { 1.0 } else { (r + l) / r };
            let a = series[i][kk];
            let e = d[kk];
            for (got, want) in [(a.x, e.x), (a.y, e.y), (a.z, e.z)] {
                let (wlo, whi) = (want.lo * scale / fact, want.hi * scale / fact);
                let slack = 1e-9 * (1.0 + wlo.abs().max(whi.abs()));
                assert!(
                    got.lo <= whi + slack && wlo <= got.hi + slack,
                    "foot {i}, order {kk}: {got:?} against [{wlo}, {whi}]"
                );
                assert!(got.lo.is_finite() && got.hi.is_finite(), "{got:?}");
                println!(
                    "foot {i}, order {kk}: width {:.3e} against the closed form's {:.3e}",
                    got.hi - got.lo,
                    whi - wlo
                );
            }
        }
    }
}

/// The chord's section face is certified (step 3 of the foot blend's certificate): in a
/// square corner and round a rod on a plate its net has a proved bound within the weld's fit
/// tolerance, and at 41 parameters along the joint the net's two sides and its middle lie
/// within that bound of the true feet and the chord's midpoint there.
#[test]
fn the_chord_s_section_face_is_within_its_proved_bound() {
    use solidcore::blend::foot_blend::WELD_FIT_TOLERANCE;
    let mut k = kernel();
    let (corner_part, at) = corner(&mut k, FRAC_PI_2);
    let edge = pick(&k, &corner_part, at);
    let in_corner = FootBlend::of_edge(&k, &corner_part, edge, None).unwrap();
    let plate = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 100.0, 100.0, 10.0).unwrap();
    let rod = create_cylinder(&mut k, Point3::new(50.0, 50.0, 10.0), 15.0, 40.0).unwrap();
    let rod_part = boolean_union(&mut k, plate, rod).unwrap();
    let joint = pick(&k, &rod_part, [65.0, 50.0, 10.0]);
    let round_rod = FootBlend::of_edge(&k, &rod_part, joint, None).unwrap();
    for (what, blend, legs) in [
        ("corner", &in_corner, [SETBACK, 3.0]),
        ("rod", &round_rod, [6.0, 6.0]),
    ] {
        let started = std::time::Instant::now();
        let bound = blend
            .section_bound(&k, legs, 0.0, WELD_FIT_TOLERANCE)
            .unwrap()
            .expect("the chord's net is certified");
        println!("{what}: bound {bound:.3e}, {:?}", started.elapsed());
        assert!(bound <= WELD_FIT_TOLERANCE, "{what}: {bound}");
        let face = blend
            .section_face(&k, legs, 0.0, WELD_FIT_TOLERANCE)
            .unwrap();
        let (lo, hi) = (blend.interval().min(), blend.interval().max());
        for j in 0..=40 {
            let t = lo + (hi - lo) * f64::from(j) / 40.0;
            let s = blend.station(&k, t, legs, None).unwrap();
            let [a, b] = s.feet;
            for (v, want) in [(0.0, a), (0.5, a + (b - a) * 0.5), (1.0, b)] {
                let got = face
                    .evaluate_point(&k, solidcore::math::Point2::new(t, v))
                    .unwrap();
                assert!(
                    got.distance(want) <= bound,
                    "{what} at {t}, v {v}: {} past {bound}",
                    got.distance(want)
                );
            }
        }
    }
}

/// The arc's section face is certified (step 4 of the foot blend's certificate): convex
/// (sagitta 1) and concave (sagitta -0.5) beads in a square corner and round a rod on a plate
/// have a proved bound within the weld's fit tolerance; at 21 parameters along each joint the
/// net's sides and middle lie within it of the true feet and apex, and its quarter points
/// within it of the true arc (sampled densely: 4000 points along it).
#[test]
fn the_arc_s_section_face_is_within_its_proved_bound() {
    use solidcore::blend::foot_blend::WELD_FIT_TOLERANCE;
    let mut k = kernel();
    let (corner_part, at) = corner(&mut k, FRAC_PI_2);
    let edge = pick(&k, &corner_part, at);
    let in_corner = FootBlend::of_edge(&k, &corner_part, edge, None).unwrap();
    let plate = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 100.0, 100.0, 10.0).unwrap();
    let rod = create_cylinder(&mut k, Point3::new(50.0, 50.0, 10.0), 15.0, 40.0).unwrap();
    let rod_part = boolean_union(&mut k, plate, rod).unwrap();
    let joint = pick(&k, &rod_part, [65.0, 50.0, 10.0]);
    let round_rod = FootBlend::of_edge(&k, &rod_part, joint, None).unwrap();
    for (what, blend, legs) in [
        ("corner", &in_corner, [SETBACK, 3.0]),
        ("rod", &round_rod, [6.0, 6.0]),
    ] {
        for h in [1.0, -0.5] {
            let started = std::time::Instant::now();
            let bound = blend
                .section_bound(&k, legs, h, WELD_FIT_TOLERANCE)
                .unwrap()
                .expect("the arc's net is certified");
            println!(
                "{what}, sagitta {h}: bound {bound:.3e}, {:?}",
                started.elapsed()
            );
            assert!(bound <= WELD_FIT_TOLERANCE, "{what} {h}: {bound}");
            let face = blend.section_face(&k, legs, h, WELD_FIT_TOLERANCE).unwrap();
            let (lo, hi) = (blend.interval().min(), blend.interval().max());
            for j in 0..=20 {
                let t = lo + (hi - lo) * f64::from(j) / 20.0;
                let s = blend.station(&k, t, legs, None).unwrap();
                let [a, b] = s.feet;
                let convex = (a + (b - a) * 0.5) - s.root;
                let arc = BeadArc::new(a, b, s.tangent, convex, h).unwrap();
                let (rows, _) = arc.rows();
                let (_, turn) = BeadArc::radius_and_turn(a.distance(b), h).unwrap();
                let at = |v: f64| {
                    face.evaluate_point(&k, solidcore::math::Point2::new(t, v))
                        .unwrap()
                };
                for (v, want) in [(0.0, a), (0.5, rows[2]), (1.0, b)] {
                    let d = at(v).distance(want);
                    assert!(d <= bound, "{what} {h} at {t}, v {v}: {d} past {bound}");
                }
                for v in [0.25, 0.75] {
                    let p = at(v);
                    let d = (0..=4000)
                        .map(|i| arc.point(turn * f64::from(i) / 4000.0).distance(p))
                        .fold(f64::INFINITY, f64::min);
                    // the samples' own gap: the chord between two of them sags by at most
                    // R (turn / 4000)^2 / 8, far below the bound
                    assert!(
                        d <= bound + 1e-6,
                        "{what} {h} at {t}, v {v}: {d} past {bound}"
                    );
                }
            }
        }
    }
}

/// An L of walls standing on a floor plate, joined by booleans: the floor [-60, 60]^2 x
/// [-10, 0], walls x in [0, 50], y in [0, 10] and x in [0, 10], y in [0, 50], 40 high. The
/// booleans leave some of its edge uses without their uv curves (saved as none), which the
/// kernel makes on demand when a point is classified on a face. The bead along a wall ends
/// where the wall does, so its last toes lie on the wall face's boundary.
fn walls_on_a_floor(k: &mut Kernel) -> Brep {
    use solidcore::boolean::api_brep::boolean_union;
    let floor = create_box(k, Point3::new(-60.0, -60.0, -10.0), 120.0, 120.0, 10.0).unwrap();
    let a = create_box(k, Point3::new(0.0, 0.0, 0.0), 50.0, 10.0, 40.0).unwrap();
    let b = create_box(k, Point3::new(0.0, 0.0, 0.0), 10.0, 50.0, 40.0).unwrap();
    let walls = boolean_union(k, a, b).unwrap();
    boolean_union(k, floor, walls).unwrap()
}

/// The toes are checked on their faces and the part is left as it was: a part saved without
/// some edge uses' uv curves (the walls on a floor: the classification would make them in the
/// part, so such a toe is classified on a copy of the part, which is dropped) keeps its file
/// byte for byte, whether its bead is built or refused for a toe past
/// its face (the wall runs 40 mm up from the joint here, so the refusal names 40 mm), and
/// under a bead with shaped ends, whose planar frame reads the edge's binormal. Toes on
/// a face's boundary (the bead's last station, where the wall ends) count as on the face.
#[test]
fn a_part_without_some_uv_curves_is_only_read() {
    let mut k = kernel();
    let mut part = walls_on_a_floor(&mut k);
    let before = smb(&k, &part);
    let without = String::from_utf8_lossy(&before).contains(" 9999999 ");
    assert!(
        without,
        "every edge use of the walls has its uv curve: the test checks nothing"
    );
    let edge = pick(&k, &part, [20.0, 0.0, 0.0]);
    let size = ChamferSize::Distances([SETBACK; 2]);
    for h in [0.0, 1.0] {
        let mut body =
            weld_bead_body(&mut k, &mut part, &[edge], &[size], h, &[], &[], SQUARE).unwrap();
        assert_sound(&mut k, &mut body, &format!("the bead on the walls, h {h}"));
        assert!(smb(&k, &part) == before, "h {h}: the walls changed");
    }
    // with shaped ends too, whether that bead is built or refused
    let ends = [BeadEnd::Taper; 2];
    let shaped = weld_bead_body(&mut k, &mut part, &[edge], &[size], 1.0, &[], &[], ends);
    assert!(
        smb(&k, &part) == before,
        "the walls changed under a bead with tapered ends ({})",
        if shaped.is_ok() { "built" } else { "refused" }
    );
    let size = ChamferSize::Distances([45.0; 2]);
    let err = weld_bead_body(&mut k, &mut part, &[edge], &[size], 0.0, &[], &[], SQUARE)
        .err()
        .unwrap();
    assert!(smb(&k, &part) == before, "the walls changed");
    assert_eq!(err.kind(), ErrorKind::FilletTooLarge, "{err}");
    let fit = err.fit().unwrap();
    assert_eq!(fit.measure, FitMeasure::Leg, "{err}");
    assert!(
        fit.size > 40.0 - leg_stop(45.0) && fit.size <= 40.0 + 1e-6,
        "{err}"
    );
}

// ---- the exact bead's refusals and the part left as it was ----

/// `err` is the refusal of a bead not built yet for `gap` (class `Unsupported`).
fn assert_not_built(err: &SolidError, gap: WeldGap) {
    assert!(
        matches!(
            err.failure().map(|f| &f.reason),
            Some(Reason::Blend(BlendFailure::WeldNotBuilt(g))) if *g == gap
        ),
        "not {gap:?}: {err:?}"
    );
    assert_eq!(err.kind(), ErrorKind::Unsupported, "{err:?}");
}

/// The edge of `b` named by `err`'s site.
fn named_edge(err: &SolidError) -> Option<EdgeId> {
    err.site()
        .and_then(|s| s.edge)
        .map(solidcore::error::TargetEdge::id)
}

/// The bead apart is a sound body of 5 faces that saves, its section along the edge: convex,
/// concave and overhanging its toe, at 60, 90 and 120 degrees; the corner's file is the same
/// byte for byte.
#[test]
fn a_bead_apart_is_sound_and_leaves_the_corner_s_file_as_it_was() {
    for (adeg, h) in [
        (90.0_f64, 1.0),
        (90.0, -1.0),
        (90.0, 3.0),
        (60.0, 1.0),
        (60.0, -1.0),
        (120.0, 2.6),
    ] {
        let alpha = adeg.to_radians();
        let mut k = kernel();
        let (mut b, at) = corner(&mut k, alpha);
        let edge = pick(&k, &b, at);
        let before = smb(&k, &b);
        let size = ChamferSize::Distances([SETBACK; 2]);
        let mut body = beads_apart(&mut k, &mut b, &[edge], &[size], h, &[])
            .unwrap()
            .remove(0);
        assert!(smb(&k, &b) == before, "{adeg} {h}: the corner changed");
        let want = bead_section(alpha, h, 0.0).0.section_area() * LENGTH;
        let got = volume(&k, &mut body);
        assert!(
            ((got - want) / want).abs() <= 1e-6,
            "{adeg} {h}: {got} against {want}"
        );
        assert_eq!(body.face_list().len(), 5, "{adeg} {h}");
        assert_sound(&mut k, &mut body, "the bead apart");
        assert!(!smb(&k, &body).is_empty());
    }
}

/// Unequal legs, the first along the face in `along`: in the square corner, legs 6 and 3 put
/// the toe 6 from the edge on the face picked and 3 on the other, whichever face is picked;
/// the volume is the triangle of the legs and the segment over its chord.
#[test]
fn unequal_legs_run_their_first_leg_along_the_face_picked() {
    let legs: [f64; 2] = [6.0, 3.0];
    let h = 0.8;
    let mut k = kernel();
    let (mut b, at) = corner(&mut k, FRAC_PI_2);
    let edge = pick(&k, &b, at);
    let faces = edge::faces(&b, edge, None).unwrap();
    assert_eq!(faces.len(), 2);
    let chord = (legs[0] * legs[0] + legs[1] * legs[1]).sqrt();
    let want = (0.5 * legs[0] * legs[1] + segment_area(chord, h)) * LENGTH;
    let mut toes_seen = Vec::new();
    for &face in &faces {
        let pair = pair_first(&b, edge, face);
        let mut body = beads_apart(
            &mut k,
            &mut b,
            &[edge],
            &[ChamferSize::Distances(legs)],
            h,
            &[Some(pair)],
        )
        .unwrap()
        .remove(0);
        let got = volume(&k, &mut body);
        assert!(((got - want) / want).abs() <= 1e-6, "{got} against {want}");
        // the toes at z = 0: the bead's vertices off the edge there
        let mut toes: Vec<Point3> = body
            .vertex_list()
            .iter()
            .map(|&v| solidcore::topology::vertex::point(&body, v).unwrap())
            .filter(|p| p.z.abs() <= 1e-9 && (p.x.abs() + p.y.abs()) > 1e-9)
            .collect();
        assert_eq!(toes.len(), 2, "{toes:?}");
        toes.sort_by(|p, q| p.x.total_cmp(&q.x));
        toes_seen.push(toes);
    }
    // the square corner's faces are y = 0 (along +x) and x = 0 (along +y): one pick puts the
    // first leg along x, the other along y
    let mut pairs: Vec<[(f64, f64); 2]> = toes_seen
        .iter()
        .map(|t| [(t[0].x, t[0].y), (t[1].x, t[1].y)])
        .collect();
    pairs.sort_by(|p, q| p[1].0.total_cmp(&q[1].0));
    let close =
        |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() <= 1e-9 && (a.1 - b.1).abs() <= 1e-9;
    assert!(
        close(pairs[0][0], (0.0, 6.0)) && close(pairs[0][1], (3.0, 0.0)),
        "{pairs:?}"
    );
    assert!(
        close(pairs[1][0], (0.0, 3.0)) && close(pairs[1][1], (6.0, 0.0)),
        "{pairs:?}"
    );
}

/// Two beads that meet at a vertex are refused before anything is built, as a bead not built
/// yet naming the vertex, and the corner's file is unchanged.
#[test]
fn beads_apart_that_meet_at_a_vertex_are_refused_naming_it() {
    let mut k = kernel();
    let (mut b, at) = corner(&mut k, FRAC_PI_2);
    let first = pick(&k, &b, at);
    let (start, _) = edge::start_end_vertices(&b, first).unwrap();
    let start = start.unwrap();
    let second = b
        .edge_list()
        .iter()
        .copied()
        .find(|&e| {
            let (s, t) = edge::start_end_vertices(&b, e).unwrap();
            e != first && (s == Some(start) || t == Some(start))
        })
        .unwrap();
    let before = smb(&k, &b);
    let size = ChamferSize::Distances([SETBACK; 2]);
    let err = beads_apart(&mut k, &mut b, &[first, second], &[size; 2], 1.0, &[]).unwrap_err();
    assert_not_built(&err, WeldGap::BeadsMeetAtVertex);
    let named = err
        .site()
        .and_then(|s| s.vertex)
        .map(solidcore::error::TargetVertex::id);
    assert_eq!(named, Some(start), "{err:?}");
    assert!(smb(&k, &b) == before, "the corner changed");
}

/// A square inside corner whose face along +x is only `w` wide: the corner's upright arm with
/// a ledge at its foot. The body and a point on the corner's edge.
fn ledge(k: &mut Kernel, w: f64) -> (Brep, [f64; 3]) {
    let corners = [
        (0.0, 40.0),
        (-ARM, 40.0),
        (-ARM, -ARM),
        (w, -ARM),
        (w, 0.0),
        (0.0, 0.0),
    ];
    let curves: Vec<Curve> = (0..corners.len())
        .map(|i| {
            let (a, b) = (corners[i], corners[(i + 1) % corners.len()]);
            Curve::from(
                create_line_segment(Vec3::new(a.0, a.1, 0.0), Vec3::new(b.0, b.1, 0.0)).unwrap(),
            )
        })
        .collect();
    let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
    let b = create_linear_sweep(k, &refs, Vec3::new(0.0, 0.0, 1.0), LENGTH, true).unwrap();
    (b, [0.0, 0.0, LENGTH / 2.0])
}

/// A leg far past a narrow face is refused with the leg that fits: on a face 0.05 wide a leg
/// of 1e6 is refused with 0.05 (the search stops at a ten-millionth of the leg found, not of
/// the leg asked, which would leave 0): no more than the face's width, where the face's plane
/// ends and no foot is found, and below it by no more than the search's stop,
/// `1e-7 (1 + 0.05)`. At the leg named the bead builds.
#[test]
fn a_leg_far_past_a_narrow_face_is_refused_with_the_leg_that_fits() {
    let mut k = kernel();
    let (mut b, at) = ledge(&mut k, 0.05);
    let joint = pick(&k, &b, at);
    // the other leg, 0.02, fits either face: the narrow one is the one that refuses 1e6 with
    // a leg below 1
    let mut narrow = None;
    for face in edge::faces(&b, joint, None).unwrap() {
        let size = ChamferSize::Distances([1e6, 0.02]);
        let along = [Some(pair_first(&b, joint, face))];
        let err = weld_bead_body(&mut k, &mut b, &[joint], &[size], 0.0, &along, &[], SQUARE)
            .err()
            .unwrap();
        let fit = err.fit().unwrap();
        assert_eq!(fit.measure, FitMeasure::Leg, "{err:?}");
        println!("a leg of 1e6 along {face:?}: {} fits, {err}", fit.size);
        if fit.size < 1.0 {
            narrow = Some((face, fit.size));
        }
    }
    let (face, fit) = narrow.expect("the narrow face refuses the leg");
    assert!((0.05 - 1.1e-7..=0.05).contains(&fit), "{fit}");
    let size = ChamferSize::Distances([fit, 0.02]);
    let along = [Some(pair_first(&b, joint, face))];
    if let Err(refused) =
        weld_bead_body(&mut k, &mut b, &[joint], &[size], 0.0, &along, &[], SQUARE)
    {
        panic!("refused at the leg named, {fit}: {refused:?}");
    }
}

/// A step of the chain from the root to the foot whose test fails over the whole step is
/// halved in `ρ` (#24180 W80): near the root a step's box spans a fair part of a small
/// tube's turn. A bead of legs 2 round a branch of diameter 10 leaning 50 degrees on a main
/// tube of 40 failed its first step; one of legs 6 round a branch of diameter 20 turned 45
/// degrees about its axis failed a step near the toe. Neither is refused as not certified
/// now: each bead builds and is sound (with #29389's foot solve past the branch's seam and
/// #29434's strip across it), and the tubes are unchanged.
#[test]
fn a_chain_step_not_proved_whole_is_halved_up_the_leg() {
    let (sin, cos) = det::sin_cos(50.0_f64.to_radians());
    let cases = [
        (
            "a branch of 10 leaning 50",
            5.0,
            Vec3::new(sin, 0.0, cos),
            0.0_f64,
            2.0,
        ),
        (
            "a branch of 20 turned 45",
            10.0,
            Vec3::new(1.0, 0.0, 0.0),
            45.0,
            6.0,
        ),
    ];
    for (what, r, d, turn, legs) in cases {
        let [main, branch] = branch_on_main(r, d);
        let mut k = kernel();
        let (mut part, joints) = spun_tubes(&mut k, &[(main, 0.0), (branch, turn.to_radians())]);
        assert_eq!(joints.len(), 1, "{what}");
        let before = smb(&k, &part);
        let size = ChamferSize::Distances([legs; 2]);
        let mut body = weld_bead_body(&mut k, &mut part, &joints, &[size], 0.0, &[], &[], SQUARE)
            .unwrap_or_else(|e| panic!("{what}, legs {legs}: {e}"));
        assert_sound(&mut k, &mut body, &format!("{what}, legs {legs}"));
        assert!(smb(&k, &part) == before, "{what}: the tubes changed");
    }
}

/// The chain from the root to the foot is proved where the joint starts exactly on the
/// support's seam (#24180 W80): round the tee (a branch of diameter 20 on a main tube of 40)
/// the joint's closed edge starts on the branch's seam, so its first piece's root path ends
/// on the seam of the branch's form. The bead of legs 3 is certified and sound.
#[test]
fn a_chain_that_starts_on_the_support_s_seam_is_proved() {
    let [main, branch] = branch_on_main(10.0, Vec3::new(1.0, 0.0, 0.0));
    let mut k = kernel();
    let (mut part, joints) = spun_tubes(&mut k, &[(main, 0.0), (branch, 0.0)]);
    assert_eq!(joints.len(), 1);
    // the joint's start, at its angle about the branch's axis from where the branch's seam
    // lies (`spun_tubes`' X axis for a tube not turned)
    let lo = edge::interval(&part, joints[0]).unwrap().min();
    let curve = edge::curve(&part, joints[0]).unwrap().unwrap();
    let start = curve.evaluate(&k, lo, 0, true, false).unwrap()[0];
    let seam = Vec3::new(0.0, 0.0, 1.0).cross(branch.d).unitize().unwrap();
    let w = start - branch.o;
    let w = w - branch.d * w.dot(branch.d);
    let off = det::atan2(w.dot(branch.d.cross(seam)), w.dot(seam)).to_degrees();
    assert!(
        off.abs() <= 1e-6,
        "the joint starts {off} degrees off the seam"
    );
    let before = smb(&k, &part);
    let size = ChamferSize::Distances([3.0; 2]);
    let mut body = weld_bead_body(&mut k, &mut part, &joints, &[size], 0.0, &[], &[], SQUARE)
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(smb(&k, &part) == before, "the tubes changed");
    assert_sound(&mut k, &mut body, "legs 3 round the tee");
}

/// A leg is named only where that side's feet are proved at it, by the proof the build runs
/// on the same segments, and "no toe at the leg" only where the face's section is proved not
/// to reach the leg (#23874). Round the tee (a branch of diameter 20 on a main tube of 40) no
/// point of either face in some station's plane is 45 from the root (the main tube's section
/// across the joint's side is a circle whose far side is 40 from it; the branch ends 40 from
/// the root on top), so a leg of 45 is refused as `NoToeAtLeg` along each face, naming that
/// face and a leg below 45, and a bead at the leg named builds. (Before #23874 one face's
/// foot solve did not converge and the bead was refused as `StationDidNotConverge` with no
/// size.) The tubes' file is unchanged.
#[test]
fn a_leg_too_large_on_a_tee_names_a_leg_whose_feet_are_proved() {
    use solidcore::blend::fillet_executive::NoRoomReason;
    let mut k = kernel();
    let (mut part, joints) = tubes(&mut k, &branch_on_main(10.0, Vec3::new(1.0, 0.0, 0.0)));
    let joint = joints[0];
    let before = smb(&k, &part);
    let mut refused = 0;
    for face in edge::faces(&part, joint, None).unwrap() {
        let along = [Some(pair_first(&part, joint, face))];
        let size = ChamferSize::Distances([45.0, 4.0]);
        let err = weld_bead_body(
            &mut k,
            &mut part,
            &[joint],
            &[size],
            0.0,
            &along,
            &[],
            SQUARE,
        )
        .err()
        .unwrap();
        assert!(
            matches!(
                err.blend_failure(),
                Some(BlendFailure::NoRoom(NoRoomReason::NoToeAtLeg))
            ),
            "along {face:?}: {err:?}"
        );
        refused += 1;
        assert_eq!(err.kind(), ErrorKind::FilletTooLarge, "{err}");
        let named = err
            .site()
            .and_then(|s| s.face)
            .map(solidcore::error::TargetFace::id);
        assert_eq!(named, Some(face), "{err:?}");
        let fit = err.fit().expect("a leg is proved on that side and named");
        assert_eq!(fit.measure, FitMeasure::Leg, "{err:?}");
        assert!(fit.size > 0.0 && fit.size < 45.0, "{}", fit.size);
        println!("a leg of 45 along {face:?}: {} is named", fit.size);
        let size = ChamferSize::Distances([fit.size, 4.0]);
        if let Err(e) = weld_bead_body(
            &mut k,
            &mut part,
            &[joint],
            &[size],
            0.0,
            &along,
            &[],
            SQUARE,
        ) {
            panic!("the bead at the leg named, {}: {e:?}", fit.size);
        }
    }
    assert_eq!(
        refused, 2,
        "neither face of the tee has a toe at a leg of 45"
    );
    assert!(smb(&k, &part) == before, "the tubes changed");
}

/// A leg the face reaches is never refused for having no toe (#23874): round the tee every
/// station's section of each face reaches at least 40 from the root, so a leg of 22 has a
/// toe on both faces all along the joint. Whatever refuses it (the feet's proof, today), it
/// is not `NoToeAtLeg`. The tubes' file is unchanged.
#[test]
fn a_leg_both_faces_of_a_tee_reach_is_not_refused_for_no_toe() {
    let mut k = kernel();
    let (mut part, joints) = tubes(&mut k, &branch_on_main(10.0, Vec3::new(1.0, 0.0, 0.0)));
    let joint = joints[0];
    let before = smb(&k, &part);
    for face in edge::faces(&part, joint, None).unwrap() {
        let along = [Some(pair_first(&part, joint, face))];
        let size = ChamferSize::Distances([22.0, 4.0]);
        let got = weld_bead_body(
            &mut k,
            &mut part,
            &[joint],
            &[size],
            0.0,
            &along,
            &[],
            SQUARE,
        );
        println!(
            "a leg of 22 along {face:?}: {:?}",
            got.as_ref().err().map(|e| e.blend_failure())
        );
        if let Err(e) = got {
            assert!(
                !format!("{:?}", e.blend_failure()).contains("NoToeAtLeg"),
                "along {face:?}: {e:?}"
            );
        }
    }
    assert!(smb(&k, &part) == before, "the tubes changed");
}

/// A face narrower than the smallest leg the body builds leaves no room: on a face 5e-5 wide
/// (the body's tolerance is 1e-5, a leg is built from eight times it) no leg that builds
/// finds its toe, whether 1 or 1e6 is asked along either face. The refusal is that a face
/// has no toe at the leg (`NoToeAtLeg`: it ends within the leg). Where the face named is the
/// narrow one no size is named: a leg below the body's resolution is not one that builds,
/// and that no leg builds is not proved, so 0 is not named either. A size that is named is
/// one the body builds.
#[test]
fn a_face_narrower_than_the_body_s_resolution_leaves_no_room() {
    use solidcore::blend::fillet_executive::NoRoomReason;
    let mut k = kernel();
    let (mut b, at) = ledge(&mut k, 5e-5);
    let smallest = 8.0 * b.tolerance();
    assert!(5e-5 < smallest, "{smallest}");
    let joint = pick(&k, &b, at);
    for leg in [1.0, 1e6] {
        let mut no_size = 0;
        let mut none_builds = 0;
        for face in edge::faces(&b, joint, None).unwrap() {
            let size = ChamferSize::Distances([leg, 5.0]);
            let along = [Some(pair_first(&b, joint, face))];
            // with no span the planar bead's refusal: no room, exact
            let planar =
                weld_bead_body(&mut k, &mut b, &[joint], &[size], 0.0, &along, &[], SQUARE)
                    .err()
                    .unwrap();
            assert!(
                matches!(planar.blend_failure(), Some(BlendFailure::NoRoom(_))),
                "{leg} along {face:?}, planar: {planar:?}"
            );
            // where it finds that no leg builds (the narrow face) it names no fit, as no size
            // is one; a fit it names is a size the body builds
            match planar.fit() {
                None => {
                    assert_eq!(
                        planar.none_builds(),
                        Some(FitMeasure::Leg),
                        "{leg} along {face:?}, planar: {planar:?}"
                    );
                    none_builds += 1;
                }
                Some(fit) => {
                    assert!(
                        fit.size >= smallest && planar.none_builds().is_none(),
                        "{leg} along {face:?}, planar: {planar:?}"
                    );
                }
            }
            // the whole edge named: the foot blend's
            let err = weld_bead_body(
                &mut k,
                &mut b,
                &[joint],
                &[size],
                0.0,
                &along,
                WHOLE,
                SQUARE,
            )
            .err()
            .unwrap();
            assert!(
                matches!(
                    err.blend_failure(),
                    Some(BlendFailure::NoRoom(NoRoomReason::NoToeAtLeg))
                ),
                "{leg} along {face:?}: {err:?}"
            );
            // nor that no leg builds: the feet missed are samples, not a proof
            assert_eq!(err.none_builds(), None, "{leg} along {face:?}: {err:?}");
            match err.fit() {
                None => no_size += 1,
                Some(fit) => assert!(fit.size >= smallest, "{leg} along {face:?}: {err:?}"),
            }
        }
        assert!(
            no_size >= 1,
            "{leg}: the narrow face's refusal names a size"
        );
        assert!(
            none_builds >= 1,
            "{leg}: no planar refusal finds that no leg builds"
        );
    }
    let size = ChamferSize::Distances([1.0, 5.0]);
    // with no span the planar bead's no room; the whole edge named, the foot blend's
    let planar = weld_bead_body(&mut k, &mut b, &[joint], &[size], 0.0, &[], &[], SQUARE)
        .err()
        .unwrap();
    assert!(
        matches!(planar.blend_failure(), Some(BlendFailure::NoRoom(_))),
        "planar: {planar:?}"
    );
    let err = weld_bead_body(&mut k, &mut b, &[joint], &[size], 0.0, &[], WHOLE, SQUARE)
        .err()
        .unwrap();
    assert!(format!("{err:?}").contains("NoToeAtLeg"), "{err:?}");
    assert_eq!(err.fit().map(|f| f.size), None, "{err:?}");
    assert_eq!(err.none_builds(), None, "{err:?}");
}

/// A leg below the body's resolution is refused for its size by the welds' one entry point
/// with square ends (the foot blend) as by the beads apart, before anything is read or
/// built: `SizeBelowResolution` naming the edge and the leg. Built, such a leg was a sliver
/// that did not close into a solid, or ran the skin to its station cap. In the square corner
/// (the body's tolerance is 1e-5, a leg is built from eight times it) legs of 5e-5 and 5,
/// 5e-5 twice, and 1e-9 and 5; on a ledge 5e-5 wide a leg of 4e-5.
#[test]
fn a_leg_below_the_body_s_resolution_is_refused_by_the_foot_blend_too() {
    let below = |err: &SolidError, leg: f64| match err.blend_failure() {
        Some(&BlendFailure::SizeBelowResolution { size, .. }) => (size - leg).abs() <= 1e-12 * leg,
        _ => false,
    };
    let mut k = kernel();
    let (mut b, at) = corner(&mut k, FRAC_PI_2);
    let joint = pick(&k, &b, at);
    let before = smb(&k, &b);
    for legs in [[5e-5, 5.0], [5e-5, 5e-5], [1e-9, 5.0]] {
        let size = ChamferSize::Distances(legs);
        let apart = beads_apart(&mut k, &mut b, &[joint], &[size], 0.0, &[]).unwrap_err();
        assert!(below(&apart, legs[0]), "{legs:?} apart: {apart:?}");
        let err = weld_bead_body(&mut k, &mut b, &[joint], &[size], 0.0, &[], &[], SQUARE)
            .err()
            .unwrap();
        assert!(below(&err, legs[0]), "{legs:?}: {err:?}");
        assert_eq!(err.kind(), ErrorKind::InvalidInput, "{err:?}");
        assert_eq!(named_edge(&err), Some(joint), "{err:?}");
        assert!(smb(&k, &b) == before, "the corner changed");
    }
    let mut k = kernel();
    let (mut b, at) = ledge(&mut k, 5e-5);
    let joint = pick(&k, &b, at);
    let size = ChamferSize::Distances([4e-5, 5.0]);
    let err = weld_bead_body(&mut k, &mut b, &[joint], &[size], 0.0, &[], &[], SQUARE)
        .err()
        .unwrap();
    assert!(below(&err, 4e-5), "{err:?}");
}

/// With shaped ends too, what does not depend on the sagitta is refused on every joint before
/// any joint's sagitta: on the T-joint with tapered ends and a sagitta of 100, the right
/// bead's legs below the body's resolution are refused for their size, naming its edge (not
/// the left bead's sagitta, nor the right's own, whose fit a retry would refuse for the legs).
/// With the right legs as the left's the sagitta is refused, with the fit the beads apart
/// name to within the foot blend's hair below the bound (a thousand-millionth of it, where
/// the exact bead's is the float below).
#[test]
fn a_shaped_bead_s_legs_are_refused_on_every_joint_before_a_sagitta() {
    let mut k = kernel();
    let mut t = tee(&mut k);
    let left = pick(&k, &t, [-5.0, 0.0, LENGTH / 2.0]);
    let right = pick(&k, &t, [5.0, 0.0, LENGTH / 2.0]);
    let spans = BeadSpan::along(&[(0.2, 0.8)]).unwrap();
    let whole = ChamferSize::Distances([SETBACK; 2]);
    let mut shaped = |sizes: [ChamferSize; 2]| {
        let ends = [BeadEnd::Taper; 2];
        weld_bead_body(
            &mut k,
            &mut t,
            &[left, right],
            &sizes,
            100.0,
            &[],
            &spans,
            ends,
        )
        .err()
        .unwrap()
    };
    for leg in [5e-5, 1e-9] {
        let err = shaped([whole, ChamferSize::Distances([leg; 2])]);
        assert!(
            matches!(
                err.blend_failure(),
                Some(BlendFailure::SizeBelowResolution { .. })
            ),
            "{leg}: {err:?}"
        );
        assert_eq!(named_edge(&err), Some(right), "{leg}: {err:?}");
    }
    let fit = shaped([whole; 2]).fit().unwrap();
    assert_eq!(fit.measure, FitMeasure::Sagitta, "{fit:?}");
    let apart = beads_apart(&mut k, &mut t, &[left, right], &[whole; 2], 100.0, &[])
        .unwrap_err()
        .fit()
        .unwrap();
    assert!(
        fit.size <= apart.size && apart.size - fit.size <= 2e-9 * apart.size,
        "{fit:?} {apart:?}"
    );
}

/// The legs are refused before the sagitta: in the square corner (faces 40 wide) legs 60 and
/// 6 with a sagitta of 100 are refused for the leg, exact and on the foot blend; at the leg
/// that fits the sagitta is refused, and at the sagitta that fits the exact bead builds.
#[test]
fn an_oversized_leg_is_refused_before_an_oversized_sagitta() {
    let mut k = kernel();
    let (mut b, at) = corner(&mut k, FRAC_PI_2);
    let joint = pick(&k, &b, at);
    let size = |leg: f64| ChamferSize::Distances([leg, 6.0]);
    let fit = |r: Result<(), SolidError>| r.unwrap_err().fit().unwrap();
    let apart = |k: &mut Kernel, b: &mut Brep, leg: f64, h: f64| {
        beads_apart(k, b, &[joint], &[size(leg)], h, &[]).map(|_| ())
    };
    let together = |k: &mut Kernel, b: &mut Brep, leg: f64, h: f64| {
        weld_bead_body(k, b, &[joint], &[size(leg)], h, &[], &[], SQUARE).map(|_| ())
    };
    let leg = fit(apart(&mut k, &mut b, 60.0, 100.0));
    assert_eq!(leg.measure, FitMeasure::Leg, "{leg:?}");
    assert!(
        leg.size > 40.0 - leg_stop(60.0) && leg.size <= 40.0,
        "{leg:?}"
    );
    let h = fit(apart(&mut k, &mut b, leg.size, 100.0));
    assert_eq!(h.measure, FitMeasure::Sagitta, "{h:?}");
    assert!(apart(&mut k, &mut b, leg.size, h.size).is_ok(), "{h:?}");
    let leg = fit(together(&mut k, &mut b, 60.0, 100.0));
    assert_eq!(leg.measure, FitMeasure::Leg, "{leg:?}");
    let h = fit(together(&mut k, &mut b, leg.size, 100.0));
    assert_eq!(h.measure, FitMeasure::Sagitta, "{h:?}");
}

/// Face pairs that are not one per edge, or not two different faces of the edge, are refused
/// as invalid input.
#[test]
fn a_face_pair_not_one_per_edge_or_not_two_faces_of_its_edge_is_refused() {
    let mut k = kernel();
    let (mut b, at) = corner(&mut k, FRAC_PI_2);
    let joint = pick(&k, &b, at);
    let size = ChamferSize::Distances([SETBACK; 2]);
    let on = edge::faces(&b, joint, None).unwrap();
    let off = b
        .face_list()
        .iter()
        .copied()
        .find(|f| !on.contains(f))
        .unwrap();
    for along in [
        &[None, None][..],
        &[Some([off, on[0]])][..],
        &[Some([on[0], on[0]])][..],
    ] {
        let err = weld_bead_body(&mut k, &mut b, &[joint], &[size], 0.0, along, &[], SQUARE)
            .err()
            .unwrap();
        assert!(matches!(err, SolidError::InvalidInput { .. }), "{err:?}");
    }
}

/// An edge listed twice is refused as invalid input before anything is built.
#[test]
fn an_edge_listed_twice_is_refused() {
    let mut k = kernel();
    let (mut b, at) = corner(&mut k, FRAC_PI_2);
    let edge = pick(&k, &b, at);
    let before = smb(&k, &b);
    let size = ChamferSize::Distances([SETBACK; 2]);
    let err = beads_apart(&mut k, &mut b, &[edge, edge], &[size; 2], 1.0, &[]).unwrap_err();
    assert!(matches!(err, SolidError::InvalidInput { .. }), "{err:?}");
    assert!(smb(&k, &b) == before, "the corner changed");
}

/// An outside edge (the chord would run through the part) and a tangent edge between two
/// faces of one plane (the chord would run through the edge) are refused as invalid input
/// before anything is built, and the part's file is unchanged.
#[test]
fn an_outside_or_a_tangent_edge_is_refused() {
    let mut k = kernel();
    // an outside edge of the corner: its first arm's end at x = 40 meets its top at y = 0
    let (mut b, _) = corner(&mut k, FRAC_PI_2);
    let outside = pick(&k, &b, [40.0, 0.0, LENGTH / 2.0]);
    let before = smb(&k, &b);
    let size = ChamferSize::Distances([SETBACK; 2]);
    let err = beads_apart(&mut k, &mut b, &[outside], &[size], 1.0, &[]).unwrap_err();
    assert!(
        matches!(err, SolidError::InvalidInput { .. }),
        "outside: {err:?}"
    );
    assert!(smb(&k, &b) == before, "outside: the corner changed");
    let (mut block, tangent) = tangent_block(&mut k);
    assert_eq!(
        edge::faces(&block, tangent, None).unwrap().len(),
        2,
        "the tangent edge lies between two faces"
    );
    let before = smb(&k, &block);
    let err = beads_apart(&mut k, &mut block, &[tangent], &[size], 1.0, &[]).unwrap_err();
    assert!(
        matches!(err, SolidError::InvalidInput { .. }),
        "tangent: {err:?}"
    );
    assert!(smb(&k, &block) == before, "tangent: the block changed");
}

/// A block whose bottom is two faces of y = 0 meeting at x = 10, and that tangent edge.
fn tangent_block(k: &mut Kernel) -> (Brep, EdgeId) {
    let points = [
        (0.0, 0.0),
        (10.0, 0.0),
        (20.0, 0.0),
        (20.0, 10.0),
        (0.0, 10.0),
    ];
    let curves: Vec<Curve> = points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|(&a, &c)| {
            Curve::from(
                create_line_segment(Vec3::new(a.0, a.1, 0.0), Vec3::new(c.0, c.1, 0.0)).unwrap(),
            )
        })
        .collect();
    let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
    let block = create_linear_sweep(k, &refs, Vec3::new(0.0, 0.0, 1.0), LENGTH, true).unwrap();
    let tangent = pick(k, &block, [10.0, 0.0, LENGTH / 2.0]);
    (block, tangent)
}

/// The bead's body, made through the foot blend, is refused on an outside and on a tangent
/// edge for the same reason as the bead apart, and the part's file is unchanged.
#[test]
fn a_bead_body_on_an_outside_or_a_tangent_edge_is_refused() {
    let mut k = kernel();
    let size = ChamferSize::Distances([SETBACK; 2]);
    let (mut b, _) = corner(&mut k, FRAC_PI_2);
    let outside = pick(&k, &b, [40.0, 0.0, LENGTH / 2.0]);
    let (mut block, tangent) = tangent_block(&mut k);
    for (name, part, e) in [
        ("outside", &mut b, outside),
        ("tangent", &mut block, tangent),
    ] {
        let before = smb(&k, part);
        let err = weld_bead_body(&mut k, part, &[e], &[size], 1.0, &[], &[], SQUARE).unwrap_err();
        assert!(
            matches!(err, SolidError::InvalidInput { .. })
                && err.to_string().contains("inside corner"),
            "{name}: {err:?}"
        );
        assert!(smb(&k, part) == before, "{name}: the part changed");
    }
}

/// A joint that is not a straight edge between two planes (the circle where a cylinder meets
/// its cap) is refused as a bead not built yet, naming
/// the edge, and the part's file is unchanged.
#[test]
fn a_curved_joint_is_refused_naming_the_edge() {
    let mut k = kernel();
    let mut tube = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, LENGTH).unwrap();
    let rim = pick(&k, &tube, [10.0, 0.0, 0.0]);
    let before = smb(&k, &tube);
    let size = ChamferSize::Distances([2.0; 2]);
    let err = beads_apart(&mut k, &mut tube, &[rim], &[size], 0.5, &[]).unwrap_err();
    assert_not_built(&err, WeldGap::CurvedJoint);
    assert_eq!(named_edge(&err), Some(rim), "{err:?}");
    assert!(smb(&k, &tube) == before, "the cylinder changed");
}

/// Legs with an obtuse toe (at 60 degrees, legs 8 and 3: 3 is less than 8 cos 60) are refused
/// as a bead not built yet, naming the edge, before anything is built.
#[test]
fn an_obtuse_toe_is_refused_naming_the_edge() {
    let mut k = kernel();
    let (mut b, at) = corner(&mut k, FRAC_PI_3);
    let edge = pick(&k, &b, at);
    let before = smb(&k, &b);
    let err = beads_apart(
        &mut k,
        &mut b,
        &[edge],
        &[ChamferSize::Distances([8.0, 3.0])],
        0.5,
        &[],
    )
    .unwrap_err();
    assert_not_built(&err, WeldGap::ObtuseToe);
    assert_eq!(named_edge(&err), Some(edge), "{err:?}");
    assert!(smb(&k, &b) == before, "the corner changed");
}

// ---- Corners --------------------------------------------------------------------------------

/// Weld beads meeting at a vertex (#17916, the welds epic #15132): walls on a floor, a bead on
/// each wall's foot. At an inside corner the beads are joined as they are; below 90 degrees each
/// is cut at the other's wall first. At an outside corner the first bead's end section is
/// turned about the floor's normal through the corner to the second's (a wrap-around). Three
/// beads at an inside corner (two on the floor, one up the walls' edge) are joined as they are.
/// The part is never changed.
mod corners {
    use super::*;
    use solidcore::primitive::api_primitives::create_box;
    use solidcore::topology::brep::validation::{check_brep, CheckLevel};

    /// The legs of every bead (mm).
    const L: f64 = 5.0;
    /// The walls' length along the floor (mm).
    const WALL: f64 = 18.0;
    /// The walls' height (mm).
    const HIGH: f64 = 12.0;
    /// The walls' thickness (mm).
    const THICK: f64 = 4.0;

    /// The edge of `b` nearest `p`.
    fn pick_at(k: &Kernel, b: &Brep, p: Point3) -> EdgeId {
        pick(k, b, [p.x, p.y, p.z])
    }

    fn dir(deg: f64) -> Vec3 {
        let a = deg.to_radians();
        Vec3::new(det::cos(a), det::sin(a), 0.0)
    }

    /// Walls `HIGH` high on a 50 x 50 x 4 floor, their plan the polygon `pts`.
    fn walls(k: &mut Kernel, pts: &[(f64, f64)]) -> Brep {
        walls_along(k, pts, Vec3::new(0.0, 0.0, 1.0))
    }

    /// Walls on the floor, their plan the polygon `pts`, swept `HIGH` along the unit `up`: a
    /// wall whose plan line is not along `up`'s lean leans with it.
    fn walls_along(k: &mut Kernel, pts: &[(f64, f64)], up: Vec3) -> Brep {
        let curves: Vec<Curve> = (0..pts.len())
            .map(|i| {
                let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
                Curve::from(
                    create_line_segment(Vec3::new(a.0, a.1, 0.0), Vec3::new(b.0, b.1, 0.0))
                        .unwrap(),
                )
            })
            .collect();
        let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
        let w = create_linear_sweep(k, &refs, up, HIGH, true).unwrap();
        let f = create_box(k, Point3::new(-25.0, -25.0, -4.0), 50.0, 50.0, 4.0).unwrap();
        boolean_union(k, f, w).unwrap()
    }

    /// Upright walls swept from a closed plan of lines and arcs, united with the floor.
    fn curved_walls(k: &mut Kernel, curves: &[Curve]) -> Brep {
        let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
        let w = create_linear_sweep(k, &refs, Vec3::new(0.0, 0.0, 1.0), HIGH, true).unwrap();
        let f = create_box(k, Point3::new(-25.0, -25.0, -4.0), 50.0, 50.0, 4.0).unwrap();
        boolean_union(k, f, w).unwrap()
    }

    /// Two walls whose inner faces leave the origin along 0 and `theta` degrees: the inside
    /// corner between them, where the beads go.
    fn inside(k: &mut Kernel, theta: f64) -> Brep {
        inside_along(k, theta, Vec3::new(0.0, 0.0, 1.0))
    }

    /// [`inside`] with the walls swept along the unit `up` ([`walls_along`]).
    fn inside_along(k: &mut Kernel, theta: f64, up: Vec3) -> Brep {
        let t = theta.to_radians();
        let d = (det::cos(t), det::sin(t));
        let x = -(THICK + THICK * det::cos(t)) / det::sin(t);
        let mut p = vec![
            (0.0, 0.0),
            (WALL * d.0, WALL * d.1),
            (WALL * d.0 - THICK * d.1, WALL * d.1 + THICK * d.0),
            (x, -THICK),
            (WALL, -THICK),
            (WALL, 0.0),
        ];
        p.reverse();
        walls_along(k, &p, up)
    }

    /// Two walls whose outer faces leave the origin along 0 and `theta` degrees, the material
    /// between them: the outside corner, where the beads go.
    fn outside(k: &mut Kernel, theta: f64) -> Brep {
        let t = theta.to_radians();
        let d = (det::cos(t), det::sin(t));
        let x = (THICK + THICK * det::cos(t)) / det::sin(t);
        let p = vec![
            (0.0, 0.0),
            (WALL, 0.0),
            (WALL, THICK),
            (x, THICK),
            (WALL * d.0 + THICK * d.1, WALL * d.1 - THICK * d.0),
            (WALL * d.0, WALL * d.1),
        ];
        walls(k, &p)
    }

    /// The floor edges at the walls' feet, and with `up` the walls' edge at the origin.
    fn joints(k: &Kernel, part: &Brep, theta: f64, up: bool) -> Vec<EdgeId> {
        let mut e = vec![
            pick_at(k, part, Point3::new(WALL / 2.0, 0.0, 0.0)),
            pick_at(
                k,
                part,
                Point3::new(0.0, 0.0, 0.0) + dir(theta) * (WALL / 2.0),
            ),
        ];
        if up {
            e.push(pick_at(k, part, Point3::new(0.0, 0.0, HIGH / 2.0)));
        }
        e
    }

    /// The bead body on `edges` of `part` at section `h`: sound, the part's file unchanged, and
    /// each bead's section face still carrying the foot blend's definition after the joins.
    fn beads(k: &mut Kernel, part: &mut Brep, edges: &[EdgeId], h: f64) -> Brep {
        let before = smb(k, part);
        let size = ChamferSize::Distances([L; 2]);
        let sizes = vec![size; edges.len()];
        let mut body = weld_bead_body(k, part, edges, &sizes, h, &[], &[], SQUARE).unwrap();
        assert!(smb(k, part) == before, "the part changed");
        let c = check_brep(k, &mut body, CheckLevel::Level2).unwrap();
        assert_eq!(c.failures().count(), 0, "{c:?}");
        let defined = body
            .face_list()
            .iter()
            .filter(|&&f| {
                body.face(f)
                    .ok()
                    .and_then(|f| f.surface.clone())
                    .is_some_and(|s| {
                        matches!(s.procedural_blend(), Some(BlendRef::FootBlend { .. }))
                    })
            })
            .count();
        assert_eq!(defined, edges.len(), "section faces with their definition");
        body
    }

    /// A flat bead's section, the triangle of its legs.
    const FLAT: f64 = L * L / 2.0;

    /// Two flat beads in a square inside corner: their sections along the walls, the overlap at
    /// the corner (a square pyramid, L^3 / 3) counted once.
    #[test]
    fn flat_beads_in_a_square_inside_corner_join() {
        let mut k = kernel();
        let mut part = inside(&mut k, 90.0);
        let edges = joints(&k, &part, 90.0, false);
        let mut body = beads(&mut k, &mut part, &edges, 0.0);
        let want = 2.0 * FLAT * WALL - det::powi(L, 3) / 3.0;
        let got = volume_to(&k, &mut body, 1e-8);
        assert!((got - want).abs() < 1e-6 * want, "{got} {want}");
    }

    /// Three flat beads at a square inside corner, one up the walls' edge: inclusion and
    /// exclusion over the beads, each pair's overlap L^3 / 3, all three's L^3 / 4
    /// (`x, y, z >= 0`, each two of them summing to at most L).
    #[test]
    fn three_flat_beads_at_a_square_inside_corner_join() {
        let mut k = kernel();
        let mut part = inside(&mut k, 90.0);
        let edges = joints(&k, &part, 90.0, true);
        let mut body = beads(&mut k, &mut part, &edges, 0.0);
        let l3 = det::powi(L, 3);
        let want = FLAT * (2.0 * WALL + HIGH) - 3.0 * l3 / 3.0 + l3 / 4.0;
        let got = volume_to(&k, &mut body, 1e-8);
        assert!((got - want).abs() < 1e-6 * want, "{got} {want}");
    }

    /// Two flat beads in a 60 degree inside corner: each runs into the other's wall and is cut
    /// there, keeping its section along the wall less the wedge behind the other wall,
    /// `cot(theta) L^3 / 6`. They overlap where both cover the floor: in the distances `y`, `s` to
    /// the two walls (area `dy ds / sin(theta)`), height `L - max(y, s)`, `L^3 / (3 sin(theta))`.
    #[test]
    fn flat_beads_in_a_sixty_degree_inside_corner_are_cut_at_the_walls() {
        let mut k = kernel();
        let theta: f64 = 60.0;
        let mut part = inside(&mut k, theta);
        let edges = joints(&k, &part, theta, false);
        let mut body = beads(&mut k, &mut part, &edges, 0.0);
        let t = theta.to_radians();
        let each = FLAT * WALL - det::powi(L, 3) / (6.0 * det::tan(t));
        let want = 2.0 * each - det::powi(L, 3) / (3.0 * det::sin(t));
        let got = volume_to(&k, &mut body, 1e-8);
        assert!((got - want).abs() < 1e-6 * want, "{got} {want}");
    }

    /// A bead cut at a wall (the 60 degree inside corner above) or carried on to a mitre (round a
    /// square outside corner) is asked for its toes between the stations too: a notch of the floor
    /// 0.45 wide, from 3 off the first wall out through the floor's side, lies under the first bead's
    /// toe (at 5) at x 16.35 to 16.8, between the stations at 29 and 30 32nds of 18 (16.31 and
    /// 16.88), and past the second bead's reach. Built as without it, the volumes of the tests above
    /// and below, and told once, at the notch; the whole floor tells of nothing, though the other
    /// wall stands in the strip of a bead that is cut there.
    #[test]
    fn a_notch_under_a_bead_cut_or_mitred_at_a_corner_is_told() {
        use solidcore::boolean::api_brep::boolean_difference;
        let l3 = det::powi(L, 3);
        let t = 60.0_f64.to_radians();
        let cut = 2.0 * FLAT * WALL - l3 / (3.0 * det::tan(t)) - l3 / (3.0 * det::sin(t));
        let mitred = 2.0 * FLAT * WALL + l3 / 3.0;
        for (theta, from, want) in [(60.0, 3.0, cut), (90.0, -26.0, mitred)] {
            for notched in [false, true] {
                let mut k = kernel();
                let mut part = if theta < 90.0 {
                    inside(&mut k, theta)
                } else {
                    outside(&mut k, theta)
                };
                if notched {
                    let at = Point3::new(16.35, from, -5.0);
                    let notch = create_box(&mut k, at, 0.45, 23.0, 6.0).unwrap();
                    part = boolean_difference(&mut k, part, notch).unwrap();
                }
                let edges = joints(&k, &part, theta, false);
                let sizes = [ChamferSize::Distances([L; 2]); 2];
                let (mut body, notices) = bead_body_with_notices(
                    &mut k,
                    &mut part,
                    &edges,
                    &sizes,
                    0.0,
                    &[],
                    &[],
                    SQUARE,
                    OutsideCorner::Mitre,
                )
                .unwrap_or_else(|e| panic!("{theta} {notched}: {e:?}"));
                let got = volume_to(&k, &mut body, 1e-8);
                assert!((got - want).abs() < 1e-6 * want, "{theta} {got} {want}");
                let told: Vec<_> = notices
                    .iter()
                    .filter(|n| matches!(n, BeadNotice::ToeNotProved { .. }))
                    .collect();
                assert_eq!(told.len(), usize::from(notched), "{theta}: {notices:?}");
                for n in told {
                    let BeadNotice::ToeNotProved {
                        joint: 0,
                        at: Some(p),
                    } = n
                    else {
                        panic!("{theta}: {n:?}");
                    };
                    assert!(
                        (16.35 - 1e-6..=16.8 + 1e-6).contains(&p.x)
                            && (3.0 - 1e-6..=5.0).contains(&p.y.abs())
                            && p.z.abs() < 1e-6,
                        "{theta}: {p:?}"
                    );
                }
            }
        }
    }

    /// Two flat beads round a square outside corner: their sections along the walls and the
    /// wrap-around, the end section turned a quarter turn about the corner's upright (Pappus: the
    /// triangle's area times its centroid's path, L / 3 from the axis).
    #[test]
    fn flat_beads_round_a_square_outside_corner_wrap() {
        let mut k = kernel();
        let mut part = outside(&mut k, 90.0);
        let edges = joints(&k, &part, 90.0, false);
        let mut body = beads(&mut k, &mut part, &edges, 0.0);
        let want = 2.0 * FLAT * WALL + FLAT * (L / 3.0) * (PI / 2.0);
        let got = volume_to(&k, &mut body, 1e-8);
        assert!((got - want).abs() < 1e-6 * want, "{got} {want}");
    }

    /// Round a 60 and a 120 degree outside corner the wrap-around turns 180 degrees less the
    /// walls' angle; convex and concave beads wrap too, and every body is sound.
    #[test]
    fn beads_wrap_round_outside_corners_at_any_angle() {
        for theta in [60.0_f64, 120.0] {
            for h in [0.0, 1.0, -0.5] {
                let mut k = kernel();
                let mut part = outside(&mut k, theta);
                let edges = joints(&k, &part, theta, false);
                let mut body = beads(&mut k, &mut part, &edges, h);
                if h == 0.0 {
                    let turn = (180.0 - theta).to_radians();
                    let want = 2.0 * FLAT * WALL + FLAT * (L / 3.0) * turn;
                    let got = volume_to(&k, &mut body, 1e-8);
                    assert!((got - want).abs() < 1e-6 * want, "{theta} {got} {want}");
                }
            }
        }
    }

    /// T31 (Q03): two beads round an outside corner mitred to a sharp point when asked, at 60,
    /// 90 and 120 degrees, flat, convex and concave: sound, the part unchanged, each section
    /// face keeping its definition. Flat, each bead is carried past the vertex and kept where
    /// its run past it is at most `s cot(theta / 2)` (`s` the distance from its wall, the plane
    /// halfway between the walls' lines): `cot(theta / 2) L^3 / 6` over its section, so
    /// `2 FLAT WALL + cot(theta / 2) L^3 / 3` in all.
    #[test]
    fn beads_round_an_outside_corner_mitre_when_asked() {
        use solidcore::blend::weld_bead::bead_body_with;
        for theta in [60.0_f64, 90.0, 120.0] {
            for h in [0.0, 1.0, -0.5] {
                let mut k = kernel();
                let mut part = outside(&mut k, theta);
                let edges = joints(&k, &part, theta, false);
                let before = smb(&k, &part);
                let sizes = vec![ChamferSize::Distances([L; 2]); edges.len()];
                let mut body = bead_body_with(
                    &mut k,
                    &mut part,
                    &edges,
                    &sizes,
                    h,
                    &[],
                    &[],
                    SQUARE,
                    OutsideCorner::Mitre,
                )
                .unwrap_or_else(|e| panic!("{theta} h {h}: {e:?}"));
                assert!(smb(&k, &part) == before, "{theta} h {h}: the part changed");
                let c = check_brep(&mut k, &mut body, CheckLevel::Level2).unwrap();
                assert_eq!(c.failures().count(), 0, "{theta} h {h}: {c:?}");
                assert_eq!(
                    foot_faces(&body).len(),
                    edges.len(),
                    "{theta} h {h}: section faces with their definition"
                );
                let got = volume_to(&k, &mut body, 1e-8);
                if h == 0.0 {
                    let want = 2.0 * FLAT * WALL
                        + det::powi(L, 3) / (3.0 * det::tan((theta / 2.0).to_radians()));
                    assert!((got - want).abs() < 1e-6 * want, "{theta} {got} {want}");
                } else {
                    assert!(got > 0.0, "{theta} h {h}");
                }
            }
        }
    }

    /// The section faces of corner bodies rebuild from their records, the part dropped
    /// first: in a 60 degree inside corner, where each bead is cut at the other's wall, and
    /// round a square outside corner, where a wrap-around joins the beads; convex, concave
    /// and flat (a join may copy a flat bead's face as the plane it lies in, which keeps its
    /// definition and its record: `a_flat_bead_united_with_a_block_keeps_its_record`).
    /// Each bead's section face keeps its foot blend through the joins; written as its
    /// record, read back and rebuilt, it has the legs and the sagitta asked, over the whole
    /// edge. A record holds its face's surface: a cut at a wall is the body's trim of that
    /// face, which the surface's record does not carry, so this says nothing of the trims.
    #[test]
    fn the_section_faces_of_corner_bodies_rebuild_from_their_records() {
        use solidcore::surface::procedural_blend::convert::{
            foot_blend_rebuild, foot_blend_to_record,
        };
        use solidcore::surface::procedural_blend::record::FootBlendRecord;
        for (what, theta, cut) in [("cut", 60.0_f64, true), ("wrapped", 90.0, false)] {
            for h in [1.0, -0.5, 0.0] {
                let mut k = kernel();
                let mut part = if cut {
                    inside(&mut k, theta)
                } else {
                    outside(&mut k, theta)
                };
                let edges = joints(&k, &part, theta, false);
                let body = beads(&mut k, &mut part, &edges, h);
                drop(part);
                drop(k);
                let k = kernel();
                let found = foot_faces(&body);
                assert_eq!(found.len(), edges.len(), "{what} h {h}");
                for (_, s) in found {
                    let rec = foot_blend_to_record(&k, &s).unwrap();
                    let json = serde_json::to_string(&rec).unwrap();
                    let back: FootBlendRecord = serde_json::from_str(&json).unwrap();
                    assert_eq!(back, rec, "{what} h {h}");
                    let rebuilt = foot_blend_rebuild(&k, &back).unwrap();
                    let def = rebuilt.procedural_blend().unwrap().foot_blend().unwrap();
                    assert_eq!(def.legs(), [L; 2], "{what} h {h}");
                    assert_eq!(def.sagitta(), h, "{what} h {h}");
                    assert_eq!(def.spans().len(), 1, "{what} h {h}");
                }
            }
        }
    }

    /// Convex and concave beads join in inside corners of 60, 90 and 120 degrees, two on the floor
    /// or three with one up the walls' edge, and every body is sound. Below 90 degrees the two on
    /// the floor are cut at each other's wall and the one up the edge joins both as it is.
    #[test]
    fn convex_and_concave_beads_join_in_inside_corners() {
        for theta in [60.0_f64, 90.0, 120.0] {
            for h in [1.0, -0.5] {
                for up in [false, true] {
                    let mut k = kernel();
                    let mut part = inside(&mut k, theta);
                    let edges = joints(&k, &part, theta, up);
                    let mut body = beads(&mut k, &mut part, &edges, h);
                    assert!(volume_to(&k, &mut body, 1e-8) > 0.0);
                }
            }
        }
    }

    /// The bead body on `edges` of `part` at `sizes` and section `h`, with what it tells the
    /// user: sound, the part's file unchanged, and each bead's section face still carrying the
    /// foot blend's definition after the joins.
    fn beads_sized(
        k: &mut Kernel,
        part: &mut Brep,
        edges: &[EdgeId],
        sizes: &[ChamferSize],
        h: f64,
    ) -> (Brep, Vec<BeadNotice>) {
        let before = smb(k, part);
        let (mut body, notices) = bead_body_with_notices(
            k,
            part,
            edges,
            sizes,
            h,
            &[],
            &[],
            SQUARE,
            OutsideCorner::Wrap,
        )
        .unwrap_or_else(|e| panic!("{sizes:?} h {h}: {e:?}"));
        assert!(smb(k, part) == before, "the part changed");
        let c = check_brep(k, &mut body, CheckLevel::Level2).unwrap();
        assert_eq!(c.failures().count(), 0, "{c:?}");
        assert_eq!(
            foot_faces(&body).len(),
            edges.len(),
            "section faces with their definition"
        );
        (body, notices)
    }

    /// T30 (Q06): beads of different sizes round an outside corner are wrapped, the section
    /// changing from the first bead's end section to the second's round the corner: at 60, 90
    /// and 120 degrees, legs 5 against 8 flat, convex and concave, and legs 5 against the
    /// unequal 5 and 4. Each body is sound, the part unchanged, no notice. Flat with legs 5 and
    /// 8 the wrap lies between the two sections' revolves (Pappus, `a^3 / 6` a radian), so the
    /// body between the two beads with the smaller wrap and with the larger.
    #[test]
    fn different_beads_round_an_outside_corner_blend_round_it() {
        for theta in [60.0_f64, 90.0, 120.0] {
            for (second, h) in [
                ([8.0, 8.0], 0.0),
                ([8.0, 8.0], 1.0),
                ([8.0, 8.0], -0.5),
                ([L, 4.0], 0.0),
            ] {
                let mut k = kernel();
                let mut part = outside(&mut k, theta);
                let edges = joints(&k, &part, theta, false);
                let sizes = [
                    ChamferSize::Distances([L; 2]),
                    ChamferSize::Distances(second),
                ];
                let (mut body, notices) = beads_sized(&mut k, &mut part, &edges, &sizes, h);
                assert!(notices.is_empty(), "{notices:?}");
                let got = volume_to(&k, &mut body, 1e-8);
                println!("{theta} degrees, legs 5 and {second:?}, h {h}: volume {got}");
                if h == 0.0 && second == [8.0, 8.0] {
                    let turn = (180.0 - theta).to_radians();
                    let beads = (FLAT + 32.0) * WALL;
                    let (low, high) = (beads + turn * 125.0 / 6.0, beads + turn * 512.0 / 6.0);
                    assert!(got > low && got < high, "{theta}: {low} {got} {high}");
                }
            }
        }
    }

    /// A D-shaped boss has a straight edge and an arc sharing both end vertices. Each vertex is
    /// its own corner: choosing an end by proximity to the other edge's ends confuses the two.
    #[test]
    fn two_edges_sharing_both_vertices_take_each_corner_from_its_vertex() {
        let mut k = kernel();
        let line = Curve::from(
            create_line_segment(Point3::new(-8.0, 0.0, 0.0), Point3::new(8.0, 0.0, 0.0)).unwrap(),
        );
        let arc = Curve::from(create_arc(Point3::ZERO, 8.0, 0.0, 180.0).unwrap());
        let mut part = curved_walls(&mut k, &[line, arc]);
        let edges = [
            pick_at(&k, &part, Point3::new(0.0, 0.0, 0.0)),
            pick_at(&k, &part, Point3::new(0.0, 8.0, 0.0)),
        ];
        let mut body = beads(&mut k, &mut part, &edges, 0.0);
        assert!(volume_to(&k, &mut body, 1e-8) > 0.0);
    }

    /// At a tangent line-to-arc vertex the two bead ends already coincide. It is a smooth
    /// continuation, not an outside corner requiring a zero-angle revolution piece.
    #[test]
    fn a_tangent_line_and_arc_join_without_a_corner_piece() {
        let mut k = kernel();
        let curves = [
            Curve::from(create_arc(Point3::new(10.0, 0.0, 0.0), 5.0, 0.0, 90.0).unwrap()),
            Curve::from(
                create_line_segment(Point3::new(10.0, 5.0, 0.0), Point3::new(-10.0, 5.0, 0.0))
                    .unwrap(),
            ),
            Curve::from(
                create_line_segment(Point3::new(-10.0, 5.0, 0.0), Point3::new(-10.0, -5.0, 0.0))
                    .unwrap(),
            ),
            Curve::from(
                create_line_segment(Point3::new(-10.0, -5.0, 0.0), Point3::new(15.0, -5.0, 0.0))
                    .unwrap(),
            ),
            Curve::from(
                create_line_segment(Point3::new(15.0, -5.0, 0.0), Point3::new(15.0, 0.0, 0.0))
                    .unwrap(),
            ),
        ];
        let mut part = curved_walls(&mut k, &curves);
        let edges = [
            pick_at(&k, &part, Point3::new(0.0, 5.0, 0.0)),
            pick_at(&k, &part, Point3::new(13.5, 3.5, 0.0)),
        ];
        assert_ne!(edges[0], edges[1], "the two tangent joint edges");
        let mut body = beads(&mut k, &mut part, &edges, 0.0);
        assert!(volume_to(&k, &mut body, 1e-8) > 0.0);
    }

    /// The error of a weld refused at a corner: it names a vertex, and the part is unchanged.
    fn refused_at_a_vertex(
        k: &mut Kernel,
        part: &mut Brep,
        edges: &[EdgeId],
        sizes: &[ChamferSize],
        ends: [BeadEnd; 2],
    ) -> SolidError {
        let before = smb(k, part);
        let err = weld_bead_body(k, part, edges, sizes, 0.0, &[], &[], ends)
            .err()
            .unwrap();
        assert!(smb(k, part) == before, "the part changed");
        assert!(err.site().and_then(|s| s.vertex).is_some(), "{err:?}");
        err
    }

    /// A rectangular boss with a bead all round its foot: each bead has an outside corner at
    /// both ends, each corner a quarter-turn wrap-around, so the ring is the section along the
    /// perimeter plus one whole turn of it about the corners' uprights (Pappus).
    #[test]
    fn a_rectangular_boss_takes_a_bead_all_round() {
        let mut k = kernel();
        let (a, b) = (8.0, 5.0);
        let mut part = walls(&mut k, &[(-a, -b), (a, -b), (a, b), (-a, b)]);
        let edges = [
            pick_at(&k, &part, Point3::new(0.0, -b, 0.0)),
            pick_at(&k, &part, Point3::new(a, 0.0, 0.0)),
            pick_at(&k, &part, Point3::new(0.0, b, 0.0)),
            pick_at(&k, &part, Point3::new(-a, 0.0, 0.0)),
        ];
        let mut body = beads(&mut k, &mut part, &edges, 0.0);
        let want = FLAT * 4.0 * (a + b) + FLAT * (L / 3.0) * 2.0 * PI;
        let got = volume_to(&k, &mut body, 1e-8);
        assert!((got - want).abs() < 1e-6 * want, "{got} {want}");
    }

    /// Inside a U of three walls the middle bead has a square inside corner at each end: three
    /// beads along the U's inner walls, two corner overlaps of `L^3 / 3`.
    #[test]
    fn a_bead_with_an_inside_corner_at_each_end_joins_both() {
        let mut k = kernel();
        let mut part = walls(
            &mut k,
            &[
                (-10.0, -8.0),
                (10.0, -8.0),
                (10.0, 8.0),
                (6.0, 8.0),
                (6.0, -4.0),
                (-6.0, -4.0),
                (-6.0, 8.0),
                (-10.0, 8.0),
            ],
        );
        let edges = [
            pick_at(&k, &part, Point3::new(6.0, 2.0, 0.0)),
            pick_at(&k, &part, Point3::new(0.0, -4.0, 0.0)),
            pick_at(&k, &part, Point3::new(-6.0, 2.0, 0.0)),
        ];
        let mut body = beads(&mut k, &mut part, &edges, 0.0);
        let want = FLAT * 3.0 * 12.0 - 2.0 * det::powi(L, 3) / 3.0;
        let got = volume_to(&k, &mut body, 1e-8);
        assert!((got - want).abs() < 1e-6 * want, "{got} {want}");
    }

    /// A bead that meets no other is built with the corner's beads: here the one along the
    /// outer face of the first wall, `x` from the walls' outer corner to the wall's end.
    #[test]
    fn a_bead_away_from_the_corner_is_built_with_the_others() {
        let mut k = kernel();
        let mut part = inside(&mut k, 90.0);
        let mut edges = joints(&k, &part, 90.0, false);
        edges.push(pick_at(&k, &part, Point3::new(WALL / 2.0, -THICK, 0.0)));
        let mut body = beads(&mut k, &mut part, &edges, 0.0);
        let outer = WALL + THICK;
        let want = 2.0 * FLAT * WALL - det::powi(L, 3) / 3.0 + FLAT * outer;
        let got = volume_to(&k, &mut body, 1e-8);
        assert!((got - want).abs() < 1e-6 * want, "{got} {want}");
    }

    /// Flat beads of different legs in a 60 degree inside corner, picked in both orders: each is
    /// cut at the other's wall by a block sized from its own legs. Bead `i` with equal legs `l_i`
    /// keeps `l_i^2 / 2` along the wall less `cot(theta) l_i^3 / 6` behind the other's; they
    /// overlap, over the distances `y`, `s` to the walls, in `min(la - y, lb - s)` high:
    /// `(lb la^2 / 2 - la^3 / 6) / sin(theta)` for `la <= lb`.
    #[test]
    fn beads_of_different_legs_below_ninety_degrees_are_cut_by_their_own_size() {
        let theta: f64 = 60.0;
        let t = theta.to_radians();
        let (la, lb) = (2.0_f64, 5.0_f64);
        let each = |l: f64| l * l / 2.0 * WALL - det::powi(l, 3) / (6.0 * det::tan(t));
        let want =
            each(la) + each(lb) - (lb * la * la / 2.0 - det::powi(la, 3) / 6.0) / det::sin(t);
        for flip in [false, true] {
            let mut k = kernel();
            let mut part = inside(&mut k, theta);
            let mut edges = joints(&k, &part, theta, false);
            let mut sizes = vec![
                ChamferSize::Distances([la; 2]),
                ChamferSize::Distances([lb; 2]),
            ];
            if flip {
                edges.reverse();
                sizes.reverse();
            }
            let before = smb(&k, &part);
            let mut body =
                weld_bead_body(&mut k, &mut part, &edges, &sizes, 0.0, &[], &[], SQUARE).unwrap();
            assert!(smb(&k, &part) == before, "the part changed");
            let c = check_brep(&mut k, &mut body, CheckLevel::Level2).unwrap();
            assert_eq!(c.failures().count(), 0, "{c:?}");
            let got = volume_to(&k, &mut body, 1e-8);
            assert!((got - want).abs() < 1e-6 * want, "{flip} {got} {want}");
        }
    }

    /// The flat bead body on `edges` of `part` along `spans` with `ends`: sound, the part's
    /// file unchanged; its volume.
    fn spanned(
        k: &mut Kernel,
        part: &mut Brep,
        edges: &[EdgeId],
        spans: &[BeadSpan],
        ends: [BeadEnd; 2],
    ) -> f64 {
        let before = smb(k, part);
        let sizes = vec![ChamferSize::Distances([L; 2]); edges.len()];
        let mut body = weld_bead_body(k, part, edges, &sizes, 0.0, &[], spans, ends)
            .unwrap_or_else(|e| panic!("{ends:?}: {e:?}"));
        assert!(smb(k, part) == before, "{ends:?}: the part changed");
        let c = check_brep(k, &mut body, CheckLevel::Level2).unwrap();
        assert_eq!(c.failures().count(), 0, "{ends:?}: {c:?}");
        volume_to(k, &mut body, 1e-8)
    }

    /// What one shaped end takes from a flat bead (its zone's volume square, less shaped): a
    /// lone bead along the first wall of a square inside corner, its one span a quarter of the
    /// wall from each end (no corner), has two free ends.
    fn end_loss(end: BeadEnd) -> f64 {
        let mut k = kernel();
        let mut part = inside(&mut k, 90.0);
        let edge = joints(&k, &part, 90.0, false)[0];
        let spans = [BeadSpan::new(0.25, 0.75).unwrap()];
        let square = spanned(&mut k, &mut part, &[edge], &spans, SQUARE);
        let shaped = spanned(&mut k, &mut part, &[edge], &spans, [end; 2]);
        assert!(shaped < square, "{end:?}: {shaped} {square}");
        (square - shaped) / 2.0
    }

    /// Spans on two beads that both reach the vertex: 0..0.4 and 0.6..1 of each wall (the
    /// same from either end of the edge, so either edge direction), 7.2 long: at least a leg,
    /// and two tapers.
    /// The corner is joined, square, and the shaped ends go on the chain's free ends only
    /// (Q286): three of each bead's four span ends. In a square inside corner the square beads
    /// overlap by `L^3 / 3` at the vertex; tapered, the body is sound and smaller (a free end's
    /// zone there reaches into the other bead). Round a square outside corner the wrap-around
    /// adds its quarter turn to the square beads, and every tapered end's zone lies clear of the
    /// other bead, so the tapered body is the square one less six ends' loss ([`end_loss`]), not
    /// eight. (A rounded end's zone, one bead reach, does not fit these spans.)
    #[test]
    fn spans_that_reach_a_corner_join_it_square_and_shape_the_free_ends() {
        let spans = [
            BeadSpan::new(0.0, 0.4).unwrap(),
            BeadSpan::new(0.6, 1.0).unwrap(),
        ];
        let along = 0.8 * WALL;
        for (what, outer) in [("inside", false), ("outside", true)] {
            let square = if outer {
                2.0 * FLAT * along + FLAT * (L / 3.0) * (PI / 2.0)
            } else {
                2.0 * FLAT * along - det::powi(L, 3) / 3.0
            };
            for end in [BeadEnd::Square, BeadEnd::Taper] {
                let mut k = kernel();
                let mut part = if outer {
                    outside(&mut k, 90.0)
                } else {
                    inside(&mut k, 90.0)
                };
                let edges = joints(&k, &part, 90.0, false);
                let got = spanned(&mut k, &mut part, &edges, &spans, [end; 2]);
                println!("{what} {end:?}: volume {got}, square {square}");
                if end == BeadEnd::Square {
                    assert!(
                        (got - square).abs() < 1e-6 * square,
                        "{what}: {got} {square}"
                    );
                } else if outer {
                    let want = square - 6.0 * end_loss(end);
                    assert!(
                        (got - want).abs() < 1e-6 * want,
                        "{what} {end:?}: {got} {want}"
                    );
                } else {
                    assert!(got > 0.0 && got < square, "{what} {end:?}: {got} {square}");
                }
            }
        }
    }

    /// Spans that reach no vertex: no corner (Q286), each bead's ends free with the weld's
    /// shape, the beads united as they are; before, refused at the vertex. The one span a
    /// quarter of the wall from each end: in a square inside corner the two square beads still
    /// overlap where both lie within `L` of both walls, `x, y` in `[4.5, 5]`, under
    /// `min(5 - x, 5 - y)`: `0.5^3 / 3`. Tapered, the beads are built sound and smaller. (A
    /// rounded end's zone, one bead reach, does not fit these spans.)
    #[test]
    fn spans_short_of_a_corner_leave_free_ends_and_unite_the_beads() {
        let spans = [BeadSpan::new(0.25, 0.75).unwrap()];
        let mut square = 0.0;
        for end in [BeadEnd::Square, BeadEnd::Taper] {
            let mut k = kernel();
            let mut part = inside(&mut k, 90.0);
            let edges = joints(&k, &part, 90.0, false);
            let got = spanned(&mut k, &mut part, &edges, &spans, [end; 2]);
            if end == BeadEnd::Square {
                square = got;
                let want = 2.0 * FLAT * 0.5 * WALL - det::powi(0.25 * WALL - L, 3).abs() / 3.0;
                assert!((got - want).abs() < 1e-6 * want, "{got} {want}");
            } else {
                assert!(got > 0.0 && got < square, "{end:?}: {got} {square}");
            }
        }
    }

    /// [`outside`] at 90 degrees with its walls swept leaning `lean` along -x (the sweep's
    /// direction `(-lean, 0, 1)`): the wall along y leans out over its bead by `atan(lean)`,
    /// the wall along x stays upright, and the walls' corner edge leans out too, so each bead's
    /// end toe at the vertex is still on its wall's face. The wall along x runs on past the
    /// floor's edge (x 25) to x 30: its end face leans with the sweep, and at the floor's edge
    /// its bead's toe stays on the wall, where at its own end face it would lie past it.
    fn outside_leaning(k: &mut Kernel, lean: f64) -> Brep {
        let t: f64 = 90.0_f64.to_radians();
        let d = (det::cos(t), det::sin(t));
        let x = (THICK + THICK * det::cos(t)) / det::sin(t);
        let pts = [
            (0.0, 0.0),
            (30.0, 0.0),
            (30.0, THICK),
            (x, THICK),
            (WALL * d.0 + THICK * d.1, WALL * d.1 - THICK * d.0),
            (WALL * d.0, WALL * d.1),
        ];
        let up = Vec3::new(-lean, 0.0, 1.0).unitize().unwrap();
        walls_along(k, &pts, up)
    }

    /// [`outside`] at 90 degrees with both walls swept along `(-lean, -lean, 1)`: each leans out
    /// over its bead by `atan(lean)`, and so does their corner edge. Both walls run on past the
    /// floor's edges (25) to 30, so each bead ends at the floor's edge with its toe on its wall.
    fn outside_both_leaning(k: &mut Kernel, lean: f64) -> Brep {
        let pts = [
            (0.0, 0.0),
            (30.0, 0.0),
            (30.0, THICK),
            (THICK, THICK),
            (THICK, 30.0),
            (0.0, 30.0),
        ];
        let up = Vec3::new(-lean, -lean, 1.0).unitize().unwrap();
        walls_along(k, &pts, up)
    }

    /// T30 (Q287): round an outside corner whose walls both lean out over their beads, 5.7
    /// degrees (each foot 0.5 mm off the floor's normal through the root, past the fit
    /// tolerance), the wrap-around's wall leg turns into the part near the walls' corner edge:
    /// the part's corner is cut from it and the weld is built with a notice naming the corner
    /// and the lean. Flat, legs 5 against 5 and against 8 (an arc, convex or concave, on a
    /// leaning wall is the bead's own gate's, [`WeldGap::ConvexNotProved`] and
    /// [`WeldGap::ConcaveNotProved`], refused before the corner as within the tolerance; a
    /// concave 0.5 is, on the PC, 5 Dec). Sound, the part unchanged, and the weld does not reach
    /// into the part: their union's volume is the sum of theirs.
    #[test]
    fn walls_leaning_out_over_their_beads_cut_the_wrap_with_a_notice() {
        let lean = 0.1_f64;
        for (second, h) in [([L; 2], 0.0), ([8.0, 8.0], 0.0)] {
            let mut k = kernel();
            let mut part = outside_both_leaning(&mut k, lean);
            let edges = joints(&k, &part, 90.0, false);
            let sizes = [
                ChamferSize::Distances([L; 2]),
                ChamferSize::Distances(second),
            ];
            let (mut body, notices) = beads_sized(&mut k, &mut part, &edges, &sizes, h);
            let [BeadNotice::WrapOnLeaningWalls { at, lean: told }] = notices[..] else {
                panic!("{second:?} h {h}: {notices:?}");
            };
            assert!(at.distance(Point3::ZERO) < 1e-9, "{at:?}");
            assert!((told - det::atan(lean).to_degrees()).abs() < 1e-6, "{told}");
            let (weld, walls) = (
                volume_to(&k, &mut body, 1e-8),
                volume_to(&k, &mut part, 1e-8),
            );
            let mut both = boolean_union(&mut k, body, part).unwrap();
            let sum = volume_to(&k, &mut both, 1e-8);
            println!(
                "leaning {second:?} h {h}: weld {weld}, union {sum}, apart {}",
                weld + walls
            );
            assert!(
                (sum - weld - walls).abs() < 1e-6 * sum,
                "{sum} {weld} {walls}"
            );
        }
    }

    /// Round an outside corner whose wall leans away from its bead the other bead's end toe
    /// lies past its wall's face at the corner (the walls' corner edge leans back from it), and
    /// the beads are refused before the corner, the part unchanged.
    #[test]
    fn a_wall_leaning_away_from_its_bead_at_an_outside_corner_is_refused() {
        let mut k = kernel();
        let mut part = outside_leaning(&mut k, -0.05);
        let edges = joints(&k, &part, 90.0, false);
        let before = smb(&k, &part);
        let sizes = [ChamferSize::Distances([L; 2]); 2];
        let err = weld_bead_body(&mut k, &mut part, &edges, &sizes, 0.0, &[], &[], SQUARE)
            .err()
            .unwrap();
        println!("leaning away: {err:?}");
        assert!(smb(&k, &part) == before, "the part changed");
    }

    /// Round an outside corner, a wall leaning within the fit tolerance. One wall leans
    /// 0.0012 rad out over its bead: its bead's foot is `L sin` of that, 0.006 mm, off the
    /// floor's normal through the root, within the fit tolerance (0.01 mm): the corner is
    /// built with no notice and no cut, the part unchanged. Both walls are planes (the sweep
    /// makes the wall along x, whose lines are oblique to it, its exact plane, #31191), so
    /// each joint is the planar bead's straight edge between two planes, whose convex arc is
    /// not gated: a convex arc of 2.5 is built as between square walls, sound. With the wall
    /// along x written as a flat B-spline surface its joint is not that edge, and the arc is
    /// held to the overhang bound, at two 45-degree toes `(5 sqrt 2 / 2) tan 22.5` = 1.4645:
    /// 2.5 is refused with that size, less the ten-thousandth the proof stops within.
    #[test]
    fn a_wall_leaning_within_the_fit_tolerance_builds_flat_round_an_outside_corner() {
        let sizes = [ChamferSize::Distances([L; 2]); 2];
        let mut k = kernel();
        let mut part = outside(&mut k, 90.0);
        let edges = joints(&k, &part, 90.0, false);
        if let Err(e) = weld_bead_body(&mut k, &mut part, &edges, &sizes, 2.5, &[], &[], SQUARE) {
            panic!("the convex beads round the square walls: {e:?}");
        }
        let mut k = kernel();
        let mut part = outside_leaning(&mut k, 0.0012);
        let edges = joints(&k, &part, 90.0, false);
        let before = smb(&k, &part);
        if let Err(e) = weld_bead_body(&mut k, &mut part, &edges, &sizes, 0.0, &[], &[], SQUARE) {
            panic!("the flat beads round the leaning wall: {e:?}");
        }
        assert!(smb(&k, &part) == before, "the part changed");
        // sound, the part unchanged
        let (_, notices) = beads_sized(&mut k, &mut part, &edges, &sizes, 2.5);
        assert!(notices.is_empty(), "{notices:?}");
        let mut k = kernel();
        let mut part = outside_leaning_spline_wall(&mut k, 0.0012, 0.0);
        let edges = joints(&k, &part, 90.0, false);
        let before = smb(&k, &part);
        let err = weld_bead_body(&mut k, &mut part, &edges, &sizes, 2.5, &[], &[], SQUARE)
            .err()
            .unwrap_or_else(|| panic!("the convex beads beside the B-spline wall were built"));
        assert!(smb(&k, &part) == before, "the part changed");
        assert_eq!(err.kind(), ErrorKind::FilletTooLarge, "{err:?}");
        let fit = err.fit().unwrap().size;
        assert!(fit < 1.46447 && fit > 1.46447 * (1.0 - 3e-4), "{fit}");
    }

    /// [`outside_leaning`] with the upright wall's outer face (the plane `y = 0`, whatever
    /// surface the sweep made it) written as a B-spline surface (some exporters write every
    /// plane so), its first control point moved `off` along the normal.
    fn outside_leaning_spline_wall(k: &mut Kernel, lean: f64, off: f64) -> Brep {
        use solidcore::nurbs::b_spline_curve::ControlPointForm;
        use solidcore::surface::surface::p2::SurfaceKind;
        use solidcore::surface::surface::Surface;
        let mut b = outside_leaning(k, lean);
        let faces: Vec<FaceId> = b.face_list().to_vec();
        let mut bent = 0;
        for f in faces {
            let old = b.face(f).unwrap().surface.clone().unwrap();
            // the swept walls are planes, extrusions or splines depending on the sweep
            let mut spline = match old.kind() {
                SurfaceKind::Plane(p) => p.base_with_nurb().unwrap().into_owned(),
                SurfaceKind::SurfOfExtrusion(e) => e.base_with_nurb(k).unwrap().into_owned(),
                SurfaceKind::BSpline(s) => s.clone(),
                _ => continue,
            };
            let net = spline.control_point_net().unwrap();
            let [p00, p01, p10, ..] = net.points[..] else {
                panic!("a bilinear net");
            };
            let n = (p01 - p00).cross(p10 - p00).unitize().unwrap();
            if n.y.abs() < 1.0 - 1e-12 || p00.y.abs() > 1e-9 {
                continue;
            }
            spline
                .set_control_point(ControlPointForm::NonRational, 0, 0, p00 + n * off, 1.0)
                .unwrap();
            let mut new = Surface::from(spline);
            new.set_owner(old.owner());
            b.face_mut(f).unwrap().surface = Some(new);
            bent += 1;
        }
        assert_eq!(
            bent, 1,
            "the upright wall's outer face (y = 0) was not found"
        );
        b
    }

    /// #26921 review: round an outside corner whose wall along y leans out over its bead
    /// (0.1, past the fit tolerance) the part's corner is cut from the wrap behind both walls'
    /// planes, so both walls must be flat. The upright wall written as a flat B-spline surface
    /// is flat: built with the notice, sound, the part unchanged. Its net's corner moved 1 mm
    /// off its plane (far past the fit tolerance) it is not, and the weld is refused.
    #[test]
    fn a_leaning_wall_beside_an_upright_b_spline_wall_wraps_where_that_wall_is_flat() {
        let sizes = [ChamferSize::Distances([L; 2]); 2];
        let mut k = kernel();
        let mut part = outside_leaning_spline_wall(&mut k, 0.1, 0.0);
        let edges = joints(&k, &part, 90.0, false);
        let (_, notices) = beads_sized(&mut k, &mut part, &edges, &sizes, 0.0);
        assert!(
            matches!(notices[..], [BeadNotice::WrapOnLeaningWalls { .. }]),
            "{notices:?}"
        );
        let mut k = kernel();
        let mut part = outside_leaning_spline_wall(&mut k, 0.1, 1.0);
        let edges = joints(&k, &part, 90.0, false);
        let before = smb(&k, &part);
        let got = weld_bead_body(&mut k, &mut part, &edges, &sizes, 0.0, &[], &[], SQUARE);
        let err = got
            .err()
            .unwrap_or_else(|| panic!("the weld beside the bent wall was built"));
        assert_not_built(&err, WeldGap::BeadsMeetAtVertex);
        assert!(smb(&k, &part) == before, "the part changed");
    }

    /// In an inside corner below 90 degrees a wall leaning off square to the floor is refused
    /// naming the vertex: the block that cuts each bead at the other's wall is sized for a
    /// square wall. Here the walls are swept leaning along -x: the wall along x stays upright,
    /// the wall along 60 degrees leans 2.5 degrees, its bead's foot `L sin` of that (0.22 mm)
    /// off the floor's normal through the root.
    #[test]
    fn a_wall_off_square_at_an_inside_corner_below_ninety_degrees_is_refused() {
        let mut k = kernel();
        let up = Vec3::new(-0.05, 0.0, 1.0).unitize().unwrap();
        let mut part = inside_along(&mut k, 60.0, up);
        let edges = joints(&k, &part, 60.0, false);
        let sizes = [ChamferSize::Distances([L; 2]); 2];
        let err = refused_at_a_vertex(&mut k, &mut part, &edges, &sizes, SQUARE);
        assert_not_built(&err, WeldGap::BeadsMeetAtVertex);
    }

    /// Round an outside corner a wall curved in its section is refused naming the vertex,
    /// though it stands upright at its bead's foot: the foot is not over the root, so the
    /// turned section would leave the second bead's. The part lies on its side: the floor is
    /// the plane y = 0, the first joint runs along z, the second along x. The first wall is a
    /// cylinder of radius 10 along its joint that leans out over its bead at the floor; the
    /// bead's foot on it, `L` from the root, is the cylinder's outermost point, `L^2 / 20`
    /// (1.25 mm) off the floor's normal through the root. The second wall is the flat end of
    /// the same block, square to the floor.
    #[test]
    fn a_wall_curved_in_its_section_at_an_outside_corner_is_refused() {
        let mut k = kernel();
        let radius = 10.0_f64;
        // the section's circle, its centre (across, up): through the root (the origin) and
        // the foot (across - radius, up), where the wall is upright, `L` apart
        let across = radius - L * L / (2.0 * radius);
        let up = (radius * radius - across * across).sqrt();
        let half = det::atan2(up, across).to_degrees();
        let top = 2.0 * up;
        let line = |a: (f64, f64), b: (f64, f64)| {
            Curve::from(
                create_line_segment(Point3::new(a.0, a.1, 0.0), Point3::new(b.0, b.1, 0.0))
                    .unwrap(),
            )
        };
        let curves = [
            line((0.0, 0.0), (WALL, 0.0)),
            line((WALL, 0.0), (WALL, top)),
            line((WALL, top), (0.0, top)),
            Curve::from(
                create_arc(
                    Point3::new(across, up, 0.0),
                    radius,
                    180.0 - half,
                    180.0 + half,
                )
                .unwrap(),
            ),
        ];
        let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
        let block =
            create_linear_sweep(&mut k, &refs, Vec3::new(0.0, 0.0, 1.0), WALL, true).unwrap();
        let floor = create_box(&mut k, Point3::new(-25.0, -4.0, -25.0), 50.0, 4.0, 50.0).unwrap();
        let mut part = boolean_union(&mut k, floor, block).unwrap();
        let edges = [
            pick_at(&k, &part, Point3::new(0.0, 0.0, WALL / 2.0)),
            pick_at(&k, &part, Point3::new(WALL / 2.0, 0.0, 0.0)),
        ];
        assert_ne!(edges[0], edges[1], "the two joints at the corner");
        let sizes = [ChamferSize::Distances([L; 2]); 2];
        let err = refused_at_a_vertex(&mut k, &mut part, &edges, &sizes, SQUARE);
        assert_not_built(&err, WeldGap::BeadsMeetAtVertex);
    }

    /// A third bead at an outside corner can only be on the walls' outer edge there, an
    /// outside edge: refused as invalid input before any corner is built, the part unchanged.
    #[test]
    fn a_third_bead_at_an_outside_corner_is_refused() {
        let mut k = kernel();
        let mut part = outside(&mut k, 90.0);
        let edges = joints(&k, &part, 90.0, true);
        let before = smb(&k, &part);
        let sizes = [ChamferSize::Distances([L; 2]); 3];
        let err = weld_bead_body(&mut k, &mut part, &edges, &sizes, 0.0, &[], &[], SQUARE)
            .err()
            .unwrap();
        assert!(matches!(err, SolidError::InvalidInput { .. }), "{err:?}");
        assert!(smb(&k, &part) == before, "the part changed");
    }

    /// An edge listed twice at a corner is refused as invalid input, not as a corner: one
    /// bead, not two in one place.
    #[test]
    fn an_edge_listed_twice_at_a_corner_is_refused_as_invalid_input() {
        let mut k = kernel();
        let mut part = inside(&mut k, 90.0);
        let e = joints(&k, &part, 90.0, false);
        let edges = [e[0], e[1], e[0]];
        let before = smb(&k, &part);
        let sizes = [ChamferSize::Distances([L; 2]); 3];
        let err = weld_bead_body(&mut k, &mut part, &edges, &sizes, 0.0, &[], &[], SQUARE)
            .err()
            .unwrap();
        assert!(matches!(err, SolidError::InvalidInput { .. }), "{err:?}");
        assert!(smb(&k, &part) == before, "the part changed");
    }
    // ---- corners on curved faces (T29) ----
    //
    // A rod (a tube's outside: a cylinder of radius ROD) standing on the floor, and a gusset
    // `GAP` off its axis (its faces `y = GAP` and `y = GAP + THICK`, from inside the rod out
    // to x = 30). On the gusset's near side the two beads meet at `acos(GAP / ROD)`, 60
    // degrees: below 90 degrees each runs into the other's wall, the gusset's bead into the
    // rod and the rod's bead into the gusset, and each is cut there: at the gusset's plane, and
    // at the rod's own cylinder.

    /// The rod's radius (mm).
    const ROD: f64 = 10.0;
    /// How far the gusset's near face lies off the rod's axis (mm).
    const GAP: f64 = 5.0;

    /// The floor (a 80 x 80 x 4 plate, its top at z = 0), the rod (30 high) and the gusset
    /// (`HIGH` high), as three parts, turned and moved by `place`.
    fn rod_and_gusset(k: &mut Kernel, place: &Axis2Placement) -> Vec<Brep> {
        use solidcore::topology::brep::p5::transform;
        let plate = create_box(k, Point3::new(-40.0, -40.0, -4.0), 80.0, 80.0, 4.0).unwrap();
        let rod = create_cylinder(k, Point3::new(0.0, 0.0, 0.0), ROD, 30.0).unwrap();
        let pts = [
            (0.0, GAP),
            (30.0, GAP),
            (30.0, GAP + THICK),
            (0.0, GAP + THICK),
        ];
        let curves: Vec<Curve> = (0..pts.len())
            .map(|i| {
                let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
                Curve::from(
                    create_line_segment(Point3::new(a.0, a.1, 0.0), Point3::new(b.0, b.1, 0.0))
                        .unwrap(),
                )
            })
            .collect();
        let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
        let gusset = create_linear_sweep(k, &refs, Vec3::new(0.0, 0.0, 1.0), HIGH, true).unwrap();
        let mut parts = vec![plate, rod, gusset];
        for p in &mut parts {
            transform(k, p, place, None, true).unwrap();
        }
        parts
    }

    /// The three parts as one.
    fn rod_and_gusset_as_one(k: &mut Kernel) -> Brep {
        let mut parts = rod_and_gusset(k, &Axis2Placement::IDENTITY);
        let g = parts.pop().unwrap();
        let r = parts.pop().unwrap();
        let p = parts.pop().unwrap();
        let p = boolean_union(k, p, r).unwrap();
        boolean_union(k, p, g).unwrap()
    }

    /// The point of the rod's foot at `angle` radians from x.
    fn on_rod(angle: f64) -> Point3 {
        Point3::new(ROD * det::cos(angle), ROD * det::sin(angle), 0.0)
    }

    /// The corner on the gusset's near side, where its face meets the rod on the floor.
    fn near_corner() -> Point3 {
        Point3::new((ROD * ROD - GAP * GAP).sqrt(), GAP, 0.0)
    }

    /// `b` as a body of its own, read back from its file: a copy a boolean may take.
    fn copy_of(k: &mut Kernel, b: &Brep) -> Brep {
        let bytes = smb(k, b);
        let fresh = Brep::new();
        let mut store = AttributeStore::new();
        let mut records = NotifyRecords::new();
        let key_of = |e| fresh.owner_identity(e);
        let mut env = TopologyEnv {
            all_attributes: &[],
            attributes: &mut store,
            key_of: &key_of,
            records: &mut records,
            next_key: 1 << 50,
        };
        let mut copy = read_brep_from_file(k, Some(bytes), true, false, &mut env).unwrap();
        copy.refresh_cached_topology();
        copy
    }

    /// Whether `p` lies inside a rod of radius `ROD` about the vertical through `(x, 0)`,
    /// deeper than `e`.
    fn in_rod(p: Point3, x: f64, e: f64) -> bool {
        det::hypot(p.x - x, p.y) < ROD - e && p.z > e
    }

    /// Whether `p` lies inside the rod on the origin or the gusset, deeper than `e`.
    fn in_rod_or_gusset(p: Point3, e: f64) -> bool {
        let gusset = p.x > e
            && p.x < 30.0 - e
            && p.y > GAP + e
            && p.y < GAP + THICK - e
            && p.z > e
            && p.z < HIGH - e;
        in_rod(p, 0.0, e) || gusset
    }

    /// The weld does not reach into the walls: none of its vertices lies `inside` them deeper
    /// than `1e-6` (a bead not cut at a wall it runs into has its end section's toe there), nor
    /// below the floor, and no point along its edges deeper than the weld's fit tolerance (a
    /// cut not on the wall's own surface, a plane across a rod, leaves the edges of its face
    /// inside the rod between their ends).
    fn clear_of(k: &Kernel, weld: &Brep, inside: &dyn Fn(Point3, f64) -> bool) {
        use solidcore::blend::foot_blend::WELD_FIT_TOLERANCE;
        for &v in weld.vertex_list() {
            let p = weld.vertex(v).unwrap().point;
            assert!(
                !inside(p, 1e-6) && p.z > -1e-6,
                "a vertex of the weld in a wall: {p:?}"
            );
        }
        for &e in weld.edge_list() {
            let Some(curve) = edge::curve(weld, e).unwrap() else {
                continue;
            };
            let ivl = edge::interval(weld, e).unwrap();
            for i in 1..16_u32 {
                let t = ivl.min() + (ivl.max() - ivl.min()) * f64::from(i) / 16.0;
                let p = curve.evaluate(k, t, 0, true, false).unwrap()[0];
                assert!(
                    !inside(p, WELD_FIT_TOLERANCE) && p.z > -WELD_FIT_TOLERANCE,
                    "a point along an edge of the weld in a wall: {p:?}"
                );
            }
        }
    }

    /// T29: a bead in a corner below 90 degrees against a rod (a tube's outside) is cut at the
    /// rod's own cylinder, and the rod's bead at the gusset's plane. The rod's foot is split by
    /// its seam (at x) 5.2 mm from the corner, less than the rod's bead's part behind the
    /// gusset: that part runs on into the next piece of the foot, which is cut as well. Flat,
    /// convex and concave: sound, the part unchanged, the weld clear of the part.
    #[test]
    fn beads_in_a_corner_below_ninety_degrees_against_a_rod_are_cut_at_its_cylinder() {
        let mut k = kernel();
        let mut part = rod_and_gusset_as_one(&mut k);
        let c = near_corner();
        let edges = [
            pick_at(&k, &part, c + Vec3::new(8.0, 0.0, 0.0)),
            pick_at(&k, &part, on_rod(det::atan2(GAP, c.x) - 0.4)),
            pick_at(&k, &part, on_rod(-0.4)),
        ];
        for h in [0.0, 1.0, -0.5] {
            let before = smb(&k, &part);
            let sizes = [ChamferSize::Distances([L; 2]); 3];
            let mut body =
                weld_bead_body(&mut k, &mut part, &edges, &sizes, h, &[], &[], SQUARE).unwrap();
            assert!(smb(&k, &part) == before, "h {h}: the part changed");
            let checked = check_brep(&mut k, &mut body, CheckLevel::Level2).unwrap();
            assert_eq!(checked.failures().count(), 0, "h {h}: {checked:?}");
            clear_of(&k, &body, &in_rod_or_gusset);
            println!("h {h}: volume {}", volume_to(&k, &mut body, 1e-8));
        }
    }

    /// T29: two rods standing on the floor, overlapping (centres 16 apart, radius 10): the
    /// air between them at their crossing is a corner of 74 degrees, both walls curved. Each
    /// bead is cut at the other's cylinder: sound, the part unchanged, the weld clear of it.
    #[test]
    fn beads_in_a_corner_between_two_rods_are_cut_at_each_other() {
        let mut k = kernel();
        let plate = create_box(&mut k, Point3::new(-40.0, -40.0, -4.0), 80.0, 80.0, 4.0).unwrap();
        let a = create_cylinder(&mut k, Point3::new(-8.0, 0.0, 0.0), ROD, 30.0).unwrap();
        let b = create_cylinder(&mut k, Point3::new(8.0, 0.0, 0.0), ROD, 30.0).unwrap();
        let p = boolean_union(&mut k, plate, a).unwrap();
        let mut part = boolean_union(&mut k, p, b).unwrap();
        let edges = [
            pick_at(&k, &part, Point3::new(-8.0, -ROD, 0.0)),
            pick_at(&k, &part, Point3::new(8.0, -ROD, 0.0)),
        ];
        let before = smb(&k, &part);
        let sizes = [ChamferSize::Distances([L; 2]); 2];
        let mut body =
            weld_bead_body(&mut k, &mut part, &edges, &sizes, 0.0, &[], &[], SQUARE).unwrap();
        assert!(smb(&k, &part) == before, "the part changed");
        let checked = check_brep(&mut k, &mut body, CheckLevel::Level2).unwrap();
        assert_eq!(checked.failures().count(), 0, "{checked:?}");
        clear_of(&k, &body, &|p, e| in_rod(p, -8.0, e) || in_rod(p, 8.0, e));
    }

    /// A rod's bead no longer than the bound on its part behind the gusset's wall (only the
    /// piece of the foot up to the seam named, 5.2 mm, against `lead / sin` = 6.9 mm at legs 6)
    /// is cut at the gusset and keeps the rest: its root runs out from the corner in front of the
    /// gusset, 5 mm in front at the seam. One sound body, the part unchanged, the weld clear of
    /// it. Both beads are heights over the floor, `1 + y` along the gusset (`-1 <= y <= 5`,
    /// `8.66 <= x <= 30`, outside the rod) and `16 - r` round the rod (`10 <= r <= 16`, 0 to 30
    /// degrees, `y <= 5`); the larger of the two summed over the floor, on a grid of 0.7 um,
    /// gives 391.417 mm3. A bead that keeps nothing is refused (`keeps_material`'s unit test in
    /// `weld_bead`), as is a run that reaches a gap
    /// ([`a_rod_s_bead_whose_run_has_a_gap_before_the_seam_is_refused_at_the_corner`]).
    #[test]
    fn a_rod_s_bead_no_longer_than_its_part_behind_the_gusset_keeps_what_the_cut_leaves() {
        let mut k = kernel();
        let mut part = rod_and_gusset_as_one(&mut k);
        let c = near_corner();
        let edges = [
            pick_at(&k, &part, c + Vec3::new(8.0, 0.0, 0.0)),
            pick_at(&k, &part, on_rod(det::atan2(GAP, c.x) - 0.4)),
        ];
        let sizes = [ChamferSize::Distances([6.0; 2]); 2];
        let before = smb(&k, &part);
        let mut body =
            weld_bead_body(&mut k, &mut part, &edges, &sizes, 0.0, &[], &[], SQUARE).unwrap();
        assert!(smb(&k, &part) == before, "the part changed");
        let checked = check_brep(&mut k, &mut body, CheckLevel::Level2).unwrap();
        assert_eq!(checked.failures().count(), 0, "{checked:?}");
        clear_of(&k, &body, &in_rod_or_gusset);
        let got = volume_to(&k, &mut body, 1e-5);
        assert!((got - 391.417).abs() < 1e-3 * 391.417, "{got}");
    }

    /// #26921 review: the rod's bead in the corner is cut on into the next piece of the foot
    /// (past the seam) only along material that runs on. Welded in spans with a gap (0 to 0.5
    /// and 0.6 to 1 of each joint), the piece up to the seam has bead at the corner only on
    /// the span there (at most 2.6 of its 5.2 mm), short of its part behind the gusset
    /// (`L / sin 60` = 5.8 mm), and the gap
    /// parts it from the next piece: refused naming the corner, the part unchanged. Welded
    /// whole, the run reaches on past the seam and builds
    /// ([`beads_in_a_corner_below_ninety_degrees_against_a_rod_are_cut_at_its_cylinder`]).
    #[test]
    fn a_rod_s_bead_whose_run_has_a_gap_before_the_seam_is_refused_at_the_corner() {
        let mut k = kernel();
        let mut part = rod_and_gusset_as_one(&mut k);
        let c = near_corner();
        let edges = [
            pick_at(&k, &part, c + Vec3::new(8.0, 0.0, 0.0)),
            pick_at(&k, &part, on_rod(det::atan2(GAP, c.x) - 0.4)),
            pick_at(&k, &part, on_rod(-0.4)),
        ];
        let spans = [
            BeadSpan::new(0.0, 0.5).unwrap(),
            BeadSpan::new(0.6, 1.0).unwrap(),
        ];
        let sizes = [ChamferSize::Distances([L; 2]); 3];
        let before = smb(&k, &part);
        let err = weld_bead_body(&mut k, &mut part, &edges, &sizes, 0.0, &[], &spans, SQUARE)
            .err()
            .unwrap();
        assert!(smb(&k, &part) == before, "the part changed");
        assert_not_built(&err, WeldGap::BeadsMeetAtVertex);
    }

    /// The face of `b` that the edges nearest `p` and `q` (each `place`d) share.
    fn face_of(k: &Kernel, b: &Brep, place: &Axis2Placement, p: [f64; 3], q: [f64; 3]) -> FaceId {
        let at = |p: [f64; 3]| {
            let at = place.transform_point(Point3::new(p[0], p[1], p[2]));
            edge::faces(b, pick(k, b, [at.x, at.y, at.z]), None).unwrap()
        };
        let (a, c) = (at(p), at(q));
        let shared: Vec<FaceId> = a.into_iter().filter(|f| c.contains(f)).collect();
        assert_eq!(shared.len(), 1, "{p:?} {q:?}");
        shared[0]
    }

    /// The weld round the rod and along the gusset's near side, on the three parts apart
    /// ([`beads_among`]): the gusset's foot from the corner out, and the rod's foot from the
    /// corner round the far side to the gusset's other face (the arc the gusset does not
    /// stand on), each joint `place`d with the parts.
    fn weld_of_three(
        k: &mut Kernel,
        parts: &mut [Brep],
        place: &Axis2Placement,
        h: f64,
    ) -> solidcore::Result<Brep> {
        use solidcore::blend::weld_bead::{beads_among, BeadJoint};
        let c = near_corner();
        let (top, rod, side) = (
            face_of(k, &parts[0], place, [0.0, -40.0, 0.0], [0.0, 40.0, 0.0]),
            face_of(k, &parts[1], place, [0.0, -ROD, 0.0], [0.0, -ROD, 30.0]),
            face_of(k, &parts[2], place, [15.0, GAP, 0.0], [15.0, GAP, HIGH]),
        );
        let far = det::atan2(
            GAP + THICK,
            ((ROD * ROD) - (GAP + THICK) * (GAP + THICK)).sqrt(),
        );
        let mut along = Curve::from(create_line_segment(c, Point3::new(30.0, GAP, 0.0)).unwrap());
        // the arc from the far face's corner round by -x to the near corner, counter-clockwise
        let mut round = Curve::from(
            create_arc(
                Point3::new(0.0, 0.0, 0.0),
                ROD,
                far.to_degrees() - 360.0,
                det::atan2(GAP, c.x).to_degrees(),
            )
            .unwrap(),
        );
        along.transform(k, place, None).unwrap();
        round.transform(k, place, None).unwrap();
        let joints = vec![
            BeadJoint::Faces {
                bodies: [2, 0],
                faces: [side, top],
                joint: Box::new(along),
            },
            BeadJoint::Faces {
                bodies: [1, 0],
                faces: [rod, top],
                joint: Box::new(round),
            },
        ];
        let sizes = vec![ChamferSize::Distances([L; 2]); joints.len()];
        let mut refs: Vec<&mut Brep> = parts.iter_mut().collect();
        beads_among(k, &mut refs, &joints, &sizes, h, &[], SQUARE)
    }

    /// T29 on separate parts (T292): the plate, the rod and the gusset apart, the corner found
    /// where the two joints' ends meet; flat and convex: sound, no part changed, the weld clear
    /// of each part. And it follows the parts (T216): built on the parts turned 37 degrees
    /// about (1, 2, 3) and moved, then read back from their files, it is the weld built in
    /// place turned and moved alike: as many faces, the same volume, every vertex where the
    /// moved one has one.
    #[test]
    fn a_corner_against_a_rod_on_separate_parts_builds_and_follows_them() {
        use solidcore::topology::brep::p5::transform;
        let mut place = Axis2Placement::IDENTITY;
        place.rotate_about_axis(
            37f64.to_radians(),
            Vec3::new(1.0, 2.0, 3.0).unitize().unwrap(),
        );
        place.translate(Vec3::new(10.0, -20.0, 5.0));
        for h in [0.0, 1.0] {
            let mut k = kernel();
            let mut parts = rod_and_gusset(&mut k, &Axis2Placement::IDENTITY);
            let before: Vec<Vec<u8>> = parts.iter().map(|p| smb(&k, p)).collect();
            let mut weld = weld_of_three(&mut k, &mut parts, &Axis2Placement::IDENTITY, h).unwrap();
            let after: Vec<Vec<u8>> = parts.iter().map(|p| smb(&k, p)).collect();
            assert!(before == after, "h {h}: a part changed");
            let checked = check_brep(&mut k, &mut weld, CheckLevel::Level2).unwrap();
            assert_eq!(checked.failures().count(), 0, "h {h}: {checked:?}");
            clear_of(&k, &weld, &in_rod_or_gusset);
            // the parts turned and moved, then read back
            let mut moved: Vec<Brep> = rod_and_gusset(&mut k, &place)
                .iter()
                .map(|p| copy_of(&mut k, p))
                .collect();
            let mut there = weld_of_three(&mut k, &mut moved, &place, h).unwrap();
            let mut turned = copy_of(&mut k, &weld);
            transform(&mut k, &mut turned, &place, None, true).unwrap();
            assert_eq!(
                there.face_list().len(),
                turned.face_list().len(),
                "h {h}: the faces"
            );
            let (v1, v2) = (
                volume_to(&k, &mut turned, 1e-8),
                volume_to(&k, &mut there, 1e-8),
            );
            assert!((v1 - v2).abs() < 1e-6 * v1, "h {h}: {v1} {v2}");
            for &v in turned.vertex_list() {
                let p = turned.vertex(v).unwrap().point;
                let near = there
                    .vertex_list()
                    .iter()
                    .map(|&w| there.vertex(w).unwrap().point.distance(p))
                    .fold(f64::INFINITY, f64::min);
                assert!(near < 1e-6, "h {h}: a vertex {near} from the moved weld's");
            }
        }
    }

    /// On the three parts apart ([`beads_among`]): the rod's whole foot as one closed joint,
    /// starting and ending at the near corner, and the gusset's foot from that corner out,
    /// welded in `spans`.
    fn closed_and_open(
        k: &mut Kernel,
        parts: &mut [Brep],
        spans: &[BeadSpan],
    ) -> solidcore::Result<Brep> {
        use solidcore::blend::weld_bead::{beads_among, BeadJoint};
        let place = Axis2Placement::IDENTITY;
        let c = near_corner();
        let (top, rod, side) = (
            face_of(k, &parts[0], &place, [0.0, -40.0, 0.0], [0.0, 40.0, 0.0]),
            face_of(k, &parts[1], &place, [0.0, -ROD, 0.0], [0.0, -ROD, 30.0]),
            face_of(k, &parts[2], &place, [15.0, GAP, 0.0], [15.0, GAP, HIGH]),
        );
        let start = det::atan2(GAP, c.x).to_degrees();
        let along = Curve::from(create_line_segment(c, Point3::new(30.0, GAP, 0.0)).unwrap());
        // a whole turn ending at the corner (the angles within -360 to 360)
        let round = Curve::from(create_arc(Point3::ZERO, ROD, start - 360.0, start).unwrap());
        let joints = vec![
            BeadJoint::Faces {
                bodies: [2, 0],
                faces: [side, top],
                joint: Box::new(along),
            },
            BeadJoint::Faces {
                bodies: [1, 0],
                faces: [rod, top],
                joint: Box::new(round),
            },
        ];
        let sizes = vec![ChamferSize::Distances([L; 2]); joints.len()];
        let mut refs: Vec<&mut Brep> = parts.iter_mut().collect();
        beads_among(k, &mut refs, &joints, &sizes, 0.0, spans, SQUARE)
    }

    /// #26921 review: a closed joint whose two ends meet an open joint's end. Welded whole,
    /// both of the closed joint's ends are in the corner, two bead ends of one joint, which is
    /// refused naming the corner. Welded on the middle of each joint only (0.2 to 0.8), no
    /// span reaches the corner: every end there is a free end, and the weld builds, sound, no
    /// part changed.
    #[test]
    fn a_closed_joint_meeting_an_open_one_builds_where_its_spans_leave_its_ends_free() {
        let mut k = kernel();
        let mut parts = rod_and_gusset(&mut k, &Axis2Placement::IDENTITY);
        let before: Vec<Vec<u8>> = parts.iter().map(|p| smb(&k, p)).collect();
        let err = closed_and_open(&mut k, &mut parts, &[]).err().unwrap();
        assert_not_built(&err, WeldGap::BeadsMeetAtVertex);
        let middle = [BeadSpan::new(0.2, 0.8).unwrap()];
        let mut weld = closed_and_open(&mut k, &mut parts, &middle).unwrap();
        let checked = check_brep(&mut k, &mut weld, CheckLevel::Level2).unwrap();
        assert_eq!(checked.failures().count(), 0, "{checked:?}");
        let after: Vec<Vec<u8>> = parts.iter().map(|p| smb(&k, p)).collect();
        assert!(before == after, "a part changed");
    }
}

/// #21138: a leg below the body's resolution (eight times its tolerance) is a toe on the edge
/// within tolerance, a sliver, and is refused as a chamfer's setback that small is (#21004):
/// `SizeBelowResolution` naming the edge and the leg, before anything is built and before
/// the sagitta's bound. In the square corner a distance of 0.001 at an angle of 1e-300 gives
/// the second leg 0.001 sin(1e-300) / sin(pi/2 + 1e-300) = 1e-303; a leg of 1e-9 given as a
/// distance is refused alike. The same distance at 22.5 degrees (second leg 0.001 tan(22.5
/// degrees) = 0.000414) builds.
#[test]
fn a_leg_below_the_body_s_resolution_is_refused_naming_the_edge() {
    let mut k = kernel();
    let (mut b, at) = corner(&mut k, FRAC_PI_2);
    let edge = pick(&k, &b, at);
    let tolerance = b.tolerance();
    let before = smb(&k, &b);
    let sliver = ChamferSize::DistanceAngle {
        distance: 0.001,
        angle: 1e-300,
    };
    for (size, sagitta, leg) in [
        (sliver, 0.0, 1e-303),
        (sliver, 1.0, 1e-303),
        (ChamferSize::Distances([SETBACK, 1e-9]), 0.0, 1e-9),
    ] {
        let err = beads_apart(&mut k, &mut b, &[edge], &[size], sagitta, &[]).unwrap_err();
        let Some(&BlendFailure::SizeBelowResolution {
            size: got,
            tolerance: t,
        }) = err.blend_failure()
        else {
            panic!("{size:?}, sagitta {sagitta}: {err:?}");
        };
        // the leg below resolution, not the distance asked: positive, finite, a sliver
        assert!(got > 0.0 && (got - leg).abs() <= 1e-12 * leg, "{got} {leg}");
        assert_eq!(t, tolerance);
        assert_eq!(err.kind(), ErrorKind::InvalidInput, "{err:?}");
        assert_eq!(err.entity(), Some(EntityRef::Edge(edge)), "{err:?}");
        assert_eq!(named_edge(&err), Some(edge), "{err:?}");
        assert_eq!(err.operation(), "blend::weld_bead");
        assert_eq!(
            solidcore::error::upstream_status(&err),
            Some(solidcore::error::SM_ERR_INVALID_INPUT)
        );
        assert!(smb(&k, &b) == before, "the corner changed");
    }
    let good = ChamferSize::DistanceAngle {
        distance: 0.001,
        angle: PI / 8.0,
    };
    let beads = beads_apart(&mut k, &mut b, &[edge], &[good], 0.0, &[]).unwrap();
    assert_eq!(beads.len(), 1);
    assert!(smb(&k, &b) == before, "the corner changed");
}

// ---- joints as other CAD systems export them (T81) ----
//
// An imported part can carry a straight joint split into two edges by a vertex, or a straight
// edge written as a B-spline curve (some exporters write both). The bead takes each piece,
// and a B-spline proved straight, as it takes a line.

/// The square corner with its edge split at the middle by a vertex, and the two pieces.
fn split_corner(k: &mut Kernel) -> (Brep, [EdgeId; 2]) {
    let (mut b, at) = corner(k, FRAC_PI_2);
    let e = pick(k, &b, at);
    let pieces = split_in_two(k, &mut b, e);
    (b, pieces)
}

/// `e` of `b` split by a vertex at its middle; its two pieces.
fn split_in_two(k: &mut Kernel, b: &mut Brep, e: EdgeId) -> [EdgeId; 2] {
    use solidcore::geom::object::ObjectRef;
    use solidcore::topology::brep::p9;
    use solidcore::topology::loopuse::notify_ref;
    b.set_editing_enabled(true);
    let pieces = {
        let mut state = ArenaNotifyState::new(b);
        p9::make_vertex_split_edge(k, b, e, 0.5, &mut state.env(None), &|edge, kind| {
            ObjectRef {
                key: notify_ref(EntityRef::Edge(edge)).key,
                type_code: kind,
            }
        })
        .unwrap()
        .edges
        .unwrap()
    };
    b.set_editing_enabled(false);
    b.refresh_cached_topology();
    pieces
}

/// A straight joint split by a vertex: both pieces lie between the same two planes, so their
/// beads are built, one body each, flush at the vertex; together they are the section along
/// the whole edge, and the corner keeps its faces, edges and volume.
#[test]
fn a_joint_split_by_a_vertex_gets_a_bead_on_each_piece() {
    for h in [0.0, 1.0, -1.0] {
        let mut k = kernel();
        let (mut b, pieces) = split_corner(&mut k);
        let (faces, edges) = (b.face_list().len(), b.edge_list().len());
        let before = volume(&k, &mut b);
        let size = ChamferSize::Distances([SETBACK; 2]);
        let beads = beads_apart(&mut k, &mut b, &pieces, &[size; 2], h, &[]).unwrap();
        // the split left its pieces' uses without trim curves, which the bead's evaluations
        // may cache (as `beads_apart` says): the corner's shape is compared, not its file
        assert_eq!(
            (b.face_list().len(), b.edge_list().len()),
            (faces, edges),
            "h {h}"
        );
        assert!(
            (volume(&k, &mut b) - before).abs() <= 1e-9 * before,
            "h {h}"
        );
        assert_eq!(beads.len(), 2, "h {h}");
        let want = bead([SETBACK; 2], FRAC_PI_2, h).section_area() * LENGTH / 2.0;
        for mut one in beads {
            let got = volume(&k, &mut one);
            assert!(
                ((got - want) / want).abs() <= 1e-6,
                "h {h}: {got} against {want}"
            );
            assert_eq!(one.face_list().len(), 5, "h {h}");
            assert_sound(&mut k, &mut one, "a piece's bead");
        }
    }
}

/// The square corner with its edge's line replaced by `curve(a, z)`, a B-spline from the
/// edge's start `a` to its end `z`, reparameterized onto the edge's interval so the edge's
/// parameters (and its uses' trim curves) keep their meaning; and the edge.
fn corner_with_edge_curve(
    k: &mut Kernel,
    curve: impl Fn(Point3, Point3) -> solidcore::nurbs::b_spline_curve::BSplineCurve,
) -> (Brep, EdgeId) {
    let (mut b, at) = corner(k, FRAC_PI_2);
    let e = pick(k, &b, at);
    let interval = edge::interval(&b, e).unwrap();
    let old = b.edge(e).unwrap().curve.as_ref().unwrap();
    let a = old.evaluate_point(k, interval.min()).unwrap();
    let z = old.evaluate_point(k, interval.max()).unwrap();
    let owner = old.owner();
    let mut spline = curve(a, z);
    spline.edit_parameterization(&interval).unwrap();
    let mut new = Curve::from(spline);
    new.set_owner(owner, Some(solidcore::topology::brep::p2::brep_ref(&b)));
    b.edge_mut(e).unwrap().curve = Some(new);
    (b, e)
}

/// A straight edge written as a cubic B-spline (a line segment raised to degree 3: four
/// collinear control points) gets the bead a line gets; a B-spline bowed 0.125 off the line
/// (an arc of a circle of radius about 10000 through the edge's ends) is refused as a joint
/// not straight, naming the edge. The corner's file is the same after either.
#[test]
fn a_straight_edge_written_as_a_b_spline_gets_its_bead() {
    use solidcore::nurbs::b_spline_curve::{BSplineCurve, NurbCircleParam};
    let size = ChamferSize::Distances([SETBACK; 2]);
    for h in [0.0, 1.0] {
        let mut k = kernel();
        let (mut b, e) = corner_with_edge_curve(&mut k, |a, z| {
            let mut c = BSplineCurve::create_line_segment(3, a, z).unwrap();
            c.degree_elevate(3).unwrap();
            c
        });
        let before = smb(&k, &b);
        let mut body = beads_apart(&mut k, &mut b, &[e], &[size], h, &[])
            .unwrap()
            .remove(0);
        assert!(smb(&k, &b) == before, "h {h}: the corner changed");
        let want = bead([SETBACK; 2], FRAC_PI_2, h).section_area() * LENGTH;
        let got = volume(&k, &mut body);
        assert!(
            ((got - want) / want).abs() <= 1e-6,
            "h {h}: {got} against {want}"
        );
        assert_sound(&mut k, &mut body, "the bead on a B-spline edge");
    }
    let mut k = kernel();
    let (mut b, e) = corner_with_edge_curve(&mut k, |a, z| {
        // the circle through both ends with its centre 10000 off the edge's middle, in the
        // plane x = y (into the air between the faces): it bows 0.125 off the line
        let mid = (a + z) * 0.5;
        let off = Vec3::new(-1.0, -1.0, 0.0) * (10000.0 / 2f64.sqrt());
        BSplineCurve::create_arc_from_points(mid + off, a, z, NurbCircleParam::Quadratic).unwrap()
    });
    let before = smb(&k, &b);
    let err = beads_apart(&mut k, &mut b, &[e], &[size], 1.0, &[]).unwrap_err();
    assert_not_built(&err, WeldGap::CurvedJoint);
    assert_eq!(named_edge(&err), Some(e), "{err:?}");
    assert!(smb(&k, &b) == before, "the corner changed");
}

/// Unequal legs on a split joint, the first leg along the same face on both pieces: the two
/// beads have the same section, so they meet flush, their toes at the shared vertex the same
/// two points (6 up one face, 3 along the other); each is half the section along the edge.
#[test]
fn unequal_legs_on_a_split_joint_meet_flush_along_the_same_face() {
    let legs: [f64; 2] = [6.0, 3.0];
    let h = 0.8;
    let mut k = kernel();
    let (mut b, pieces) = split_corner(&mut k);
    let face = edge::faces(&b, pieces[0], None).unwrap()[0];
    let size = ChamferSize::Distances(legs);
    let pair = pair_first(&b, pieces[0], face);
    let beads = beads_apart(&mut k, &mut b, &pieces, &[size; 2], h, &[Some(pair); 2]).unwrap();
    assert_eq!(beads.len(), 2);
    let chord = (legs[0] * legs[0] + legs[1] * legs[1]).sqrt();
    let want = (0.5 * legs[0] * legs[1] + segment_area(chord, h)) * LENGTH / 2.0;
    let mut toes_seen = Vec::new();
    for mut one in beads {
        let got = volume(&k, &mut one);
        assert!(((got - want) / want).abs() <= 1e-6, "{got} against {want}");
        // the toes at the shared vertex (z = LENGTH / 2): the bead's vertices off the edge
        let mut toes: Vec<(f64, f64)> = one
            .vertex_list()
            .iter()
            .map(|&v| solidcore::topology::vertex::point(&one, v).unwrap())
            .filter(|p| (p.z - LENGTH / 2.0).abs() <= 1e-9 && (p.x.abs() + p.y.abs()) > 1e-9)
            .map(|p| (p.x, p.y))
            .collect();
        assert_eq!(toes.len(), 2, "{toes:?}");
        toes.sort_by(|p, q| p.0.total_cmp(&q.0));
        toes_seen.push(toes);
    }
    let close =
        |p: (f64, f64), q: (f64, f64)| (p.0 - q.0).abs() <= 1e-9 && (p.1 - q.1).abs() <= 1e-9;
    let [first, second] = [&toes_seen[0], &toes_seen[1]];
    assert!(
        close(first[0], second[0]) && close(first[1], second[1]),
        "{toes_seen:?}"
    );
    // the square corner's faces are x = 0 and y = 0
    assert!(
        (close(first[0], (0.0, 6.0)) && close(first[1], (3.0, 0.0)))
            || (close(first[0], (0.0, 3.0)) && close(first[1], (6.0, 0.0))),
        "{toes_seen:?}"
    );
}

/// A cubic from `a` to `z` (the square corner's edge, along z) whose farthest control point
/// lies `off` from the line through them, across it toward x = y: the line from a start
/// moved that way, raised to degree 3, its start put back at `a`. Its inner control points
/// then lie a share of the move off the line, the first the most; the move is scaled so that
/// share is `off`.
fn line_bowed_by(a: Point3, z: Point3, off: f64) -> solidcore::nurbs::b_spline_curve::BSplineCurve {
    use solidcore::nurbs::b_spline_curve::BSplineCurve;
    let across = Vec3::new(1.0, 1.0, 0.0) * (1.0 / 2f64.sqrt());
    let moved = |m: f64| {
        let mut c = BSplineCurve::create_line_segment(3, a + across * m, z).unwrap();
        c.degree_elevate(3).unwrap();
        c.edit_end_point(a, true, None).unwrap();
        c
    };
    let share = (moved(1.0).control_polygon().unwrap().0[1] - a).dot(across);
    assert!(share > 0.0 && share < 1.0, "{share}");
    moved(off / share)
}

/// The tolerance a B-spline edge is proved straight within is the edge's own, at least the
/// body's: with the edge's own at 0 (as a new or split edge has it), a cubic whose farthest
/// control point lies 0.5 times the body's tolerance off the line gets the line's bead, and
/// one 2 times off is refused as a joint not straight, naming the edge. The corner's file is
/// the same after either.
#[test]
fn a_b_spline_edge_is_straight_within_the_body_s_tolerance() {
    let size = ChamferSize::Distances([SETBACK; 2]);
    for (times, builds) in [(0.5, true), (2.0, false)] {
        let mut k = kernel();
        let tol = corner(&mut k, FRAC_PI_2).0.tolerance();
        assert!(tol > 0.0, "{tol}");
        let (mut b, e) = corner_with_edge_curve(&mut k, |a, z| line_bowed_by(a, z, times * tol));
        b.edge_mut(e).unwrap().tolerance = 0.0;
        let before = smb(&k, &b);
        let got = beads_apart(&mut k, &mut b, &[e], &[size], 1.0, &[]);
        assert!(smb(&k, &b) == before, "{times}: the corner changed");
        if builds {
            let mut body = got.unwrap().remove(0);
            let want = bead([SETBACK; 2], FRAC_PI_2, 1.0).section_area() * LENGTH;
            let v = volume(&k, &mut body);
            assert!(((v - want) / want).abs() <= 1e-6, "{v} against {want}");
        } else {
            let err = got.unwrap_err();
            assert_not_built(&err, WeldGap::CurvedJoint);
            assert_eq!(named_edge(&err), Some(e), "{err:?}");
        }
    }
}

/// The bead face's definition decides its placements within the part's tolerance, whatever
/// the edge's own (brett19 on #22603): with the edge's own at 0 (a new or split edge) or 50
/// times the body's (a loose import), the flat and the convex bead store the body's tolerance
/// and keep their section along the edge.
#[test]
fn a_bead_s_definition_reads_the_body_s_tolerance_not_the_edge_s() {
    let size = ChamferSize::Distances([SETBACK; 2]);
    for times in [0.0, 50.0] {
        for h in [0.0, 1.0] {
            let mut k = kernel();
            let (mut b, at) = corner(&mut k, FRAC_PI_2);
            let e = pick(&k, &b, at);
            let tol = b.tolerance();
            b.edge_mut(e).unwrap().tolerance = times * tol;
            let mut body = beads_apart(&mut k, &mut b, &[e], &[size], h, &[])
                .unwrap()
                .remove(0);
            let face = bead_face(&body);
            let BlendRef::Exact { round, .. } = face.procedural_blend().unwrap() else {
                panic!("{times} {h}: the bead face is exact");
            };
            assert_eq!(round.inputs().tol, tol, "{times} {h}");
            let want = bead([SETBACK; 2], FRAC_PI_2, h).section_area() * LENGTH;
            let v = volume(&k, &mut body);
            assert!(
                ((v - want) / want).abs() <= 1e-6,
                "{times} {h}: {v} against {want}"
            );
        }
    }
}

/// The square corner with every plane written as the B-spline it is (its bilinear NURB over
/// the plane's own domain, so the edge uses' trims keep their meaning), each net's first
/// corner moved `off` along the plane's normal (0: exactly flat).
fn corner_as_flat_splines(k: &mut Kernel, off: f64) -> (Brep, EdgeId) {
    use solidcore::nurbs::b_spline_curve::ControlPointForm;
    use solidcore::surface::surface::p2::SurfaceKind;
    use solidcore::surface::surface::Surface;
    let (mut b, at) = corner(k, FRAC_PI_2);
    let e = pick(k, &b, at);
    let faces: Vec<FaceId> = b.face_list().to_vec();
    for f in faces {
        let old = b.face(f).unwrap().surface.clone().unwrap();
        let SurfaceKind::Plane(p) = old.kind() else {
            continue;
        };
        let mut spline = p.base_with_nurb().unwrap().into_owned();
        let net = spline.control_point_net().unwrap();
        let [p00, p01, p10, ..] = net.points[..] else {
            panic!("a bilinear net");
        };
        let n = (p01 - p00).cross(p10 - p00).unitize().unwrap();
        spline
            .set_control_point(ControlPointForm::NonRational, 0, 0, p00 + n * off, 1.0)
            .unwrap();
        let mut new = Surface::from(spline);
        new.set_owner(old.owner());
        b.face_mut(f).unwrap().surface = Some(new);
    }
    (b, e)
}

/// Flat faces written as B-spline surfaces (some exporters write every plane so): a face
/// whose control points all lie within its tolerance, at least the body's, of the plane at
/// the edge gets the bead a plane gets, on that exact plane (the face lies in its control
/// points' hull); one bent 2 times that far off is refused as a joint not between planes,
/// naming the edge. The corner's file is the same after either.
#[test]
fn flat_faces_written_as_b_splines_get_the_bead_of_their_plane() {
    let size = ChamferSize::Distances([SETBACK; 2]);
    for (times, builds) in [(0.0, true), (0.5, true), (2.0, false)] {
        for h in [0.0, 1.0] {
            let mut k = kernel();
            let tol = corner(&mut k, FRAC_PI_2).0.tolerance();
            let (mut b, e) = corner_as_flat_splines(&mut k, times * tol);
            let before = smb(&k, &b);
            let got = beads_apart(&mut k, &mut b, &[e], &[size], h, &[]);
            assert!(smb(&k, &b) == before, "{times} {h}: the corner changed");
            if builds {
                let mut body = got.unwrap().remove(0);
                let want = bead([SETBACK; 2], FRAC_PI_2, h).section_area() * LENGTH;
                let v = volume(&k, &mut body);
                assert!(
                    ((v - want) / want).abs() <= 1e-6,
                    "{times} {h}: {v} against {want}"
                );
                assert_sound(&mut k, &mut body, "the bead on flat B-spline faces");
            } else {
                let err = got.unwrap_err();
                assert_not_built(&err, WeldGap::CurvedJoint);
                assert_eq!(named_edge(&err), Some(e), "{err:?}");
            }
        }
    }
}

/// A flat B-spline face tilted along the edge, so it leaves the edge's line (an import's
/// gap): its control points lie on its own plane, but 1.5 times the tolerance off the plane
/// that holds the edge and the face's normal, where the bead is built. It is refused as a joint
/// not between planes, naming the edge, whichever end the face turns about. The check used to
/// test the points against the face's own normal: it took the face turned about the edge's
/// start for flat and refused the bead later as `NoRoom(LegPastFace)` at size 0, sending the
/// user to the leg instead of the joint.
#[test]
fn a_flat_b_spline_face_tilted_off_the_edge_s_line_is_refused() {
    use solidcore::nurbs::b_spline_curve::ControlPointForm;
    use solidcore::surface::surface::p2::SurfaceKind;
    use solidcore::surface::surface::Surface;
    let size = ChamferSize::Distances([SETBACK; 2]);
    for pivot in [0.0, LENGTH] {
        let mut k = kernel();
        let (mut b, e) = corner_as_flat_splines(&mut k, 0.0);
        let tol = b.tolerance();
        // the first face holding the edge's line (the z axis): turned about z = pivot
        let faces: Vec<FaceId> = b.face_list().to_vec();
        let f = faces
            .into_iter()
            .find(|&f| {
                let s = b.face(f).unwrap().surface.clone().unwrap();
                let SurfaceKind::BSpline(s) = s.kind() else {
                    return false;
                };
                let net = s.control_point_net().unwrap();
                let n = (net.points[1] - net.points[0])
                    .cross(net.points[2] - net.points[0])
                    .unitize()
                    .unwrap();
                n.z.abs() < 1e-9 && (net.points[0] - Point3::new(0.0, 0.0, 0.0)).dot(n).abs() < 1e-9
            })
            .expect("a face holding the edge");
        let old = b.face(f).unwrap().surface.clone().unwrap();
        let SurfaceKind::BSpline(s) = old.kind() else {
            unreachable!()
        };
        let mut spline = s.clone();
        let net = spline.control_point_net().unwrap();
        let n = (net.points[1] - net.points[0])
            .cross(net.points[2] - net.points[0])
            .unitize()
            .unwrap();
        let far = net
            .points
            .iter()
            .map(|p| (p.z - pivot).abs())
            .fold(0.0, f64::max);
        let slope = 1.5 * tol / far;
        for (i, &p) in net.points.iter().enumerate() {
            let q = p + n * (slope * (p.z - pivot));
            spline
                .set_control_point(
                    ControlPointForm::NonRational,
                    i / net.v_count,
                    i % net.v_count,
                    q,
                    1.0,
                )
                .unwrap();
        }
        let mut new = Surface::from(spline);
        new.set_owner(old.owner());
        b.face_mut(f).unwrap().surface = Some(new);
        let before = smb(&k, &b);
        let err = beads_apart(&mut k, &mut b, &[e], &[size], 0.0, &[]).unwrap_err();
        assert!(smb(&k, &b) == before, "{pivot}: the corner changed");
        assert_not_built(&err, WeldGap::CurvedJoint);
        assert_eq!(named_edge(&err), Some(e), "{pivot}: {err:?}");
    }
}

/// A part finer than the kernel's zone tolerance (an import's 5e-8): the bead body is swept at
/// the zone tolerance, so a leg below eight times that is refused as `SizeBelowResolution`
/// naming the zone tolerance and the edge, where it used to fail in the sweep with no reason
/// (4.25e-7 and 1e-6) or build an empty body (1e-5, flat). Eight and a half times it builds,
/// flat and convex, at the closed form's volume. The corner is the same after each.
#[test]
fn a_leg_below_the_sweep_s_resolution_is_refused_on_a_finer_part() {
    let mut k = kernel();
    let zone = k.context.this_zone_tol_3d();
    for (leg, builds) in [
        (4.25e-7, false),
        (1e-6, false),
        (1e-5, false),
        (8.5 * zone, true),
    ] {
        for h in [0.0, 1.0] {
            let (mut b, at) = corner(&mut k, FRAC_PI_2);
            solidcore::topology::brep::p2::set_tolerance(&k, &mut b, 5e-8, false, true).unwrap();
            let edge = pick(&k, &b, at);
            let before = smb(&k, &b);
            let got = beads_apart(
                &mut k,
                &mut b,
                &[edge],
                &[ChamferSize::Distances([leg; 2])],
                h * leg,
                &[],
            );
            assert!(smb(&k, &b) == before, "{leg} {h}: the corner changed");
            if builds {
                let mut body = got.unwrap().remove(0);
                let want = bead([leg; 2], FRAC_PI_2, h * leg).section_area() * LENGTH;
                let v = volume(&k, &mut body);
                assert!(
                    ((v - want) / want).abs() <= 1e-6,
                    "{leg} {h}: {v} against {want}"
                );
            } else {
                let err = got.unwrap_err();
                let Some(&BlendFailure::SizeBelowResolution { size, tolerance }) =
                    err.blend_failure()
                else {
                    panic!("{leg} {h}: {err:?}");
                };
                assert_eq!((size, tolerance), (leg, zone), "{err:?}");
                assert_eq!(named_edge(&err), Some(edge), "{err:?}");
            }
        }
    }
}

/// Reading a face's binormal may make the edge uses' missing trim
/// curves on the part; the frames read a copy, so a B-spline face with no trim curves, bent
/// past the tolerance, is refused as `CurvedJoint` and leaves the part as it came. The same
/// part, flat, builds and is left as it came too.
#[test]
fn a_b_spline_face_without_trim_curves_leaves_the_part_as_it_came() {
    let size = ChamferSize::Distances([SETBACK; 2]);
    for (times, builds) in [(2.0, false), (0.0, true)] {
        let mut k = kernel();
        let tol = corner(&mut k, FRAC_PI_2).0.tolerance();
        let (mut b, e) = corner_as_flat_splines(&mut k, times * tol);
        let uses: Vec<_> = b.edgeuses().ids().collect();
        for eu in uses {
            b.edgeuse_mut(eu).unwrap().uv_trim_curve = None;
        }
        let before = smb(&k, &b);
        let got = beads_apart(&mut k, &mut b, &[e], &[size], 0.0, &[]);
        assert!(smb(&k, &b) == before, "{times}: the part changed");
        if builds {
            assert_eq!(got.unwrap().len(), 1);
        } else {
            assert_not_built(&got.unwrap_err(), WeldGap::CurvedJoint);
        }
    }
}

// ---- sheets (#21695): a bead between two faces of a sheet body ----

/// The open sheet swept `LENGTH` along +z from the segments `xy` (no caps): each segment one
/// face, the faces of segments that meet end to end joined at an edge.
fn sheet(k: &mut Kernel, xy: &[([f64; 2], [f64; 2])]) -> Brep {
    let curves: Vec<Curve> = xy
        .iter()
        .map(|&(a, b)| {
            Curve::from(
                create_line_segment(Point3::new(a[0], a[1], 0.0), Point3::new(b[0], b[1], 0.0))
                    .unwrap(),
            )
        })
        .collect();
    let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
    create_linear_sweep(k, &refs, Vec3::new(0.0, 0.0, 1.0), LENGTH, false).unwrap()
}

/// A sheet's arms, 20 long from the joint at the origin.
const SHEET_ARM: f64 = 20.0;

/// The middle of `face`'s box on `b`, in the plane square to the joint (z dropped).
fn face_middle(k: &Kernel, b: &Brep, face: FaceId) -> [f64; 2] {
    let m = solidcore::query::face::p1::calculate_bounding_box(k, b, face, false)
        .unwrap()
        .mid();
    [m.x, m.y]
}

/// Whether every vertex of `bead` lies on the side of the joint (the z axis) that `side`
/// points to in x and y (a sign each, 0 for either), within 1e-9.
fn on_side(bead: &Brep, side: [f64; 2]) -> bool {
    bead.vertex_list().iter().all(|&v| {
        let p = solidcore::topology::vertex::point(bead, v).unwrap();
        p.x * side[0] >= -1e-9 && p.y * side[1] >= -1e-9
    })
}

/// The bead along `joint` of `b` between `pair`, flat and convex, both by the planar bead and
/// by the weld's bead body: each built in the corner `side` points to (signs in x and y) with
/// the section's area along the joint for legs of `SETBACK` at the corner's `alpha`, and the
/// part's file unchanged after every call.
fn builds_in(
    k: &mut Kernel,
    b: &mut Brep,
    joint: EdgeId,
    pair: Option<[FaceId; 2]>,
    alpha: f64,
    side: [f64; 2],
    what: &str,
) {
    let before = smb(k, b);
    let size = ChamferSize::Distances([SETBACK; 2]);
    for h in [0.0, 1.0] {
        let want = section_area(SETBACK, alpha, h) * LENGTH;
        let mut apart = beads_apart(k, b, &[joint], &[size], h, &[pair])
            .unwrap_or_else(|e| panic!("{what}, h {h}, planar: {e:?}"))
            .remove(0);
        assert!(smb(k, b) == before, "{what}, h {h}: the sheet changed");
        let mut body = weld_bead_body(k, b, &[joint], &[size], h, &[pair], &[], SQUARE)
            .unwrap_or_else(|e| panic!("{what}, h {h}, bead body: {e:?}"));
        assert!(smb(k, b) == before, "{what}, h {h}: the sheet changed");
        for (bead, how) in [(&mut apart, "planar"), (&mut body, "bead body")] {
            let got = volume(k, bead);
            assert!(
                ((got - want) / want).abs() <= 1e-6,
                "{what}, h {h}, {how}: {got} against {want}"
            );
            assert!(on_side(bead, side), "{what}, h {h}, {how}: off its corner");
        }
    }
}

/// `pair` on `joint` of `b` refused as invalid input whose reason holds `reason`, by the
/// planar bead and the bead body alike, the part's file unchanged.
fn refused_as(
    k: &mut Kernel,
    b: &mut Brep,
    joint: EdgeId,
    pair: Option<[FaceId; 2]>,
    reason: &str,
) {
    let before = smb(k, b);
    let size = ChamferSize::Distances([SETBACK; 2]);
    let planar = beads_apart(k, b, &[joint], &[size], 1.0, &[pair]).unwrap_err();
    assert!(smb(k, b) == before, "{reason}: the sheet changed");
    let body = weld_bead_body(k, b, &[joint], &[size], 1.0, &[pair], &[], SQUARE).unwrap_err();
    assert!(smb(k, b) == before, "{reason}: the sheet changed");
    for err in [planar, body] {
        assert!(
            matches!(&err, SolidError::InvalidInput { reason: r, .. } if r.contains(reason)),
            "{reason}: {err:?}"
        );
    }
}

/// An L of two sheet faces (y = 0 for x in [0, 20] and x = 0 for y in [0, 20]): the bead lies
/// in its 90 degree corner (x, y > 0) with either face first or none named, as swept and with
/// the sheet turned over, flat and convex, exact, the sheet's file unchanged. Before the pair,
/// the face whose edge use came first decided: one order built, the other was refused as an
/// outside corner.
#[test]
fn a_bead_on_an_l_of_sheets_builds_in_its_corner_with_either_face_first() {
    for turned in [false, true] {
        let mut k = kernel();
        let mut b = sheet(
            &mut k,
            &[
                ([SHEET_ARM, 0.0], [0.0, 0.0]),
                ([0.0, 0.0], [0.0, SHEET_ARM]),
            ],
        );
        if turned {
            turn_over_sheet(&k, &mut b).unwrap();
        }
        let joint = pick(&k, &b, [0.0, 0.0, LENGTH / 2.0]);
        let faces = edge::faces(&b, joint, None).unwrap();
        assert_eq!(faces.len(), 2);
        let (Some(&floor), Some(&wall)) = (
            faces
                .iter()
                .find(|&&f| face_middle(&k, &b, f)[1].abs() < 1e-9),
            faces
                .iter()
                .find(|&&f| face_middle(&k, &b, f)[0].abs() < 1e-9),
        ) else {
            panic!("the L's faces: {faces:?}");
        };
        for pair in [None, Some([floor, wall]), Some([wall, floor])] {
            let what = format!("L turned over {turned}, pair {pair:?}");
            builds_in(&mut k, &mut b, joint, pair, FRAC_PI_2, [1.0, 1.0], &what);
        }
    }
}

/// The three faces of the T's joint on `b` (the edge at the origin): the left flange (x < 0),
/// the right flange (x > 0) and the stem (y > 0).
fn t_faces(k: &Kernel, b: &Brep, joint: EdgeId) -> [FaceId; 3] {
    let faces = edge::faces(b, joint, None).unwrap();
    assert_eq!(faces.len(), 3, "{faces:?}");
    let find = |test: &dyn Fn([f64; 2]) -> bool| {
        *faces.iter().find(|&&f| test(face_middle(k, b, f))).unwrap()
    };
    [
        find(&|m| m[1].abs() < 1e-9 && m[0] < 0.0),
        find(&|m| m[1].abs() < 1e-9 && m[0] > 0.0),
        find(&|m| m[1] > 0.0),
    ]
}

/// A T of sheets as one body whose joint edge carries three faces, made two ways: the swept T
/// stitched with spine (non-manifold) edges allowed, and the union of a flange sheet and a stem
/// sheet (whose stem comes without uv trims, so reading it through the binormal's evaluation
/// cached them in the part). Either side of the stem builds with the stem and that side's
/// flange named, in either order, flat and convex; no pair, and the two flanges (a tangent
/// edge), are refused; the sheet's file is unchanged after every call, built or refused.
#[test]
fn beads_on_a_t_of_sheets_take_either_side_of_the_stem() {
    let flange = [
        ([-SHEET_ARM, 0.0], [0.0, 0.0]),
        ([0.0, 0.0], [SHEET_ARM, 0.0]),
    ];
    let stem = ([0.0, 0.0], [0.0, SHEET_ARM]);
    for how in ["stitched", "union"] {
        let mut k = kernel();
        let mut b = if how == "stitched" {
            let mut t = sheet(&mut k, &[flange[0], flange[1], stem]);
            solidcore::topology::brep::p4::stitch_faces(&mut k, &mut t, 1e-5, None, true).unwrap();
            t
        } else {
            let f = sheet(&mut k, &[([-SHEET_ARM, 0.0], [SHEET_ARM, 0.0])]);
            let s = sheet(&mut k, &[stem]);
            boolean_union(&mut k, f, s).unwrap()
        };
        let joint = pick(&k, &b, [0.0, 0.0, LENGTH / 2.0]);
        let [left, right, upright] = t_faces(&k, &b, joint);
        for (pair, side) in [
            ([left, upright], [-1.0, 1.0]),
            ([upright, left], [-1.0, 1.0]),
            ([right, upright], [1.0, 1.0]),
            ([upright, right], [1.0, 1.0]),
        ] {
            let what = format!("{how} T, pair {pair:?}");
            builds_in(&mut k, &mut b, joint, Some(pair), FRAC_PI_2, side, &what);
        }
        refused_as(&mut k, &mut b, joint, None, "names its two faces");
        refused_as(&mut k, &mut b, joint, Some([left, right]), "inside corner");
    }
}

/// Three sheet faces round one edge at 0, 60 and 120 degrees: the bead between the 0 and the
/// 120 degree faces is refused, the 60 degree face standing in its corner; between the 0 and
/// the 60 degree faces it builds, exact. The sheet's file is unchanged.
#[test]
fn a_bead_whose_corner_holds_another_face_is_refused() {
    let mut k = kernel();
    let ray = |deg: f64| {
        let a = deg * PI / 180.0;
        (
            [0.0, 0.0],
            [SHEET_ARM * det::cos(a), SHEET_ARM * det::sin(a)],
        )
    };
    let mut b = sheet(&mut k, &[ray(0.0), ray(60.0), ray(120.0)]);
    solidcore::topology::brep::p4::stitch_faces(&mut k, &mut b, 1e-5, None, true).unwrap();
    let joint = pick(&k, &b, [0.0, 0.0, LENGTH / 2.0]);
    let faces = edge::faces(&b, joint, None).unwrap();
    assert_eq!(faces.len(), 3, "{faces:?}");
    let at = |deg: f64| {
        let a = deg * PI / 180.0;
        let (c, s) = (det::cos(a), det::sin(a));
        *faces
            .iter()
            .find(|&&f| {
                let m = face_middle(&k, &b, f);
                (m[0] * s - m[1] * c).abs() < 1e-6 && m[0] * c + m[1] * s > 0.0
            })
            .unwrap()
    };
    let (zero, sixty, hundred_twenty) = (at(0.0), at(60.0), at(120.0));
    refused_as(
        &mut k,
        &mut b,
        joint,
        Some([zero, hundred_twenty]),
        "stands in the corner",
    );
    builds_in(
        &mut k,
        &mut b,
        joint,
        Some([zero, sixty]),
        FRAC_PI_3,
        [1.0, 1.0],
        "0 and 60",
    );
}

/// The stitched T of sheets with its joint split by a vertex at its middle: beads on both
/// pieces between the same flange and the stem run on along the joint, one body each with
/// half the section's volume, whichever order each piece names its faces in, the sheet's file
/// unchanged; pieces naming different flanges meet at the vertex and are refused there. The
/// corner check counted the joint's faces (three here) and refused every pair.
#[test]
fn a_split_joint_of_a_t_of_sheets_runs_on_between_the_same_faces() {
    let mut k = kernel();
    let mut b = sheet(
        &mut k,
        &[
            ([-SHEET_ARM, 0.0], [0.0, 0.0]),
            ([0.0, 0.0], [SHEET_ARM, 0.0]),
            ([0.0, 0.0], [0.0, SHEET_ARM]),
        ],
    );
    solidcore::topology::brep::p4::stitch_faces(&mut k, &mut b, 1e-5, None, true).unwrap();
    let joint = pick(&k, &b, [0.0, 0.0, LENGTH / 2.0]);
    let [left, right, upright] = t_faces(&k, &b, joint);
    let pieces = split_in_two(&mut k, &mut b, joint);
    let before = smb(&k, &b);
    let size = ChamferSize::Distances([SETBACK; 2]);
    for h in [0.0, 1.0] {
        let want = section_area(SETBACK, FRAC_PI_2, h) * LENGTH / 2.0;
        for pairs in [
            [Some([right, upright]); 2],
            [Some([right, upright]), Some([upright, right])],
        ] {
            let beads = beads_apart(&mut k, &mut b, &pieces, &[size; 2], h, &pairs)
                .unwrap_or_else(|e| panic!("h {h}, {pairs:?}: {e:?}"));
            assert!(smb(&k, &b) == before, "h {h}, {pairs:?}: the sheet changed");
            assert_eq!(beads.len(), 2, "h {h}, {pairs:?}");
            for mut one in beads {
                let got = volume(&k, &mut one);
                assert!(
                    ((got - want) / want).abs() <= 1e-6,
                    "h {h}, {pairs:?}: {got} against {want}"
                );
                assert!(
                    on_side(&one, [1.0, 1.0]),
                    "h {h}, {pairs:?}: off its corner"
                );
            }
        }
        let err = beads_apart(
            &mut k,
            &mut b,
            &pieces,
            &[size; 2],
            h,
            &[Some([right, upright]), Some([left, upright])],
        )
        .unwrap_err();
        assert_not_built(&err, WeldGap::BeadsMeetAtVertex);
        assert!(smb(&k, &b) == before, "h {h}: the sheet changed");
    }
}

/// A T of sheets whose left arm is a quarter circle leaving the joint along -x (outside the
/// corner of the right flange and the stem): tapered and rounded ends build between the two
/// planes, the curved face not being one of the bead's. With the curved face named, a shaped
/// end is the leg law's on any joint (#18495), so no end shape is refused there: the bead is
/// built sound, or refused for another reason than its ends, and the sheet stays as it was
/// either way. The shaped-end check read every face of the joint, so the curved arm refused
/// the planes' bead too.
#[test]
fn shaped_ends_read_only_the_bead_s_two_faces() {
    let mut k = kernel();
    let line = |a: [f64; 2], z: [f64; 2]| {
        Curve::from(
            create_line_segment(Point3::new(a[0], a[1], 0.0), Point3::new(z[0], z[1], 0.0))
                .unwrap(),
        )
    };
    // centred under the joint, so it starts there (90 degrees) heading along -x
    let arc = Curve::from(create_arc(Point3::new(0.0, -10.0, 0.0), 10.0, 90.0, 180.0).unwrap());
    let curves = [
        arc,
        line([0.0, 0.0], [SHEET_ARM, 0.0]),
        line([0.0, 0.0], [0.0, SHEET_ARM]),
    ];
    let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
    let mut b =
        create_linear_sweep(&mut k, &refs, Vec3::new(0.0, 0.0, 1.0), LENGTH, false).unwrap();
    solidcore::topology::brep::p4::stitch_faces(&mut k, &mut b, 1e-5, None, true).unwrap();
    let joint = pick(&k, &b, [0.0, 0.0, LENGTH / 2.0]);
    let faces = edge::faces(&b, joint, None).unwrap();
    assert_eq!(faces.len(), 3, "{faces:?}");
    let find = |test: &dyn Fn([f64; 2]) -> bool| {
        *faces
            .iter()
            .find(|&&f| test(face_middle(&k, &b, f)))
            .unwrap()
    };
    let right = find(&|m| m[1].abs() < 1e-9 && m[0] > 0.0);
    let upright = find(&|m| m[0].abs() < 1e-9 && m[1] > 0.0);
    let curved = find(&|m| m[1] < -1e-6);
    let before = smb(&k, &b);
    let size = ChamferSize::Distances([SETBACK; 2]);
    let spans = BeadSpan::along(&[(0.1, 0.4), (0.6, 0.95)]).unwrap();
    for ends in [BeadEnd::Taper, BeadEnd::Round] {
        for pair in [[right, upright], [upright, right]] {
            let mut body = weld_bead_body(
                &mut k,
                &mut b,
                &[joint],
                &[size],
                1.0,
                &[Some(pair)],
                &spans,
                [ends; 2],
            )
            .unwrap_or_else(|e| panic!("{ends:?}, {pair:?}: {e:?}"));
            assert!(
                smb(&k, &b) == before,
                "{ends:?}, {pair:?}: the sheet changed"
            );
            assert!(volume(&k, &mut body) > 0.0, "{ends:?}, {pair:?}");
            assert!(
                on_side(&body, [1.0, 1.0]),
                "{ends:?}, {pair:?}: off its corner"
            );
            assert_sound(&mut k, &mut body, "a shaped bead beside a curved face");
        }
        match weld_bead_body(
            &mut k,
            &mut b,
            &[joint],
            &[size],
            1.0,
            &[Some([curved, upright])],
            &spans,
            [ends; 2],
        ) {
            Ok(mut body) => {
                println!("{ends:?} between the curved arm and the stem: built");
                assert!(volume(&k, &mut body) > 0.0, "{ends:?}");
                assert_sound(&mut k, &mut body, "a shaped bead on the curved arm");
            }
            Err(err) => {
                println!("{ends:?} between the curved arm and the stem: refused, {err:?}");
                assert!(
                    !matches!(
                        err.failure().map(|f| &f.reason),
                        Some(Reason::Blend(BlendFailure::WeldNotBuilt(_)))
                    ),
                    "{ends:?}: a shaped end refused as not built: {err:?}"
                );
            }
        }
        assert!(smb(&k, &b) == before, "{ends:?}: the sheet changed");
    }
}

/// The reads an application sizes and places a bead by, on a solid corner at 60 and 90 degrees
/// and on the stitched T of sheets: the angle between the pair's faces is the corner's, and the
/// inside corners are the edge's one corner on a solid and one each side of the stem on the T
/// (its two flanges, 180 degrees apart, are no corner), each pair in the part's face order; the
/// part's file is unchanged after every read.
#[test]
fn the_pair_angle_and_the_inside_corners_are_read_without_changing_the_part() {
    let mut k = kernel();
    for alpha in [FRAC_PI_3, FRAC_PI_2] {
        let (b, at) = corner(&mut k, alpha);
        let e = pick(&k, &b, at);
        let before = smb(&k, &b);
        let got = pair_angle(&k, &b, e, None).unwrap();
        assert!((got - alpha).abs() < 1e-12, "{alpha}: {got}");
        let corners = inside_corners(&k, &b, e).unwrap();
        assert_eq!(corners.len(), 1, "{alpha}: {corners:?}");
        let got = pair_angle(&k, &b, e, Some(corners[0])).unwrap();
        assert!(
            (got - alpha).abs() < 1e-12,
            "{alpha}: {got} on the corner's pair"
        );
        assert!(smb(&k, &b) == before, "{alpha}: the part changed");
    }
    let mut b = sheet(
        &mut k,
        &[
            ([-SHEET_ARM, 0.0], [0.0, 0.0]),
            ([0.0, 0.0], [SHEET_ARM, 0.0]),
            ([0.0, 0.0], [0.0, SHEET_ARM]),
        ],
    );
    solidcore::topology::brep::p4::stitch_faces(&mut k, &mut b, 1e-5, None, true).unwrap();
    let joint = pick(&k, &b, [0.0, 0.0, LENGTH / 2.0]);
    let [left, right, upright] = t_faces(&k, &b, joint);
    let before = smb(&k, &b);
    let corners = inside_corners(&k, &b, joint).unwrap();
    assert_eq!(corners.len(), 2, "{corners:?}");
    let rank = |f: FaceId| b.face_list().iter().position(|g| *g == f).unwrap();
    for pair in &corners {
        assert!(rank(pair[0]) < rank(pair[1]), "{pair:?} not in face order");
        assert!(pair.contains(&upright), "{pair:?} without the stem");
        let got = pair_angle(&k, &b, joint, Some(*pair)).unwrap();
        assert!((got - FRAC_PI_2).abs() < 1e-12, "{pair:?}: {got}");
    }
    assert!(corners.iter().any(|p| p.contains(&left)), "{corners:?}");
    assert!(corners.iter().any(|p| p.contains(&right)), "{corners:?}");
    assert!(
        rank(corners[0][0]) <= rank(corners[1][0]),
        "{corners:?} not in order"
    );
    assert!(
        pair_angle(&k, &b, joint, None).is_err(),
        "no pair on three faces"
    );
    assert!(
        pair_angle(&k, &b, joint, Some([left, right])).is_err(),
        "the flanges are no corner"
    );
    assert!(smb(&k, &b) == before, "the sheet changed");
}

/// A read of the edge's uses that fails is `inside_corners`' error, not "no corner here": a corner
/// whose face has lost its surface gives back the read's own error ("a face with no surface"),
/// where a pair refused as invalid input would have left an empty list.
#[test]
fn a_failed_read_of_an_edge_use_is_the_inside_corners_error() {
    let mut k = kernel();
    let (mut b, at) = corner(&mut k, FRAC_PI_2);
    let e = pick(&k, &b, at);
    let corners = inside_corners(&k, &b, e).unwrap();
    let [face, _] = corners[0];
    b.face_mut(face).unwrap().surface = None;
    let err = inside_corners(&k, &b, e).expect_err("a face with no surface read as no corner");
    assert_eq!(err.kind(), ErrorKind::InvalidInput, "{err}");
    assert!(
        err.to_string().contains("a face with no surface"),
        "not the read's error: {err}"
    );
}

mod among {
    //! Beads of one weld on several parts (`beads_among`): a gusset standing on a plate against a
    //! square post, three separate bodies, with a bead on each pair (gusset and plate, gusset and
    //! post, post and plate) meeting in the inside corner at the gusset's foot. The corner is
    //! built by the inside-corner rules (`generic-blend.md` §2.5, Corners: joined as they are
    //! at 90 degrees), found where the joints' ends meet, not at a vertex the parts share (they
    //! share none). The flat beads' volume is the closed form, and every part is the same after,
    //! in its file bytes. The weld built again on the parts saved and read back is the same: its
    //! faces, its volume and its section faces' records (T32).
    //!
    //! The volume: each flat bead is a prism of the right triangle of legs `L`; two of them meet
    //! in `{a, b, c >= 0: a + b <= L, b + c <= L}` (`L^3 / 3`), all three in
    //! `{a + b, b + c, a + c <= L}` (`L^3 / 4`), so the union is
    //! `L^2 / 2 (45 + 35 + 12) - 3 L^3 / 3 + L^3 / 4` = 1494 for `L` 6. The beads are planes,
    //! on which the volume's rule is exact, so it is held to the accuracy asked.

    use super::*;
    use solidcore::blend::weld_bead::{beads_among, beads_among_with_notices, BeadJoint};
    use solidcore::geom::extent3d::Extent3d;
    use solidcore::query::api_queries::brep_bounding_box;

    const L: f64 = 6.0;

    /// The volume's accuracy asked, relative.
    const ACCURACY: f64 = 1e-9;

    const SQUARE: [BeadEnd; 2] = [BeadEnd::Square; 2];

    /// The parts' places in the list given to `beads_among`.
    const PLATE: usize = 0;
    const POST: usize = 1;
    const GUSSET: usize = 2;

    fn kernel() -> Kernel {
        let mut k = Kernel::new(&KernelOptions::default());
        let mut f = UpstreamFixes::default();
        for &name in UpstreamFixes::NAMES {
            if name != "geometric_g2_continuity" {
                *f.flag_mut(name).unwrap() = true;
            }
        }
        k.fixes = f;
        k
    }

    fn block(k: &mut Kernel, at: [f64; 3], size: [f64; 3]) -> Brep {
        create_box(
            k,
            Point3::new(at[0], at[1], at[2]),
            size[0],
            size[1],
            size[2],
        )
        .unwrap()
    }

    /// The plate (top at `z = 0`), the post (its face `x = 15` toward the gusset) and the
    /// gusset (`y` from -3 to 3, its end on the post's face, its foot on the plate).
    fn parts(k: &mut Kernel) -> Vec<Brep> {
        vec![
            block(k, [-40.0, -40.0, -6.0], [110.0, 80.0, 6.0]),
            block(k, [-15.0, -15.0, 0.0], [30.0, 30.0, 50.0]),
            block(k, [15.0, -3.0, 0.0], [45.0, 6.0, 35.0]),
        ]
    }

    /// The edge of `b` nearest `p`.
    fn edge_at(k: &Kernel, b: &Brep, p: [f64; 3]) -> EdgeId {
        let q = Point3::new(p[0], p[1], p[2]);
        let mut best = (f64::INFINITY, None);
        for &e in b.edge_list() {
            if let Ok(c) = edge_closest_point(k, b, e, q) {
                if c.closest.distance < best.0 {
                    best = (c.closest.distance, Some(e));
                }
            }
        }
        best.1.unwrap()
    }

    /// The face of `b` that the edges nearest `p` and `q` share.
    fn face_at(k: &Kernel, b: &Brep, p: [f64; 3], q: [f64; 3]) -> FaceId {
        let a = edge::faces(b, edge_at(k, b, p), None).unwrap();
        let c = edge::faces(b, edge_at(k, b, q), None).unwrap();
        let shared: Vec<FaceId> = a.into_iter().filter(|f| c.contains(f)).collect();
        assert_eq!(shared.len(), 1, "{p:?} {q:?}");
        *shared.first().unwrap()
    }

    fn line(a: [f64; 3], b: [f64; 3]) -> Box<Curve> {
        Box::new(Curve::from(
            create_line_segment(Point3::new(a[0], a[1], a[2]), Point3::new(b[0], b[1], b[2]))
                .unwrap(),
        ))
    }

    /// The three joints on the gusset's `+y` side, all starting at the corner `(15, 3, 0)`.
    fn joints(k: &Kernel, parts: &[Brep]) -> Vec<BeadJoint> {
        let top = face_at(
            k,
            parts.get(PLATE).unwrap(),
            [0.0, -40.0, 0.0],
            [0.0, 40.0, 0.0],
        );
        let post = face_at(
            k,
            parts.get(POST).unwrap(),
            [15.0, 0.0, 0.0],
            [15.0, 0.0, 50.0],
        );
        let side = face_at(
            k,
            parts.get(GUSSET).unwrap(),
            [37.0, 3.0, 0.0],
            [37.0, 3.0, 35.0],
        );
        vec![
            BeadJoint::Faces {
                bodies: [GUSSET, PLATE],
                faces: [side, top],
                joint: line([15.0, 3.0, 0.0], [60.0, 3.0, 0.0]),
            },
            BeadJoint::Faces {
                bodies: [GUSSET, POST],
                faces: [side, post],
                joint: line([15.0, 3.0, 0.0], [15.0, 3.0, 35.0]),
            },
            BeadJoint::Faces {
                bodies: [POST, PLATE],
                faces: [post, top],
                joint: line([15.0, 3.0, 0.0], [15.0, 15.0, 0.0]),
            },
        ]
    }

    /// The weld across the three parts, at `sagitta`.
    fn weld(k: &mut Kernel, parts: &mut [Brep], sagitta: f64) -> Brep {
        let joints = joints(k, parts);
        let sizes = vec![ChamferSize::Distances([L; 2]); joints.len()];
        let mut refs: Vec<&mut Brep> = parts.iter_mut().collect();
        beads_among(k, &mut refs, &joints, &sizes, sagitta, &[], SQUARE).unwrap()
    }

    fn smb(k: &Kernel, b: &Brep) -> Vec<u8> {
        let store = AttributeStore::new();
        let records = NotifyRecords::new();
        let env = FromBrepEnv {
            attributes: &store,
            key_of: &|e| b.owner_identity(e),
            records: &records,
            curve_key: &|_: EdgeId| ObjectKey(0),
            uv_curve_key: &|_: EdgeuseId| ObjectKey(0),
            surface_key: &|_: FaceId| ObjectKey(0),
        };
        write_brep_to_file(k, Some(b), &env, true).unwrap()
    }

    /// `bytes` (a text .smb, as [`smb`] writes it) read back as a body.
    fn load(k: &mut Kernel, bytes: &[u8]) -> Brep {
        let fresh = Brep::new();
        let mut store = AttributeStore::new();
        let mut records = NotifyRecords::new();
        let key_of = |e| fresh.owner_identity(e);
        let mut env = TopologyEnv {
            all_attributes: &[],
            attributes: &mut store,
            key_of: &key_of,
            records: &mut records,
            next_key: 1 << 50,
        };
        let mut b = read_brep_from_file(k, Some(bytes.to_vec()), true, false, &mut env).unwrap();
        b.refresh_cached_topology();
        b
    }

    fn volume(k: &Kernel, b: &mut Brep) -> f64 {
        let store = AttributeStore::new();
        let key_of = |_| ObjectKey(0);
        let attrs = PropertyAttributes {
            store: &store,
            key_of: &key_of,
        };
        brep_volume(k, b, ACCURACY, &attrs).unwrap()
    }

    /// The section faces' records, as JSON, sorted.
    fn records(k: &Kernel, body: &Brep) -> Vec<String> {
        use solidcore::surface::procedural_blend::convert::foot_blend_to_record;
        let mut out: Vec<String> = body
            .face_list()
            .iter()
            .filter_map(|&f| body.face(f).ok()?.surface.clone())
            .filter(|s| matches!(s.procedural_blend(), Some(BlendRef::FootBlend { .. })))
            .map(|s| serde_json::to_string(&foot_blend_to_record(k, &s).unwrap()).unwrap())
            .collect();
        out.sort();
        out
    }

    /// One weld across a plate, a post and a gusset (three bodies): the three beads meet in the
    /// inside corner at the gusset's foot, joined as they are; the flat body's volume is the
    /// closed form 1494, and no part changes.
    #[test]
    fn a_gusset_on_a_plate_against_a_post_is_one_weld_across_three_parts() {
        let mut k = kernel();
        let mut parts = parts(&mut k);
        let before: Vec<Vec<u8>> = parts.iter().map(|p| smb(&k, p)).collect();
        let mut body = weld(&mut k, &mut parts, 0.0);
        let after: Vec<Vec<u8>> = parts.iter().map(|p| smb(&k, p)).collect();
        assert!(before == after, "a part changed");
        let want = L * L / 2.0 * (45.0 + 35.0 + 12.0) - L * L * L + L * L * L / 4.0;
        let v = volume(&k, &mut body);
        println!("three parts, flat beads: volume {v}, closed form {want}");
        assert!((v - want).abs() <= 10.0 * ACCURACY * want, "{v} {want}");
        // each joint read on its own pair of parts keeps the foot blend's definition
        assert_eq!(records(&k, &body).len(), 3);
        let joints = joints(&k, &parts);
        for j in &joints {
            let BeadJoint::Faces {
                bodies: [a, b],
                faces: [fa, fb],
                joint,
            } = j
            else {
                panic!("a joint of two faces");
            };
            FootBlend::of_faces(
                &k,
                parts.get(*a).unwrap(),
                *fa,
                parts.get(*b).unwrap(),
                *fb,
                joint,
            )
            .unwrap();
        }
    }

    /// Two flat bars, separate parts, the top one lapped across the lower at 90 degrees, both
    /// placed by `place` (a turn and a move), and the four joints round the lap: two above
    /// (the top bar's sides on the lower bar's face) and two below (the lower bar's sides on
    /// the top bar's face).
    fn lapped(k: &mut Kernel, place: &Axis2Placement) -> (Vec<Brep>, Vec<BeadJoint>) {
        let mut parts = vec![
            block(k, [-50.0, -10.0, 0.0], [100.0, 20.0, 10.0]),
            block(k, [-10.0, -50.0, 10.0], [20.0, 100.0, 10.0]),
        ];
        let at = |p: [f64; 3]| {
            let (x, y) = (place.x_axis(), place.y_axis());
            let z = x.cross(y);
            let q = place.origin() + x * p[0] + y * p[1] + z * p[2];
            [q.x, q.y, q.z]
        };
        for b in &mut parts {
            solidcore::topology::brep::p5::transform(k, b, place, None, false).unwrap();
        }
        let (low, top) = (parts.first().unwrap(), parts.get(1).unwrap());
        let low_top = face_at(k, low, at([0.0, -10.0, 10.0]), at([0.0, 10.0, 10.0]));
        let top_under = face_at(k, top, at([-10.0, 0.0, 10.0]), at([10.0, 0.0, 10.0]));
        let side = |b: &Brep, p: [f64; 3], q: [f64; 3]| face_at(k, b, at(p), at(q));
        let joint = |bodies, faces, a, b| BeadJoint::Faces {
            bodies,
            faces,
            joint: line(at(a), at(b)),
        };
        let joints = vec![
            joint(
                [1, 0],
                [side(top, [10.0, 0.0, 10.0], [10.0, 0.0, 20.0]), low_top],
                [10.0, -10.0, 10.0],
                [10.0, 10.0, 10.0],
            ),
            joint(
                [1, 0],
                [side(top, [-10.0, 0.0, 10.0], [-10.0, 0.0, 20.0]), low_top],
                [-10.0, -10.0, 10.0],
                [-10.0, 10.0, 10.0],
            ),
            joint(
                [0, 1],
                [side(low, [0.0, 10.0, 0.0], [0.0, 10.0, 10.0]), top_under],
                [-10.0, 10.0, 10.0],
                [10.0, 10.0, 10.0],
            ),
            joint(
                [0, 1],
                [side(low, [0.0, -10.0, 0.0], [0.0, -10.0, 10.0]), top_under],
                [-10.0, -10.0, 10.0],
                [10.0, -10.0, 10.0],
            ),
        ];
        (parts, joints)
    }

    /// The weld round the lapped bars placed by `place`, and its volume and tight box.
    fn lapped_weld(k: &mut Kernel, place: &Axis2Placement) -> (Brep, f64, Extent3d) {
        let (mut parts, joints) = lapped(k, place);
        let before: Vec<Vec<u8>> = parts.iter().map(|p| smb(k, p)).collect();
        let sizes = vec![ChamferSize::Distances([L; 2]); joints.len()];
        let mut refs: Vec<&mut Brep> = parts.iter_mut().collect();
        let mut body = beads_among(k, &mut refs, &joints, &sizes, 0.0, &[], SQUARE).unwrap();
        let after: Vec<Vec<u8>> = parts.iter().map(|p| smb(k, p)).collect();
        assert!(before == after, "a bar changed");
        let v = volume(k, &mut body);
        let bx = brep_bounding_box(k, &body, true).unwrap();
        (body, v, bx)
    }

    /// Lapped bars as two parts: the beads above and below the joint meet two at each corner
    /// of the lap sharing no face (on two parts, as in one body), cross there and run through
    /// (T27): the weld is the four prisms, `4 L^2 / 2 * 20`. T216: on the bars turned 37
    /// degrees about (1, 2, 3) and moved by (10, -20, 5) the weld is the one built in place,
    /// moved the same way (its volume, and its tight box within 1e-6 mm).
    #[test]
    fn beads_round_lapped_bars_on_two_parts_cross_and_follow_the_bars() {
        let mut k = kernel();
        let (mut here, v, _) = lapped_weld(&mut k, &Axis2Placement::IDENTITY);
        assert_eq!(here.face_list().len(), 20, "four beads of five faces");
        let want = 4.0 * L * L / 2.0 * 20.0;
        assert!((v - want).abs() <= 10.0 * ACCURACY * want, "{v} {want}");
        let mut place = Axis2Placement::IDENTITY;
        place.rotate_about_axis(
            37f64.to_radians(),
            Vec3::new(1.0, 2.0, 3.0).unitize().unwrap(),
        );
        place.translate(Vec3::new(10.0, -20.0, 5.0));
        let (_, moved_v, moved_box) = lapped_weld(&mut k, &place);
        solidcore::topology::brep::p5::transform(&mut k, &mut here, &place, None, false).unwrap();
        let want_box = brep_bounding_box(&k, &here, true).unwrap();
        assert!((moved_v - v).abs() <= 10.0 * ACCURACY * v, "{moved_v} {v}");
        for (a, b) in [
            (moved_box.min(), want_box.min()),
            (moved_box.max(), want_box.max()),
        ] {
            assert!(a.distance(b) <= 1e-6, "{a:?} against {b:?}");
        }
    }

    /// The L of sheets (`y = 0` for `x` in [-25, 0], `x = 0` for `y` in [0, 25], 30 high) standing
    /// on the plate, and the same sheet turned over: a part per side, so a joint names the side
    /// its bead lies on by the part its sheet face is of.
    fn l_of_sheets(k: &mut Kernel) -> Vec<Brep> {
        let curves = [
            Curve::from(
                create_line_segment(Point3::new(-25.0, 0.0, 0.0), Point3::new(0.0, 0.0, 0.0))
                    .unwrap(),
            ),
            Curve::from(
                create_line_segment(Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 25.0, 0.0))
                    .unwrap(),
            ),
        ];
        let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
        let sheet = create_linear_sweep(k, &refs, Vec3::new(0.0, 0.0, 1.0), 30.0, false).unwrap();
        let mut turned =
            create_linear_sweep(k, &refs, Vec3::new(0.0, 0.0, 1.0), 30.0, false).unwrap();
        turn_over_sheet(k, &mut turned).unwrap();
        vec![
            block(k, [-40.0, -40.0, -6.0], [80.0, 80.0, 6.0]),
            sheet,
            turned,
        ]
    }

    /// The four joints of the L welded on both sides, each ending at the L's corner `(0, 0, 0)`:
    /// on each sheet face, one on each side (part 1 and part 2, the sheet and its turned copy).
    fn l_joints(k: &Kernel, parts: &[Brep]) -> Vec<BeadJoint> {
        let top = face_at(
            k,
            parts.get(PLATE).unwrap(),
            [0.0, -40.0, 0.0],
            [0.0, 40.0, 0.0],
        );
        let mut out = Vec::new();
        for side in [1, 2] {
            let sheet = parts.get(side).unwrap();
            let a = face_at(k, sheet, [-12.0, 0.0, 0.0], [-12.0, 0.0, 30.0]);
            let b = face_at(k, sheet, [0.0, 12.0, 0.0], [0.0, 12.0, 30.0]);
            out.push(BeadJoint::Faces {
                bodies: [side, PLATE],
                faces: [a, top],
                joint: line([-25.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
            });
            out.push(BeadJoint::Faces {
                bodies: [side, PLATE],
                faces: [b, top],
                joint: line([0.0, 25.0, 0.0], [0.0, 0.0, 0.0]),
            });
        }
        out
    }

    /// T26 (Q285 C): an L of sheets on a plate welded on both sides, four beads at the L's
    /// corner. The inside pair is joined as it is (90 degrees); the outside pair is mitred to a
    /// sharp point, each bead carried past the corner and cut on the plane between the two;
    /// beads on the two sides of one sheet touch along it. Sound, every part's file unchanged,
    /// each bead's section face keeping its definition and rebuilding from its record. Flat, the volume is the closed form
    /// `4 W L^2 / 2`: the inside pair's overlap at the corner (`L^3 / 3`) is what the mitre adds
    /// (each bead's part past the corner, `integral of s dA = L^3 / 6` over its section, `s`
    /// the distance from the sheet).
    #[test]
    fn an_l_of_sheets_welded_on_both_sides_mitres_outside_and_joins_inside() {
        use solidcore::surface::procedural_blend::convert::foot_blend_rebuild;
        use solidcore::surface::procedural_blend::record::FootBlendRecord;
        for h in [0.0, 1.0, -0.5] {
            let mut k = kernel();
            let mut parts = l_of_sheets(&mut k);
            let before: Vec<Vec<u8>> = parts.iter().map(|p| smb(&k, p)).collect();
            let joints = l_joints(&k, &parts);
            let sizes = vec![ChamferSize::Distances([L; 2]); joints.len()];
            let mut refs: Vec<&mut Brep> = parts.iter_mut().collect();
            let mut body = beads_among(&mut k, &mut refs, &joints, &sizes, h, &[], SQUARE)
                .unwrap_or_else(|e| panic!("h {h}: {e:?}"));
            let after: Vec<Vec<u8>> = parts.iter().map(|p| smb(&k, p)).collect();
            assert!(before == after, "h {h}: a part changed");
            assert_sound(
                &mut k,
                &mut body,
                &format!("the L welded on both sides, h {h}"),
            );
            let recs = records(&k, &body);
            assert_eq!(recs.len(), 4, "h {h}: section faces with their definition");
            // T32: each record (a mitred bead's is its carried edge; the mitre is a trim) reads
            // back and rebuilds with the legs and the sagitta asked
            for json in &recs {
                let rec: FootBlendRecord = serde_json::from_str(json).unwrap();
                let rebuilt = foot_blend_rebuild(&k, &rec).unwrap();
                let def = rebuilt.procedural_blend().unwrap().foot_blend().unwrap();
                assert_eq!(def.legs(), [L; 2], "h {h}");
                assert_eq!(def.sagitta(), h, "h {h}");
            }
            let v = volume(&k, &mut body);
            if h == 0.0 {
                let want = 4.0 * 25.0 * L * L / 2.0;
                println!("L of sheets, flat beads: volume {v}, closed form {want}");
                assert!((v - want).abs() <= 10.0 * ACCURACY * want, "{v} {want}");
            } else {
                println!("L of sheets, h {h}: volume {v}");
                assert!(v > 0.0, "h {h}");
            }
        }
    }

    /// The four joints of [`l_joints`], the faces along the L's second arm (`x = 0`) named floor
    /// first where `floor_first` (so the plate's top takes those beads' first half), the sheet's
    /// face first otherwise, as [`l_joints`] names them all.
    fn l_joints_ordered(k: &Kernel, parts: &[Brep], floor_first: bool) -> Vec<BeadJoint> {
        let mut joints = l_joints(k, parts);
        if floor_first {
            for (i, j) in joints.iter_mut().enumerate() {
                if let (1 | 3, BeadJoint::Faces { bodies, faces, .. }) = (i, j) {
                    bodies.reverse();
                    faces.reverse();
                }
            }
        }
        joints
    }

    /// Whether `p` lies in `b`'s material.
    fn inside_of(k: &Kernel, b: &Brep, p: Point3) -> bool {
        use solidcore::query::brep::BrepClassifier;
        let c = BrepClassifier::of_brep(b)
            .point_3d_classify(k, p, 1e-6, false)
            .unwrap();
        match c.object() {
            Some(EntityRef::Region(r)) => b.region(r).unwrap().is_void() == 0,
            _ => false,
        }
    }

    /// Probes of the L's beads of two halves: in the section at `(x, y, 0)` on the plate whose
    /// floor's toe lies along `out` (a unit vector on the plate, away from the sheet), the wall's
    /// half's middle `off_wall` and the floor's half's middle `off_floor` out from their chords
    /// (toward the bead's outside, the legs `L`).
    fn l_probes(at: [f64; 2], out: [f64; 2], off_wall: f64, off_floor: f64) -> [Point3; 2] {
        let n = 0.5_f64.sqrt();
        let point = |along: f64, up: f64, off: f64| {
            Point3::new(
                at[0] + out[0] * (along + off * n),
                at[1] + out[1] * (along + off * n),
                up + off * n,
            )
        };
        [
            point(L / 4.0, 3.0 * L / 4.0, off_wall),
            point(3.0 * L / 4.0, L / 4.0, off_floor),
        ]
    }

    /// Beads of two halves (`BeadFace::Halves`) on the L of sheets welded on both sides: the
    /// outside pair mitred at the corner, each half on its own face. Every joint names the
    /// sheet's face first, so every bead's first half (convex 0.5) is on the sheet and its second
    /// (concave, 0.3) on the plate. Sound; at the middle of each arm on both sides, and in each
    /// outside bead's part carried past the corner (in its own cell), the sheet's half bulges
    /// (a point 0.25 out from its chord is in the bead) and the plate's dips (its chord's middle
    /// is not).
    #[test]
    fn an_l_of_sheets_welded_with_two_halves_mitres_each_half_on_its_own_face() {
        let mut k = kernel();
        let mut parts = l_of_sheets(&mut k);
        let joints = l_joints_ordered(&k, &parts, false);
        let sizes = vec![ChamferSize::Distances([L; 2]); joints.len()];
        let mut refs: Vec<&mut Brep> = parts.iter_mut().collect();
        let face = BeadFace::Halves([0.5, -0.3]);
        let mut body = beads_among(&mut k, &mut refs, &joints, &sizes, face, &[], SQUARE)
            .unwrap_or_else(|e| panic!("{e:?}"));
        assert_sound(&mut k, &mut body, "the L welded with two halves");
        // each section: where it lies and the way its floor's toe lies
        for (at, out) in [
            ([-12.0, 0.0], [0.0, -1.0]),
            ([-12.0, 0.0], [0.0, 1.0]),
            ([0.0, 12.0], [1.0, 0.0]),
            ([0.0, 12.0], [-1.0, 0.0]),
            // the outside pair past the corner, each in its own cell
            ([1.0, 0.0], [0.0, -1.0]),
            ([0.0, -1.0], [1.0, 0.0]),
        ] {
            let [wall, floor] = l_probes(at, out, 0.25, 0.0);
            assert!(
                inside_of(&k, &body, wall),
                "{at:?} {out:?}: the sheet's half"
            );
            assert!(
                !inside_of(&k, &body, floor),
                "{at:?} {out:?}: the plate's half"
            );
        }
    }

    /// The L of two halves with the second arm's faces named floor first: the halves are each
    /// their own face's, so at the mitre the outside pair have different halves on the plate.
    /// Two equal halves agree on every face and the corner builds (sound, both halves bulging on
    /// every bead); two that differ are refused, naming the halves
    /// ([`WeldGap::HalvesDifferAtCorner`]), not as a corner not built.
    #[test]
    fn an_l_of_sheets_with_faces_named_in_other_orders_mitres_only_halves_that_agree() {
        let mut k = kernel();
        let mut parts = l_of_sheets(&mut k);
        let joints = l_joints_ordered(&k, &parts, true);
        let sizes = vec![ChamferSize::Distances([L; 2]); joints.len()];
        let mut refs: Vec<&mut Brep> = parts.iter_mut().collect();
        let same = BeadFace::Halves([0.4, 0.4]);
        let mut body = beads_among(&mut k, &mut refs, &joints, &sizes, same, &[], SQUARE)
            .unwrap_or_else(|e| panic!("{e:?}"));
        assert_sound(&mut k, &mut body, "the L welded with two equal halves");
        for (at, out) in [
            ([-12.0, 0.0], [0.0, -1.0]),
            ([0.0, 12.0], [1.0, 0.0]),
            ([1.0, 0.0], [0.0, -1.0]),
            ([0.0, -1.0], [1.0, 0.0]),
        ] {
            for p in l_probes(at, out, 0.2, 0.2) {
                assert!(inside_of(&k, &body, p), "{at:?} {out:?}: {p:?}");
            }
        }
        let differ = BeadFace::Halves([0.5, -0.3]);
        let got = beads_among(&mut k, &mut refs, &joints, &sizes, differ, &[], SQUARE);
        let Err(e) = got else {
            panic!("halves that differ on the plate were mitred")
        };
        assert!(
            matches!(
                e.blend_failure(),
                Some(BlendFailure::WeldNotBuilt(WeldGap::HalvesDifferAtCorner))
            ),
            "{e:?}"
        );
    }

    /// `p` turned 37 degrees about `(1, 2, 3)` and moved by `(10, -20, 5)`, and the matrix that
    /// does it (`transform_matrix`'s: its rows the images of x, y and z, then the move).
    fn moved(p: [f64; 3]) -> [f64; 3] {
        let m = motion();
        let row = |j: usize| p[0] * m[0][j] + p[1] * m[1][j] + p[2] * m[2][j] + m[3][j];
        [row(0), row(1), row(2)]
    }

    fn motion() -> [[f64; 4]; 4] {
        let (s, c) = det::sin_cos(37.0_f64.to_radians());
        let n = 14.0_f64.sqrt();
        let (x, y, z, v) = (1.0 / n, 2.0 / n, 3.0 / n, 1.0 - c);
        [
            [c + v * x * x, v * x * y + s * z, v * x * z - s * y, 0.0],
            [v * x * y - s * z, c + v * y * y, v * y * z + s * x, 0.0],
            [v * x * z + s * y, v * y * z - s * x, c + v * z * z, 0.0],
            [10.0, -20.0, 5.0, 1.0],
        ]
    }

    /// A post standing on a plate, two bodies, both moved by `place`.
    fn post_on_plate(k: &mut Kernel, place: bool) -> Vec<Brep> {
        let mut parts = vec![
            block(k, [-40.0, -40.0, -6.0], [80.0, 80.0, 6.0]),
            block(k, [-15.0, -15.0, 0.0], [30.0, 30.0, 50.0]),
        ];
        if place {
            for p in &mut parts {
                transform_matrix(k, p, &motion(), true).unwrap();
            }
        }
        parts
    }

    /// The beads along the post's faces `y = 15` and `x = 15`, meeting at its corner
    /// `(15, 15, 0)`, each joint's points `place`d alike.
    fn post_joints(k: &Kernel, parts: &[Brep], place: bool) -> Vec<BeadJoint> {
        let at = |p: [f64; 3]| if place { moved(p) } else { p };
        let top = face_at(
            k,
            parts.get(PLATE).unwrap(),
            at([0.0, -40.0, 0.0]),
            at([0.0, 40.0, 0.0]),
        );
        let back = face_at(
            k,
            parts.get(POST).unwrap(),
            at([0.0, 15.0, 0.0]),
            at([0.0, 15.0, 50.0]),
        );
        let side = face_at(
            k,
            parts.get(POST).unwrap(),
            at([15.0, 0.0, 0.0]),
            at([15.0, 0.0, 50.0]),
        );
        vec![
            BeadJoint::Faces {
                bodies: [POST, PLATE],
                faces: [back, top],
                joint: line(at([-15.0, 15.0, 0.0]), at([15.0, 15.0, 0.0])),
            },
            BeadJoint::Faces {
                bodies: [POST, PLATE],
                faces: [side, top],
                joint: line(at([15.0, 15.0, 0.0]), at([15.0, -15.0, 0.0])),
            },
        ]
    }

    /// T31 (Q03): two beads round the outside corner of a post on a plate, two parts: wrapped
    /// round it by default, mitred to a sharp point when asked; flat, convex and concave, sound,
    /// both parts unchanged, each section face keeping its definition through the joins. Flat,
    /// the volume is the closed form: the beads along the post's 30 mm faces and the wrap (the
    /// section turned a quarter, Pappus) or the mitre (`L^3 / 6` past the corner per bead).
    #[test]
    fn two_beads_round_a_post_on_a_plate_wrap_by_default_and_mitre_when_asked() {
        use solidcore::blend::weld_bead::beads_among_with;
        assert_eq!(OutsideCorner::default(), OutsideCorner::Wrap);
        for h in [0.0, 1.0, -0.5] {
            for corner in [None, Some(OutsideCorner::Mitre)] {
                let mut k = kernel();
                let mut parts = post_on_plate(&mut k, false);
                let before: Vec<Vec<u8>> = parts.iter().map(|p| smb(&k, p)).collect();
                let joints = post_joints(&k, &parts, false);
                let sizes = vec![ChamferSize::Distances([L; 2]); joints.len()];
                let mut refs: Vec<&mut Brep> = parts.iter_mut().collect();
                let built = match corner {
                    None => beads_among(&mut k, &mut refs, &joints, &sizes, h, &[], SQUARE),
                    Some(c) => {
                        beads_among_with(&mut k, &mut refs, &joints, &sizes, h, &[], SQUARE, c)
                    }
                };
                let mut body = built.unwrap_or_else(|e| panic!("{corner:?} h {h}: {e:?}"));
                let after: Vec<Vec<u8>> = parts.iter().map(|p| smb(&k, p)).collect();
                assert!(before == after, "{corner:?} h {h}: a part changed");
                assert_sound(
                    &mut k,
                    &mut body,
                    &format!("the post on the plate, {corner:?}, h {h}"),
                );
                assert_eq!(
                    records(&k, &body).len(),
                    2,
                    "{corner:?} h {h}: section faces with their definition"
                );
                let v = volume(&k, &mut body);
                if h == 0.0 {
                    let flat = L * L / 2.0;
                    let at_corner = if corner.is_some() {
                        L * L * L / 3.0
                    } else {
                        flat * (L / 3.0) * FRAC_PI_2
                    };
                    let want = 2.0 * flat * 30.0 + at_corner;
                    println!(
                        "post on a plate, {corner:?}, flat beads: volume {v}, closed form {want}"
                    );
                    assert!(
                        (v - want).abs() <= 10.0 * ACCURACY * want,
                        "{corner:?} {v} {want}"
                    );
                } else {
                    assert!(v > 0.0, "{corner:?} h {h}");
                }
            }
        }
    }

    /// T216 (welds follow moving parts) for the mitre: the post and the plate turned 37 degrees
    /// about `(1, 2, 3)` and moved, the mitred weld built on them where they now are has the
    /// volume it had and both section faces with their definitions, each re-checking against
    /// it; the weld built before, turned and moved the same way, keeps both definitions, each
    /// re-checking too.
    #[test]
    fn a_mitred_corner_follows_its_parts_turned_and_moved() {
        use solidcore::blend::weld_bead::beads_among_with;
        for h in [0.0, 1.0] {
            let mut k = kernel();
            let weld = |k: &mut Kernel, parts: &mut [Brep], place: bool| {
                let joints = post_joints(k, parts, place);
                let sizes = vec![ChamferSize::Distances([L; 2]); joints.len()];
                let mut refs: Vec<&mut Brep> = parts.iter_mut().collect();
                beads_among_with(
                    k,
                    &mut refs,
                    &joints,
                    &sizes,
                    h,
                    &[],
                    SQUARE,
                    OutsideCorner::Mitre,
                )
                .unwrap_or_else(|e| panic!("h {h}: {e:?}"))
            };
            let mut parts = post_on_plate(&mut k, false);
            let mut here = weld(&mut k, &mut parts, false);
            let want = volume(&k, &mut here);
            let mut parts = post_on_plate(&mut k, true);
            let mut there = weld(&mut k, &mut parts, true);
            assert_sound(
                &mut k,
                &mut there,
                &format!("the mitre on the moved parts, h {h}"),
            );
            let got = volume(&k, &mut there);
            assert!(
                (got - want).abs() <= 10.0 * ACCURACY * want,
                "h {h}: {got} {want}"
            );
            transform_matrix(&mut k, &mut here, &motion(), true).unwrap();
            for body in [&here, &there] {
                let found = foot_faces(body);
                assert_eq!(found.len(), 2, "h {h}: section faces with their definition");
                for (_, face) in found {
                    let def = face.procedural_blend().unwrap();
                    assert!(
                        def.recertify(&k).is_ok(),
                        "h {h}: a face is no longer its definition's"
                    );
                }
            }
        }
    }

    /// The weld of legs 6 and 4 round the post's corner, on the parts `place`d or not.
    fn post_weld(k: &mut Kernel, parts: &mut [Brep], place: bool, h: f64) -> Brep {
        let joints = post_joints(k, parts, place);
        let sizes = [
            ChamferSize::Distances([L; 2]),
            ChamferSize::Distances([4.0; 2]),
        ];
        let mut refs: Vec<&mut Brep> = parts.iter_mut().collect();
        let (body, notices) = beads_among_with_notices(
            k,
            &mut refs,
            &joints,
            &sizes,
            h,
            &[],
            SQUARE,
            OutsideCorner::Wrap,
        )
        .unwrap_or_else(|e| panic!("h {h}: {e:?}"));
        assert!(notices.is_empty(), "{notices:?}");
        body
    }

    /// T30 (Q06) on two parts: a post on a plate, two bodies, with beads of legs 6 and 4 along
    /// two of its faces meeting round its corner: wrapped, the section changing from one bead's
    /// to the other's. Sound, both parts' files unchanged, the two section faces keeping their
    /// definitions; flat, the volume between the beads (30 long each) with the smaller wrap and
    /// with the larger (Pappus, `a^3 / 6` a radian, a quarter turn).
    #[test]
    fn a_post_on_a_plate_takes_beads_of_two_sizes_round_its_corner() {
        for h in [0.0, 1.0, -0.5] {
            let mut k = kernel();
            let mut parts = post_on_plate(&mut k, false);
            let before: Vec<Vec<u8>> = parts.iter().map(|p| smb(&k, p)).collect();
            let mut body = post_weld(&mut k, &mut parts, false, h);
            let after: Vec<Vec<u8>> = parts.iter().map(|p| smb(&k, p)).collect();
            assert!(before == after, "h {h}: a part changed");
            assert_sound(&mut k, &mut body, &format!("the post's corner, h {h}"));
            assert_eq!(
                records(&k, &body).len(),
                2,
                "h {h}: section faces with their definition"
            );
            let v = volume(&k, &mut body);
            println!("post on a plate, legs 6 and 4, h {h}: volume {v}");
            if h == 0.0 {
                let beads = (18.0 + 8.0) * 30.0;
                let (low, high) = (
                    beads + FRAC_PI_2 * 64.0 / 6.0,
                    beads + FRAC_PI_2 * 216.0 / 6.0,
                );
                assert!(v > low && v < high, "{low} {v} {high}");
            }
        }
    }

    /// T216 (welds follow moving parts): the weld round the post's corner built on the parts
    /// turned 37 degrees about (1, 2, 3) and moved by (10, -20, 5) is the weld built in place,
    /// moved alike: as many faces, the same volume, and every vertex where the moved one's is
    /// (within 1e-6 mm), flat, convex and concave.
    #[test]
    fn the_weld_round_the_post_s_corner_follows_the_parts_moved_and_turned() {
        for h in [0.0, 1.0, -0.5] {
            let mut k = kernel();
            let mut parts = post_on_plate(&mut k, false);
            let mut here = post_weld(&mut k, &mut parts, false, h);
            let mut turned = post_on_plate(&mut k, true);
            let mut there = post_weld(&mut k, &mut turned, true, h);
            assert_eq!(
                here.face_list().len(),
                there.face_list().len(),
                "h {h}: the faces"
            );
            let (v1, v2) = (volume(&k, &mut here), volume(&k, &mut there));
            assert!((v1 - v2).abs() <= 1e-6 * v1, "h {h}: {v1} {v2}");
            let points = |b: &Brep| -> Vec<Point3> {
                b.vertex_list()
                    .iter()
                    .map(|&v| b.vertex(v).unwrap().point)
                    .collect()
            };
            let theirs = points(&there);
            for p in points(&here) {
                let q = moved([p.x, p.y, p.z]);
                let q = Point3::new(q[0], q[1], q[2]);
                assert!(
                    theirs.iter().any(|t| t.distance(q) < 1e-6),
                    "h {h}: no vertex at {q:?}"
                );
            }
        }
    }

    /// A joint naming a part not given is refused as invalid input before anything is built.
    #[test]
    fn a_part_not_given_is_refused() {
        let mut k = kernel();
        let mut parts = parts(&mut k);
        let mut joints = joints(&k, &parts);
        if let Some(BeadJoint::Faces { bodies, .. }) = joints.first_mut() {
            bodies[1] = 7;
        }
        let sizes = vec![ChamferSize::Distances([L; 2]); joints.len()];
        let mut refs: Vec<&mut Brep> = parts.iter_mut().collect();
        let err = beads_among(&mut k, &mut refs, &joints, &sizes, 0.0, &[], SQUARE)
            .err()
            .unwrap();
        assert!(
            format!("{err:?}").contains("a part that is not given"),
            "{err:?}"
        );
    }

    /// T32: the weld built again on the parts saved as .smb and read back is the same: as many
    /// faces, the same volume to the accuracy asked, and the same records of its section faces
    /// (flat, convex and concave), so a weld rebuilt from its record and the parts finds the body
    /// it found before.
    #[test]
    fn a_weld_across_parts_rebuilds_the_same_on_the_parts_read_back() {
        for h in [0.0, 1.0, -0.5] {
            let mut k = kernel();
            let mut parts = parts(&mut k);
            let mut first = weld(&mut k, &mut parts, h);
            let saved: Vec<Vec<u8>> = parts.iter().map(|p| smb(&k, p)).collect();
            drop(parts);
            let mut k2 = kernel();
            let mut back: Vec<Brep> = saved.iter().map(|b| load(&mut k2, b)).collect();
            let mut again = weld(&mut k2, &mut back, h);
            assert_eq!(
                first.face_list().len(),
                again.face_list().len(),
                "h {h}: the faces"
            );
            let (v1, v2) = (volume(&k, &mut first), volume(&k2, &mut again));
            println!("h {h}: volume {v1}, read back {v2}");
            assert!((v1 - v2).abs() <= 10.0 * ACCURACY * v1, "h {h}: {v1} {v2}");
            let (r1, r2) = (records(&k, &first), records(&k2, &again));
            assert_eq!(r1.len(), 3, "h {h}");
            assert!(r1 == r2, "h {h}: the section faces' records differ");
        }
    }

    /// Joint ends chained within the fit tolerance (0.009 apart, the outer two 0.0127 apart) are
    /// one group whatever the joints' order, and refused there as not all within the tolerance of
    /// each other: listed either way round, the same refusal at the corner, before any bead.
    #[test]
    fn ends_linked_within_the_tolerance_are_grouped_whatever_their_order() {
        let mut k = kernel();
        let mut parts = parts(&mut k);
        let mut joints = joints(&k, &parts);
        // the gusset-and-plate joint starts 0.009 along +x, the post-and-plate one 0.009 along -y
        if let Some(BeadJoint::Faces { joint, .. }) = joints.get_mut(0) {
            *joint = line([15.009, 3.0, 0.0], [60.0, 3.0, 0.0]);
        }
        if let Some(BeadJoint::Faces { joint, .. }) = joints.get_mut(2) {
            *joint = line([15.0, 2.991, 0.0], [15.0, 15.0, 0.0]);
        }
        let sizes = vec![ChamferSize::Distances([L; 2]); joints.len()];
        for order in [[0, 1, 2], [2, 0, 1], [1, 2, 0]] {
            let listed: Vec<BeadJoint> = order
                .iter()
                .map(|&i| joints.get(i).unwrap().clone())
                .collect();
            let mut refs: Vec<&mut Brep> = parts.iter_mut().collect();
            let err = beads_among(&mut k, &mut refs, &listed, &sizes, 0.0, &[], SQUARE)
                .err()
                .unwrap();
            assert!(
                format!("{err:?}").contains("BeadsMeetAtVertex"),
                "{order:?}: {err:?}"
            );
        }
    }

    /// The flat beads along `joints` on the three parts with `spans` and `ends`: sound, no part
    /// changed; the body's volume.
    fn spanned(
        k: &mut Kernel,
        parts: &mut [Brep],
        joints: &[BeadJoint],
        spans: &[BeadSpan],
        ends: [BeadEnd; 2],
    ) -> f64 {
        use solidcore::topology::brep::validation::{check_brep, CheckLevel};
        let before: Vec<Vec<u8>> = parts.iter().map(|p| smb(k, p)).collect();
        let sizes = vec![ChamferSize::Distances([L; 2]); joints.len()];
        let mut refs: Vec<&mut Brep> = parts.iter_mut().collect();
        let mut body = beads_among(k, &mut refs, joints, &sizes, 0.0, spans, ends)
            .unwrap_or_else(|e| panic!("{ends:?}: {e:?}"));
        let after: Vec<Vec<u8>> = parts.iter().map(|p| smb(k, p)).collect();
        assert!(before == after, "{ends:?}: a part changed");
        let c = check_brep(k, &mut body, CheckLevel::Level2).unwrap();
        assert_eq!(c.failures().count(), 0, "{ends:?}: {c:?}");
        volume(k, &mut body)
    }

    /// Q286 on three parts: every joint starts at the gusset's corner and runs over its first
    /// nine tenths, so all three spans reach the corner. It is joined square as without spans
    /// (`L^2 / 2` along each span, less the overlaps), and a shaped end goes on each span's
    /// free end only: three ends' loss, read off the gusset-and-plate bead alone over its
    /// middle eight tenths (two free ends). Each tapered end's zone (a bead height, 4.24) lies
    /// clear of the others' beads (the shortest span is 10.8, the corner's beads within 6 of
    /// it). Rounded ends, whose zone (a bead reach) on the post-and-plate bead reaches into the
    /// gusset-and-post one, give a sound body smaller than the square one.
    #[test]
    fn spans_that_reach_the_gusset_s_corner_join_it_square_across_three_parts() {
        let reach = [BeadSpan::new(0.0, 0.9).unwrap()];
        let middle = [BeadSpan::new(0.1, 0.9).unwrap()];
        let square = L * L / 2.0 * (45.0 + 35.0 + 12.0) * 0.9 - L * L * L + L * L * L / 4.0;
        for end in [BeadEnd::Square, BeadEnd::Taper, BeadEnd::Round] {
            let mut k = kernel();
            let mut parts = parts(&mut k);
            let joints = joints(&k, &parts);
            let got = spanned(&mut k, &mut parts, &joints, &reach, [end; 2]);
            println!("three parts, {end:?}: volume {got}, square {square}");
            match end {
                BeadEnd::Square => {
                    assert!((got - square).abs() <= 1e-6 * square, "{got} {square}");
                }
                BeadEnd::Taper => {
                    let lone = &joints[..1];
                    let loss = (spanned(&mut k, &mut parts, lone, &middle, SQUARE)
                        - spanned(&mut k, &mut parts, lone, &middle, [end; 2]))
                        / 2.0;
                    let want = square - 3.0 * loss;
                    assert!((got - want).abs() <= 1e-6 * want, "{end:?}: {got} {want}");
                }
                BeadEnd::Round => assert!(got > 0.0 && got < square, "{end:?}: {got} {square}"),
            }
        }
    }

    /// Q286, one span short of the corner: the post-and-plate joint is given from its far end,
    /// so its span over the first nine tenths stops 1.2 short of the corner. The corner joins
    /// the two beads whose spans reach it, square; the third bead's end there is a free end
    /// with the weld's shape, and it is united with the others as it is. Built sound square and
    /// tapered, the tapered body smaller, and no part changed. (Two rounded ends do not fit
    /// that bead's 10.8.)
    #[test]
    fn a_span_short_of_the_corner_leaves_that_bead_out_of_it() {
        let reach = [BeadSpan::new(0.0, 0.9).unwrap()];
        let mut square = 0.0;
        for end in [BeadEnd::Square, BeadEnd::Taper] {
            let mut k = kernel();
            let mut parts = parts(&mut k);
            let mut joints = joints(&k, &parts);
            if let Some(BeadJoint::Faces { joint, .. }) = joints.get_mut(2) {
                *joint = line([15.0, 15.0, 0.0], [15.0, 3.0, 0.0]);
            }
            let got = spanned(&mut k, &mut parts, &joints, &reach, [end; 2]);
            println!("one span short, {end:?}: volume {got}");
            if end == BeadEnd::Square {
                square = got;
            } else {
                assert!(got > 0.0 && got < square, "{end:?}: {got} {square}");
            }
        }
    }
}

/// #24180 W80: a foot just past its tube's seam is found. Round a 20 mm branch on a 40 mm main,
/// the branch turned 45 degrees about its own axis, the branch's feet at legs of 2.5 cross its
/// seam near s = 63.27: there the root lies on one side of the seam and the foot on the other.
/// Every station solves, each foot at its leg from the root, square to the joint, on its own
/// tube. Before, the foot's Newton stepped past the seam, the surface held its parameter at the
/// seam, and the station did not converge.
#[test]
fn a_foot_just_past_its_tube_s_seam_is_found() {
    let [main, branch] = branch_on_main(10.0, Vec3::new(1.0, 0.0, 0.0));
    let joint = [main, branch];
    let mut k = kernel();
    let (part, joints) = spun_tubes(&mut k, &[(main, 0.0), (branch, 45.0_f64.to_radians())]);
    assert_eq!(joints.len(), 1);
    let blend = FootBlend::of_edge(&k, &part, joints[0], None).unwrap();
    let (lo, hi) = (blend.interval().min(), blend.interval().max());
    let crossing = 63.273_436_976_265_145;
    assert!(lo < crossing && crossing < hi, "[{lo}, {hi}]");
    let ts = (0..2000)
        .map(|i| lo + (hi - lo) * (f64::from(i) + 0.5) / 2000.0)
        .chain([crossing]);
    for t in ts {
        let s = blend
            .station(&k, t, [2.5, 2.5], None)
            .unwrap_or_else(|e| panic!("t {t}: {e}"));
        let mut on = Vec::new();
        for foot in s.feet {
            let w = foot - s.root;
            assert!(
                (w.length() - 2.5).abs() <= 1e-9,
                "t {t}: a leg of {}",
                w.length()
            );
            assert!(
                w.dot(s.tangent).abs() <= 1e-9,
                "t {t}: not square to the joint"
            );
            on.push(joint.iter().position(|tb| tb.off(foot) <= 1e-9));
        }
        assert!(
            on.iter().all(Option::is_some) && on[0] != on[1],
            "t {t}: {on:?}"
        );
    }
}

/// The angle (degrees) about `t`'s axis of `p`, from where the tube's seam lies when it is
/// turned `spin` (radians) as [`spun_tubes`] turns it.
fn angle_from_seam(t: Tube, spin: f64, p: Point3) -> f64 {
    let helper = if t.d.z.abs() < 0.9 {
        Vec3::new(0.0, 0.0, 1.0)
    } else {
        Vec3::new(1.0, 0.0, 0.0)
    };
    let x0 = helper.cross(t.d).unitize().unwrap();
    let (sin, cos) = det::sin_cos(spin);
    let x = x0 * cos + t.d.cross(x0) * sin;
    let w = p - t.o;
    det::atan2(w.dot(t.d.cross(x)), w.dot(x)).to_degrees()
}

/// #24180 W80: round a 20 mm branch on a 40 mm main the bead is sound however the branch is
/// turned about its own axis (the same tubes, its seam elsewhere), in steps of 15 degrees, at
/// legs of 3, with the volume of the branch not turned. The closed joint starts on the
/// branch's seam, so its first segment cut lies on it at every turn (checked); only at the
/// joint's symmetric points (turns of 0, 90, 180 and 270) does the strip's end run along the
/// seam. At any other turn the strip on the branch crosses the seam where it ends, and its
/// face was built over the support's natural domain with its edges a period apart: unsound,
/// with no error. The strip's support is now turned so its seam lies in the strip's gap.
#[test]
fn a_bead_round_a_tube_joint_is_sound_however_the_branch_is_turned() {
    let [main, branch] = branch_on_main(10.0, Vec3::new(1.0, 0.0, 0.0));
    let size = ChamferSize::Distances([3.0; 2]);
    let mut first = None;
    for step in 0..24 {
        let spin = (15.0 * f64::from(step)).to_radians();
        let what = format!("branch turned {}", 15 * step);
        let mut k = kernel();
        let (mut part, joints) = spun_tubes(&mut k, &[(main, 0.0), (branch, spin)]);
        assert_eq!(joints.len(), 1, "{what}");
        let lo = edge::interval(&part, joints[0]).unwrap().min();
        let curve = edge::curve(&part, joints[0]).unwrap().unwrap();
        let start = curve.evaluate(&k, lo, 0, true, false).unwrap()[0];
        let off = angle_from_seam(branch, spin, start);
        assert!(
            off.abs() <= 1e-6,
            "{what}: the first cut {off} degrees off the seam"
        );
        let before = smb(&k, &part);
        let mut body = weld_bead_body(&mut k, &mut part, &joints, &[size], 0.0, &[], &[], SQUARE)
            .unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(smb(&k, &part) == before, "{what}: the tubes changed");
        assert_sound(&mut k, &mut body, &what);
        let v = volume_to(&k, &mut body, 1e-5);
        let v0 = *first.get_or_insert(v);
        assert!((v - v0).abs() <= 1e-3 * v0, "{what}: {v} against {v0}");
    }
}
