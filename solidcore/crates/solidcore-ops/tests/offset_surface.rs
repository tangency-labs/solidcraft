//! Offset surfaces (tangency-labs/solidcore#3138): faces copied out at a distance, each on its
//! surface's exact offset, joined where they meet; the cases of SolidCraft's
//! `surface_offset.rs`, on closed forms measured on the exact B-rep.
#![allow(
    clippy::unwrap_used,
    clippy::disallowed_methods // the closed forms' oracle, not ops geometry
)]

use std::f64::consts::PI;

use solidcore_ops::history::{recorded_into, Change, FaceOrigin, Made};
use solidcore_ops::{make_box, make_cylinder, make_sphere, offset_surface, session, Body, Order};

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
            let nurbs = f.nurbs.take().unwrap();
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
            let nurbs = f.nurbs.take().unwrap();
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
                        if homogeneous.len() == 3 && homogeneous[0].len() == 3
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
        let runs = loft_runs(&given, true, true).unwrap();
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
