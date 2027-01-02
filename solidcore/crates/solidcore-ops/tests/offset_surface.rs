//! Offset surfaces (tangency-labs/solidcore#3138): faces copied out at a distance, each on its
//! surface's exact offset, joined where they meet; the cases of SolidCraft's
//! `surface_offset.rs`, on closed forms measured on the exact B-rep.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::disallowed_methods // the closed forms' oracle, not ops geometry
)]

use std::f64::consts::PI;

#[test]
fn parabolic_sheet_opposite_offsets_cancel_the_curvature_term() {
    use solidcore_ops::history::recorded;
    use solidcore_ops::offset::thicken;
    use solidcore_ops::sweep::{loft_sheet, Curve};
    let sections: Vec<_> = (0..50)
        .map(|i| {
            let z = 120.0 * f64::from(i) / 49.0;
            vec![Curve::Nurbs {
                degree: 2,
                points: vec![
                    [-20.0, 0.0, z, 1.0],
                    [0.0, 4.0, z, 1.0],
                    [20.0, 0.0, z, 1.0],
                ],
                knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            }]
        })
        .collect();
    // y = 2 - x^2/200. The loft runs along +Z and the section along +X,
    // so their cross product points toward +Y, away from the curvature centre.
    // The tangent turns from atan(0.2) to -atan(0.2), so at signed distance d
    // the section length is L + 2*d*atan(0.2).
    let length = 20.0 * 1.04_f64.sqrt() + 100.0 * 0.2_f64.asinh();
    let mut volume = 0.0;
    for t in [-3.0, 3.0] {
        let (rib, _) = loft_sheet(&sections, 3).unwrap();
        let (_, order) = rib.to_record().unwrap();
        let history = recorded(&rib, &order, Made::Offset, || thicken(&rib, t, false)).unwrap();
        let mut origins: Vec<_> = history
            .faces
            .iter()
            .flat_map(|face| face.origins.iter().copied())
            .collect();
        origins.sort_unstable();
        let mut expected = vec![FaceOrigin::Face(0), FaceOrigin::OffsetOf(0)];
        expected.extend((0..4).map(FaceOrigin::AlongEdge));
        expected.sort_unstable();
        assert_eq!(origins, expected);
        assert_eq!(rib.counts().unwrap(), [6, 12, 8]);
        let actual = rib.volume(1e-8).unwrap();
        let expected = 120.0 * t.abs() * (length + t * 0.2_f64.atan());
        assert!(
            rel(actual, expected) < 1e-6,
            "t={t}: {actual} vs {expected}"
        );
        volume += actual;
    }
    // Integrating over [-3,3] cancels the curvature term.
    assert!(rel(volume, 6.0 * 120.0 * length) < 1e-6, "{volume}");
}

use solidcore_ops::history::{recorded_into, Change, FaceOrigin, Made};
use solidcore_ops::{make_box, make_cylinder, make_sphere, offset_surface, session, Body, Order};
use solidcore_record::brep::{
    Brep as Record, Curve, Curve2, Edge, EdgeUseRef, Face, Loop, OrientedEdge, OrientedFace,
    Region, Shell, Surface, Vertex,
};

fn all_fixes() {
    session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied()).unwrap();
}

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(1e-9)
}

fn face_at(b: &Body, o: &Order, p: [f64; 3]) -> usize {
    b.face_at(o, p, 1e-6).unwrap().unwrap()
}

fn edges(b: &Body) -> usize {
    b.to_record().unwrap().1.edges.len()
}

/// Planes move exactly: a 10 cube's top 5 up is a 10 × 10 square at z = 15, the offset of the
/// top. Two faces across a sharp edge come apart (8 edges, none shared); a zero distance copies.
#[test]
fn planes_move_and_sharp_edges_come_apart() {
    all_fixes();
    let b = make_box([0.0; 3], [10.0; 3]).unwrap();
    let (_, o) = b.to_record().unwrap();
    let top = face_at(&b, &o, [5.0, 5.0, 10.0]);
    let (up, h) = recorded_into(&b, &o, Made::Offset, || {
        offset_surface(&b, &o, &[top], 5.0, 0.01).map(|(r, _)| r)
    })
    .unwrap();
    assert!(rel(up.area(1e-8).unwrap(), 100.0) < 1e-9);
    let (lo, hi) = up.bounds().unwrap();
    assert!(
        (lo[2] - 15.0).abs() < 1e-9 && (hi[2] - 15.0).abs() < 1e-9,
        "{lo:?} {hi:?}"
    );
    assert_eq!(h.faces.len(), 1);
    assert_eq!(h.faces[0].change, Change::Generated);
    assert_eq!(h.faces[0].origins, vec![FaceOrigin::OffsetOf(top)]);
    let side = face_at(&b, &o, [5.0, 0.0, 5.0]);
    let (two, closed) = offset_surface(&b, &o, &[top, side], 1.0, 0.01).unwrap();
    assert!(!closed);
    assert_eq!(
        (two.to_record().unwrap().1.faces.len(), edges(&two)),
        (2, 8)
    );
    let (copy, _) = offset_surface(&b, &o, &[top, side], 0.0, 0.01).unwrap();
    assert!(rel(copy.area(1e-8).unwrap(), 200.0) < 1e-9);
    // the body itself is unchanged
    assert!(rel(b.volume(1e-8).unwrap(), 1000.0) < 1e-9);
}

/// A cylinder's side (r 10, h 20, one face closed round its seam) moved out by 2 keeps its seam
/// joined, with radius 12: area 2π·12·20. Moved in past its axis: refused.
#[test]
fn a_cylinder_side_changes_radius() {
    all_fixes();
    let c = make_cylinder([0.0; 3], 10.0, 20.0).unwrap();
    let (_, o) = c.to_record().unwrap();
    let d = 10.0 / 2f64.sqrt();
    let side = face_at(&c, &o, [d, d, 10.0]);
    assert_eq!(
        face_at(&c, &o, [-d, -d, 10.0]),
        side,
        "the side is one face"
    );
    let (out, _) = offset_surface(&c, &o, &[side], 2.0, 0.01).unwrap();
    assert!(rel(out.area(1e-8).unwrap(), 2.0 * PI * 12.0 * 20.0) < 1e-7);
    let (joined, _) = offset_surface(&c, &o, &[side], 0.0, 0.01).unwrap();
    assert_eq!(
        edges(&out),
        edges(&joined),
        "the side still closes on its seam"
    );
    assert!(offset_surface(&c, &o, &[side], -10.5, 0.01).is_err());
}

/// A ball (r 10) moved out by 2: its faces meet smoothly, so their offsets share every edge and
/// close into the ball of radius 12 (area 4π·144, volume 4π·1728/3); moved in to its centre:
/// refused.
#[test]
fn a_ball_closes_and_is_refused_at_its_centre() {
    all_fixes();
    let s = make_sphere([0.0; 3], 10.0).unwrap();
    let (_, o) = s.to_record().unwrap();
    let all: Vec<usize> = (0..o.faces.len()).collect();
    let (out, closed) = offset_surface(&s, &o, &all, 2.0, 0.01).unwrap();
    assert!(closed, "the offset ball closes into a solid");
    assert_eq!(edges(&out), edges(&s));
    assert!(rel(out.area(1e-8).unwrap(), 4.0 * PI * 144.0) < 1e-7);
    assert!(rel(out.volume(1e-8).unwrap(), 4.0 / 3.0 * PI * 1728.0) < 1e-7);
    assert!(offset_surface(&s, &o, &all, -10.0, 0.01).is_err());
}

/// Arguments: no face, a face twice, an index past the faces, a tolerance of 0.
#[test]
fn bad_arguments_are_refused() {
    all_fixes();
    let b = make_box([0.0; 3], [10.0; 3]).unwrap();
    let (_, o) = b.to_record().unwrap();
    assert!(offset_surface(&b, &o, &[], 1.0, 0.01).is_err());
    assert!(offset_surface(&b, &o, &[0, 0], 1.0, 0.01).is_err());
    assert!(offset_surface(&b, &o, &[6], 1.0, 0.01).is_err());
    assert!(offset_surface(&b, &o, &[0], 1.0, 0.0).is_err());
}

/// A smooth order-1 polar rational NURBS cap (an octant of a radius-10 sphere stripped of its
/// analytic `Sphere` tag so it offsets through the general rational-spline certified offsetter
/// across its `(0, 0, 10)` pole):
/// - direct face offset in both directions (`±2`) yields valid sheets with exact area
///   `(pi/2) * (10 ± 2)^2`, and past the centre (`-10.5`) is refused;
/// - shelling the 4-face octant solid in both directions (`±1`, opening the three planar faces
///   or opening `z = 0` alone) yields valid solids matching closed-form spherical-shell volume.
#[test]
fn smooth_order1_polar_rational_cap_offsets_and_shells_in_both_directions() {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::{BooleanOp, CheckLevel};
    use solidcore_record::brep::Surface;

    all_fixes();

    let sphere = make_sphere([0.0; 3], 10.0).unwrap();
    let box_oct = make_box([0.0; 3], [12.0; 3]).unwrap();
    let octant = boolean(sphere, box_oct, BooleanOp::Intersect)
        .unwrap()
        .unwrap();
    let (mut rec, _) = octant.to_record().unwrap();

    // Strip the analytic `Sphere` wrapper so the octant cap is a plain rational NURBS surface
    // with a smooth order-1 pole at (0, 0, 10) and must pass through certified spline offsetting.
    let mut cap_idx = None;
    for (i, f) in rec.faces.iter_mut().enumerate() {
        if matches!(f.surface, Surface::Sphere { .. }) {
            let nurbs = f.nurbs.take().unwrap().into_inner();
            assert!(
                matches!(nurbs, Surface::RationalSpline { .. }),
                "expected rational spline NURBS form, got {nurbs:?}"
            );
            f.surface = nurbs;
            cap_idx = Some(i);
        }
    }
    let cap = cap_idx.unwrap();

    let (body, order) = Body::from_record(&rec, true).unwrap();
    body.check_solid().unwrap();
    assert!(body.check(CheckLevel::All).unwrap().is_valid());

    // 1. Direct face offset of the rational-spline polar cap in both directions.
    for (dist, want_r) in [(-2.0_f64, 8.0_f64), (2.0_f64, 12.0_f64)] {
        let (off, closed) = offset_surface(&body, &order, &[cap], dist, 0.01)
            .unwrap_or_else(|e| panic!("octant cap offset d={dist} failed: {e}"));
        assert!(!closed);
        let check = off.check(CheckLevel::All).unwrap();
        assert!(check.is_valid(), "d={dist}: {check}");
        let want_area = 0.5 * PI * want_r * want_r;
        let got_area = off.area(1e-8).unwrap();
        assert!(
            rel(got_area, want_area) < 1e-6,
            "d={dist}: area {got_area} vs {want_area}"
        );
        // Record v5 offset definition round-trip: re-importing re-certifies `offset_net_bound`.
        let (off_rec, _) = off.to_record().unwrap();
        let (reimported, _) = Body::from_record(&off_rec, false).unwrap();
        assert!(
            reimported.check(CheckLevel::All).unwrap().is_valid(),
            "d={dist}: reimported offset record invalid"
        );
        assert!(rel(reimported.area(1e-8).unwrap(), want_area) < 1e-6);
    }
    // Past the centre of curvature (R = 10): cleanly refused.
    assert!(offset_surface(&body, &order, &[cap], -10.5, 0.01).is_err());

    // 2. Shell opening all three planar faces: exact spherical octant shell volume
    //    (pi/6) * |10^3 - (10 + t)^3|.
    let planes: Vec<usize> = (0..order.faces.len()).filter(|&i| i != cap).collect();
    assert_eq!(planes.len(), 3);
    for (thickness, want_vol) in [
        (-1.0_f64, (PI / 6.0) * (1000.0 - 729.0)),
        (1.0_f64, (PI / 6.0) * (1331.0 - 1000.0)),
    ] {
        let (sh, ord) = Body::from_record(&rec, true).unwrap();
        solidcore_ops::shell(&sh, &ord, &planes, thickness)
            .unwrap_or_else(|e| panic!("3-open shell t={thickness} failed: {e}"));
        sh.check_solid().unwrap();
        let report = sh.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "3-open shell t={thickness}: {report}");
        let got_vol = sh.volume(1e-8).unwrap();
        assert!(
            rel(got_vol, want_vol) < 1e-6,
            "3-open shell t={thickness}: vol {got_vol} vs {want_vol}"
        );
    }

    // 3. Cylinder (r = 10, h = 10) topped by a rational-NURBS hemispherical dome (r = 10, smooth
    //    order-1 pole at (0, 0, 20)), shelled opening the z = 0 base in both directions (+-1):
    //    exact closed-form volumes (1112/3)*pi inward and (1292/3)*pi outward.
    let cyl = make_cylinder([0.0; 3], 10.0, 10.0).unwrap();
    let dome_sphere = make_sphere([0.0, 0.0, 10.0], 10.0).unwrap();
    let capsule = boolean(cyl, dome_sphere, BooleanOp::Union)
        .unwrap()
        .unwrap();
    let (mut cap_rec, _) = capsule.to_record().unwrap();
    let mut stripped_dome = 0usize;
    for f in &mut cap_rec.faces {
        if matches!(f.surface, Surface::Sphere { .. }) {
            let nurbs = f.nurbs.take().unwrap().into_inner();
            assert!(matches!(nurbs, Surface::RationalSpline { .. }));
            f.surface = nurbs;
            stripped_dome += 1;
        }
    }
    assert!(stripped_dome >= 1, "capsule has a hemispherical dome face");
    for (thickness, want_vol) in [
        (-1.0_f64, (1112.0 / 3.0) * PI),
        (1.0_f64, (1292.0 / 3.0) * PI),
    ] {
        let (sh, ord) = Body::from_record(&cap_rec, true).unwrap();
        let bottom = face_at(&sh, &ord, [0.0, 0.0, 0.0]);
        solidcore_ops::shell(&sh, &ord, &[bottom], thickness)
            .unwrap_or_else(|e| panic!("dome-capsule shell t={thickness} failed: {e}"));
        sh.check_solid().unwrap();
        let report = sh.check(CheckLevel::All).unwrap();
        assert!(
            report.is_valid(),
            "dome-capsule shell t={thickness}: {report}"
        );
        let got_vol = sh.volume(1e-8).unwrap();
        assert!(
            rel(got_vol, want_vol) < 1e-6,
            "dome-capsule shell t={thickness}: vol {got_vol} vs {want_vol}"
        );
    }
}

/// Offsetting a `TightCorner` face directly across its smooth order-1 apex `P`: `d = 0` copies
/// the exact patch (identical concave/convex area), and non-zero offsets (`±0.5`) produce valid
/// offset sheets on both concave and convex corners whose areas match across the normal-flip
/// symmetry (`concave(+0.5) == convex(-0.5)` and `concave(-0.5) == convex(+0.5)`).
#[test]
fn tight_corner_face_offsets_in_both_directions() {
    use solidcore_ops::blend::{blend, Blend, Corners};
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::{pick, BooleanOp, CheckLevel};
    use solidcore_record::brep::Surface;

    all_fixes();

    let edge_at =
        |body: &Body, p: [f64; 3]| -> usize { pick::edges(body, &[p], 1e-4).unwrap().unwrap()[0] };

    // Concave #17346 pocket (r = 2, R = 5).
    let outer = make_box([0.0, 0.0, 0.0], [40.0, 20.0, 20.0]).unwrap();
    let cut = make_box([10.0, 0.0, 10.0], [20.0, 10.0, 10.0]).unwrap();
    let concave = boolean(outer, cut, BooleanOp::Subtract).unwrap().unwrap();
    let v_edges = [
        edge_at(&concave, [10.0, 10.0, 15.0]),
        edge_at(&concave, [30.0, 10.0, 15.0]),
    ];
    blend(
        &concave,
        Blend::Round,
        &v_edges,
        &[2.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    let d2 = 2.0 * (1.0 - 0.5_f64.sqrt());
    let floor_edges = [
        edge_at(&concave, [10.0, 5.0, 10.0]),
        edge_at(&concave, [20.0, 10.0, 10.0]),
        edge_at(&concave, [30.0, 5.0, 10.0]),
        edge_at(&concave, [10.0 + d2, 10.0 - d2, 10.0]),
        edge_at(&concave, [30.0 - d2, 10.0 - d2, 10.0]),
    ];
    blend(
        &concave,
        Blend::Round,
        &floor_edges,
        &[5.0],
        &[],
        Corners::Filled,
    )
    .unwrap();

    // Convex rounded box (r = 2, R = 5).
    let convex = make_box([0.0, 0.0, 0.0], [40.0, 20.0, 20.0]).unwrap();
    let cv_edges = [
        edge_at(&convex, [0.0, 0.0, 10.0]),
        edge_at(&convex, [40.0, 0.0, 10.0]),
        edge_at(&convex, [40.0, 20.0, 10.0]),
        edge_at(&convex, [0.0, 20.0, 10.0]),
    ];
    blend(
        &convex,
        Blend::Round,
        &cv_edges,
        &[2.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    let top_edges = [
        edge_at(&convex, [20.0, 0.0, 20.0]),
        edge_at(&convex, [40.0, 10.0, 20.0]),
        edge_at(&convex, [20.0, 20.0, 20.0]),
        edge_at(&convex, [0.0, 10.0, 20.0]),
        edge_at(&convex, [d2, d2, 20.0]),
        edge_at(&convex, [40.0 - d2, d2, 20.0]),
        edge_at(&convex, [40.0 - d2, 20.0 - d2, 20.0]),
        edge_at(&convex, [d2, 20.0 - d2, 20.0]),
    ];
    blend(
        &convex,
        Blend::Round,
        &top_edges,
        &[5.0],
        &[],
        Corners::Filled,
    )
    .unwrap();

    let mut base_areas = Vec::new();
    let mut offset_areas = Vec::new();
    for (label, body, want_tc) in [("concave", &concave, 2usize), ("convex", &convex, 4usize)] {
        let (rec, order) = body.to_record().unwrap();
        let tc_faces: Vec<usize> = rec
            .faces
            .iter()
            .enumerate()
            .filter_map(|(i, f)| {
                matches!(
                    &f.surface,
                    Surface::RationalSpline { homogeneous, .. }
                        if homogeneous.len() == 9 && homogeneous[0].len() == 3
                )
                .then_some(i)
            })
            .collect();
        assert_eq!(tc_faces.len(), want_tc, "{label}: TightCorner face count");
        let tc = tc_faces[0];
        let (copy, closed) = offset_surface(body, &order, &[tc], 0.0, 0.01).unwrap();
        assert!(!closed);
        let check = copy.check(CheckLevel::All).unwrap();
        assert!(check.is_valid(), "{label} d=0: check {check}");
        let base_area = copy.area(1e-7).unwrap();
        assert!(base_area > 1.0, "{label}: base area {base_area}");

        let mut pair = [0.0_f64; 2];
        for (idx, dist) in [-0.5_f64, 0.5_f64].into_iter().enumerate() {
            let (off, closed) = offset_surface(body, &order, &[tc], dist, 0.01)
                .unwrap_or_else(|e| panic!("{label} d={dist} offset failed: {e}"));
            assert!(!closed);
            let check = off.check(CheckLevel::All).unwrap();
            assert!(check.is_valid(), "{label} d={dist}: check {check}");
            let area = off.area(1e-7).unwrap();
            assert!(area > 0.5, "{label} d={dist}: area {area}");
            let (off_rec, _) = off.to_record().unwrap();
            let (reimported, _) = Body::from_record(&off_rec, false).unwrap();
            assert!(
                reimported.check(CheckLevel::All).unwrap().is_valid(),
                "{label} d={dist}: reimported offset record invalid"
            );
            assert!(rel(reimported.area(1e-7).unwrap(), area) < 1e-6);
            pair[idx] = area;
        }
        assert!(
            pair[0] != pair[1] && (pair[0] - base_area) * (pair[1] - base_area) < 0.0,
            "{label}: offset areas {pair:?} should bracket base area {base_area}"
        );
        base_areas.push(base_area);
        offset_areas.push(pair);
    }
    // Concave and convex TightCorner patches have identical geometry with opposite normal signs.
    assert!(rel(base_areas[0], base_areas[1]) < 1e-7);
    assert!(
        rel(offset_areas[0][0], offset_areas[1][1]) < 1e-6,
        "concave(-0.5) {} vs convex(+0.5) {}",
        offset_areas[0][0],
        offset_areas[1][1]
    );
    assert!(
        rel(offset_areas[0][1], offset_areas[1][0]) < 1e-6,
        "concave(+0.5) {} vs convex(-0.5) {}",
        offset_areas[0][1],
        offset_areas[1][0]
    );
}

/// solidcraft#31383: a 60 x 40 x 25 block with its upright edges and corners rounded off by a
/// ball, shelled closed. Near the wall at which the insets of two sides first meet, the corner of
/// the two and the ball's inset was left as two vertices about 2e-5 apart, and at all of these
/// walls but 1.1 the edge between them was shorter than its tolerance, which the check refuses.
/// The body is convex, so the cavity is the block and the ball each moved in by the wall; the
/// volumes are that difference by Simpson's rule over 200 000 slices (`box_ball_volume` in
/// solidcore's shell tests). The cavity has 36 edges: 8 corners of 3 arcs, 8 straight ones, and
/// the 4 upright ones where the sides meet. The body goes through its record, as SolidCraft hands
/// it over; as the boolean leaves it, the two vertices were one.
#[test]
fn a_block_rounded_by_a_ball_shells_with_one_vertex_at_each_corner() {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::offset::shell_with;
    use solidcore_ops::{BooleanOp, CheckLevel, Contract};
    all_fixes();
    let cases = [
        (35.75, 1.1, 10073.181115),
        (35.75, 1.0, 9202.542833),
        (35.75, 1.2, 10934.874287),
        (35.5, 1.8, 15868.794726),
        (36.0, 0.4, 3802.484156),
        (36.0, 0.5, 4730.023749),
    ];
    let mut wrong = Vec::new();
    for (radius, wall, volume) in cases {
        let block = make_box([-30.0, -20.0, 0.0], [60.0, 40.0, 25.0]).unwrap();
        let ball = make_sphere([0.0, 0.0, 12.5], radius).unwrap();
        let body = boolean(block, ball, BooleanOp::Intersect).unwrap().unwrap();
        let body = Body::from_record(&body.to_record().unwrap().0, true)
            .unwrap()
            .0;
        let order = body.to_record().unwrap().1;
        let [_, skin, _] = body.counts().unwrap();
        shell_with(&body, &order, &[], -wall, Contract::Closed)
            .unwrap_or_else(|e| panic!("ball {radius}, wall {wall}: {e}"));
        let check = body.check(CheckLevel::All).unwrap();
        let got = body.volume(1e-9).unwrap();
        let [_, edges, _] = body.counts().unwrap();
        if !check.is_valid() || (got - volume).abs() > 1e-8 * volume || edges != skin + 36 {
            wrong.push(format!(
                "ball {radius}, wall {wall}: {edges} edges, {got} for {volume}, {check}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// solidcraft#32347: hollowing a cylinder `(R, h) = (20s, 30s)` whose top rim is chamfered
/// `(d1, d2) = (3s, 4s)` (3-4-5 right triangle; the offset chamfer closes to the circle
/// `(r, z) = (14s, 24s)` at wall `t = 6s`) must succeed far from the origin `(100000, -200000, 50000)`
/// at every scale (`0.01`, `1`, `1000`) and for walls below, at, and above `6s`, with the
/// exact closed-form volume and a valid body.
#[test]
fn issue_32347_shell_chamfered_cylinder_far_from_origin() {
    use solidcore_ops::{chamfer_sides_facing, pick, shell, ChamferSecond, CheckLevel};
    all_fixes();

    let pi = PI;
    let exact_vol = |s: f64, t: f64| -> f64 {
        let (r, h, d1, d2) = (20.0 * s, 30.0 * s, 3.0 * s, 4.0 * s);
        let r_top_out = r - d1;
        let v_out = pi * r * r * (h - d2)
            + (pi * d2 / 3.0) * (r * r + r * r_top_out + r_top_out * r_top_out);
        let (r_in, z_in) = (r - t, h - t);
        let v_in = if t >= 6.0 * s {
            pi * r_in * r_in * z_in
        } else {
            let hyp = d1.hypot(d2);
            let r_top_in = r - d1 + (d1 - hyp) * t / d2;
            let z_side_in = h - d2 + (d2 - hyp) * t / d1;
            let d2_in = z_in - z_side_in;
            pi * r_in * r_in * z_side_in
                + (pi * d2_in / 3.0) * (r_in * r_in + r_in * r_top_in + r_top_in * r_top_in)
        };
        v_out - v_in
    };

    // Sanity-check the closed-form formula against the issue's exact values.
    assert!((exact_vol(1.0, 6.0) - 7068.0 * pi).abs() < 1e-10);
    assert!((exact_vol(1.0, 6.5) - 7489.125 * pi).abs() < 1e-10);

    let rt = |b: &Body| -> Body {
        let (rec, _) = b.to_record().unwrap();
        Body::from_record(&rec, true).unwrap().0
    };

    let far = [100_000.0, -200_000.0, 50_000.0];
    // Covers all 13 `chamfer_cap` corpus items in #32347 (both absolute `6s + eps` and scaled
    // `(6 + eps) * s` wall readings):
    // - s=1 far: 5.99 (4e319efac6), 5.9999 (d7a31eda86), 5.99998 (46101396fd),
    //   6.0 (6a7b5d3093), 6.00002 (f999232820), 6.5 (14722bb90e).
    // - s=0.01 far: 0.05 (e903f8ee85 abs), 0.0599 (79130c18a3 abs / e903f8ee85 scaled),
    //   0.05998 (0be88c7372 abs), 0.05999 (79130c18a3 scaled), 0.0599998 (0be88c7372 scaled),
    //   0.06 (1e57bb0896), 0.0600002 (f77c35f2d3 scaled), 0.06002 (f77c35f2d3 abs),
    //   0.065 (e9c3b331d0).
    // - s=1000 far: 6000.01 (9d211d5d01 abs), 6010.0 (9d211d5d01 scaled), plus boundary walls.
    let cases: &[(&str, [f64; 3], f64, &[f64])] = &[
        ("s=1 origin", [0.0; 3], 1.0, &[5.99998, 6.0, 6.00002, 6.5]),
        (
            "s=1 far",
            far,
            1.0,
            &[5.99, 5.9999, 5.99998, 6.0, 6.00002, 6.5],
        ),
        (
            "s=0.01 origin",
            [0.0; 3],
            0.01,
            &[0.0599998, 0.06, 0.0600002, 0.065],
        ),
        (
            "s=0.01 far",
            far,
            0.01,
            &[
                0.05, 0.0599, 0.05998, 0.05999, 0.0599998, 0.06, 0.0600002, 0.06002, 0.065,
            ],
        ),
        (
            "s=1000 far",
            far,
            1000.0,
            &[
                5999.98, 5999.99998, 6000.0, 6000.00002, 6000.01, 6010.0, 6500.0,
            ],
        ),
    ];

    let mut failures = Vec::new();
    for &(label, base, s, walls) in cases {
        let (r, h, d1, d2) = (20.0 * s, 30.0 * s, 3.0 * s, 4.0 * s);
        for &t in walls {
            let want = exact_vol(s, t);
            let body = make_cylinder(base, r, h).unwrap();
            let top_rim = [base[0], base[1] + r, base[2] + h];
            let rim_edges = pick::edges(&body, &[top_rim], 1e-3 * r).unwrap().unwrap();
            chamfer_sides_facing(
                &body,
                &rim_edges,
                d1,
                ChamferSecond::Distance(d2),
                [0.0, 0.0, 1.0],
            )
            .unwrap_or_else(|e| panic!("{label} t={t}: chamfer failed: {e:?}"));
            let body = rt(&body);
            let bottom = pick::faces(&body, &[base], 1e-3 * r).unwrap().unwrap();
            let order = body.own_order();
            match shell(&body, &order, &bottom, -t) {
                Ok(()) => {
                    let body = rt(&body);
                    let report = body.check(CheckLevel::All).unwrap();
                    if report.is_valid() {
                        let [got_faces, _, _] = body.counts().unwrap();
                        let d1_in = 0.5 * (6.0 * s - t);
                        let face_ok = if t >= 6.0 * s {
                            got_faces == 6
                        } else if d1_in > 2e-5 * s.max(1.0) {
                            got_faces == 7
                        } else {
                            got_faces == 6 || got_faces == 7
                        };
                        if !face_ok {
                            failures.push(format!("{label} t={t}: unexpected faces={got_faces}"));
                        }
                        let got = body.volume(1e-7).unwrap();
                        if !got.is_finite() || (got - want).abs() > 1e-6 * want {
                            failures.push(format!("{label} t={t}: vol={got:.9} vs want={want:.9}"));
                        }
                    } else {
                        failures.push(format!("{label} t={t}: invalid: {}", report.text));
                    }
                }
                Err(e) => failures.push(format!("{label} t={t}: shell failed: {e:?}")),
            }
        }
    }

    assert!(
        failures.is_empty(),
        "#32347 failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// solidcraft#32235: a block with all twelve edges rounded and hollowed closed builds far from
/// the origin `(100000, -200000, 50000)` as it does at the origin. The shell extends each
/// face's surface by its neighbours' reach and one wall more. Far out, a corner ball's
/// extension measures a few `1e-12` off the length it was solved to, a rounding of
/// coordinates near `1e5`; the ball's length test allows one rounding of its points'
/// coordinates as well as `MEET` of the goal, so it is met. The corpus's four parts:
/// 60 x 40 x 25 round 5 wall 3 and the 20 cube round 8 wall 2, each also at a hundredth.
/// The 20 cube builds at both places; the 60 block only at the origin here, as it is still
/// refused far out after its balls' length test is met (#32235 stays open for it).
///
/// The volumes by hand. A box rounded by `r` on every edge is its inner box `p x q x s`
/// (each side less `2r`) swept by a ball of radius `r`:
/// `pqs + 2r(pq + qs + sp) + pi r^2 (p + q + s) + 4/3 pi r^3`. The cavity is the same inner
/// box swept by `r - t`, so the wall is the difference of the last three terms. For
/// `(p, q, s) = (50, 30, 15)`, `r = 5`, `t = 3`: `2 (5 - 2) (1500 + 450 + 750) = 16200`,
/// `pi (25 - 4) 95 = 1995 pi` and `4/3 pi (125 - 8) = 156 pi`, so `16200 + 2151 pi`. For
/// `(4, 4, 4)`, `r = 8`, `t = 2`: `2 (8 - 6) 48 = 192`, `pi (64 - 36) 12 = 336 pi` and
/// `4/3 pi (512 - 216) = 1184/3 pi`, so `192 + 2192/3 pi`. A hundredth scales each by 1e-6.
#[test]
fn issue_32235_shell_fully_rounded_block_far_from_origin() {
    use solidcore_ops::{blend, pick, shell, Blend, CheckLevel, Corners};
    all_fixes();

    let rt = |b: &Body| -> Body {
        let (rec, _) = b.to_record().unwrap();
        Body::from_record(&rec, true).unwrap().0
    };

    let far = [100_000.0, -200_000.0, 50_000.0];
    // (size, round, wall, volume) at a scale of 1, and whether it is tried far out
    let parts = [
        ([60.0, 40.0, 25.0], 5.0, 3.0, 16200.0 + 2151.0 * PI, false),
        (
            [20.0, 20.0, 20.0],
            8.0,
            2.0,
            192.0 + 2192.0 / 3.0 * PI,
            true,
        ),
    ];
    let mut failures = Vec::new();
    for (size, round, wall, volume, far_too) in parts {
        let places = [
            (1.0, [0.0; 3], false),
            (1.0, far, true),
            (0.01, [0.0; 3], false),
            (0.01, far, true),
        ];
        for (s, corner, is_far) in places {
            if is_far && !far_too {
                continue;
            }
            let [a, b, c] = size.map(|l| l * s);
            let (r, t, want) = (round * s, wall * s, volume * s * s * s);
            let [x, y, z] = corner;
            let label = format!("{a} x {b} x {c} round {r} wall {t} at {corner:?}");
            let body = make_box(corner, [a, b, c]).unwrap();
            let (ha, hb, hc) = (0.5 * a, 0.5 * b, 0.5 * c);
            let middles = [
                [x + ha, y, z],
                [x + ha, y, z + c],
                [x + ha, y + b, z],
                [x + ha, y + b, z + c],
                [x, y + hb, z],
                [x, y + hb, z + c],
                [x + a, y + hb, z],
                [x + a, y + hb, z + c],
                [x, y, z + hc],
                [x, y + b, z + hc],
                [x + a, y, z + hc],
                [x + a, y + b, z + hc],
            ];
            let edges = pick::edges(&body, &middles, 1e-3 * r).unwrap().unwrap();
            if let Err(e) = blend(&body, Blend::Round, &edges, &[r; 12], &[], Corners::Filled) {
                failures.push(format!("{label}: round failed: {e:?}"));
                continue;
            }
            let body = rt(&body);
            let order = body.own_order();
            match shell(&body, &order, &[], -t) {
                Ok(()) => {
                    let body = rt(&body);
                    let report = body.check(CheckLevel::All).unwrap();
                    let got = body.volume(1e-9).unwrap();
                    if !report.is_valid() {
                        failures.push(format!("{label}: invalid: {}", report.text));
                    } else if !got.is_finite() || (got - want).abs() > 1e-9 * want {
                        failures.push(format!("{label}: vol={got:.12} vs want={want:.12}"));
                    }
                }
                Err(e) => failures.push(format!("{label}: shell failed: {e:?}")),
            }
        }
    }

    assert!(
        failures.is_empty(),
        "#32235 failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// The 60 x 40 x 25 block of [`issue_32235_shell_fully_rounded_block_far_from_origin`], round 5
/// wall 3, hollowed far from the origin at `(100000, -200000, 50000)`, at full size and at a
/// hundredth: the rows that test leaves out. The volumes are its hand values,
/// `16200 + 2151 pi` and a millionth of it, each met to 1e-9 of itself.
///
/// The integrals are asked to 1e-8, as the applications ask them. The small block's did not
/// converge there while its cavity's rounds were kept on their extension for trims that pass
/// their surface by up to 7e-10 of a parameter, which is the rounding of a coordinate at 2e5.
#[test]
fn issue_32235_shell_rounded_oblong_block_far_from_origin() {
    use solidcore_ops::{blend, pick, shell, Blend, CheckLevel, Corners};
    all_fixes();
    let rt = |b: &Body| -> Body {
        Body::from_record(&b.to_record().unwrap().0, true)
            .unwrap()
            .0
    };
    let [x, y, z] = [100_000.0, -200_000.0, 50_000.0];
    for s in [1.0, 0.01] {
        let [a, b, c] = [60.0 * s, 40.0 * s, 25.0 * s];
        let (r, t, want) = (5.0 * s, 3.0 * s, (16200.0 + 2151.0 * PI) * s * s * s);
        let body = make_box([x, y, z], [a, b, c]).unwrap();
        // the middle of each edge: along x, y and z, at each corner of the other two
        let mut middles = Vec::new();
        for (i, j) in [(0.0, 0.0), (0.0, 1.0), (1.0, 0.0), (1.0, 1.0)] {
            middles.push([x + 0.5 * a, y + i * b, z + j * c]);
            middles.push([x + i * a, y + 0.5 * b, z + j * c]);
            middles.push([x + i * a, y + j * b, z + 0.5 * c]);
        }
        let edges = pick::edges(&body, &middles, 1e-3 * r).unwrap().unwrap();
        blend(&body, Blend::Round, &edges, &[r; 12], &[], Corners::Filled).unwrap();
        let body = rt(&body);
        let order = body.own_order();
        let hollowed = shell(&body, &order, &[], -t);
        assert!(hollowed.is_ok(), "{a} x {b} x {c}: {hollowed:?}");
        let body = rt(&body);
        let report = body.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{a} x {b} x {c}: {}", report.text);
        let got = body.volume(1e-8).unwrap();
        assert!(
            (got - want).abs() <= 1e-9 * want,
            "{a} x {b} x {c}: vol={got:.12} vs want={want:.12}"
        );
    }
}

/// A wall just below the chamfer's collapse leaves a narrow conical band: its radial
/// width is (6000 - 5999.99) / 2 = 0.005 mm. Moving the part far from the origin must keep
/// that face (seven faces, as at the origin), a valid body, and the volume of the outer
/// cylinder and frustum less its inset cavity.
#[test]
fn issue_34135_shell_thin_chamfer_far_from_origin() {
    use solidcore_ops::{chamfer_sides_facing, pick, shell, ChamferSecond, CheckLevel};
    all_fixes();

    let pi = PI;
    let exact_vol = |s: f64, t: f64| -> f64 {
        let (r, h, d1, d2) = (20.0 * s, 30.0 * s, 3.0 * s, 4.0 * s);
        let r_top_out = r - d1;
        let v_out = pi * r * r * (h - d2)
            + (pi * d2 / 3.0) * (r * r + r * r_top_out + r_top_out * r_top_out);
        let (r_in, z_in) = (r - t, h - t);
        let v_in = if t >= 6.0 * s {
            pi * r_in * r_in * z_in
        } else {
            let hyp = d1.hypot(d2);
            let r_top_in = r - d1 + (d1 - hyp) * t / d2;
            let z_side_in = h - d2 + (d2 - hyp) * t / d1;
            let d2_in = z_in - z_side_in;
            pi * r_in * r_in * z_side_in
                + (pi * d2_in / 3.0) * (r_in * r_in + r_in * r_top_in + r_top_in * r_top_in)
        };
        v_out - v_in
    };

    // Sanity-check the closed-form formula against the issue's exact values.
    assert!((exact_vol(1.0, 6.0) - 7068.0 * pi).abs() < 1e-10);
    assert!((exact_vol(1.0, 6.5) - 7489.125 * pi).abs() < 1e-10);

    let rt = |b: &Body| -> Body {
        let (rec, _) = b.to_record().unwrap();
        Body::from_record(&rec, true).unwrap().0
    };

    let far = [100_000.0, -200_000.0, 50_000.0];
    let cases: &[(&str, [f64; 3], f64, &[f64])] = &[
        ("s=1000 origin", [0.0; 3], 1000.0, &[5999.99]),
        ("s=1000 far", far, 1000.0, &[5999.99]),
    ];

    let mut failures = Vec::new();
    for &(label, base, s, walls) in cases {
        let (r, h, d1, d2) = (20.0 * s, 30.0 * s, 3.0 * s, 4.0 * s);
        for &t in walls {
            let want = exact_vol(s, t);
            let body = make_cylinder(base, r, h).unwrap();
            let top_rim = [base[0], base[1] + r, base[2] + h];
            let rim_edges = pick::edges(&body, &[top_rim], 1e-3 * r).unwrap().unwrap();
            chamfer_sides_facing(
                &body,
                &rim_edges,
                d1,
                ChamferSecond::Distance(d2),
                [0.0, 0.0, 1.0],
            )
            .unwrap_or_else(|e| panic!("{label} t={t}: chamfer failed: {e:?}"));
            let body = rt(&body);
            let bottom = pick::faces(&body, &[base], 1e-3 * r).unwrap().unwrap();
            let order = body.own_order();
            match shell(&body, &order, &bottom, -t) {
                Ok(()) => {
                    let body = rt(&body);
                    let report = body.check(CheckLevel::All).unwrap();
                    if report.is_valid() {
                        let [got_faces, _, _] = body.counts().unwrap();
                        // The 0.005 mm conical band is #34135's case: it must stay, so the
                        // shell keeps all seven faces at the origin and far from it.
                        if got_faces != 7 {
                            failures.push(format!("{label} t={t}: unexpected faces={got_faces}"));
                        }
                        let got = body.volume(1e-7).unwrap();
                        if !got.is_finite() || (got - want).abs() > 1e-6 * want {
                            failures.push(format!("{label} t={t}: vol={got:.9} vs want={want:.9}"));
                        }
                    } else {
                        failures.push(format!("{label} t={t}: invalid: {}", report.text));
                    }
                }
                Err(e) => failures.push(format!("{label} t={t}: shell failed: {e:?}")),
            }
        }
    }

    assert!(
        failures.is_empty(),
        "thin chamfer shell failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// SolidCraft #32528: moving the flat face of a cut sphere (by +1 or -1) must succeed with
/// the exact closed-form cut-sphere volume regardless of which axis direction the flat face
/// points along (`±X`, `±Y`, `±Z`) and whether less or more than a hemisphere remains.
#[test]
fn issue_32528_offset_flat_face_of_cut_ball_every_orientation() {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::{offset_faces, pick, BooleanOp, CheckLevel};

    let rt = |b: &Body| -> Body {
        let (rec, _) = b.to_record().unwrap();
        Body::from_record(&rec, true).unwrap().0
    };

    let r = 10.0_f64;
    let exact_vol = |h: f64| -> f64 { PI * (2.0 * r * r * r / 3.0 + r * r * h - h * h * h / 3.0) };

    // Each axis `(label, axis_idx, sign)`: the flat face lies at `coord = sign * h`,
    // facing outward along `sign * e_axis`, so the cut box removes the half-space beyond it.
    let axes: &[(&str, usize, f64)] = &[
        ("+X", 0, 1.0),
        ("-X", 0, -1.0),
        ("+Y", 1, 1.0),
        ("-Y", 1, -1.0),
        ("+Z", 2, 1.0),
        ("-Z", 2, -1.0),
    ];

    let mut failures = Vec::new();
    for &(label, axis, sign) in axes {
        for &h in &[-3.0_f64, 0.0, 3.0, 5.0] {
            for &d in &[1.0_f64, -1.0] {
                let mut corner = [-20.0_f64; 3];
                corner[axis] = if sign > 0.0 { h } else { -h - 40.0 };
                let ball = make_sphere([0.0, 0.0, 0.0], r).unwrap();
                let cutter = make_box(corner, [40.0, 40.0, 40.0]).unwrap();
                let body = boolean(ball, cutter, BooleanOp::Subtract).unwrap().unwrap();
                let body = rt(&body);
                let [faces_before, _, _] = body.counts().unwrap();

                let mut pick_pt = [0.0_f64; 3];
                pick_pt[axis] = sign * h;
                let flat = pick::faces(&body, &[pick_pt], 1e-2).unwrap().unwrap();
                let order = body.own_order();
                let h_new = h + d;
                let want = exact_vol(h_new);
                match offset_faces(&body, &order, &flat, d) {
                    Ok(()) => {
                        let body = rt(&body);
                        let report = body.check(CheckLevel::All).unwrap();
                        let [faces, _, _] = body.counts().unwrap();
                        let got = body.volume(1e-7).unwrap();
                        if !report.is_valid() {
                            failures.push(format!("{label} h={h} d={d}: invalid: {}", report.text));
                        } else if faces != faces_before {
                            failures.push(format!(
                                "{label} h={h} d={d}: faces={faces} vs before={faces_before}"
                            ));
                        } else if !got.is_finite() || (got - want).abs() > 1e-6 * want {
                            failures.push(format!(
                                "{label} h={h} d={d}: vol={got:.6} vs want={want:.6}"
                            ));
                        }
                    }
                    Err(e) => failures.push(format!("{label} h={h} d={d}: failed: {e:?}")),
                }
            }
        }
    }

    // Off-origin ball cut on +Y (one of the failing orientations) with smaller radius.
    {
        let r2 = 7.5_f64;
        let h2 = 2.5_f64;
        let d2 = 1.0_f64;
        let ball = make_sphere([17.0, -23.0, 9.0], r2).unwrap();
        let cutter = make_box([0.0, -23.0 + h2, -10.0], [40.0, 40.0, 40.0]).unwrap();
        let body = boolean(ball, cutter, BooleanOp::Subtract).unwrap().unwrap();
        let body = rt(&body);
        let flat = pick::faces(&body, &[[17.0, -23.0 + h2, 9.0]], 1e-2)
            .unwrap()
            .unwrap();
        let order = body.own_order();
        let h_new = h2 + d2;
        let want = PI * (2.0 * r2 * r2 * r2 / 3.0 + r2 * r2 * h_new - h_new * h_new * h_new / 3.0);
        match offset_faces(&body, &order, &flat, d2) {
            Ok(()) => {
                let body = rt(&body);
                let report = body.check(CheckLevel::All).unwrap();
                let got = body.volume(1e-7).unwrap();
                if !report.is_valid() || !got.is_finite() || (got - want).abs() > 1e-6 * want {
                    failures.push(format!(
                        "off-origin +Y: valid={} vol={got:.6} vs want={want:.6}",
                        report.is_valid()
                    ));
                }
            }
            Err(e) => failures.push(format!("off-origin +Y failed: {e:?}")),
        }
    }

    // Refusal controls: moving the flat face completely past the sphere's bounds must refuse.
    for &(label, h, d) in &[
        ("+Y past top", 5.0_f64, 6.0_f64),
        ("+Y past bottom", -3.0_f64, -8.0_f64),
    ] {
        let ball = make_sphere([0.0, 0.0, 0.0], r).unwrap();
        let cutter = make_box([-20.0, h, -20.0], [40.0, 40.0, 40.0]).unwrap();
        let body = boolean(ball, cutter, BooleanOp::Subtract).unwrap().unwrap();
        let body = rt(&body);
        let flat = pick::faces(&body, &[[0.0, h, 0.0]], 1e-2).unwrap().unwrap();
        let order = body.own_order();
        if offset_faces(&body, &order, &flat, d).is_ok() {
            failures.push(format!("{label}: expected refusal, got Ok"));
        }
    }

    assert!(
        failures.is_empty(),
        "#32528 failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// SolidCraft #32413: moving a top face down beside a bore's round torus groove whose top
/// circle touches the top face must trim the moved top face at the groove's outer
/// intersection circle (`R + sqrt(r^2 - (r - d)^2)`), not the inner circle inside the bore.
#[test]
fn issue_32413_offset_face_beside_tangent_torus_groove() {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::{make_torus, offset_faces, pick, BooleanOp, CheckLevel};

    let rt = |b: &Body| -> Body {
        let (rec, _) = b.to_record().unwrap();
        Body::from_record(&rec, true).unwrap().0
    };

    // Exact closed-form volume of an `lx x ly x (h0 - d)` block minus a vertical bore of
    // radius `big_r` minus the outer half of a torus `(major = big_r, minor = small_r)`
    // centred at `z = zc` below `z = h0 - d`.
    let exact_vol = |lx: f64, ly: f64, h0: f64, big_r: f64, small_r: f64, zc: f64, d: f64| -> f64 {
        let h_top = h0 - d;
        let v_box = lx * ly * h_top;
        let v_bore = PI * big_r * big_r * h_top;
        let u_hi = (h_top - zc).min(small_r);
        let theta = (u_hi / small_r).asin();
        let int_sqrt = 0.5 * small_r * small_r * (theta + 0.5 * PI)
            + 0.5 * u_hi * (small_r * small_r - u_hi * u_hi).sqrt();
        let int_quad = small_r * small_r * (u_hi + small_r)
            - (u_hi * u_hi * u_hi + small_r * small_r * small_r) / 3.0;
        let v_groove = PI * (2.0 * big_r * int_sqrt + int_quad);
        v_box - v_bore - v_groove
    };

    let cases: &[(&str, f64, f64, f64)] = &[
        ("R=4.5 r=1 d=0.5", 4.5, 1.0, 0.5),
        ("R=6 r=1 d=0.5", 6.0, 1.0, 0.5),
        ("R=6 r=2 d=1.0", 6.0, 2.0, 1.0),
        ("R=6 r=2 d=0.5", 6.0, 2.0, 0.5),
        ("R=10 r=4 d=1.5", 10.0, 4.0, 1.5),
    ];

    let mut failures = Vec::new();
    for &(label, big_r, small_r, d) in cases {
        let zc = 14.0 - small_r;
        let want = exact_vol(40.0, 40.0, 14.0, big_r, small_r, zc, d);
        let plate = make_box([-20.0, -20.0, 0.0], [40.0, 40.0, 14.0]).unwrap();
        let bore = make_cylinder([0.0, 0.0, -1.0], big_r, 40.0).unwrap();
        let body = boolean(plate, bore, BooleanOp::Subtract).unwrap().unwrap();
        let body = rt(&body);
        let groove = make_torus([0.0, 0.0, zc], big_r, small_r).unwrap();
        let body = boolean(body, groove, BooleanOp::Subtract).unwrap().unwrap();
        let body = rt(&body);
        let [faces_before, _, _] = body.counts().unwrap();

        let top = pick::faces(&body, &[[18.0, 18.0, 14.0]], 1e-2)
            .unwrap()
            .unwrap();
        let order = body.own_order();
        match offset_faces(&body, &order, &top, -d) {
            Ok(()) => {
                let body = rt(&body);
                let report = body.check(CheckLevel::All).unwrap();
                let [faces_after, _, _] = body.counts().unwrap();
                if !report.is_valid() {
                    failures.push(format!("{label}: invalid: {}", report.text));
                } else if faces_after != faces_before {
                    failures.push(format!("{label}: faces {faces_after} != {faces_before}"));
                } else {
                    let got = body.volume(1e-7).unwrap();
                    if !got.is_finite() || (got - want).abs() > 1e-5 * want {
                        failures.push(format!("{label}: vol={got:.6} vs want={want:.6}"));
                    }
                }
            }
            Err(e) => failures.push(format!("{label}: offset_faces failed: {e:?}")),
        }
    }

    // Neighbouring control (groove 0.1 mm higher on off-centre 35 x 38 x 14 block):
    // must keep building the exact trimmed volume.
    {
        let plate = make_box([-17.5, -19.0, 0.0], [35.0, 38.0, 14.0]).unwrap();
        let bore = make_cylinder([-2.0, 7.0, -1.0], 4.5, 40.0).unwrap();
        let body = boolean(plate, bore, BooleanOp::Subtract).unwrap().unwrap();
        let body = rt(&body);
        let groove = make_torus([-2.0, 7.0, 13.1], 4.5, 1.0).unwrap();
        let body = boolean(body, groove, BooleanOp::Subtract).unwrap().unwrap();
        let body = rt(&body);
        let top = pick::faces(&body, &[[15.0, -15.0, 14.0]], 1e-2)
            .unwrap()
            .unwrap();
        let order = body.own_order();
        let want = exact_vol(35.0, 38.0, 14.0, 4.5, 1.0, 13.1, 0.5);
        match offset_faces(&body, &order, &top, -0.5) {
            Ok(()) => {
                let body = rt(&body);
                let report = body.check(CheckLevel::All).unwrap();
                let got = body.volume(1e-7).unwrap();
                if !report.is_valid() || !got.is_finite() || (got - want).abs() > 1e-5 * want {
                    failures.push(format!(
                        "neighbour z=13.1: valid={} vol={got:.6} vs want={want:.6}",
                        report.is_valid()
                    ));
                }
            }
            Err(e) => failures.push(format!("neighbour z=13.1 failed: {e:?}")),
        }
    }

    // Neighbouring controls that cannot intersect the torus (groove 0.1 mm below top face, or
    // moving the top face upward away from the tangent groove) must be refused cleanly rather
    // than silently producing a wrong volume.
    for (label, zc, dist) in [
        ("neighbour z=12.9 down", 12.9, -0.5),
        ("tangent groove upward", 13.0, 0.5),
    ] {
        let plate = make_box([-20.0, -20.0, 0.0], [40.0, 40.0, 14.0]).unwrap();
        let bore = make_cylinder([0.0, 0.0, -1.0], 4.5, 40.0).unwrap();
        let body = boolean(plate, bore, BooleanOp::Subtract).unwrap().unwrap();
        let body = rt(&body);
        let groove = make_torus([0.0, 0.0, zc], 4.5, 1.0).unwrap();
        let body = boolean(body, groove, BooleanOp::Subtract).unwrap().unwrap();
        let body = rt(&body);
        let top = pick::faces(&body, &[[18.0, 18.0, 14.0]], 1e-2)
            .unwrap()
            .unwrap();
        let order = body.own_order();
        if offset_faces(&body, &order, &top, dist).is_ok() {
            failures.push(format!("{label}: expected refusal, got Ok"));
        }
    }

    assert!(
        failures.is_empty(),
        "#32413 failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// SolidCraft #32442: shelling a plate with a chamfered hemispherical ball pocket when the
/// wall consumes the chamfer must build consistently across pocket positions, wall
/// thicknesses, and both open-bottom and closed shells, with exact cavity volume.
#[test]
fn issue_32442_shell_chamfered_ball_pocket_across_positions() {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::offset::shell_with;
    use solidcore_ops::{
        chamfer_sides_facing, pick, shell, BooleanOp, ChamferSecond, CheckLevel, Contract,
    };

    let rt = |b: &Body| -> Body {
        let (rec, _) = b.to_record().unwrap();
        Body::from_record(&rec, true).unwrap().0
    };

    let build_pocket = |cx: f64, cy: f64, radius: f64, d: f64| -> (Body, f64) {
        let plate = make_box([-20.0, -20.0, 0.0], [40.0, 40.0, 20.0]).unwrap();
        let ball = make_sphere([cx, cy, 20.0], radius).unwrap();
        let body = boolean(plate, ball, BooleanOp::Subtract).unwrap().unwrap();
        let body = rt(&body);
        let rim = pick::edges(&body, &[[cx, cy + radius, 20.0]], 1e-2)
            .unwrap()
            .unwrap();
        chamfer_sides_facing(&body, &rim, d, ChamferSecond::Distance(d), [0.0, 0.0, 1.0])
            .unwrap_or_else(|e| panic!("chamfer at ({cx},{cy}): {e:?}"));
        let body = rt(&body);
        let v_outer = body.volume(1e-7).unwrap();
        (body, v_outer)
    };

    let cavity_vol = |r: f64, t: f64, closed: bool| -> f64 {
        let h_in = if closed { 20.0 - 2.0 * t } else { 20.0 - t };
        let v_box = (40.0 - 2.0 * t).powi(2) * h_in;
        // Expanded ball of radius `r + t` centred at `z = 20` extends below the ceiling
        // `z = 20 - t` as a spherical cap of height `r`.
        let v_cap = (PI / 3.0) * r * r * (2.0 * r + 3.0 * t);
        v_box - v_cap
    };

    let r = 6.0;
    let d = 0.5;
    let mut failures = Vec::new();

    // Grid of positions at t = 1.0 (bottom open): reproduces position-dependent
    // `topology::brep::p6: no radial sector of the edge takes the new edge use`.
    let open_cases: &[(&str, f64, f64, f64)] = &[
        ("pos (0,0) t=1", 0.0, 0.0, 1.0),
        ("pos (-6,0) t=1", -6.0, 0.0, 1.0),
        ("pos (-6,3) t=1", -6.0, 3.0, 1.0),
        ("pos (-3,6) t=1", -3.0, 6.0, 1.0),
        ("pos (-3,3) t=1", -3.0, 3.0, 1.0),
        ("pos (0,6) t=1", 0.0, 6.0, 1.0),
        ("pos (3,3) t=1", 3.0, 3.0, 1.0),
        ("pos (6,3) t=1", 6.0, 3.0, 1.0),
        ("pos (-3,-3) t=1", -3.0, -3.0, 1.0),
        ("pos (3,-3) t=1", 3.0, -3.0, 1.0),
        ("pos (-3,-6) t=1", -3.0, -6.0, 1.0),
        ("pos (0,-6) t=1", 0.0, -6.0, 1.0),
        ("pos (6,-6) t=1", 6.0, -6.0, 1.0),
        ("pos (5,0) t=1", 5.0, 0.0, 1.0),
        ("pos (0,0) t=1.2", 0.0, 0.0, 1.2),
        ("pos (5,0) t=1.2", 5.0, 0.0, 1.2),
        ("pos (0,0) t=1.5", 0.0, 0.0, 1.5),
        ("pos (5,0) t=1.5", 5.0, 0.0, 1.5),
        ("pos (0,0) t=2.0", 0.0, 0.0, 2.0),
        ("pos (5,0) t=2.0", 5.0, 0.0, 2.0),
        ("pos (0,0) t=3.0", 0.0, 0.0, 3.0),
        ("pos (5,0) t=3.0", 5.0, 0.0, 3.0),
    ];

    for &(label, cx, cy, t) in open_cases {
        let (body, v_outer) = build_pocket(cx, cy, r, d);
        let want = v_outer - cavity_vol(r, t, false);
        let bottom = pick::faces(&body, &[[-19.0, -19.0, 0.0]], 1e-2)
            .unwrap()
            .unwrap();
        let order = body.own_order();
        match shell(&body, &order, &bottom, -t) {
            Ok(()) => {
                let body = rt(&body);
                let report = body.check(CheckLevel::All).unwrap();
                if report.is_valid() {
                    let [faces, _, _] = body.counts().unwrap();
                    if faces != 14 {
                        failures.push(format!("{label}: faces={faces} vs want=14"));
                    }
                    let got = body.volume(1e-7).unwrap();
                    if !got.is_finite() || (got - want).abs() > 1e-5 * want {
                        failures.push(format!("{label}: vol={got:.6} vs want={want:.6}"));
                    }
                } else {
                    failures.push(format!("{label}: invalid: {}", report.text));
                }
            }
            Err(e) => failures.push(format!("{label}: shell failed: {e:?}")),
        }
    }

    // Control: at t = 0.9 the chamfer still survives (15 faces, strictly smaller cavity than
    // the collapsed-chamfer formula).
    {
        let (body, _) = build_pocket(0.0, 0.0, r, d);
        let bottom = pick::faces(&body, &[[-19.0, -19.0, 0.0]], 1e-2)
            .unwrap()
            .unwrap();
        let order = body.own_order();
        shell(&body, &order, &bottom, -0.9).expect("control t=0.9 should build");
        let body = rt(&body);
        assert!(body.check(CheckLevel::All).unwrap().is_valid());
        let [faces, _, _] = body.counts().unwrap();
        assert_eq!(
            faces, 15,
            "control t=0.9 must retain the inner chamfer face"
        );
    }

    // Other pocket radii and chamfer sizes reported in #32442.
    for &(label, rad, ch, t) in &[
        ("r=4 d=0.5 t=1", 4.0, 0.5, 1.0),
        ("r=5 d=1.0 t=2.5", 5.0, 1.0, 2.5),
        ("r=8 d=1.0 t=2", 8.0, 1.0, 2.0),
    ] {
        let (body, v_outer) = build_pocket(0.0, 0.0, rad, ch);
        let want = v_outer - cavity_vol(rad, t, false);
        let bottom = pick::faces(&body, &[[-19.0, -19.0, 0.0]], 1e-2)
            .unwrap()
            .unwrap();
        let order = body.own_order();
        match shell(&body, &order, &bottom, -t) {
            Ok(()) => {
                let body = rt(&body);
                let report = body.check(CheckLevel::All).unwrap();
                if report.is_valid() {
                    let [faces, _, _] = body.counts().unwrap();
                    if faces != 14 {
                        failures.push(format!("{label}: faces={faces} vs want=14"));
                    }
                    let got = body.volume(1e-7).unwrap();
                    if !got.is_finite() || (got - want).abs() > 1e-5 * want {
                        failures.push(format!("{label}: vol={got:.6} vs want={want:.6}"));
                    }
                } else {
                    failures.push(format!("{label}: invalid: {}", report.text));
                }
            }
            Err(e) => failures.push(format!("{label}: shell failed: {e:?}")),
        }
    }

    // Closed shells (no open face) at t = 1.0 across positions.
    for &(label, cx, cy, t) in &[
        ("closed (0,0) t=1", 0.0, 0.0, 1.0),
        ("closed (5,0) t=1", 5.0, 0.0, 1.0),
    ] {
        let (body, v_outer) = build_pocket(cx, cy, r, d);
        let want = v_outer - cavity_vol(r, t, true);
        let order = body.own_order();
        match shell_with(&body, &order, &[], -t, Contract::Closed) {
            Ok(()) => {
                let body = rt(&body);
                let report = body.check(CheckLevel::All).unwrap();
                if report.is_valid() {
                    let [faces, _, _] = body.counts().unwrap();
                    if faces != 15 {
                        failures.push(format!("{label}: faces={faces} vs want=15"));
                    }
                    let got = body.volume(1e-7).unwrap();
                    if !got.is_finite() || (got - want).abs() > 1e-5 * want {
                        failures.push(format!("{label}: vol={got:.6} vs want={want:.6}"));
                    }
                } else {
                    failures.push(format!("{label}: invalid: {}", report.text));
                }
            }
            Err(e) => failures.push(format!("{label}: shell failed: {e:?}")),
        }
    }

    assert!(
        failures.is_empty(),
        "#32442 failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// #32854: thickening a cone lofted up to a tiny tip circle (`r_tip = 2e-5`) outward must
/// build both at the origin and far from the origin (at scale 1 and scale 1000) with the
/// exact Pappus volume, rather than failing `certify_regular_on` with `NotCertified`.
#[test]
fn issue_32854_thicken_lofted_cone_near_tip_far_from_origin() {
    use solidcore_ops::check::CheckLevel;
    use solidcore_ops::offset::thicken;
    use solidcore_ops::sweep::{loft_runs, loft_sheet, Curve, LoftCurve, LoftRunSection};

    all_fixes();

    let rt = |b: &Body| -> Body {
        let (rec, _) = b.to_record().unwrap();
        Body::from_record(&rec, true).unwrap().0
    };

    // Exact Pappus volume of a frustum (base radius r0, top radius r1, height h) thickened
    // outward normal to the wall by `t`: meridian cross-section is an L x t rectangle.
    let exact_vol = |r0: f64, r1: f64, h: f64, t: f64| -> f64 {
        let dr = r0 - r1;
        let slant = (h * h + dr * dr).sqrt();
        PI * t * (slant * (r0 + r1) + t * h)
    };
    assert!((exact_vol(15.00002, 2e-5, 20.0, 2.0) - (415_001.0 / 500.0) * PI).abs() < 1e-9);
    assert!(
        (exact_vol(15_000.000_02, 2e-5, 20_000.0, 2000.0) - 830_000_002_000.0 * PI).abs() < 1e-3
    );

    // Exact 4-span rational quadratic NURBS circle in homogeneous coordinates, passed through
    // `loft_runs(..., true, true)` as SolidCraft's `surface.loft` does.
    let circle_section = |center: [f64; 3], radius: f64| -> LoftRunSection {
        let [cx, cy, cz] = center;
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let pts = [
            (1.0, 0.0, 1.0),
            (1.0, 1.0, w),
            (0.0, 1.0, 1.0),
            (-1.0, 1.0, w),
            (-1.0, 0.0, 1.0),
            (-1.0, -1.0, w),
            (0.0, -1.0, 1.0),
            (1.0, -1.0, w),
            (1.0, 0.0, 1.0),
        ];
        let points = pts
            .iter()
            .map(|&(dx, dy, wi)| {
                [
                    (cx + radius * dx) * wi,
                    (cy + radius * dy) * wi,
                    cz * wi,
                    wi,
                ]
            })
            .collect();
        let knots = vec![
            0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0,
        ];
        LoftRunSection {
            pieces: vec![LoftCurve {
                degree: 2,
                knots,
                points,
            }],
            joins: vec![false],
        }
    };

    let cases = [
        ("s1 origin t=2", 15.00002, 2e-5, 20.0, 2.0, [0.0, 0.0, 0.0]),
        (
            "s1 (1e5,0,0) t=2",
            15.00002,
            2e-5,
            20.0,
            2.0,
            [100_000.0, 0.0, 0.0],
        ),
        (
            "s1 (3e5,0,0) t=2",
            15.00002,
            2e-5,
            20.0,
            2.0,
            [300_000.0, 0.0, 0.0],
        ),
        (
            "s1 (0,0,5e4) t=2",
            15.00002,
            2e-5,
            20.0,
            2.0,
            [0.0, 0.0, 50_000.0],
        ),
        (
            "s1 (0,-1e5,0) t=2",
            15.00002,
            2e-5,
            20.0,
            2.0,
            [0.0, -100_000.0, 0.0],
        ),
        (
            "s1 (1e5,-2e5,5e4) t=2",
            15.00002,
            2e-5,
            20.0,
            2.0,
            [100_000.0, -200_000.0, 50_000.0],
        ),
        (
            "s1 (0,-2e5,0) t=2",
            15.00002,
            2e-5,
            20.0,
            2.0,
            [0.0, -200_000.0, 0.0],
        ),
        (
            "s1 (1e5,-2e5,0) t=2",
            15.00002,
            2e-5,
            20.0,
            2.0,
            [100_000.0, -200_000.0, 0.0],
        ),
        (
            "s1 (0,-4e5,0) t=2",
            15.00002,
            2e-5,
            20.0,
            2.0,
            [0.0, -400_000.0, 0.0],
        ),
        (
            "s1 (1e5,-2e5,5e4) t=0.5",
            15.00002,
            2e-5,
            20.0,
            0.5,
            [100_000.0, -200_000.0, 50_000.0],
        ),
        (
            "s1 (1e5,-2e5,5e4) t=1",
            15.00002,
            2e-5,
            20.0,
            1.0,
            [100_000.0, -200_000.0, 50_000.0],
        ),
        (
            "s1 (1e5,-2e5,5e4) t=4",
            15.00002,
            2e-5,
            20.0,
            4.0,
            [100_000.0, -200_000.0, 50_000.0],
        ),
        (
            "s1000 origin t=2000",
            15_000.000_02,
            2e-5,
            20_000.0,
            2000.0,
            [0.0, 0.0, 0.0],
        ),
        (
            "s1000 (1e5,-2e5,5e4) t=2000",
            15_000.000_02,
            2e-5,
            20_000.0,
            2000.0,
            [100_000.0, -200_000.0, 50_000.0],
        ),
    ];

    let mut failures = Vec::new();
    for (label, r0, r1, h, t, origin) in cases {
        let want = exact_vol(r0, r1, h, t);
        let given = [
            circle_section(origin, r0),
            circle_section([origin[0], origin[1], origin[2] + h], r1),
        ];
        let runs = loft_runs(&given, true, true, true).unwrap();
        let sections: Vec<Vec<Curve>> = runs
            .into_iter()
            .map(|sec| {
                sec.into_iter()
                    .map(|run| {
                        let points = run
                            .curve
                            .points
                            .iter()
                            .map(|h| [h[0] / h[3], h[1] / h[3], h[2] / h[3], h[3]])
                            .collect();
                        Curve::Nurbs {
                            degree: run.curve.degree,
                            points,
                            knots: run.curve.knots,
                        }
                    })
                    .collect()
            })
            .collect();
        let (sheet, _) = loft_sheet(&sections, 1).unwrap();
        let sheet = rt(&sheet);
        match thicken(&sheet, -t, false) {
            Ok(()) => {
                let sheet = rt(&sheet);
                let report = sheet.check(CheckLevel::All).unwrap();
                if report.is_valid() {
                    let got = sheet.volume(1e-7).unwrap();
                    if !got.is_finite() || rel(got, want) > 1e-6 {
                        failures.push(format!("{label}: vol={got:.6} vs want={want:.6}"));
                    }
                } else {
                    failures.push(format!("{label}: invalid: {}", report.text));
                }
            }
            Err(e) => failures.push(format!("{label}: thicken failed: {e:?}")),
        }
    }

    assert!(
        failures.is_empty(),
        "#32854 failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// #32412: growing a spherical pocket or closed cavity with Offset Face past a non-neighbour
/// planar wall must open the wall cleanly (matching a direct boolean cut at the final radius)
/// rather than leaving the wall closed with the sphere protruding outside the solid.
#[test]
fn issue_32412_offset_face_ball_pocket_and_cavity_breakthrough() {
    use solidcore_ops::boolean::{boolean, BooleanOp};
    use solidcore_ops::check::CheckLevel;
    use solidcore_ops::offset::offset_faces;
    use solidcore_ops::pick;

    all_fixes();

    let rt = |b: &Body| -> Body {
        let (rec, _) = b.to_record().unwrap();
        Body::from_record(&rec, true).unwrap().0
    };
    let cap_vol = |r: f64, h: f64| -> f64 {
        if h <= 0.0 {
            0.0
        } else {
            PI * h * h * (3.0 * r - h) / 3.0
        }
    };

    let mut failures = Vec::new();

    // Part 1: 45 x 28 x 22 block with spherical pocket centered at (9, 10, 20).
    // Side plane y = 14 is 4 mm from the center; top plane z = 22 is 2 mm from the center.
    let pocket_cases = [
        ("pocket R3.8 d=-0.2", 3.8, -0.2),
        ("pocket R3.8 d=-0.25", 3.8, -0.25),
        ("pocket R3.8 d=-0.4", 3.8, -0.4),
        ("pocket R3.9 d=-0.2", 3.9, -0.2),
        ("pocket R3.8 d=-0.8", 3.8, -0.8),
        ("pocket R3.8 d=-1.1", 3.8, -1.1),
    ];
    for (label, r0, d) in pocket_cases {
        let r_final = r0 - d;
        let box_body = make_box([-22.5, -14.0, 0.0], [45.0, 28.0, 22.0]).unwrap();
        let sphere = make_sphere([9.0, 10.0, 20.0], r0).unwrap();
        let body = boolean(box_body, sphere, BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let body = rt(&body);
        let pocket_faces = pick::faces(&body, &[[9.0, 10.0, 20.0 - r0]], 1e-2)
            .unwrap()
            .unwrap();
        let order = body.own_order();

        // Direct boolean at the final radius gives the exact target volume (and for
        // non-overlapping caps R <= sqrt(20), verify against the closed form too).
        let want = if r_final * r_final <= 20.0 {
            45.0 * 28.0 * 22.0
                - (4.0 / 3.0 * PI * r_final.powi(3)
                    - cap_vol(r_final, r_final - 2.0)
                    - cap_vol(r_final, r_final - 4.0))
        } else {
            let b_ref = make_box([-22.5, -14.0, 0.0], [45.0, 28.0, 22.0]).unwrap();
            let s_ref = make_sphere([9.0, 10.0, 20.0], r_final).unwrap();
            boolean(b_ref, s_ref, BooleanOp::Subtract)
                .unwrap()
                .unwrap()
                .volume(1e-7)
                .unwrap()
        };

        match offset_faces(&body, &order, &pocket_faces, d) {
            Ok(()) => {
                let body = rt(&body);
                let report = body.check(CheckLevel::All).unwrap();
                if report.is_valid() {
                    let got = body.volume(1e-7).unwrap();
                    if !got.is_finite() || (got - want).abs() > 1e-4 {
                        failures.push(format!("{label}: vol={got:.6} vs want={want:.6}"));
                    }
                    // Follow-up slot cut along the side wall (y in [13.9, 14.1]) must succeed
                    // on the broken-through pocket R3.8 d=-0.4 and remove the exact trimmed slice.
                    if label == "pocket R3.8 d=-0.4" {
                        let b_slot_ref = make_box([-22.5, -14.0, 0.0], [45.0, 27.9, 22.0]).unwrap();
                        let s_slot_ref = make_sphere([9.0, 10.0, 20.0], r_final).unwrap();
                        let want_cut = boolean(b_slot_ref, s_slot_ref, BooleanOp::Subtract)
                            .unwrap()
                            .unwrap()
                            .volume(1e-7)
                            .unwrap();
                        let slot = make_box([-25.0, 13.9, -1.0], [50.0, 0.2, 24.0]).unwrap();
                        match boolean(body, slot, BooleanOp::Subtract) {
                            Ok(Some(cut)) => {
                                let cut = rt(&cut);
                                let cut_report = cut.check(CheckLevel::All).unwrap();
                                if cut_report.is_valid() {
                                    let cut_vol = cut.volume(1e-7).unwrap();
                                    if !cut_vol.is_finite()
                                        || (cut_vol - want_cut).abs() > 1e-4
                                        || cut_vol >= got - 50.0
                                    {
                                        failures.push(format!(
                                            "{label} slot cut vol={cut_vol:.6} vs want={want_cut:.6} (before={got:.6})"
                                        ));
                                    }
                                } else {
                                    failures.push(format!(
                                        "{label} slot cut invalid: {}",
                                        cut_report.text
                                    ));
                                }
                            }
                            Ok(None) => failures.push(format!("{label} slot cut returned None")),
                            Err(e) => failures.push(format!("{label} slot cut failed: {e:?}")),
                        }
                    }
                } else {
                    failures.push(format!("{label}: invalid: {}", report.text));
                }
            }
            Err(e) => failures.push(format!("{label}: offset_faces failed: {e:?}")),
        }
    }

    // Part 2: 30 x 30 x 10 block with closed spherical cavity R = 4.8 centered at (0, 0, 5).
    // Top (z = 10) and bottom (z = 0) are 5 mm from the center.
    let cavity_cases = [
        ("cavity R4.8 d=-0.1", -0.1),
        ("cavity R4.8 d=-0.3", -0.3),
        ("cavity R4.8 d=-1.0", -1.0),
    ];
    for (label, d) in cavity_cases {
        let r0: f64 = 4.8;
        let r_final: f64 = r0 - d;
        let want = 30.0 * 30.0 * 10.0
            - (4.0 / 3.0 * PI * r_final.powi(3) - 2.0 * cap_vol(r_final, r_final - 5.0));
        let box_body = make_box([-15.0, -15.0, 0.0], [30.0, 30.0, 10.0]).unwrap();
        let sphere = make_sphere([0.0, 0.0, 5.0], r0).unwrap();
        let body = boolean(box_body, sphere, BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let body = rt(&body);
        let cavity_faces = pick::faces(&body, &[[0.0, 0.0, 5.0 - r0]], 1e-2)
            .unwrap()
            .unwrap();
        let order = body.own_order();

        match offset_faces(&body, &order, &cavity_faces, d) {
            Ok(()) => {
                let body = rt(&body);
                let report = body.check(CheckLevel::All).unwrap();
                if report.is_valid() {
                    let got = body.volume(1e-7).unwrap();
                    if !got.is_finite() || (got - want).abs() > 1e-4 {
                        failures.push(format!("{label}: vol={got:.6} vs want={want:.6}"));
                    }
                } else {
                    failures.push(format!("{label}: invalid: {}", report.text));
                }
            }
            Err(e) => failures.push(format!("{label}: offset_faces failed: {e:?}")),
        }
    }

    // Part 3: Additional poses and geometry:
    // - Pocket breaking out through -Y, +X, and -X sides of the block;
    // - Asymmetric closed cavity breaking out through only the top face (z = 10);
    // - Simultaneous untouched closed cavity + breakthrough pocket on the same solid;
    // - Ball pocket breaking out through a curved cylindrical wall.
    for (label, center, r0, d) in [
        ("pocket -Y side", [9.0, -10.0, 20.0], 3.8_f64, -0.4_f64),
        ("pocket +X side", [18.5, 0.0, 20.0], 3.8_f64, -0.4_f64),
        ("pocket -X side", [-18.5, 0.0, 20.0], 3.8_f64, -0.4_f64),
    ] {
        let r_final = r0 - d;
        let want = 45.0 * 28.0 * 22.0
            - (4.0 / 3.0 * PI * r_final.powi(3)
                - cap_vol(r_final, r_final - 2.0)
                - cap_vol(r_final, r_final - 4.0));
        let box_body = make_box([-22.5, -14.0, 0.0], [45.0, 28.0, 22.0]).unwrap();
        let sphere = make_sphere(center, r0).unwrap();
        let body = boolean(box_body, sphere, BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let body = rt(&body);
        let pocket_faces = pick::faces(&body, &[[center[0], center[1], center[2] - r0]], 1e-2)
            .unwrap()
            .unwrap();
        let order = body.own_order();
        match offset_faces(&body, &order, &pocket_faces, d) {
            Ok(()) => {
                let body = rt(&body);
                let report = body.check(CheckLevel::All).unwrap();
                if report.is_valid() {
                    let got = body.volume(1e-7).unwrap();
                    if !got.is_finite() || (got - want).abs() > 1e-4 {
                        failures.push(format!("{label}: vol={got:.6} vs want={want:.6}"));
                    }
                } else {
                    failures.push(format!("{label}: invalid: {}", report.text));
                }
            }
            Err(e) => failures.push(format!("{label}: offset_faces failed: {e:?}")),
        }
    }

    // Single-side asymmetric cavity breakthrough (top z = 10 only; center at z = 6, R 3.8 -> 4.3).
    {
        let label = "cavity single-side top";
        let (r0, d) = (3.8_f64, -0.5_f64);
        let r_final = r0 - d;
        let want = 30.0 * 30.0 * 10.0
            - (4.0 / 3.0 * PI * r_final.powi(3) - cap_vol(r_final, r_final - 4.0));
        let box_body = make_box([-15.0, -15.0, 0.0], [30.0, 30.0, 10.0]).unwrap();
        let sphere = make_sphere([0.0, 0.0, 6.0], r0).unwrap();
        let body = boolean(box_body, sphere, BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let body = rt(&body);
        let cavity_faces = pick::faces(&body, &[[0.0, 0.0, 6.0 - r0]], 1e-2)
            .unwrap()
            .unwrap();
        let order = body.own_order();
        match offset_faces(&body, &order, &cavity_faces, d) {
            Ok(()) => {
                let body = rt(&body);
                let report = body.check(CheckLevel::All).unwrap();
                if report.is_valid() {
                    let got = body.volume(1e-7).unwrap();
                    if !got.is_finite() || (got - want).abs() > 1e-4 {
                        failures.push(format!("{label}: vol={got:.6} vs want={want:.6}"));
                    }
                } else {
                    failures.push(format!("{label}: invalid: {}", report.text));
                }
            }
            Err(e) => failures.push(format!("{label}: offset_faces failed: {e:?}")),
        }
    }

    // Simultaneous untouched internal closed cavity + breakthrough pocket on the same block.
    {
        let label = "untouched cavity + breakthrough pocket";
        let (r0, d, r_cav) = (3.8_f64, -0.4_f64, 3.0_f64);
        let r_final = r0 - d;
        let want = 45.0 * 28.0 * 22.0
            - (4.0 / 3.0 * PI * r_final.powi(3)
                - cap_vol(r_final, r_final - 2.0)
                - cap_vol(r_final, r_final - 4.0))
            - 4.0 / 3.0 * PI * r_cav.powi(3);
        let box_body = make_box([-22.5, -14.0, 0.0], [45.0, 28.0, 22.0]).unwrap();
        let pocket = make_sphere([9.0, 10.0, 20.0], r0).unwrap();
        let body = boolean(box_body, pocket, BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let cav = make_sphere([-10.0, -4.0, 10.0], r_cav).unwrap();
        let body = boolean(body, cav, BooleanOp::Subtract).unwrap().unwrap();
        let body = rt(&body);
        let pocket_faces = pick::faces(&body, &[[9.0, 10.0, 20.0 - r0]], 1e-2)
            .unwrap()
            .unwrap();
        let order = body.own_order();
        match offset_faces(&body, &order, &pocket_faces, d) {
            Ok(()) => {
                let body = rt(&body);
                let report = body.check(CheckLevel::All).unwrap();
                if report.is_valid() {
                    let got = body.volume(1e-7).unwrap();
                    if !got.is_finite() || (got - want).abs() > 1e-4 {
                        failures.push(format!("{label}: vol={got:.6} vs want={want:.6}"));
                    }
                } else {
                    failures.push(format!("{label}: invalid: {}", report.text));
                }
            }
            Err(e) => failures.push(format!("{label}: offset_faces failed: {e:?}")),
        }
    }

    // Ball pocket breaking out through a curved cylindrical wall (R_cyl = 15, H = 20).
    {
        let label = "pocket through curved cylinder wall";
        let (r0, d) = (3.8_f64, -0.4_f64);
        let r_final = r0 - d;
        let cyl = make_cylinder([0.0, 0.0, 0.0], 15.0, 20.0).unwrap();
        let sphere = make_sphere([11.0, 0.0, 18.0], r0).unwrap();
        let body = boolean(cyl, sphere, BooleanOp::Subtract).unwrap().unwrap();
        let body = rt(&body);
        let cyl_ref = make_cylinder([0.0, 0.0, 0.0], 15.0, 20.0).unwrap();
        let sphere_ref = make_sphere([11.0, 0.0, 18.0], r_final).unwrap();
        let want = boolean(cyl_ref, sphere_ref, BooleanOp::Subtract)
            .unwrap()
            .unwrap()
            .volume(1e-7)
            .unwrap();
        let pocket_faces = pick::faces(&body, &[[11.0, 0.0, 18.0 - r0]], 1e-2)
            .unwrap()
            .unwrap();
        let order = body.own_order();
        match offset_faces(&body, &order, &pocket_faces, d) {
            Ok(()) => {
                let body = rt(&body);
                let report = body.check(CheckLevel::All).unwrap();
                if report.is_valid() {
                    let got = body.volume(1e-7).unwrap();
                    if !got.is_finite() || (got - want).abs() > 1e-4 {
                        failures.push(format!("{label}: vol={got:.6} vs want={want:.6}"));
                    }
                } else {
                    failures.push(format!("{label}: invalid: {}", report.text));
                }
            }
            Err(e) => failures.push(format!("{label}: offset_faces failed: {e:?}")),
        }
    }

    assert!(
        failures.is_empty(),
        "#32412 failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// #33018: a 60000 x 40000 x 25000 block with a radius-5000 through-hole drafted inward by
/// atan(0.2) about its bottom face so the drafted end face cuts shallowly (<= 0.02 mm) into
/// the hole at the top must build identically regardless of translation along Y (and at the
/// origin, X-shift, and Z-shift).
#[test]
fn issue_33018_draft_cutting_shallowly_into_hole_shifted_along_y() {
    use solidcore_ops::prism::extrude_planar_regions;
    use solidcore_ops::sweep::{extrude as sweep_extrude, Curve as SweepCurve, DraftCorner};
    use solidcore_ops::{draft, pick, BooleanOp, CheckLevel};
    use solidcore_record::{Loop2, Plane, Region2, Vec2};

    let angle = 11.309932474020215_f64.to_radians();
    // Analytic volume ignoring the tiny (< 400 mm^3 for cut <= 1.0 mm) wedge where the drafted
    // face overlaps the hole: 60000*40000*25000 - 0.5*5000*25000*40000 - pi*5000^2*25000.
    let base_vol = 60_000.0 * 40_000.0 * 25_000.0
        - 0.5 * 5_000.0 * 25_000.0 * 40_000.0
        - PI * 5_000.0 * 5_000.0 * 25_000.0;

    let cases: &[(&str, [f64; 3], f64, bool)] = &[
        ("(0,0,0) cut 0.01", [0.0, 0.0, 0.0], 0.01, false),
        (
            "issue (100k,-200k,50k) cut 0.01",
            [100_000.0, -200_000.0, 50_000.0],
            0.01,
            false,
        ),
        (
            "(100k,-200k,50k) cut 0.001",
            [100_000.0, -200_000.0, 50_000.0],
            0.001,
            false,
        ),
        (
            "(100k,-200k,50k) cut 0.005",
            [100_000.0, -200_000.0, 50_000.0],
            0.005,
            false,
        ),
        (
            "(100k,-200k,50k) cut 0.02",
            [100_000.0, -200_000.0, 50_000.0],
            0.02,
            false,
        ),
        (
            "(100k,-200k,50k) cut 0.1",
            [100_000.0, -200_000.0, 50_000.0],
            0.1,
            false,
        ),
        (
            "(100k,-200k,50k) cut 1.0",
            [100_000.0, -200_000.0, 50_000.0],
            1.0,
            false,
        ),
        (
            "(100k,-200k,50k) cut -0.01",
            [100_000.0, -200_000.0, 50_000.0],
            -0.01,
            false,
        ),
        ("(0,-200k,0) cut 0.01", [0.0, -200_000.0, 0.0], 0.01, false),
        ("(100k,0,0) cut 0.01", [100_000.0, 0.0, 0.0], 0.01, false),
        ("(0,0,50k) cut 0.01", [0.0, 0.0, 50_000.0], 0.01, false),
        (
            "(100k,-200k,50k) planar-prism hole cut 0.1",
            [100_000.0, -200_000.0, 50_000.0],
            0.1,
            true,
        ),
    ];

    let mut failures = Vec::new();
    let mut origin_cut_001_vol: Option<f64> = None;
    for &(label, corner, cut, planar_hole) in cases {
        let [ox, oy, oz] = corner;
        let rect = Loop2::polygon(&[
            Vec2::new(ox, oy),
            Vec2::new(ox + 60_000.0, oy),
            Vec2::new(ox + 60_000.0, oy + 40_000.0),
            Vec2::new(ox, oy + 40_000.0),
        ]);
        let block = extrude_planar_regions(
            &Plane::XY,
            &[Region2 {
                outer: rect,
                holes: vec![],
            }],
            oz,
            oz + 25_000.0,
        )
        .unwrap();
        let hole = if planar_hole {
            let hole_plane = Plane {
                origin: solidcore_record::Vec3::new(ox + 50_000.0 + cut, oy + 20_000.0, oz),
                x: solidcore_record::Vec3::X,
                y: solidcore_record::Vec3::Y,
            };
            extrude_planar_regions(
                &hole_plane,
                &[Region2 {
                    outer: Loop2::circle_from(Vec2::new(0.0, 0.0), 5_000.0, 0.6131),
                    holes: vec![],
                }],
                0.0,
                25_000.0,
            )
            .unwrap()
        } else {
            let circle = SweepCurve::Arc {
                center: [ox + 50_000.0 + cut, oy + 20_000.0, oz],
                axis: [0.0, 0.0, 1.0],
                reference: [1.0, 0.0, 0.0],
                radius: 5_000.0,
                start: 0.6131,
                end: 0.6131 + std::f64::consts::TAU,
            };
            sweep_extrude(
                &[circle],
                [0.0, 0.0, 1.0],
                25_000.0,
                0.0,
                DraftCorner::default(),
                true,
            )
            .unwrap()
        };
        let body = solidcore_ops::boolean::boolean(block, hole, BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let face_pt = [ox + 60_000.0, oy + 20_000.0, oz + 12_500.0];
        let face = pick::faces(&body, &[face_pt], 1.0).unwrap().unwrap()[0];
        let order = body.own_order();
        match draft(
            &body,
            &order,
            &[face],
            corner,
            [0.0, 0.0, 1.0],
            [0.0, 0.0, 1.0],
            angle,
        ) {
            Ok(()) => {
                let report = body.check(CheckLevel::All).unwrap();
                if report.is_valid() {
                    let vol = body.volume(1e-7).unwrap();
                    if !vol.is_finite() || (vol - base_vol).abs() > 1e-8 * base_vol {
                        failures.push(format!("{label}: vol={vol:.4} vs base={base_vol:.4}"));
                    }
                    if !planar_hole && (cut - 0.01).abs() < 1e-12 {
                        if let Some(ref_vol) = origin_cut_001_vol {
                            if (vol - ref_vol).abs() > 1e-9 * base_vol {
                                failures.push(format!(
                                    "{label}: vol={vol:.4} drifted from origin vol={ref_vol:.4}"
                                ));
                            }
                        } else {
                            origin_cut_001_vol = Some(vol);
                        }
                    }
                } else {
                    failures.push(format!("{label}: invalid: {}", report.text));
                }
            }
            Err(e) => failures.push(format!("{label}: draft refused: {e:?}")),
        }
    }

    assert!(
        failures.is_empty(),
        "#33018 failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// `n` equal rational quadratic arcs of the unit circle from angle `a0` to `a1`: the
/// `2n + 1` homogeneous-free points `(cos, sin)` with their weights (1 at the arcs' ends,
/// `cos(h/2)` at each middle, which sits at `1 / cos(h/2)`), and the knots, doubled between
/// arcs. Every point of the curve lies on the circle exactly (to rounding).
fn circle_arcs(n: usize, a0: f64, a1: f64) -> (Vec<([f64; 2], f64)>, Vec<f64>) {
    let h = (a1 - a0) / n as f64;
    let w = (0.5 * h).cos();
    let mut points = Vec::with_capacity(2 * n + 1);
    let mut knots = vec![0.0; 3];
    for i in 0..n {
        let a = a0 + h * i as f64;
        points.push(([a.cos(), a.sin()], 1.0));
        let m = a + 0.5 * h;
        points.push(([m.cos() / w, m.sin() / w], w));
        if i > 0 {
            knots.extend([i as f64 / n as f64; 2]);
        }
    }
    points.push(([a1.cos(), a1.sin()], 1.0));
    knots.extend([1.0; 3]);
    (points, knots)
}

/// One open face on the rational net `homogeneous` (`[x w, y w, z w, w]`, rows along u) over
/// the knots `u_knots`, `v_knots`, both clamped on [0, 1]: its four sides are the net's
/// boundary rows, each its own edge, with straight pcurves round the unit box; the face takes
/// the net's natural normal `S_u × S_v`. A net whose weights are all 1 is kept as a polynomial
/// spline.
fn net_sheet(homogeneous: Vec<Vec<[f64; 4]>>, u_knots: Vec<f64>, v_knots: Vec<f64>) -> Record {
    let rational = homogeneous.iter().flatten().any(|h| h[3] != 1.0);
    let point = |h: [f64; 4]| [h[0] / h[3], h[1] / h[3], h[2] / h[3]];
    let (iu, iv) = (homogeneous.len() - 1, homogeneous[0].len() - 1);
    let corners = [
        point(homogeneous[0][0]),
        point(homogeneous[iu][0]),
        point(homogeneous[iu][iv]),
        point(homogeneous[0][iv]),
    ];
    let curve = |h: Vec<[f64; 4]>, knots: &[f64]| {
        if rational {
            Curve::RationalSpline {
                knots: knots.to_vec(),
                homogeneous: h,
            }
        } else {
            Curve::Spline {
                knots: knots.to_vec(),
                points: h.into_iter().map(point).collect(),
            }
        }
    };
    let row = |i: usize| -> Vec<[f64; 4]> { homogeneous[i].clone() };
    let column = |j: usize| -> Vec<[f64; 4]> { homogeneous.iter().map(|r| r[j]).collect() };
    let line = |a: [f64; 2], b: [f64; 2]| Curve2::Spline {
        knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![a, b],
    };
    // (0, 0) → (1, 0) along u, (1, 0) → (1, 1) along v, then back along each; every edge's
    // curve and pcurve run as the net's rows do (a use's pcurve runs in its curve's direction)
    let sides = [
        (
            curve(column(0), &u_knots),
            [0, 1],
            true,
            line([0.0, 0.0], [1.0, 0.0]),
        ),
        (
            curve(row(iu), &v_knots),
            [1, 2],
            true,
            line([1.0, 0.0], [1.0, 1.0]),
        ),
        (
            curve(column(iv), &u_knots),
            [3, 2],
            false,
            line([0.0, 1.0], [1.0, 1.0]),
        ),
        (
            curve(row(0), &v_knots),
            [0, 3],
            false,
            line([0.0, 0.0], [0.0, 1.0]),
        ),
    ];
    let edges = sides
        .iter()
        .enumerate()
        .map(|(position, (curve, vertices, forward, _))| Edge {
            nurbs: None,
            curve: curve.clone(),
            interval: [0.0, 1.0],
            vertices: *vertices,
            tolerance: 1e-7,
            uses: vec![EdgeUseRef {
                face: 0,
                r#loop: 0,
                position: position as u32,
                upper: !forward,
            }],
        })
        .collect();
    let uses = sides
        .iter()
        .enumerate()
        .map(|(edge, (_, _, forward, pcurve))| OrientedEdge {
            edge: edge as u32,
            forward: *forward,
            pcurve: pcurve.clone().into(),
        })
        .collect();
    let surface = if rational {
        Surface::RationalSpline {
            u_knots,
            v_knots,
            homogeneous,
        }
    } else {
        Surface::Spline {
            u_knots,
            v_knots,
            points: homogeneous
                .into_iter()
                .map(|r| r.into_iter().map(point).collect())
                .collect(),
        }
    };
    Record {
        version: solidcore_record::brep::VERSION,
        tolerance: 1e-7,
        vertices: corners
            .iter()
            .map(|&point| Vertex {
                point,
                tolerance: 1e-7,
            })
            .collect(),
        edges,
        faces: vec![Face {
            nurbs: None,
            surface,
            domain: [[0.0, 1.0], [0.0, 1.0]],
            loops: vec![Loop::Edges { edges: uses }],
        }],
        shells: vec![Shell::Faces {
            faces: vec![OrientedFace {
                face: 0,
                forward: true,
            }],
            wires: Vec::new(),
        }],
        regions: vec![Region {
            shells: vec![0],
            void: false,
        }],
    }
}

/// One open face on a patch of the sphere of `radius` about the origin, longitudes 0 to
/// `lon` along u and latitudes `-lat` to `lat` along v, as a rational biquadratic net of
/// `(2 nu + 1) × (2 nv + 1)` points (a meridian of `nv` arcs turned by `nu` arcs): exactly the
/// sphere, its natural normal `S_u × S_v` pointing out.
fn sphere_patch_sheet(radius: f64, lon: f64, lat: f64, nu: usize, nv: usize) -> Record {
    let (turn, u_knots) = circle_arcs(nu, 0.0, lon);
    let (meridian, v_knots) = circle_arcs(nv, -lat, lat);
    // the meridian's (cos, sin) is (distance from the axis, height) over the radius
    let homogeneous: Vec<Vec<[f64; 4]>> = turn
        .iter()
        .map(|&([c, s], a)| {
            meridian
                .iter()
                .map(|&([r, z], b)| {
                    let w = a * b;
                    [radius * r * c * w, radius * r * s * w, radius * z * w, w]
                })
                .collect()
        })
        .collect();
    net_sheet(homogeneous, u_knots, v_knots)
}

/// A doubly curved skin like an aircraft fuselage's, 12 m long and about 3.6 m across, as a
/// bicubic net of `nu × nv` points on uniform clamped knots (the points at their Greville
/// abscissae on the shape `x = 12000 u`, `y = a(u) sin θ`, `z = b(u) cos θ + c(u)`, `θ` from
/// -1.3 to 1.3 rad, its half axes `a`, `b` swelling mid-length and its middle `c` rising and
/// falling): its natural normal points out.
fn fuselage_sheet(nu: usize, nv: usize) -> Record {
    let clamped = |n: usize| {
        let spans = n - 3;
        let mut k = vec![0.0; 4];
        k.extend((1..spans).map(|i| i as f64 / spans as f64));
        k.extend([1.0; 4]);
        k
    };
    let greville = |k: &[f64]| -> Vec<f64> {
        (0..k.len() - 4)
            .map(|i| (k[i + 1] + k[i + 2] + k[i + 3]) / 3.0)
            .collect()
    };
    let (u_knots, v_knots) = (clamped(nu), clamped(nv));
    let at = |u: f64, v: f64| {
        let th = -1.3 + 2.6 * v;
        let a = 1800.0 + 400.0 * (PI * u).sin();
        let b = 1600.0 + 300.0 * (PI * u).sin();
        let c = 200.0 * (2.0 * PI * u).sin();
        [12000.0 * u, a * th.sin(), b * th.cos() + c, 1.0]
    };
    let gv = greville(&v_knots);
    let homogeneous = greville(&u_knots)
        .iter()
        .map(|&u| gv.iter().map(|&v| at(u, v)).collect())
        .collect();
    net_sheet(homogeneous, u_knots, v_knots)
}

/// The distances from the origin of a face's surface sampled on an `n` by `n` grid of its
/// parameter box: (least, largest, mean).
fn radii_of_face(face: &Face, n: usize) -> (f64, f64, f64) {
    let [[u0, u1], [v0, v1]] = face.domain;
    let uvs: Vec<[f64; 2]> = (0..=n)
        .flat_map(|i| {
            (0..=n).map(move |j| {
                let (s, t) = (i as f64 / n as f64, j as f64 / n as f64);
                [u0 + (u1 - u0) * s, v0 + (v1 - v0) * t]
            })
        })
        .collect();
    let points = solidcore_ops::pcurve::surface_points(face.parameters(), &uvs).unwrap();
    let radii: Vec<f64> = points
        .iter()
        .map(|p| (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt())
        .collect();
    let least = radii.iter().copied().fold(f64::INFINITY, f64::min);
    let largest = radii.iter().copied().fold(0.0, f64::max);
    (
        least,
        largest,
        radii.iter().sum::<f64>() / radii.len() as f64,
    )
}

/// A doubly curved skin thickened 1.2 mm inward, against a closed form: a patch of the sphere
/// of radius 1500 (120° of longitude, ±60° of latitude) held as a rational biquadratic net of
/// 41 × 25 points (20 and 12 arcs), exactly the sphere. Its inner skin is the sphere of
/// radius 1498.8, so every point of that face's net, sampled on a 200 × 200 grid, lies 1.2 mm
/// inside the sheet: its distance from the centre is 1498.8 ± 1e-3.
#[test]
fn a_sphere_patch_thickens_inward_by_its_exact_offset() {
    use solidcore_ops::check::CheckLevel;
    use solidcore_ops::offset::thicken;
    all_fixes();
    let (radius, t) = (1500.0, 1.2);
    let rec = sphere_patch_sheet(radius, 2.0 * PI / 3.0, PI / 3.0, 20, 12);
    let sheet = Body::from_record(&rec, true).unwrap().0;
    let report = sheet.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "the sheet: {}", report.text);
    let (least, largest, _) = radii_of_face(&sheet.to_record().unwrap().0.faces[0], 50);
    assert!(
        (least - radius).abs() < 1e-9 && (largest - radius).abs() < 1e-9,
        "the sheet is the sphere: {least} to {largest}"
    );
    thicken(&sheet, -t, false).unwrap();
    let report = sheet.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let (made, _) = sheet.to_record().unwrap();
    // the skin inside: the face whose middle is nearest the centre
    let inner = made
        .faces
        .iter()
        .min_by(|a, b| radii_of_face(a, 2).2.total_cmp(&radii_of_face(b, 2).2))
        .unwrap();
    let (least, largest, mean) = radii_of_face(inner, 200);
    let want = radius - t;
    eprintln!(
        "sphere: thickness least {:.9}, largest {:.9}, mean {:.9} mm",
        radius - largest,
        radius - least,
        radius - mean
    );
    assert!(
        (least - want).abs() <= 1e-3 && (largest - want).abs() <= 1e-3,
        "the inner skin lies {least} to {largest} from the centre, not {want} ± 1e-3"
    );
}

/// The distances from the face `base` of `record_base` of the points of the face `skin`'s
/// surface on an `n` by `n` grid of its parameter box, each its exact distance from the
/// base's surface (the kernel's nearest point, from the same (u, v)): (least, largest, mean).
fn distances_from_base(base: &Record, skin: &Face, n: usize) -> (f64, f64, f64) {
    let surface = solidcore_ops::face_surface::FaceSurface::of(base, 0).unwrap();
    let [[u0, u1], [v0, v1]] = skin.domain;
    let uvs: Vec<[f64; 2]> = (0..=n)
        .flat_map(|i| {
            (0..=n).map(move |j| {
                let (s, t) = (i as f64 / n as f64, j as f64 / n as f64);
                [u0 + (u1 - u0) * s, v0 + (v1 - v0) * t]
            })
        })
        .collect();
    let points = solidcore_ops::pcurve::surface_points(skin.parameters(), &uvs).unwrap();
    let gaps: Vec<f64> = points
        .iter()
        .zip(&uvs)
        .map(|(p, uv)| surface.closest_point(*p, *uv).unwrap().distance)
        .collect();
    let least = gaps.iter().copied().fold(f64::INFINITY, f64::min);
    let largest = gaps.iter().copied().fold(0.0, f64::max);
    (least, largest, gaps.iter().sum::<f64>() / gaps.len() as f64)
}

/// A fuselage skin thickened 1.2 mm inward (an aircraft structures case: a constant skin of
/// 1.2 ± 0.05 mm inside an imported loft): the bicubic loft of [`fuselage_sheet`] at `nu × nv`
/// points, thickened by -1.2 along its outward normal. Every
/// point of the inner skin, sampled on a 100 × 100 grid of its net, lies 1.2 ± 1e-3 mm from
/// the loft (its exact nearest point on it), and the body is a valid solid.
fn fuselage_thickens_inward_by_its_exact_offset(nu: usize, nv: usize) {
    use solidcore_ops::check::CheckLevel;
    use solidcore_ops::offset::thicken;
    all_fixes();
    let t = 1.2;
    let rec = fuselage_sheet(nu, nv);
    let sheet = Body::from_record(&rec, true).unwrap().0;
    let report = sheet.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "the sheet: {}", report.text);
    let started = std::time::Instant::now();
    thicken(&sheet, -t, false).unwrap();
    let took = started.elapsed();
    let report = sheet.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let (made, _) = sheet.to_record().unwrap();
    // the inner skin: the face farthest from the loft at its corners and middle
    let inner = made
        .faces
        .iter()
        .max_by(|a, b| {
            distances_from_base(&rec, a, 2)
                .0
                .total_cmp(&distances_from_base(&rec, b, 2).0)
        })
        .unwrap();
    let (least, largest, mean) = distances_from_base(&rec, inner, 100);
    eprintln!("{nu} x {nv}: thickness least {least:.9}, largest {largest:.9}, mean {mean:.9} mm, thickened in {took:?}");
    assert!(
        (least - t).abs() <= 1e-3 && (largest - t).abs() <= 1e-3,
        "the inner skin lies {least} to {largest} from the loft, not {t} ± 1e-3"
    );
}

/// [`fuselage_thickens_inward_by_its_exact_offset`] on a loft of 300 × 240 points, whose
/// offset's net (596 × 476 points, a joint at each of the loft's knots doubled) is past the
/// evaluator's old cap of 2^18 points: on main the inner skin's net could not be evaluated
/// (refused as too large), so the app's Thicken failed making its pcurves ("pcurve: too large:
/// a spline surface of 796 × 476 points" for a 400 × 240 loft, 869 × 515 for an imported
/// aircraft loft).
#[test]
fn a_fuselage_loft_whose_offset_net_is_past_the_old_cap_thickens_inward_by_its_exact_offset() {
    fuselage_thickens_inward_by_its_exact_offset(300, 240);
}

/// solidcraft#36969: a quarter turn of a cone reaching its tip on the sheet's rim thickens,
/// one face ruled from the arc the tip opens into closing the wall there. The slant from the
/// origin to (5, 5√3) about y has length L = 10 and half angle h = 30°. By Pappus the volume
/// is L × t × r × π/2, with r the distance from the axis of the middle of the L × t section,
/// (L/2) sin h + (t/2) cos h = 2.5 + √3/4 for t = 1: 5π (2.5 + √3/4) = 46.0716. The faces
/// are the two skins, the walls on the two straight rim edges and on the rim arc, and the
/// face at the tip: 6.
#[test]
fn a_quarter_cone_with_its_tip_on_the_rim_thickens() {
    use solidcore_ops::check::CheckLevel;
    use solidcore_ops::offset::thicken;
    use solidcore_ops::sweep::{revolve, Curve};
    all_fixes();
    let slant = Curve::Line {
        start: [0.0; 3],
        end: [5.0, 5.0 * 3.0_f64.sqrt(), 0.0],
    };
    let sheet = revolve(&[slant], [0.0; 3], [0.0, 1.0, 0.0], PI / 2.0, false).unwrap();
    // thicken away from the axis, where the apex moves off the face: that side's normal
    // has -sin h along y
    let at = 2.5 * std::f64::consts::FRAC_1_SQRT_2;
    let normal = sheet
        .face_normal_at_point(&sheet.own_order(), 0, [at, 2.5 * 3.0_f64.sqrt(), -at])
        .unwrap()
        .unwrap()
        .value;
    let t = if normal[1] < 0.0 { 1.0 } else { -1.0 };
    thicken(&sheet, t, false).unwrap();
    let report = sheet.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert_eq!(sheet.to_record().unwrap().0.faces.len(), 6);
    let want = 5.0 * PI * (2.5 + 3.0_f64.sqrt() / 4.0);
    let got = sheet.volume(1e-8).unwrap();
    assert!(rel(got, want) < 1e-6, "{got} vs {want}");
}

/// `[W, H, K]` of a Bézier net at `(u, v)`: `W = |S_u × S_v|` and the mean and Gaussian curvature
/// against the normal `S_u × S_v`. The oracle's own arithmetic, not the kernel's.
fn bezier_curvature(net: &[Vec<[f64; 3]>], u: f64, v: f64) -> [f64; 3] {
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    // the Bernstein polynomials of degree n and their first two derivatives at x
    let bernstein = |n: usize, x: f64| -> [Vec<f64>; 3] {
        let value = |n: usize, i: i64| -> f64 {
            if i < 0 || i > n as i64 {
                return 0.0;
            }
            let i = i as usize;
            let choose = (0..i).fold(1.0, |c, k| c * (n - k) as f64 / (k + 1) as f64);
            choose * x.powi(i as i32) * (1.0 - x).powi((n - i) as i32)
        };
        let m = n as f64;
        let each = |f: &dyn Fn(i64) -> f64| (0..=n as i64).map(f).collect::<Vec<_>>();
        [
            each(&|i| value(n, i)),
            each(&|i| m * (value(n - 1, i - 1) - value(n - 1, i))),
            each(&|i| {
                let v = |j| value(n - 2, j);
                m * (m - 1.0) * (v(i - 2) - 2.0 * v(i - 1) + v(i))
            }),
        ]
    };
    let (bu, bv) = (bernstein(net.len() - 1, u), bernstein(net[0].len() - 1, v));
    let d = |a: usize, b: usize| {
        let mut p = [0.0; 3];
        for (row, x) in net.iter().zip(&bu[a]) {
            for (q, y) in row.iter().zip(&bv[b]) {
                for (p, q) in p.iter_mut().zip(q) {
                    *p += x * y * q;
                }
            }
        }
        p
    };
    let (su, sv) = (d(1, 0), d(0, 1));
    let n = [
        su[1] * sv[2] - su[2] * sv[1],
        su[2] * sv[0] - su[0] * sv[2],
        su[0] * sv[1] - su[1] * sv[0],
    ];
    let w = dot(n, n).sqrt();
    let n = n.map(|c| c / w);
    let [e, f, g] = [dot(su, su), dot(su, sv), dot(sv, sv)];
    let [l, m, k] = [dot(n, d(2, 0)), dot(n, d(1, 1)), dot(n, d(0, 2))];
    [
        w,
        (l * g - 2.0 * m * f + k * e) / (2.0 * w * w),
        (l * k - m * m) / (w * w),
    ]
}

/// `[∫ W, ∫ H W, ∫ K W]` of [`bezier_curvature`] over the net's unit square: Gauss-Legendre on
/// 12 × 12 panels of 5 × 5 points, none on a side, so a side drawn together into a point is
/// never evaluated.
fn bezier_curvature_integrals(net: &[Vec<[f64; 3]>]) -> [f64; 3] {
    let (root, tail) = (2.0 * (10.0_f64 / 7.0).sqrt(), 13.0 * 70.0_f64.sqrt());
    let (near, far) = ((5.0 - root).sqrt() / 3.0, (5.0 + root).sqrt() / 3.0);
    let (heavy, light) = ((322.0 + tail) / 900.0, (322.0 - tail) / 900.0);
    let rule = [
        (0.0, 128.0 / 225.0),
        (near, heavy),
        (-near, heavy),
        (far, light),
        (-far, light),
    ];
    let stations: Vec<(f64, f64)> = (0..12)
        .flat_map(|p| rule.map(|(x, w)| ((f64::from(p) + 0.5 + 0.5 * x) / 12.0, w / 24.0)))
        .collect();
    let mut out = [0.0; 3];
    for &(u, wu) in &stations {
        for &(v, wv) in &stations {
            let [w, mean, gauss] = bezier_curvature(net, u, v);
            for (sum, x) in out.iter_mut().zip([1.0, mean, gauss]) {
                *sum += wu * wv * w * x;
            }
        }
    }
    out
}

/// The volume between a sheet and its offset by the signed distance `d` along its normal, by
/// Steiner's formula on [`bezier_curvature_integrals`]: `|d ∫W - d² ∫HW + d³/3 ∫KW|`. The
/// segments along the normals at a tip fill a face, not a volume, so a tip adds nothing.
fn steiner_volume([area, mean, gauss]: [f64; 3], d: f64) -> f64 {
    (d * area - d * d * mean + d * d * d / 3.0 * gauss).abs()
}

/// The Bézier net of `n + 1` points a side of `f` read at even steps, one face.
fn bezier_net(n: usize, f: &dyn Fn(f64, f64) -> [f64; 3]) -> Vec<Vec<[f64; 3]>> {
    let at = |i: usize| i as f64 / n as f64;
    (0..=n)
        .map(|i| (0..=n).map(|j| f(at(i), at(j))).collect())
        .collect()
}

/// Three-sided faces on four-sided nets, the side `v = 1` one point where the normal turns:
/// a bulging and a hollow part of a cone, and a shallow leaf whose two long sides meet at its end.
fn nets_with_a_tip(n: usize) -> [(&'static str, Vec<Vec<[f64; 3]>>); 3] {
    let cone = |swell: f64| {
        move |u: f64, v: f64| {
            let (a, r) = (1.2 * u, 30.0 * (1.0 - v));
            [
                r * a.cos(),
                r * a.sin(),
                20.0 * v + swell * 6.0 * v * (1.0 - v),
            ]
        }
    };
    let leaf = |u: f64, v: f64| {
        let (x, y) = (40.0 * v, (24.0 * u - 12.0) * (1.0 - v * v));
        [
            x,
            y,
            6.0 - 0.012 * (x - 4.0) * (x - 4.0) - 0.02 * y * y + 0.004 * x * y,
        ]
    };
    [
        ("bulging cone", bezier_net(n, &cone(1.0))),
        ("hollow cone", bezier_net(n, &cone(-1.0))),
        ("leaf", bezier_net(n, &leaf)),
    ]
}

/// One open face on the Bézier net `net`.
fn bezier_sheet(net: &[Vec<[f64; 3]>]) -> Body {
    let degree = [net.len() - 1, net[0].len() - 1];
    let (record, _) = solidcore_ops::net_sheet::sheet_from_net(degree, None, net, None).unwrap();
    Body::from_record(&record, true).unwrap().0
}

/// Thickens `sheet` by the signed `t` and holds the result to a valid closed solid of `counts`
/// (faces, edges, vertices) and of the volume `want`.
fn thickens_to(name: &str, sheet: &Body, t: f64, counts: [usize; 3], want: f64) {
    use solidcore_ops::check::CheckLevel;
    let thickened = solidcore_ops::offset::thicken(sheet, t, false);
    assert!(thickened.is_ok(), "{name} {t}: {thickened:?}");
    let report = sheet.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{name} {t}: {}", report.text);
    let record = sheet.to_record().unwrap().0;
    let closed = record.edges.iter().all(|e| e.uses.len() == 2);
    assert!(closed, "{name} {t}: an edge is open");
    assert_eq!(sheet.counts().unwrap(), counts, "{name} {t}");
    let got = sheet.volume(1e-8).unwrap();
    eprintln!(
        "{name} {t}: {got:.6} vs {want:.6}, off {:.1e}",
        rel(got, want)
    );
    assert!(rel(got, want) < 1e-5, "{name} {t}: {got} vs {want}");
}

/// The sign of the side of `net` its normals part on beside the tip `v = 1`: the one against the
/// mean curvature there, which a tip where the normal turns makes as large as you like.
fn outer_side(net: &[Vec<[f64; 3]>]) -> f64 {
    -bezier_curvature(net, 0.5, 1.0 - 1e-6)[1].signum()
}

/// A three-sided face on a spline net whose fourth side is one point thickens away from the side
/// where its tip folds: 6 faces (two skins, three walls on the sides and one ruled from the arc
/// the tip opens into), with 11 edges and 7 corners. The volume is Steiner's on the net itself.
/// Before, the wall at the tip was made on a cone only, so the result stayed open and the
/// thicken was refused.
#[test]
fn a_spline_face_with_one_side_a_point_thickens() {
    thickens_outwards(2, &[0.4, 3.0]);
}

/// [`a_spline_face_with_one_side_a_point_thickens`] on nets of degree 3.
#[test]
fn a_cubic_spline_face_with_one_side_a_point_thickens() {
    thickens_outwards(3, &[1.5]);
}

fn thickens_outwards(degree: usize, walls: &[f64]) {
    all_fixes();
    for (name, net) in nets_with_a_tip(degree) {
        let (integrals, out) = (bezier_curvature_integrals(&net), outer_side(&net));
        for t in walls {
            let want = steiner_volume(integrals, out * t);
            thickens_to(name, &bezier_sheet(&net), out * t, [6, 11, 7], want);
        }
    }
}

/// [`a_spline_face_with_one_side_a_point_thickens`] with the tip on each other side of the net.
#[test]
fn a_spline_face_thickens_with_any_of_its_sides_a_point() {
    all_fixes();
    let [(name, net), ..] = nets_with_a_tip(2);
    let out = outer_side(&net) * 1.5;
    let back: Vec<Vec<_>> = net
        .iter()
        .map(|r| r.iter().rev().copied().collect())
        .collect();
    let across = |net: &[Vec<[f64; 3]>]| -> Vec<Vec<[f64; 3]>> {
        (0..net[0].len())
            .map(|j| net.iter().map(|r| r[j]).collect())
            .collect()
    };
    // each of the two moves turns S_u × S_v over, so the outer side changes its sign
    for (net, t) in [(across(&net), -out), (across(&back), out), (back, -out)] {
        let want = steiner_volume(bezier_curvature_integrals(&net), t);
        thickens_to(name, &bezier_sheet(&net), t, [6, 11, 7], want);
    }
}

/// A face drawn to a point at both ends: each tip gets its own ruled wall, so the lens has two
/// skins, two side walls and two ruled ones, with 10 edges and 6 corners.
#[test]
fn a_spline_face_with_two_sides_a_point_thickens() {
    all_fixes();
    let lens = bezier_net(3, &|u, v| {
        let (across, along) = (2.0 * u - 1.0, v * (1.0 - v) * 4.5);
        let z = along * (8.0 - 6.0 * across * across);
        [40.0 * v, 12.0 * across * along, z]
    });
    // the upper side of the lens is the outer one at both tips
    let out = outer_side(&lens) * 1.5;
    let want = steiner_volume(bezier_curvature_integrals(&lens), out);
    thickens_to("lens", &bezier_sheet(&lens), out, [6, 10, 6], want);
}

/// Towards the inner side the radius of curvature falls to nothing at a tip where the normal
/// turns, so the face's offset folds there at every wall, however thin: refused at the tip, one
/// way and both ways, with the sheet kept.
#[test]
fn a_spline_face_with_one_side_a_point_is_refused_on_its_inner_side() {
    use solidcore_ops::Error;
    all_fixes();
    for degree in [2, 3] {
        for (name, net) in nets_with_a_tip(degree) {
            let (tip, out) = (net[0][degree], outer_side(&net));
            for (t, symmetric) in [(-0.05, false), (-1.5, false), (1.5, true)] {
                let sheet = bezier_sheet(&net);
                match solidcore_ops::offset::thicken(&sheet, out * t, symmetric) {
                    Err(Error::WallFolds { largest, at }) => {
                        let at = at.expect("the refusal names the place");
                        let off = (0..3).map(|c| (at[c] - tip[c]).powi(2)).sum::<f64>().sqrt();
                        assert!(off < 1e-3, "{name} {t}: folds at {at:?}, tip {tip:?}");
                        assert!(largest.is_some_and(|r| r < 1e-3), "{name} {t}: {largest:?}");
                    }
                    other => panic!("{name} {t}: expected WallFolds at the tip, got {other:?}"),
                }
                assert_eq!(sheet.counts().unwrap()[0], 1, "{name} {t}: the sheet");
            }
        }
    }
}

/// The controls of [`a_spline_face_with_one_side_a_point_thickens`], both ways each: a leaf cut
/// short of its tip, with four sides, and one whose tip has a single normal (its last two rows
/// lie in one plane), which opens into no arc and keeps 5 faces.
#[test]
fn a_four_sided_spline_face_and_one_with_a_smooth_tip_thicken_both_ways() {
    all_fixes();
    let four = bezier_net(3, &|u, v| {
        let (x, y) = (30.0 * v, (24.0 * u - 12.0) * (1.0 - 0.4 * v));
        [x, y, 6.0 - 0.012 * (x - 4.0) * (x - 4.0) - 0.02 * y * y]
    });
    let smooth = bezier_net(3, &|u, v| {
        let (w, y) = (1.0 - v, (24.0 * u - 12.0) * (1.0 - v));
        let z = if w < 0.5 {
            0.0
        } else {
            0.01 * y * y * w + 8.0 * w * w
        };
        [40.0 * v, y, z]
    });
    for (name, net, counts) in [
        ("four sides", four, [6, 12, 8]),
        ("smooth tip", smooth, [5, 9, 6]),
    ] {
        let integrals = bezier_curvature_integrals(&net);
        for t in [0.4, -0.4, 1.5, -1.5] {
            let want = steiner_volume(integrals, t);
            thickens_to(name, &bezier_sheet(&net), t, counts, want);
        }
    }
}

/// [`a_quarter_cone_with_its_tip_on_the_rim_thickens`] with the same cone written as an exact
/// rational spline net, as an import brings it: the same closed form, 5π (2.5 + √3/4) for t = 1,
/// and 5π t (2.5 + t √3/4) for any other wall.
#[test]
fn a_quarter_cone_on_a_spline_net_thickens_to_the_closed_form() {
    all_fixes();
    let (turn, u_knots) = circle_arcs(2, 0.0, PI / 2.0);
    let height = 5.0 * 3.0_f64.sqrt();
    // from the tip to the rim about y: S_u × S_v points away from the axis or to it by the
    // order of the turn, so both orders are held
    for reversed in [false, true] {
        let mut rows: Vec<(Vec<[f64; 3]>, Vec<f64>)> = turn
            .iter()
            .map(|&([c, s], w)| (vec![[0.0; 3], [5.0 * c, height, 5.0 * s]], vec![w, w]))
            .collect();
        if reversed {
            rows.reverse();
        }
        let (points, weights): (Vec<_>, Vec<_>) = rows.into_iter().unzip();
        let knots = Some([u_knots.clone(), vec![0.0, 0.0, 1.0, 1.0]]);
        // at the turn's start S_u is ±z and S_v (1, √3, 0)/2: S_u × S_v is ±(-√3, 1, 0)/2
        let out = if reversed { 1.0 } else { -1.0 };
        for t in [0.25, 1.0, 4.0] {
            let (record, _) = solidcore_ops::net_sheet::sheet_from_net(
                [2, 1],
                knots.clone(),
                &points,
                Some(&weights),
            )
            .unwrap();
            let (sheet, _) = Body::from_record(&record, true).unwrap();
            let want = 5.0 * PI * t * (2.5 + t * 3.0_f64.sqrt() / 4.0);
            thickens_to("quarter cone", &sheet, out * t, [6, 11, 7], want);
        }
    }
}

/// Past the radius of a face's own curves away from its tip, the wall is refused with the
/// largest that works, not built: a horn thickened outwards folds along its hollow. The largest
/// is the least radius of the net itself, read on a grid of 200 × 200 cells, whose least is
/// above the true one by a part in 200² at most; 1 % holds that.
#[test]
fn a_spline_face_with_a_point_side_too_curved_for_the_wall_is_refused() {
    use solidcore_ops::Error;
    all_fixes();
    // rows of radius 30, 6 and 0 at heights 0, 2 and 30, turned 1.2 radians
    let net = bezier_net(2, &|u, v| {
        let a = 1.2 * u;
        let (r, z) = match (2.0 * v) as usize {
            0 => (30.0, 0.0),
            1 => (6.0, 2.0),
            _ => (0.0, 30.0),
        };
        [r * a.cos(), r * a.sin(), z]
    });
    let out = outer_side(&net);
    // the least radius on that side: one over the greatest principal curvature along it
    let least = (0..=200)
        .flat_map(|i| (0..200).map(move |j| (f64::from(i) / 200.0, f64::from(j) / 200.0)))
        .map(|(u, v)| {
            let [_, mean, gauss] = bezier_curvature(&net, u, v);
            1.0 / (out * mean + (mean * mean - gauss).max(0.0).sqrt())
        })
        .filter(|r| *r > 0.0)
        .fold(f64::INFINITY, f64::min);
    for t in [1.1 * least, 40.0] {
        let sheet = bezier_sheet(&net);
        match solidcore_ops::offset::thicken(&sheet, out * t, false) {
            Err(Error::WallFolds {
                largest: Some(largest),
                at: Some(_),
            }) => assert!(
                rel(largest, least) < 0.01,
                "largest {largest}, least radius {least}"
            ),
            other => panic!("{t}: expected WallFolds over {least}, got {other:?}"),
        }
        assert_eq!(sheet.counts().unwrap()[0], 1, "the sheet is kept");
    }
    let t = 0.8 * least;
    let want = steiner_volume(bezier_curvature_integrals(&net), out * t);
    thickens_to("horn", &bezier_sheet(&net), out * t, [6, 11, 7], want);
}

/// #34632: a block with its four upright edges rounded `d = 0.0001` larger than the shell wall
/// must shell to 19 faces (keeping the four `d`-radius inner rounds) at large scale (60 m at the
/// origin) and far from the origin (60 mm at `(100000, -200000, 50000)`), just as it does at
/// 60 mm at the origin.
#[test]
fn a_block_with_upright_rounds_just_over_wall_shells_at_large_scale_and_far_from_origin() {
    use solidcore_ops::blend::{blend, Blend, Corners};
    use solidcore_ops::check::CheckLevel;
    use solidcore_ops::offset::shell;
    use solidcore_ops::pick;

    all_fixes();

    let cases: &[(&str, [f64; 3], f64, f64, usize)] = &[
        ("60 mm at origin d=1e-4", [0.0, 0.0, 0.0], 1.0, 1e-4, 19),
        ("60 m at origin d=1e-4", [0.0, 0.0, 0.0], 1000.0, 1e-4, 19),
        (
            "60 mm far from origin d=1e-4",
            [100_000.0, -200_000.0, 50_000.0],
            1.0,
            1e-4,
            19,
        ),
        ("60 m at origin d=1", [0.0, 0.0, 0.0], 1000.0, 1.0, 19),
        (
            "60 mm far from origin d=1e-3",
            [100_000.0, -200_000.0, 50_000.0],
            1.0,
            1e-3,
            19,
        ),
        ("60 m at origin d=0", [0.0, 0.0, 0.0], 1000.0, 0.0, 15),
        (
            "60 mm far from origin d=0",
            [100_000.0, -200_000.0, 50_000.0],
            1.0,
            0.0,
            15,
        ),
    ];

    for &(label, corner, scale, d, want_faces) in cases {
        let [cx, cy, cz] = corner;
        let lx = 60.0 * scale;
        let ly = 40.0 * scale;
        let lz = 25.0 * scale;
        let wall = 3.0 * scale;
        let radius = wall + d;

        let body = make_box(corner, [lx, ly, lz]).unwrap();
        let edge_picks = [
            [cx, cy, cz + lz * 0.5],
            [cx + lx, cy, cz + lz * 0.5],
            [cx, cy + ly, cz + lz * 0.5],
            [cx + lx, cy + ly, cz + lz * 0.5],
        ];
        let edges = pick::edges(&body, &edge_picks, 1e-2 * scale)
            .unwrap()
            .unwrap();
        let radii = vec![radius; edges.len()];
        blend(&body, Blend::Round, &edges, &radii, &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{label}: fillet failed: {e:?}"));

        let top = pick::faces(
            &body,
            &[[cx + 52.5 * scale, cy + 20.0 * scale, cz + lz]],
            1e-2 * scale,
        )
        .unwrap()
        .unwrap();
        let order = body.own_order();
        shell(&body, &order, &top, -wall)
            .unwrap_or_else(|e| panic!("{label}: shell failed: {e:?}"));

        let report = body.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{label}: invalid body: {}", report.text);
        let [faces, _, _] = body.counts().unwrap();
        assert_eq!(faces, want_faces, "{label}: unexpected face count");

        let outer = lx * ly * lz - 4.0 * (1.0 - PI / 4.0) * radius * radius * lz;
        let inner = (lx - 2.0 * wall) * (ly - 2.0 * wall) * (lz - wall)
            - 4.0 * (1.0 - PI / 4.0) * d * d * (lz - wall);
        let want = outer - inner;
        let got = body.volume(1e-8).unwrap();
        assert!(
            rel(got, want) < 1e-7,
            "{label}: volume {got} vs expected {want} (rel {})",
            rel(got, want)
        );
    }
}

/// A loft through five elliptical sections, as an imported fuselage skin is often held: one
/// face of degree 12 round the section and 4 along the length, on 13 × 5 points (one span each
/// way), the half ellipse from its keel to its crown, 1.2 m long, its sections swelling and
/// rising mid-length; its file states a tolerance of 1e-7 mm. Its natural normal points out.
fn elliptic_loft_sheet() -> Record {
    // (station, half width, half height, rise)
    let stations = [
        (-100.0, 300.0, 355.0, 0.0),
        (250.0, 330.0, 370.0, 20.0),
        (600.0, 360.0, 400.0, 60.0),
        (950.0, 320.0, 360.0, 10.0),
        (1100.0, 290.0, 330.0, 0.0),
    ];
    let homogeneous: Vec<Vec<[f64; 4]>> = (0..13)
        .map(|i| {
            let th = -PI / 2.0 + PI * f64::from(i) / 12.0;
            stations
                .iter()
                .map(|&(x, a, b, c)| [x, a * th.sin(), b * th.cos() + c, 1.0])
                .collect()
        })
        .collect();
    let bezier = |p: usize| {
        let mut k = vec![0.0; p + 1];
        k.extend(vec![1.0; p + 1]);
        k
    };
    net_sheet(homogeneous, bezier(12), bezier(4))
}

/// The elliptical loft of [`elliptic_loft_sheet`] thickened 1.2 mm inward stays compact: its
/// offset is fitted within a ten-thousandth of the wall, up to 250 of the body's tolerances
/// (2.5e-5 mm here), not a quarter of the file's 1e-7 mm, so the inner skin's net has under a
/// tenth of the 157,491 points (307 × 513) the finer fit took; an imported loft of this kind
/// took ten minutes to an 869 × 515 net its pcurves refused. Every
/// point of the inner skin, sampled 101 × 101, is 1.2 ± 1e-3 mm from the loft (its exact nearest
/// point), the body is a valid solid, and each face states a tolerance covering its net's bound.
#[test]
fn an_elliptical_loft_of_degree_12_thickens_inward_with_a_compact_offset() {
    use solidcore_ops::check::CheckLevel;
    use solidcore_ops::offset::thicken;
    all_fixes();
    let t = 1.2;
    let rec = elliptic_loft_sheet();
    let sheet = Body::from_record(&rec, true).unwrap().0;
    let report = sheet.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "the sheet: {}", report.text);
    let started = std::time::Instant::now();
    thicken(&sheet, -t, false).unwrap();
    let took = started.elapsed();
    let report = sheet.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let (made, _) = sheet.to_record().unwrap();
    let points = |f: &Face| match f.parameters() {
        Surface::Spline { points, .. } => points.len() * points[0].len(),
        Surface::RationalSpline { homogeneous, .. } => homogeneous.len() * homogeneous[0].len(),
        _ => 0,
    };
    let inner = made
        .faces
        .iter()
        .max_by(|a, b| {
            distances_from_base(&rec, a, 2)
                .0
                .total_cmp(&distances_from_base(&rec, b, 2).0)
        })
        .unwrap();
    assert!(
        points(inner) <= 157_491 / 10,
        "the inner skin's net has {} points",
        points(inner)
    );
    let (least, largest, mean) = distances_from_base(&rec, inner, 100);
    eprintln!(
        "elliptical loft: inner net {} points, thickness least {least:.9}, largest {largest:.9}, mean {mean:.9} mm, thickened in {took:?}",
        points(inner)
    );
    assert!(
        (least - t).abs() <= 1e-3 && (largest - t).abs() <= 1e-3,
        "the inner skin lies {least} to {largest} from the loft, not {t} ± 1e-3"
    );
}

/// A lemon, the segment of a circle of radius 10 above a chord of 10 turned about the chord
/// (solidcraft#37281): one face with a sharp point at each end, grown by `d` with rounded
/// corners.
///
/// By hand: the circle's centre lies `h = 5√3` past the axis. Grown, the face is the arc of
/// radius `r = 10 + d` over `|x| <= r/2` turned at distance `√(r² - x²) - h` from the axis, and
/// each point carries the cap of a ball of radius `d` past `x = 5 + d/2`, of height `d/2`. So
/// `V = π ∫ (√(r² - x²) - h)² dx + 2 · 5πd³/24
///    = π (11r³/12 + 75r - 2 h r² (π/6 + √3/4)) + 5πd³/12`
/// and `A = 2πr ∫ (10 + d) sin θ - h over θ from 60° to 120°, + 2 · πd²
///    = 2πr (r - hπ/3) + 2πd²`.
#[test]
fn a_pointed_solid_of_revolution_grows_with_rounded_points() {
    use solidcore_ops::sweep::{revolve, Curve};
    all_fixes();
    let h = 5.0 * 3.0_f64.sqrt();
    let profile = [
        Curve::Line {
            start: [0.0, 0.0, 5.0],
            end: [0.0, 0.0, -5.0],
        },
        Curve::Arc {
            center: [-h, 0.0, 0.0],
            axis: [0.0, -1.0, 0.0],
            reference: [1.0, 0.0, 0.0],
            radius: 10.0,
            start: -PI / 6.0,
            end: PI / 6.0,
        },
    ];
    for d in [0.1, 1.0, 3.0] {
        let body = revolve(&profile, [0.0; 3], [0.0, 0.0, 1.0], 2.0 * PI, true).unwrap();
        solidcore_ops::offset::offset_solid(&body, d, true)
            .unwrap_or_else(|e| panic!("grown by {d}: {e}"));
        body.check_solid().unwrap();
        let r = 10.0 + d;
        let volume = PI
            * (11.0 * r * r * r / 12.0 + 75.0 * r
                - 2.0 * h * r * r * (PI / 6.0 + 3.0_f64.sqrt() / 4.0))
            + 5.0 * PI * d * d * d / 12.0;
        let area = 2.0 * PI * r * (r - h * PI / 3.0) + 2.0 * PI * d * d;
        let got = body.volume(1e-8).unwrap();
        assert!(rel(got, volume) < 1e-5, "d {d}: volume {got} vs {volume}");
        let got = body.area(1e-8).unwrap();
        assert!(rel(got, area) < 1e-5, "d {d}: area {got} vs {area}");
    }
}

/// #3758: a radius-2 through-hole cut by a long tool (z = -20..40) through a 60×40×10 plate
/// (z = -10..0) and a slotted rib (z = -5..30) is drafted about z = -30 (pull = -Z). The
/// tool's unused end at z = 40 would close past atan(2/70) ≈ 1.637°, whereas the hole face
/// ends at z = 30 and closes only past atan(2/60) ≈ 1.909°. At 1.64° and 1.80° it builds
/// and passes `CheckLevel::All`; at 1.95° it is refused.
#[test]
fn issue_3758_draft_of_hole_judges_face_span_not_cutting_tool() {
    use solidcore_ops::boolean::{boolean, BooleanOp};
    use solidcore_ops::sweep::{extrude as sweep_extrude, Curve as SweepCurve, DraftCorner};
    use solidcore_ops::{draft, make_box, make_cylinder, pick, CheckLevel};

    let part_at = || {
        let plate = make_box([-30.0, -20.0, -10.0], [60.0, 40.0, 10.0]).unwrap();
        let profile = [
            SweepCurve::Line {
                start: [-20.0, 5.0, -5.0],
                end: [-20.0, 5.0, 25.0],
            },
            SweepCurve::Arc {
                center: [-20.0, 0.0, 25.0],
                axis: [1.0, 0.0, 0.0],
                reference: [0.0, 1.0, 0.0],
                radius: 5.0,
                start: 0.0,
                end: PI,
            },
            SweepCurve::Line {
                start: [-20.0, -5.0, 25.0],
                end: [-20.0, -5.0, -5.0],
            },
            SweepCurve::Arc {
                center: [-20.0, 0.0, -5.0],
                axis: [1.0, 0.0, 0.0],
                reference: [0.0, -1.0, 0.0],
                radius: 5.0,
                start: 0.0,
                end: PI,
            },
        ];
        let rib = sweep_extrude(
            &profile,
            [1.0, 0.0, 0.0],
            40.0,
            0.0,
            DraftCorner::default(),
            true,
        )
        .unwrap();
        let with_rib = boolean(plate, rib, BooleanOp::Union).unwrap().unwrap();
        let tool = make_cylinder([0.0, 0.0, -20.0], 2.0, 60.0).unwrap();
        boolean(with_rib, tool, BooleanOp::Subtract)
            .unwrap()
            .unwrap()
    };

    for deg in [1.64_f64, 1.80_f64] {
        let body = part_at();
        let Ok(picked) = pick::faces(&body, &[[0.0, 2.0, -5.0]], 1e-2).unwrap() else {
            panic!("hole face not found");
        };
        let order = body.own_order();
        draft(
            &body,
            &order,
            &[picked[0]],
            [0.0, 0.0, -30.0],
            [0.0, 0.0, 1.0],
            [0.0, 0.0, -1.0],
            deg.to_radians(),
        )
        .unwrap_or_else(|e| panic!("{deg}° failed: {e:?}"));
        let report = body.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{deg}°: {}", report.text);
    }

    let body = part_at();
    let Ok(picked) = pick::faces(&body, &[[0.0, 2.0, -5.0]], 1e-2).unwrap() else {
        panic!("hole face not found");
    };
    let order = body.own_order();
    let err = draft(
        &body,
        &order,
        &[picked[0]],
        [0.0, 0.0, -30.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, -1.0],
        1.95_f64.to_radians(),
    )
    .unwrap_err();
    assert!(
        matches!(
            err,
            solidcore_ops::Error::OffsetRefused {
                why: solidcore_ops::OffsetRefusal::DraftConeCloses,
                ..
            }
        ),
        "expected DraftConeCloses refusal at 1.95°, got {err:?}"
    );
}

/// Start with the edges of the trimmed extrusion, then put them on the full surface
/// with its internal knot just above the bottom edge.
fn trimmed_extrusion(section: &[(f64, f64)], u: Vec<f64>, z_lo: f64, z_top: f64) -> Record {
    let v_lo = z_lo / z_top;
    let u_hi = *u.last().unwrap();
    let homogeneous: Vec<Vec<[f64; 4]>> = section
        .iter()
        .map(|&(x, y)| vec![[x, y, z_lo, 1.0], [x, y, z_top, 1.0]])
        .collect();
    let mut rec = net_sheet(homogeneous, u.clone(), vec![v_lo, v_lo, 1.0, 1.0]);
    let line_2d = |a: [f64; 2], b: [f64; 2], k0: f64, k1: f64| Curve2::Spline {
        knots: vec![k0, k0, k1, k1],
        points: vec![a, b],
    };
    let pcurves = [
        line_2d([0.0, v_lo], [u_hi, v_lo], 0.0, u_hi),
        line_2d([u_hi, v_lo], [u_hi, 1.0], v_lo, 1.0),
        line_2d([0.0, 1.0], [u_hi, 1.0], 0.0, u_hi),
        line_2d([0.0, v_lo], [0.0, 1.0], v_lo, 1.0),
    ];
    if let Loop::Edges { edges } = &mut rec.faces[0].loops[0] {
        for (oe, pc) in edges.iter_mut().zip(pcurves) {
            oe.pcurve = pc.into();
        }
    }
    rec.faces[0].domain = [[0.0, u_hi], [0.0, 1.0]];
    rec.edges[0].interval = [0.0, u_hi];
    rec.edges[1].interval = [v_lo, 1.0];
    rec.edges[2].interval = [0.0, u_hi];
    rec.edges[3].interval = [v_lo, 1.0];
    rec.faces[0].surface = Surface::Spline {
        u_knots: u,
        v_knots: vec![0.0, 0.0, 0.5, 1.0, 1.0],
        points: section
            .iter()
            .map(|&(x, y)| vec![[x, y, 0.0], [x, y, z_top / 2.0], [x, y, z_top]])
            .collect(),
    };
    rec
}

/// Parabolic arc `y = 5 - x²/20` extruded along `z` with an internal surface knot at `z = 5`,
/// trimmed `1e-7` mm below that knot. Thickening ±1 mm keeps the straight upright side rails in
/// one span and produces a valid closed solid matching the closed-form Steiner volume.
#[test]
fn thicken_a_sheet_trimmed_just_past_a_surface_knot() {
    let section = [
        (-10.0, 0.0),
        (-5.0, 5.0),
        (0.0, 5.0),
        (5.0, 5.0),
        (10.0, 0.0),
    ];
    let u = vec![0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0];
    let bottom = 5.0 - 1e-7;
    let rec = trimmed_extrusion(&section, u, bottom, 10.0);
    let length = 10.0 * (2.0_f64.sqrt() + 1.0_f64.asinh());
    for t in [1.0_f64, -1.0] {
        let (sheet, _) = Body::from_record(&rec, true).unwrap();
        solidcore_ops::thicken(&sheet, t, false).unwrap();
        let report = sheet.check(solidcore_ops::check::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "t={t}: {report}");
        let (_, made) = sheet.to_record().unwrap();
        assert_eq!((made.faces.len(), made.edges.len()), (6, 12));
        let expected = (10.0 - bottom) * (length - t * std::f64::consts::FRAC_PI_4);
        let volume = sheet.volume(1e-8).unwrap();
        assert!(
            (volume - expected).abs() < 1e-4,
            "t={t}: {volume} vs {expected}"
        );
    }
}

/// The first half of a symmetric thicken already offsets the sheet. Its upright
/// edges and their UV trims can both inherit the short span at the surface knot.
#[test]
fn symmetric_thicken_of_a_sheet_trimmed_just_past_a_surface_knot() {
    all_fixes();
    let section = [
        (0.0, 0.0),
        (1.527_768_744_687_855_8, -0.001_037_091_498_083_209_2),
        (3.108_685_788_466_005, 0.150_028_744_595_792_52),
        (4.608_610_715_861_098, 0.440_379_609_899_664_35),
        (6.108_535_643_256_191, 0.730_730_475_203_536_2),
        (7.620_687_663_811_164_5, 1.335_772_054_084_580_8),
        (8.906_912_279_968_637, 2.160_214_077_270_229_6),
    ];
    let z_top = 32.892_552_294_097_88;
    let z_lo = z_top / 2.0 - 1e-7;
    let u = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0];
    let rec = trimmed_extrusion(&section, u, z_lo, z_top);
    // Integrating |C'| on the two cubic Bézier spans gives L. The change of
    // tangent angle from the first control leg to the last gives the turn.
    // At signed distance d the section length is L + d * turn. Integrating
    // across the wall cancels the turn for a symmetric thicken.
    let length = 9.293_141_917_811_546;
    let turn = 0.570_685_712_334_169_9;
    for (t, symmetric) in [(-2.0_f64, true), (2.0, true), (-2.0, false), (2.0, false)] {
        let (sheet, _) = Body::from_record(&rec, true).unwrap();
        let input = sheet.check(solidcore_ops::check::CheckLevel::All).unwrap();
        assert!(input.is_valid(), "{input}");
        solidcore_ops::thicken(&sheet, t, symmetric).unwrap();
        let report = sheet.check(solidcore_ops::check::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "t={t} sym={symmetric}: {report}");
        let (_, made) = sheet.to_record().unwrap();
        assert_eq!((made.faces.len(), made.edges.len()), (6, 12));
        let middle = if symmetric { 0.0 } else { t / 2.0 };
        let expected = (z_top - z_lo) * t.abs() * (length + middle * turn);
        let volume = sheet.volume(1e-8).unwrap();
        assert!(
            (volume - expected).abs() < 1e-4,
            "t={t} sym={symmetric}: {volume} vs {expected}"
        );
    }
}

/// A 40 x 40 sheet with a round hole of radius 5, thickened 2 to either side: the hole's wall is a
/// cylinder of radius 5 between two circles, whether its rim is one edge or two, and the solid's
/// volume is (1600 - 25 pi) 2. The wall was written as a cone of half angle 0.
#[test]
fn a_thickened_sheet_s_round_hole_is_a_cylinder() {
    use solidcore_ops::offset::thicken;
    use solidcore_ops::sweep::{planar_faces, Curve};
    use solidcore_ops::CheckLevel;
    use solidcore_record::brep::Surface;
    let p = [
        [-20.0, -20.0, 0.0],
        [20.0, -20.0, 0.0],
        [20.0, 20.0, 0.0],
        [-20.0, 20.0, 0.0],
    ];
    let arc = |start: f64, end: f64| Curve::Arc {
        center: [3.0, 2.0, 0.0],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius: 5.0,
        start,
        end,
    };
    for rim in [
        vec![arc(0.0, 2.0 * PI)],
        vec![arc(0.0, PI), arc(PI, 2.0 * PI)],
    ] {
        for t in [2.0, -2.0] {
            let mut curves: Vec<_> = (0..4)
                .map(|i| Curve::Line {
                    start: p[i],
                    end: p[(i + 1) % 4],
                })
                .collect();
            curves.extend(rim.iter().cloned());
            let what = format!("a rim of {}, thickened {t}", rim.len());
            let sheet = planar_faces(&curves).unwrap();
            thicken(&sheet, t, false).unwrap();
            assert!(sheet.check(CheckLevel::All).unwrap().is_valid(), "{what}");
            let volume = sheet.volume(1e-9).unwrap();
            assert!(
                rel(volume, 2.0 * (1600.0 - 25.0 * PI)) < 1e-9,
                "{what}: {volume}"
            );
            let (record, _) = sheet.to_record().unwrap();
            let round: Vec<_> = record
                .faces
                .iter()
                .map(|f| &f.surface)
                .filter(|s| !matches!(s, Surface::Plane { .. }))
                .collect();
            assert_eq!(round.len(), rim.len(), "{what}: {round:?}");
            for wall in round {
                assert!(
                    matches!(wall, Surface::Cylinder { radius, .. } if (radius - 5.0).abs() < 1e-12),
                    "{what}: {wall:?}"
                );
            }
        }
    }
}

/// The flat top and radial ends of an extruded ring sector. Removing both cylindrical
/// walls leaves four free corners where the circular rails meet the offset ends.
fn ring_sheet([inner, outer, height]: [f64; 3], degrees: f64, turn: f64) -> Body {
    use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
    use solidcore_ops::trim::remove_faces;

    let a = turn.to_radians();
    let b = a + degrees.to_radians();
    let point = |r: f64, t: f64| [r * t.cos(), r * t.sin(), 0.0];
    let arc = |radius, start, direction| Curve::Arc {
        center: [0.0; 3],
        axis: [0.0, 0.0, direction],
        reference: point(1.0, start),
        radius,
        start: 0.0,
        end: b - a,
    };
    let profile = [
        arc(outer, a, 1.0),
        Curve::Line {
            start: point(outer, b),
            end: point(inner, b),
        },
        arc(inner, b, -1.0),
        Curve::Line {
            start: point(inner, a),
            end: point(outer, a),
        },
    ];
    let solid = extrude(
        &profile,
        [0.0, 0.0, 1.0],
        height,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap();
    let (_, order) = solid.to_record().unwrap();
    let middle = 0.5 * (a + b);
    let mut remove = vec![face_at(
        &solid,
        &order,
        point(0.5 * (inner + outer), middle),
    )];
    for r in [inner, outer] {
        let [x, y, _] = point(r, middle);
        remove.push(face_at(&solid, &order, [x, y, height * 0.5]));
    }
    remove_faces(&solid, &order, &remove).unwrap()
}

#[test]
fn offset_ring_sheet_keeps_both_radial_mitres() {
    use solidcore_ops::{offset::offset_sheet_joined, CheckLevel, Contract};

    all_fixes();
    let ring = [20.0, 80.0, 40.0];
    for (dims, degrees, turn, d) in [
        (ring, 270.0, 0.0, 0.5),
        (ring, 300.0, 37.0, 0.5),
        (ring, 330.0, 90.0, 5.0),
        (ring, 270.0, 180.0, -0.5),
        ([40.0, 80.0, 50.0], 270.0, 0.0, 1.0),
        ([40.0, 80.0, 50.0], 270.0, 0.0, -1.0),
        ([20.0, 40.0, 25.0], 284.0, 0.0, 1.0),
        ([20.0, 60.0, 25.0], 284.0, 0.0, 1.0),
    ] {
        let sheet = ring_sheet(dims, degrees, turn);
        offset_sheet_joined(&sheet, d, Contract::Closed).unwrap();
        assert!(sheet.check(CheckLevel::All).unwrap().is_valid());
        let (record, _) = sheet.to_record().unwrap();
        assert_eq!((record.shells.len(), record.faces.len()), (1, 3));
        assert_eq!(record.edges.iter().filter(|e| e.uses.len() == 2).count(), 2);

        // On the top each end gains the integral from 0 to d of the chord between
        // the two circles. The end faces keep their width and gain d in height.
        let [r, big, h] = dims;
        let strip = |x: f64| 0.5 * (d * (x * x - d * d).sqrt() + x * x * (d / x).asin());
        let top = 0.5 * degrees.to_radians() * (big * big - r * r) + 2.0 * (strip(big) - strip(r));
        let expected = top + 2.0 * (big - r) * (h + d);
        let actual = sheet.area(1e-8).unwrap();
        assert!(
            (actual - expected).abs() < 1e-6,
            "{dims:?} {degrees} {d}: {actual} vs {expected}"
        );
    }
}

/// A cylindrical sheet ending at a radial wall. Its offset radius is 80 + d and
/// the wall moves to x = d. Their crossing is on the negative-y side of the ring.
#[test]
fn offset_ring_sheet_cylindrical_wall_meets_a_radial_end() {
    use solidcore_ops::offset::offset_sheet_joined;
    use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
    use solidcore_ops::{CheckLevel, Contract};

    all_fixes();
    let z = [0.0, 0.0, 1.0];
    let profile = [
        Curve::Arc {
            center: [0.0; 3],
            axis: z,
            reference: [1.0, 0.0, 0.0],
            radius: 80.0,
            start: 0.0,
            end: 1.5 * PI,
        },
        Curve::Line {
            start: [0.0, -80.0, 0.0],
            end: [0.0, -20.0, 0.0],
        },
    ];
    for d in [0.5, -0.5] {
        let sheet = extrude(&profile, z, 40.0, 0.0, DraftCorner::default(), false).unwrap();
        offset_sheet_joined(&sheet, d, Contract::Closed).unwrap();
        assert!(sheet.check(CheckLevel::All).unwrap().is_valid());
        let (record, _) = sheet.to_record().unwrap();
        assert_eq!((record.shells.len(), record.faces.len()), (1, 2));
        let r = 80.0 + d;
        let arc = r * (1.5 * PI + (d / r).asin());
        let wall = (r * r - d * d).sqrt() - 20.0;
        let expected = (arc + wall) * 40.0;
        let actual = sheet.area(1e-8).unwrap();
        assert!(
            (actual - expected).abs() < 1e-6,
            "{d}: {actual} vs {expected}"
        );
    }
}
