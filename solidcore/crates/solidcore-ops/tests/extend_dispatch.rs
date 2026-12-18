//! One Extend for any sheet: `extend_sheet` takes the sheet as it is and routes it to the one
//! path that fits it. A sheet of one face is extended as that face; several faces that are the
//! pieces of one surface as that surface; plane faces that merge into one plane face as that
//! face, its trim grown; a curved face with the plane faces beside it as one side across them;
//! a curved face trimmed within its surface by its trim grown across the surface. Anything else
//! is refused with its reason.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::float_arithmetic
)]

use std::f64::consts::{FRAC_1_SQRT_2, PI};

mod common;

use solidcore_ops::extend::{extend_sheet, Continuation};
use solidcore_ops::sweep::{extrude, loft, planar_faces, Curve, DraftCorner};
use solidcore_ops::trim::trim_sheet;
use solidcore_ops::{Body, Error, Order};

/// How far each sheet is extended.
const DISTANCE: f64 = 5.0;
/// `1 / sqrt 2` (ops' tests compute no roots).
const W: f64 = FRAC_1_SQRT_2;

fn line(start: [f64; 3], end: [f64; 3]) -> Curve {
    Curve::Line { start, end }
}

/// The half circle of radius `r` about `c`, counter-clockwise about +z from +x.
fn half_circle(c: [f64; 3], r: f64) -> Curve {
    Curve::Arc {
        center: c,
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius: r,
        start: 0.0,
        end: PI,
    }
}

/// The skin through `sections`, degree 1, open, and its order.
fn skin(sections: &[Vec<Curve>]) -> (Body, Order) {
    let body = loft(sections, 1, false).unwrap();
    let (_, order) = body.to_record().unwrap();
    (body, order)
}

/// The record edge of `body` through `p`.
fn edge_through(body: &Body, order: &Order, p: [f64; 3]) -> usize {
    (0..order.edges.len())
        .find(|&i| {
            body.edge_closest_point(order, i, p)
                .unwrap()
                .is_some_and(|at| at.distance < 1e-9)
        })
        .unwrap_or_else(|| panic!("no edge through {p:?}"))
}

/// The record's vertices of `body`.
fn vertices(body: &Body) -> Vec<[f64; 3]> {
    let (r, _) = body.to_record().unwrap();
    r.vertices.iter().map(|v| v.point).collect()
}

/// Whether `body` has a vertex within `1e-6` of `p`.
fn has_vertex(body: &Body, p: [f64; 3]) -> bool {
    vertices(body)
        .iter()
        .any(|v| (0..3).all(|i| (v[i] - p[i]).abs() < 1e-6))
}

/// The plane sheet x from 0 to 9, y from 0 to 8, at z = 0: one face.
fn flat() -> (Body, Order) {
    skin(&[
        vec![line([0.0, 0.0, 0.0], [9.0, 0.0, 0.0])],
        vec![line([0.0, 8.0, 0.0], [9.0, 8.0, 0.0])],
    ])
}

/// A quarter circle at height `z`: one rational quadratic span from `p0` to `p2` about the
/// corner `p1`.
fn quarter(p0: [f64; 2], p1: [f64; 2], p2: [f64; 2], z: f64) -> Curve {
    Curve::Nurbs {
        degree: 2,
        points: vec![
            [p0[0], p0[1], z, 1.0],
            [p1[0], p1[1], z, W],
            [p2[0], p2[1], z, 1.0],
        ],
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
    }
}

/// The compound arch, 10 high: the quarter circle of radius 5 about the origin from (5, 0) to
/// (0, 5) running on, tangent, into the quarter circle of radius 3 about (0, 2) to (-3, 2). The
/// skin splits it at the join: two curved faces, the pieces of one surface.
fn compound_arch() -> (Body, Order) {
    let section = |z: f64| {
        vec![
            quarter([5.0, 0.0], [5.0, 5.0], [0.0, 5.0], z),
            quarter([0.0, 5.0], [-3.0, 5.0], [-3.0, 2.0], z),
        ]
    };
    skin(&[section(0.0), section(10.0)])
}

/// The flat arch, in z = 0: the line from (10, 0) to (0, 0) skinned to the half circle about
/// (5, 5) of radius 5 from (10, 5) over (5, 10) to (0, 5). The skin splits the wall at the half
/// circle's middle: two plane faces of one plane, their seam x = 5.
fn flat_arch() -> (Body, Order) {
    skin(&[
        vec![line([10.0, 0.0, 0.0], [0.0, 0.0, 0.0])],
        vec![half_circle([5.0, 5.0, 0.0], 5.0)],
    ])
}

/// The arch on legs, 10 high: the leg from (5, -5) up to (5, 0), the half circle of radius 5
/// about the origin over to (-5, 0), the leg down to (-5, -5). The skin makes the legs planes
/// and the top a B-spline: three faces, two seams.
fn legs_arch() -> (Body, Order) {
    let section = |z: f64| {
        vec![
            line([5.0, -5.0, z], [5.0, 0.0, z]),
            half_circle([0.0, 0.0, z], 5.0),
            line([-5.0, 0.0, z], [-5.0, -5.0, z]),
        ]
    };
    skin(&[section(0.0), section(10.0)])
}

#[test]
fn one_face_is_extended_as_that_face() {
    let (sheet, order) = flat();
    assert_eq!(sheet.counts().unwrap()[0], 1);
    let bottom = edge_through(&sheet, &order, [4.5, 0.0, 0.0]);
    let out = extend_sheet(&sheet, &order, bottom, DISTANCE, Continuation::Natural).unwrap();
    assert_eq!(out.counts().unwrap(), [1, 4, 4]);
    for p in [
        [0.0, -5.0, 0.0],
        [9.0, -5.0, 0.0],
        [0.0, 8.0, 0.0],
        [9.0, 8.0, 0.0],
    ] {
        assert!(has_vertex(&out, p), "{p:?}");
    }
}

#[test]
fn pieces_of_one_surface_are_extended_as_that_surface() {
    let (sheet, order) = compound_arch();
    assert_eq!(sheet.counts().unwrap(), [2, 7, 6]);
    let top = edge_through(&sheet, &order, [5.0 * W, 5.0 * W, 10.0]);
    let out = extend_sheet(&sheet, &order, top, DISTANCE, Continuation::Natural).unwrap();
    assert_eq!(out.counts().unwrap(), [2, 7, 6]);
    for p in [[5.0, 0.0], [0.0, 5.0], [-3.0, 2.0]] {
        assert!(has_vertex(&out, [p[0], p[1], 15.0]), "{p:?}");
        assert!(!has_vertex(&out, [p[0], p[1], 10.0]), "{p:?}");
    }
}

/// The flat arch's two plane faces merge into one plane face, whose trim grows: its bottom
/// (picked on either half) moves 5 outward, the straight sides x = 0 and x = 10 carried along
/// to meet it. One face again, of four edges, 10 by 5 more of area.
#[test]
fn coplanar_faces_are_extended_as_one_plane_face() {
    for through in [[2.5, 0.0, 0.0], [7.5, 0.0, 0.0]] {
        let (sheet, order) = flat_arch();
        assert_eq!(sheet.counts().unwrap()[0], 2, "{through:?}");
        let (input, _) = sheet.to_record().unwrap();
        let bottom = edge_through(&sheet, &order, through);
        let out = extend_sheet(&sheet, &order, bottom, DISTANCE, Continuation::Natural)
            .unwrap_or_else(|e| panic!("{through:?}: {e:?}"));
        assert_eq!(out.counts().unwrap(), [1, 4, 4], "{through:?}");
        for p in [
            [0.0, -5.0, 0.0],
            [10.0, -5.0, 0.0],
            [0.0, 5.0, 0.0],
            [10.0, 5.0, 0.0],
        ] {
            assert!(has_vertex(&out, p), "{through:?}: {p:?}");
        }
        assert!(!has_vertex(&out, [0.0, 0.0, 0.0]), "{through:?}");
        let grown = out.area(1e-9).unwrap() - sheet.area(1e-9).unwrap();
        assert!((grown - 50.0).abs() < 1e-6, "{through:?}: grew {grown}");
        // the input is unchanged
        assert_eq!(sheet.to_record().unwrap().0, input, "{through:?}");
    }
}

/// The arch on legs extended 5 at its top, from the curved face's top edge or a leg's: the whole
/// top rises to z = 15, the legs stay planes, each seam one edge, the bottom where it was.
#[test]
fn a_curved_face_and_the_planes_beside_it_are_extended_as_one_side() {
    for through in [[5.0 * W, 5.0 * W, 10.0], [5.0, -2.5, 10.0]] {
        let (sheet, order) = legs_arch();
        assert_eq!(sheet.counts().unwrap(), [3, 10, 8], "{through:?}");
        let top = edge_through(&sheet, &order, through);
        let out = extend_sheet(&sheet, &order, top, DISTANCE, Continuation::Natural)
            .unwrap_or_else(|e| panic!("{through:?}: {e:?}"));
        assert_eq!(out.counts().unwrap(), [3, 10, 8], "{through:?}");
        for v in vertices(&out) {
            assert!(
                v[2].abs() < 1e-6 || (v[2] - 15.0).abs() < 1e-6,
                "{through:?}: {v:?}"
            );
        }
        let (_, out_order) = out.to_record().unwrap();
        for p in [
            [5.0, 0.0, 12.5],
            [-5.0, 0.0, 12.5],
            [5.0, -2.5, 15.0],
            [5.0 * W, 5.0 * W, 15.0],
            [-5.0, -2.5, 15.0],
        ] {
            edge_through(&out, &out_order, p);
        }
    }
}

/// Two plane walls at a right angle (a skin of an L) do not merge into one plane face, and a
/// leg's outer edge does not run on into the curved face: each refused with its reason.
#[test]
fn a_sheet_no_route_fits_is_refused_with_its_reason() {
    let (walls, order) = skin(&[
        vec![
            line([0.0, 0.0, 0.0], [5.0, 0.0, 0.0]),
            line([5.0, 0.0, 0.0], [5.0, 5.0, 0.0]),
        ],
        vec![
            line([0.0, 0.0, 10.0], [5.0, 0.0, 10.0]),
            line([5.0, 0.0, 10.0], [5.0, 5.0, 10.0]),
        ],
    ]);
    assert_eq!(walls.counts().unwrap()[0], 2);
    let top = edge_through(&walls, &order, [2.5, 0.0, 10.0]);
    assert_eq!(
        extend_sheet(&walls, &order, top, DISTANCE, Continuation::Natural).err(),
        Some(Error::Unsupported("plane faces that do not merge into one"))
    );

    let (arch, order) = legs_arch();
    let outer = edge_through(&arch, &order, [5.0, -5.0, 5.0]);
    assert!(matches!(
        extend_sheet(&arch, &order, outer, DISTANCE, Continuation::Natural),
        Err(Error::Unsupported(_))
    ));
}

/// `200 pi`: the half cylinder of radius 10, 20 high (pi r h). Ops' tests compute no pi products.
const HALF_CYLINDER_20: f64 = 628.318_530_717_958_6;
/// `230 pi`: the half cylinder of radius 10, 23 high.
const HALF_CYLINDER_23: f64 = 722.566_310_325_652_5;
/// The half cylinder cut by the plane through (0, 0, 15) with normal (0, 0.5, 1), its slanted top
/// moved 5 up across the cylinder: unrolled (s = 10 theta, z up), the top z = 15 - 5 sin(s / 10)
/// over s in [0, 10 pi] and the moved top its parallel curve 5 above, carried on along its end
/// tangents (slope -+1/2) from its ends at s = sqrt 5 and 10 pi - sqrt 5 to the sides. The area
/// under it, `150 pi - 100 + 5 L - 25 atan(1/2) + 12.5`, `L = 20 sqrt(5/4) E(1/5)` the old top's
/// length (33.295836107826...), as `trim_extend::curved`'s test derives it: 538.626888352583.
const SLANTED_GROWN: f64 = 538.626_888_352_582_6;
/// `15 + 2.5 sqrt 5`: the slanted grown top's corners on the sides x = +-10 (y = 0).
const SLANTED_CORNER: f64 = 20.590_169_943_749_473;

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs()
}

/// A wall on the half circle of radius 10 about the z axis, from (10, 0) over (0, 10) to
/// (-10, 0), 20 high: the arc extruded (one cylindrical face), or with `spline` the skin between
/// the arc at z = 0 and at z = 20 (one B-spline face). Cut by the plane sheet with corners
/// `cut`, keeping the part through (0, 10, 1), and its order.
fn half_wall(spline: bool, cut: [[f64; 3]; 4]) -> (Body, Order) {
    let wall = if spline {
        loft(
            &[
                vec![half_circle([0.0, 0.0, 0.0], 10.0)],
                vec![half_circle([0.0, 0.0, 20.0], 10.0)],
            ],
            1,
            false,
        )
        .unwrap()
    } else {
        extrude(
            &[half_circle([0.0, 0.0, 0.0], 10.0)],
            [0.0, 0.0, 1.0],
            20.0,
            0.0,
            DraftCorner::default(),
            false,
        )
        .unwrap()
    };
    assert_eq!(wall.counts().unwrap()[0], 1);
    let sheet = planar_faces(&[
        line(cut[0], cut[1]),
        line(cut[1], cut[2]),
        line(cut[2], cut[3]),
        line(cut[3], cut[0]),
    ])
    .unwrap();
    let kept = trim_sheet(&wall, &sheet, &[[0.0, 10.0, 1.0]]).unwrap();
    let (_, order) = kept.to_record().unwrap();
    (kept, order)
}

/// The plane z = `h`, wide enough to cut the wall.
fn flat_cut(h: f64) -> [[f64; 3]; 4] {
    [
        [-20.0, -20.0, h],
        [20.0, -20.0, h],
        [20.0, 20.0, h],
        [-20.0, 20.0, h],
    ]
}

/// The plane through (0, 0, 15) with normal (0, 0.5, 1): z = 15 - y / 2.
const SLANTED_CUT: [[f64; 3]; 4] = [
    [-20.0, -20.0, 25.0],
    [20.0, -20.0, 25.0],
    [20.0, 20.0, 5.0],
    [-20.0, 20.0, 5.0],
];

/// A cylindrical wall cut flat at z = 15 is a face trimmed within its surface (20 high): its top
/// moved up 5 grows its trim, to the half cylinder 20 high (200 pi), one face of four edges.
/// Cut at 18 and moved up 5 it passes the surface's top: the surface is continued (along its
/// rulings: itself every way), to 23 high (230 pi). The same on the wall as a B-spline skin.
#[test]
fn a_trimmed_curved_face_grows_its_trim_across_its_surface() {
    for spline in [false, true] {
        let (sheet, order) = half_wall(spline, flat_cut(15.0));
        let top = edge_through(&sheet, &order, [0.0, 10.0, 15.0]);
        let out = extend_sheet(&sheet, &order, top, DISTANCE, Continuation::Natural)
            .unwrap_or_else(|e| panic!("{spline}: {e:?}"));
        assert_eq!(out.counts().unwrap(), [1, 4, 4], "{spline}");
        let a = out.area(1e-9).unwrap();
        assert!(rel(a, HALF_CYLINDER_20) < 1e-6, "{spline}: {a}");

        let (sheet, order) = half_wall(spline, flat_cut(18.0));
        let top = edge_through(&sheet, &order, [0.0, 10.0, 18.0]);
        for how in [
            Continuation::Natural,
            Continuation::Tangent,
            Continuation::Curvature,
        ] {
            let out = extend_sheet(&sheet, &order, top, DISTANCE, how)
                .unwrap_or_else(|e| panic!("{spline} {how:?}: {e:?}"));
            assert_eq!(out.counts().unwrap(), [1, 4, 4], "{spline} {how:?}");
            let a = out.area(1e-9).unwrap();
            assert!(rel(a, HALF_CYLINDER_23) < 1e-6, "{spline} {how:?}: {a}");
            for x in [10.0, -10.0] {
                assert!(has_vertex(&out, [x, 0.0, 23.0]), "{spline} {how:?}: {x}");
            }
        }
    }
}

/// The issue's wall (#30989): cut at a slant, its top moved up 5 across the cylinder, in every
/// continuity (the surface left only along its rulings, where it is itself): the area derived
/// in closed form, the moved top carried on to the sides at z = 15 + 2.5 sqrt 5, one face.
/// Moved 25, the top's ends (sloping at atan(1/2) unrolled) go round the axis
/// 25 sin(atan(1/2)) = 11.2, past the half cylinder's continuation (a quarter of its open
/// turn, 5 pi / 2 = 7.85): refused with the kernel's reason (the fold past the top's radius of
/// curvature, 20, is the kernel's own test on a whole cylinder).
#[test]
fn a_slanted_trim_of_a_cylinder_grows_up_it() {
    let (sheet, order) = half_wall(false, SLANTED_CUT);
    let top = edge_through(&sheet, &order, [0.0, 10.0, 10.0]);
    for how in [
        Continuation::Natural,
        Continuation::Tangent,
        Continuation::Curvature,
    ] {
        let out = extend_sheet(&sheet, &order, top, DISTANCE, how)
            .unwrap_or_else(|e| panic!("{how:?}: {e:?}"));
        assert_eq!(out.counts().unwrap()[0], 1, "{how:?}");
        let a = out.area(1e-9).unwrap();
        assert!(rel(a, SLANTED_GROWN) < 1e-6, "{how:?}: {a}");
        for x in [10.0, -10.0] {
            assert!(has_vertex(&out, [x, 0.0, SLANTED_CORNER]), "{how:?}: {x}");
        }
    }
    match extend_sheet(&sheet, &order, top, 25.0, Continuation::Natural) {
        Err(Error::Refused { reason, .. }) => {
            assert!(reason.contains("leaves the surface"), "{reason}");
        }
        other => panic!("{other:?}"),
    }
    // a distance within the body's tolerance moves nothing
    for d in [1e-9, f64::MIN_POSITIVE] {
        assert_eq!(
            extend_sheet(&sheet, &order, top, d, Continuation::Natural).err(),
            Some(Error::NoEffect),
            "{d:e}"
        );
    }
}

/// A face on a procedural blend (a variable round's: 2 to 5 along the block's edge at x = 10,
/// z = 30, from y = 0), grown 1 past its rail on the block's top (z = 30) by the curved trim
/// extension. Its net only approximates the definition it evaluates by, so the moved edge's
/// distance from it is not enclosed: the edge is taken on its measured gaps, as before the bound
/// (and counted unproved), so the face still grows, or is refused with a reason of its own, never
/// as an edge proved off the surface.
#[test]
fn a_procedural_blend_face_grows_past_its_top_rail() {
    use solidcore::surface::extend::Continuity;
    use solidcore::surface::surface::SurfaceKind;
    use solidcore::topology::brep::trim_extend::curved::extend_trim_on_surface;
    use solidcore::topology::face::p4 as face_p4;
    use solidcore::SolidError;
    use solidcore_ops::{fillet_variable, make_box};

    common::all_fixes();
    let b = make_box([0.0; 3], [10.0, 20.0, 30.0]).unwrap();
    let e = common::edge_at(&b, [10.0, 10.0, 30.0]);
    let start = common::vertex_at(&b, [10.0, 0.0, 30.0]);
    // a law of two linear pieces, 2 to 4 to 5: a linear one between planes is built as its
    // cone, which leaves no procedural face
    fillet_variable(
        &b,
        e,
        start,
        1,
        &[0.0, 0.0, 0.5, 1.0, 1.0],
        &[2.0, 4.0, 5.0],
    )
    .unwrap();
    let (record, _) = b.to_record().unwrap();
    let mut k = solidcore::kernel::Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        ..solidcore::kernel::Kernel::default()
    };
    let (made, _) = solidcore_convert::brep::to_kernel(&mut k, &record, true).unwrap();
    let blend = *made
        .face_list()
        .iter()
        .find(|&&f| {
            made.face(f)
                .unwrap()
                .surface
                .as_ref()
                .is_some_and(|s| matches!(s.kind(), SurfaceKind::ProceduralBlend(_)))
        })
        .expect("the variable round keeps its definition");
    // the rail on the top z = 30: the outer loop's edge with both ends there
    let end = face_p4::edges(&made, blend, None, true, None)
        .unwrap()
        .into_iter()
        .find(|&e| {
            made.edge(e)
                .unwrap()
                .vertices
                .iter()
                .all(|&v| (made.vertex(v).unwrap().point.z - 30.0).abs() < 1e-6)
        })
        .expect("the round's rail on the top");
    match extend_trim_on_surface(&mut k, &made, blend, end, 1.0, Continuity::Natural) {
        Ok(_) => {}
        Err(SolidError::Unsupported { reason, .. }) => {
            assert!(!reason.contains("moved edge proved"), "{reason}");
        }
        Err(e) => assert!(
            matches!(
                e,
                SolidError::InvalidInput { .. } | SolidError::NotConverged { .. }
            ),
            "{e:?}"
        ),
    }
    assert!(k.work_counters.moved_edges_unproved() > 0);
}
