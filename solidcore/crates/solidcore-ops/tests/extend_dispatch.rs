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

use solidcore_ops::eval_curve::ExactCurve;
use solidcore_ops::extend::{
    extend_sheet, extend_sheet_measured, side_is_uniform, Continuation, ExtendNote, ExtendRefusal,
    Measure, FLAT_RUN_OFF_OF_A_TRIMMED_EDGE,
};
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

/// The quarter ellipse (10 cos t, 6 sin t) at z = 0: a quarter circle stretched, so its weights.
fn quarter_ellipse() -> Curve {
    quarter([10.0, 0.0], [10.0, 6.0], [0.0, 6.0], 0.0)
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
/// Moved 25, the top is past its radius of curvature, 20 at its middle (unrolled it is
/// z = 15 - 5 sin(s / 10)): the offset folds, so the top goes up the rulings instead, 25 along
/// each, whichever measure is asked, and the note says so with the kernel's reason and no distance.
/// The surface runs on along its rulings for that, however little of its turn is left open round
/// the axis. The strip added is 10 pi by 25.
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
    let was = sheet.area(1e-9).unwrap();
    for measure in [Measure::AllAlong, Measure::AtMiddle] {
        let natural = Continuation::Natural;
        let (out, note) = extend_sheet_measured(&sheet, &order, top, 25.0, natural, measure)
            .unwrap_or_else(|e| panic!("{measure:?}: {e:?}"));
        assert_eq!(
            note,
            Some(ExtendNote::MiddleOnly {
                uniform_up_to: None,
                why: Error::TooFar {
                    largest: None,
                    why: ExtendRefusal::Folds,
                },
            }),
            "{measure:?}"
        );
        let a = out.area(1e-9).unwrap();
        assert!(rel(a, was + 250.0 * PI) < 1e-6, "{measure:?}: {a}");
        for x in [10.0, -10.0] {
            assert!(has_vertex(&out, [x, 0.0, 40.0]), "{measure:?}: {x}");
        }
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

/// A quarter of an ellipse extruded, its slanted top moved far up it. The wall stands 20 high on
/// (10 cos t, 6 sin t), t from 0 to 90 degrees, cut at z = 14 + 0.3 x. Unrolled (s the length along
/// the ellipse, s' = f = sqrt(100 sin^2 t + 36 cos^2 t), 12.763499431699 in all) the top is
/// z = 14 + 3 cos t, of slope p = -3 sin t / f, which only falls the steeper along s: it bends away
/// from the side it moves to, so its offset never folds. Moved by d it is the curve
/// S = s - d p / sqrt(1 + p^2), Z = z + d / sqrt(1 + p^2). At t = 0 it ends on the side x = 10, at
/// z = 17 + d; at the other end it runs past the side x = 0 and is cut there, at the t where
/// S = 12.763499431699. The area is the integral of Z dS up to that t. Both by Simpson's rule.
///
/// The 20 are why the surface goes as far as it can along each of its directions: it does not run
/// on round the ellipse by the three times 20 asked of it, and held to the same along its rulings
/// it ended below z = 37.
#[test]
fn a_slanted_top_of_an_elliptic_wall_goes_up_past_what_is_left_round_it() {
    let wall = extrude(
        &[quarter_ellipse()],
        [0.0, 0.0, 1.0],
        20.0,
        0.0,
        DraftCorner::default(),
        false,
    )
    .unwrap();
    let cut = planar_faces(&[
        line([-20.0, -20.0, 8.0], [20.0, -20.0, 20.0]),
        line([20.0, -20.0, 20.0], [20.0, 20.0, 20.0]),
        line([20.0, 20.0, 20.0], [-20.0, 20.0, 8.0]),
        line([-20.0, 20.0, 8.0], [-20.0, -20.0, 8.0]),
    ])
    .unwrap();
    let sheet = trim_sheet(&wall, &cut, &[[10.0 * W, 6.0 * W, 1.0]]).unwrap();
    let (_, order) = sheet.to_record().unwrap();
    let top = edge_where(&sheet, |p| p[2] > 13.0);
    for (d, area, end) in [
        (14.0, 384.361_829_817_528, 28.604_513_723_647),
        (20.0, 462.420_645_043_285, 34.845_465_465_663),
    ] {
        let natural = Continuation::Natural;
        let (out, note) = extend_sheet_measured(&sheet, &order, top, d, natural, Measure::AllAlong)
            .unwrap_or_else(|e| panic!("{d}: {e:?}"));
        assert_eq!(note, None, "{d}");
        assert_eq!(out.counts().unwrap(), [1, 4, 4], "{d}");
        let a = out.area(1e-9).unwrap();
        assert!(rel(a, area) < 1e-6, "{d}: {a}");
        for p in [[10.0, 0.0, 17.0 + d], [0.0, 6.0, end]] {
            assert!(has_vertex(&out, p), "{d}: {p:?} {:?}", vertices(&out));
        }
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
    fillet_variable(&b, e, start, 1, &[0.0, 0.0, 1.0, 1.0], &[2.0, 5.0]).unwrap();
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
                SolidError::InvalidInput { .. }
                    | SolidError::NotConverged { .. }
                    | SolidError::ExtendRefused { .. }
            ),
            "{e:?}"
        ),
    }
    assert!(k.work_counters.moved_edges_unproved() > 0);
}

/// Every continuation.
const HOWS: [Continuation; 3] = [
    Continuation::Natural,
    Continuation::Tangent,
    Continuation::Curvature,
];

/// The cubic Bezier section at `y` through x = 0, 30, 70, 100 with heights `z` (the issue's
/// sections, #32916).
fn wavy(y: f64, z: [f64; 4]) -> Curve {
    Curve::Nurbs {
        degree: 3,
        points: vec![
            [0.0, y, z[0], 1.0],
            [30.0, y, z[1], 1.0],
            [70.0, y, z[2], 1.0],
            [100.0, y, z[3], 1.0],
        ],
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    }
}

/// The issue's loft (#32916): four wavy sections at y = 0, 40, 80, 120, skinned cubic across
/// them: one B-spline face, 100 by 120, whose rows across its edge at y = 120 differ (their
/// heights there run 0, 10, -5, 3 along it), and its order.
fn issue_loft() -> (Body, Order) {
    let body = loft(
        &[
            vec![wavy(0.0, [0.0, 0.0, 0.0, 0.0])],
            vec![wavy(40.0, [0.0, 8.0, -4.0, 2.4])],
            vec![wavy(80.0, [0.0, -6.0, 3.0, -1.8])],
            vec![wavy(120.0, [0.0, 10.0, -5.0, 3.0])],
        ],
        3,
        false,
    )
    .unwrap();
    assert_eq!(body.counts().unwrap()[0], 1);
    let (_, order) = body.to_record().unwrap();
    (body, order)
}

/// Points along record edge `e` of `body`: `n + 1` evenly in its parameter.
fn along_edge(body: &Body, e: usize, n: u32) -> Vec<[f64; 3]> {
    let (r, _) = body.to_record().unwrap();
    let edge = &r.edges[e];
    let c = ExactCurve::read(edge.parameters()).unwrap();
    let [t0, t1] = edge.interval;
    (0..=n)
        .map(|i| {
            let p = c
                .point(t0 + (t1 - t0) * f64::from(i) / f64::from(n))
                .unwrap();
            [p.x, p.y, p.z]
        })
        .collect()
}

/// Points along every record edge of `body` whose ends both pass `beyond` (the new far edge,
/// in one piece or several: an offset across the surface is built in pieces), `n + 1` evenly in
/// each one's parameter.
fn along_edges_where(body: &Body, beyond: impl Fn([f64; 3]) -> bool, n: u32) -> Vec<[f64; 3]> {
    let (r, _) = body.to_record().unwrap();
    let found: Vec<usize> = (0..r.edges.len())
        .filter(|&i| {
            r.edges[i]
                .vertices
                .iter()
                .all(|&v| beyond(r.vertices[v as usize].point))
        })
        .collect();
    assert!(!found.is_empty(), "an edge past the old one");
    found
        .into_iter()
        .flat_map(|e| along_edge(body, e, n))
        .collect()
}

/// The straight distance from `p` to the polyline `line`.
#[allow(clippy::disallowed_methods, reason = "the test's own measure: a root")]
fn to_polyline(p: [f64; 3], line: &[[f64; 3]]) -> f64 {
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    line.windows(2)
        .map(|w| {
            let (d, q) = (sub(w[1], w[0]), sub(p, w[0]));
            let t = (dot(q, d) / dot(d, d)).clamp(0.0, 1.0);
            let f = sub(q, [d[0] * t, d[1] * t, d[2] * t]);
            dot(f, f).sqrt()
        })
        .fold(f64::INFINITY, f64::min)
}

/// [`to_polyline`] where the nearest point of `line` is within it, not one of its ends: a point
/// past an end of the old edge (where the far edge runs on to meet a side carried along its own
/// tangent) lies farther than the distance from the edge, by the side's slant, as it should.
#[allow(clippy::disallowed_methods, reason = "the test's own measure: a root")]
fn to_polyline_within(p: [f64; 3], line: &[[f64; 3]]) -> Option<f64> {
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let last = line.len().checked_sub(2)?;
    let (i, t, at) = line
        .windows(2)
        .enumerate()
        .map(|(i, w)| {
            let (d, q) = (sub(w[1], w[0]), sub(p, w[0]));
            let t = (dot(q, d) / dot(d, d)).clamp(0.0, 1.0);
            let f = sub(q, [d[0] * t, d[1] * t, d[2] * t]);
            (i, t, dot(f, f).sqrt())
        })
        .min_by(|a, b| a.2.total_cmp(&b.2))?;
    let at_an_end = (i == 0 && t == 0.0) || (i == last && t == 1.0);
    (!at_an_end).then_some(at)
}

/// Every point of `far` whose nearest point of the polyline `old` is within it lies `d` from
/// it, or short of it by at most 2 % (the chord against the path across the surface: see
/// [`a_lofted_sheet_is_extended_the_distance_all_along_its_edge`]). Every other point is past an
/// end of the old edge, where the far edge runs on to meet a side (built in its own piece, so
/// it may hold many of the points): it lies the distance from that end, short of it by at most
/// 2 % or past it by at most 1 % (the side's slant). At least half the points are within the
/// old edge. `label` names the case.
#[allow(clippy::disallowed_methods, reason = "the test's own measure: a root")]
fn far_is_the_distance(far: &[[f64; 3]], old: &[[f64; 3]], d: f64, label: &str) {
    let measured: Vec<(f64, [f64; 3])> = far
        .iter()
        .filter_map(|&p| to_polyline_within(p, old).map(|at| (at, p)))
        .collect();
    assert!(
        2 * measured.len() >= far.len(),
        "{label}: {} of {}",
        measured.len(),
        far.len()
    );
    let ends = [old[0], old[old.len() - 1]];
    let to = |a: [f64; 3], b: [f64; 3]| {
        ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
    };
    for &p in far
        .iter()
        .filter(|&&p| to_polyline_within(p, old).is_none())
    {
        let at = to(p, ends[0]).min(to(p, ends[1]));
        assert!(
            at <= d * 1.01 && at >= 0.98 * d,
            "{label}: {at} from an end at {p:?}"
        );
    }
    for (at, p) in measured {
        assert!(
            at <= d * (1.0 + 1e-6) && at >= 0.98 * d,
            "{label}: {at} at {p:?}"
        );
    }
}

/// The issue's loft (#32916), its edge at y = 120 extended 10 and 20 in every continuation:
/// every point of the new edge lies the distance from the old edge across the surface, with no
/// note (Tangent, and Curvature at some distances, fell back to the middle extension until the
/// geodesics that start on the continuation's seam read the surface they run into: #37096).
/// Measured
/// here independently, straight: the chord to the old edge is no longer than the path across
/// the surface (`<= d`; where the nearest point of the old edge is within it, not an end: the far
/// edge runs on past an end to meet the side, carried along its own tangent), and short of it by
/// about `(kappa d)^2 / 24` of it, the surface's continuation bending by `kappa` up to about
/// 0.024 a mm across the side: 0.96 % at 20 at most, so within 2 % below (the rows' own chords, worked out from the sections' cubic in y,
/// are within 0.3 %). Measured at the middle, as before (and as the faces of a sheet grown one
/// by one still are), the far edge is the distance there only: the middle row (heights 0, 1.8,
/// -1.35, 2.25 at y = 0, 40, 80, 120, sloping 0.27 at 120) reaches 20 across at y = 138.6, so
/// the flat row at x = 0, every row's y the same, lies 18.6 from the old edge.
#[test]
fn a_lofted_sheet_is_extended_the_distance_all_along_its_edge() {
    let (sheet, order) = issue_loft();
    let edge = edge_through(&sheet, &order, [50.0, 120.0, 2.25]);
    let old = along_edge(&sheet, edge, 4000);
    let far_of = |out: &Body| along_edges_where(out, |p| p[1] > 121.0, 40);
    for d in [10.0, 20.0] {
        for how in HOWS.into_iter().chain([Continuation::Ruled]) {
            let (out, note) =
                extend_sheet_measured(&sheet, &order, edge, d, how, Measure::AllAlong)
                    .unwrap_or_else(|e| panic!("{d} {how:?}: {e:?}"));
            assert_eq!(out.counts().unwrap()[0], 1, "{d} {how:?}");
            assert_eq!(note, None, "{d} {how:?}");
            far_is_the_distance(&far_of(&out), &old, d, &format!("{d} {how:?}"));
            // extend_sheet asks all along
            let plain = extend_sheet(&sheet, &order, edge, d, how).unwrap();
            assert_eq!(plain.to_record().unwrap().0, out.to_record().unwrap().0);
            // and so is the first of several sides, which is still all of a side of the box
            let its_side = Measure::AllAlongItsSide;
            let (out, note) =
                extend_sheet_measured(&sheet, &order, edge, d, how, its_side).unwrap();
            assert_eq!(note, None, "{d} {how:?}, its side");
            far_is_the_distance(&far_of(&out), &old, d, &format!("{d} {how:?}, its side"));
        }
    }
    let (out, note) = extend_sheet_measured(
        &sheet,
        &order,
        edge,
        20.0,
        Continuation::Natural,
        Measure::AtMiddle,
    )
    .unwrap();
    assert_eq!(note, None);
    let at: Vec<f64> = far_of(&out).iter().map(|&p| to_polyline(p, &old)).collect();
    // at the middle 20, but 18.6 at the flat row (the issue measured up to 41.75 on its own
    // sections)
    assert!(at.iter().any(|&a| a < 19.5), "{at:?}");
}

/// The issue's loft (#32916) extended 10 past y = 120, then 10 past y = 0, flat both times. The
/// first grows the trim, so the face is no longer its surface's whole box and a flat run-off of
/// any edge is refused: where the surface goes on past an edge it bends. Past y = 0, a side of the
/// box before the first extension, it does not go on but flat: said to be such a side
/// ([`Measure::AllAlongItsSide`]) it grows its trim too, every point of its new edge the distance
/// from the old one.
#[test]
fn a_second_side_runs_off_flat_past_what_was_a_side_of_the_box() {
    let (sheet, order) = issue_loft();
    let far = edge_through(&sheet, &order, [50.0, 120.0, 2.25]);
    let how = Continuation::Ruled;
    let (first, note) =
        extend_sheet_measured(&sheet, &order, far, 10.0, how, Measure::AllAlong).unwrap();
    assert_eq!(note, None);
    let (_, order) = first.to_record().unwrap();
    let near = edge_through(&first, &order, [50.0, 0.0, 0.0]);
    let old = along_edge(&first, near, 4000);
    let second = |m| extend_sheet_measured(&first, &order, near, 10.0, how, m);
    assert_eq!(
        second(Measure::AllAlong).err(),
        Some(Error::Unsupported(FLAT_RUN_OFF_OF_A_TRIMMED_EDGE))
    );
    let (out, note) = second(Measure::AllAlongItsSide).unwrap();
    assert_eq!(note, None);
    assert_eq!(out.counts().unwrap()[0], 1);
    far_is_the_distance(
        &along_edges_where(&out, |p| p[1] < -1.0, 40),
        &old,
        10.0,
        "y = 0 after y = 120",
    );
}

/// Whether one step of the surface is one distance all along a side is told before anything is
/// built: a cylinder up its axis, not a loft whose rows differ. An edge that is not all of a side
/// of its surface's box (the top of a wall cut flat below its surface's) and a plane's are neither.
#[test]
fn a_side_says_whether_one_step_extends_it_alike() {
    let how = Continuation::Natural;
    let wall = extrude(
        &[half_circle([0.0, 0.0, 0.0], 10.0)],
        [0.0, 0.0, 1.0],
        20.0,
        0.0,
        DraftCorner::default(),
        false,
    )
    .unwrap();
    let (_, order) = wall.to_record().unwrap();
    let top = edge_through(&wall, &order, [0.0, 10.0, 20.0]);
    assert_eq!(side_is_uniform(&wall, &order, top, how), Ok(Some(true)));
    let (loft, order) = issue_loft();
    let far = edge_through(&loft, &order, [50.0, 120.0, 2.25]);
    assert_eq!(side_is_uniform(&loft, &order, far, how), Ok(Some(false)));
    assert_eq!(
        side_is_uniform(&loft, &order, 99, how),
        Err(Error::Argument)
    );
    let (cut, order) = half_wall(true, flat_cut(15.0));
    let top = edge_through(&cut, &order, [0.0, 10.0, 15.0]);
    assert_eq!(side_is_uniform(&cut, &order, top, how), Ok(None));
    let plane = planar_faces(&[
        line([0.0, 0.0, 0.0], [9.0, 0.0, 0.0]),
        line([9.0, 0.0, 0.0], [9.0, 8.0, 0.0]),
        line([9.0, 8.0, 0.0], [0.0, 8.0, 0.0]),
        line([0.0, 8.0, 0.0], [0.0, 0.0, 0.0]),
    ])
    .unwrap();
    let (_, order) = plane.to_record().unwrap();
    let side = edge_through(&plane, &order, [9.0, 4.0, 0.0]);
    assert_eq!(side_is_uniform(&plane, &order, side, how), Ok(None));
}

/// The cubic section at `y` with the simple interior knots `knots` (twice differentiable there,
/// its third derivative jumping) and heights `z` at x = 0, 15, 35, 65, 85, 100 (its net).
fn knotted_wavy(y: f64, knots: [f64; 2], z: [f64; 6]) -> Curve {
    let x = [0.0, 15.0, 35.0, 65.0, 85.0, 100.0];
    Curve::Nurbs {
        degree: 3,
        points: (0..6).map(|i| [x[i], y, z[i], 1.0]).collect(),
        knots: vec![0.0, 0.0, 0.0, 0.0, knots[0], knots[1], 1.0, 1.0, 1.0, 1.0],
    }
}

/// The issue's sheet as the issue made it (#32916): lofted through fit-point sections, cubic
/// splines with simple interior knots, each section's a little apart from the others' (the
/// issue's own merge to 0.2985, 0.2989, 0.2993, 0.6058, 0.6100, 0.6150). Skinned cubic: one
/// B-spline face, 100 by 120, with C2 knot lines across its edge at y = 120, and its order.
fn knotted_loft() -> (Body, Order) {
    let body = loft(
        &[
            vec![knotted_wavy(0.0, [0.3, 0.6], [0.0; 6])],
            vec![knotted_wavy(
                40.0,
                [0.2985, 0.6058],
                [0.0, 4.0, 8.0, -4.0, 1.0, 2.4],
            )],
            vec![knotted_wavy(
                80.0,
                [0.2989, 0.61],
                [0.0, -3.0, -6.0, 3.0, 1.0, -1.8],
            )],
            vec![knotted_wavy(
                120.0,
                [0.2993, 0.615],
                [0.0, 5.0, 10.0, -5.0, 0.0, 3.0],
            )],
        ],
        3,
        false,
    )
    .unwrap();
    assert_eq!(body.counts().unwrap()[0], 1);
    let (_, order) = body.to_record().unwrap();
    (body, order)
}

/// The record edge of `body` whose ends both pass `at`.
fn edge_where(body: &Body, at: impl Fn([f64; 3]) -> bool) -> usize {
    let (r, _) = body.to_record().unwrap();
    (0..r.edges.len())
        .find(|&i| {
            r.edges[i]
                .vertices
                .iter()
                .all(|&v| at(r.vertices[v as usize].point))
        })
        .expect("an edge there")
}

/// [`knotted_loft`]'s edge at y = 120 extended 10 and 20 every way, and 3 Natural: built all along
/// (#32916), no note, every point of the new edge the distance from the old one (measured as for
/// [`a_lofted_sheet_is_extended_the_distance_all_along_its_edge`]). The edge's offset across
/// the surface was fitted in one piece between the edge's knots where it is at most once
/// differentiable, and an interpolating cubic converges too slowly across a jump in the third
/// derivative (on the issue's sheet still 1.1e-5 off at 1025 stations, against a tenth of the
/// tolerance): the edge was extended at its middle only, with a note. Split at every knot it is
/// built, and so are Tangent and Curvature, whose geodesics start on the continuation's seam with
/// the surface (#37096). The fit gets stations until the quarter points of its spans are within the
/// tolerance as well as the middles: 3 Natural and 10 Curvature were refused where the middles
/// were within it first, the offset less smooth where its geodesics end on a knot line.
#[test]
fn a_fit_point_loft_is_extended_the_distance_across_its_knot_lines() {
    let (sheet, order) = knotted_loft();
    let edge = edge_where(&sheet, |p| (p[1] - 120.0).abs() < 1e-9);
    let old = along_edge(&sheet, edge, 4000);
    let far_of = |out: &Body| along_edges_where(out, |p| p[1] > 121.0, 40);
    let every = [10.0, 20.0].into_iter().flat_map(|d| {
        let ways = HOWS.into_iter().chain([Continuation::Ruled]);
        ways.map(move |how| (d, how))
    });
    for (d, how) in every.chain([(3.0, Continuation::Natural)]) {
        let (out, note) = extend_sheet_measured(&sheet, &order, edge, d, how, Measure::AllAlong)
            .unwrap_or_else(|e| panic!("{d} {how:?}: {e:?}"));
        assert_eq!(out.counts().unwrap()[0], 1, "{d} {how:?}");
        assert_eq!(note, None, "{d} {how:?}");
        far_is_the_distance(&far_of(&out), &old, d, &format!("{d} {how:?}"));
    }
}

/// A cone as a loft (#32916): the quarter circles of radius 10 at z = 0 and 5 at z = 10 about
/// the z axis, skinned: one B-spline face on the cone whose apex is (0, 0, 20). Its straight
/// edge at 90 degrees extended 2 round the axis: the cone unrolls flat (half angle
/// `asin(1/sqrt 5)`, a point at slant `rho` from the apex and angle `theta` round it lies at
/// `rho sin(theta / sqrt 5)` from the edge's line, unrolled), so every point of the new edge
/// lies 2 from it there. Measured at the middle (radius 7.5) the turn is 2 / 7.5 radians:
/// 22.36 sin(0.2667 / sqrt 5) = 2.66 from the line at the bottom.
#[test]
#[allow(
    clippy::disallowed_methods,
    reason = "the test's closed form: roots and angles"
)]
fn a_cone_is_extended_round_its_axis_the_distance_from_its_line() {
    let (sheet, order) = skin(&[
        vec![quarter([10.0, 0.0], [10.0, 10.0], [0.0, 10.0], 0.0)],
        vec![quarter([5.0, 0.0], [5.0, 5.0], [0.0, 5.0], 10.0)],
    ]);
    let edge = edge_through(&sheet, &order, [0.0, 7.5, 5.0]);
    // the distance from the edge's line, unrolled
    let unrolled = |p: [f64; 3]| {
        let r = (p[0] * p[0] + p[1] * p[1]).sqrt();
        let rho = (r * r + (20.0 - p[2]) * (20.0 - p[2])).sqrt();
        let theta = solidcore::math::det::atan2(p[1], p[0]) - PI / 2.0;
        rho * solidcore::math::det::sin(theta / 5.0_f64.sqrt())
    };
    // Natural and Curvature continue the cone as itself; Tangent mirrors each control row
    // normal to its last leg, which leaves the cone, so the closed form is not its
    for how in [Continuation::Natural, Continuation::Curvature] {
        let (out, note) = extend_sheet_measured(&sheet, &order, edge, 2.0, how, Measure::AllAlong)
            .unwrap_or_else(|e| panic!("{how:?}: {e:?}"));
        assert_eq!(note, None, "{how:?}");
        for p in along_edges_where(&out, |p| p[0] < -0.1, 20) {
            let at = unrolled(p);
            assert!((at - 2.0).abs() < 1e-5, "{how:?}: {at} at {p:?}");
        }
    }
    let out = extend_sheet_measured(
        &sheet,
        &order,
        edge,
        2.0,
        Continuation::Natural,
        Measure::AtMiddle,
    )
    .unwrap()
    .0;
    let bottom = along_edges_where(&out, |p| p[0] < -0.1, 20)
        .into_iter()
        .find(|p| p[2].abs() < 1e-6)
        .expect("the far edge's bottom end");
    assert!(unrolled(bottom) > 2.5, "{bottom:?}");
}

/// Where one step is one distance all along the side (#32916), the surface grows past it as
/// before, bit for bit, measured all along or at the middle: a half cylinder up its axis and
/// round it, and the parabola z = x^2 / 40, x from 0 to 20, skinned between y = 0 and y = 30
/// (a B-spline whose rows are translates), continued 5 past x = 20 along itself, to the x where
/// its arc length from 20 is 5 (23.388) and the area 30 times its arc length from 0
/// (838.676).
#[test]
fn a_side_one_step_extends_all_along_grows_its_surface_as_before() {
    let cylinder = extrude(
        &[half_circle([0.0, 0.0, 0.0], 10.0)],
        [0.0, 0.0, 1.0],
        20.0,
        0.0,
        DraftCorner::default(),
        false,
    )
    .unwrap();
    let (_, cyl_order) = cylinder.to_record().unwrap();
    let parabola = |y: f64| Curve::Nurbs {
        degree: 2,
        points: vec![
            [0.0, y, 0.0, 1.0],
            [10.0, y, 0.0, 1.0],
            [20.0, y, 10.0, 1.0],
        ],
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
    };
    let (para, para_order) = skin(&[vec![parabola(0.0)], vec![parabola(30.0)]]);
    let cases = [
        (&cylinder, &cyl_order, [0.0, 10.0, 20.0]),
        (&cylinder, &cyl_order, [10.0, 0.0, 10.0]),
        (&para, &para_order, [20.0, 15.0, 10.0]),
        (&para, &para_order, [10.0, 30.0, 2.5]),
    ];
    for (sheet, order, p) in cases {
        let edge = edge_through(sheet, order, p);
        for how in HOWS {
            let (along, note) =
                extend_sheet_measured(sheet, order, edge, 5.0, how, Measure::AllAlong)
                    .unwrap_or_else(|e| panic!("{p:?} {how:?}: {e:?}"));
            assert_eq!(note, None);
            let (middle, _) =
                extend_sheet_measured(sheet, order, edge, 5.0, how, Measure::AtMiddle).unwrap();
            assert_eq!(
                along.to_record().unwrap().0,
                middle.to_record().unwrap().0,
                "{p:?} {how:?}"
            );
        }
    }
    let edge = edge_through(&para, &para_order, [20.0, 15.0, 10.0]);
    let out = extend_sheet(&para, &para_order, edge, 5.0, Continuation::Natural).unwrap();
    assert!(rel(out.area(1e-9).unwrap(), 838.676_144_817_791_2) < 1e-6);
    assert!(has_vertex(
        &out,
        [23.388_225_855_808_73, 0.0, 13.675_227_717_058]
    ));
}

/// Where the offset across the surface cannot be built, the surface grows as before, said so
/// (#32916): a sheet ruled from the line y = 0, z = 0 (x from 10 to 20) to the quarter circle at
/// z = 5 about (10, 30) of radius 10 from (10, 20) to (20, 30), bulging into the sheet (one
/// span: a half circle's double knot would skin two faces). Its curved edge moved 20 outward
/// runs past the circle's centre (radius 10): its offset cannot be built (its geodesics leave
/// the continued surface, or the offset folds over itself). Measured all along, the sheet grows
/// as measured at the middle, bit for bit, with the note, which keeps the offset route's
/// refusal; nothing that
/// builds at the middle is refused. A distance within the body's tolerance, whose offset is not
/// measured, builds as at the middle too, said ([`Error::NoEffect`] in the note), or is refused
/// as at the middle.
#[test]
fn an_offset_that_cannot_be_built_keeps_the_middle_extension_and_says_so() {
    let line = line([10.0, 0.0, 0.0], [20.0, 0.0, 0.0]);
    let quarter = Curve::Nurbs {
        degree: 2,
        points: vec![
            [10.0, 20.0, 5.0, 1.0],
            [20.0, 20.0, 5.0, W],
            [20.0, 30.0, 5.0, 1.0],
        ],
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
    };
    let (sheet, order) = skin(&[vec![line], vec![quarter]]);
    assert_eq!(sheet.counts().unwrap()[0], 1);
    // the quarter circle's middle, 45° round from (10, 20)
    let edge = edge_through(&sheet, &order, [10.0 + 10.0 * W, 30.0 - 10.0 * W, 5.0]);
    let (along, note) = extend_sheet_measured(
        &sheet,
        &order,
        edge,
        20.0,
        Continuation::Natural,
        Measure::AllAlong,
    )
    .unwrap();
    // the note keeps the offset route's refusal, typed, in the kernel's words
    match &note {
        Some(ExtendNote::MiddleOnly {
            why: Error::Refused { reason, .. },
            ..
        }) => assert!(
            reason.contains("folds over itself") || reason.contains("leaves the surface"),
            "{reason}"
        ),
        // the same refusal typed as too far, with the distance the offset builds to (#32982)
        Some(ExtendNote::MiddleOnly {
            why: Error::TooFar { largest, .. },
            uniform_up_to,
        }) => assert_eq!(largest, uniform_up_to),
        other => panic!("{other:?}"),
    }
    let (middle, _) = extend_sheet_measured(
        &sheet,
        &order,
        edge,
        20.0,
        Continuation::Natural,
        Measure::AtMiddle,
    )
    .unwrap();
    assert_eq!(along.to_record().unwrap().0, middle.to_record().unwrap().0);

    let (sheet, order) = issue_loft();
    let edge = edge_through(&sheet, &order, [50.0, 120.0, 2.25]);
    for d in [1e-9, f64::MIN_POSITIVE] {
        let r = |m| {
            extend_sheet_measured(&sheet, &order, edge, d, Continuation::Natural, m)
                .map(|(b, note)| (b.to_record().unwrap().0, note))
        };
        let (along, middle) = (r(Measure::AllAlong), r(Measure::AtMiddle));
        match (along, middle) {
            // built as at the middle, and said: the offset is not measured below the tolerance
            (Ok((along, note)), Ok((middle, None))) => {
                assert_eq!(along, middle, "{d:e}");
                assert!(
                    matches!(
                        note,
                        Some(ExtendNote::MiddleOnly {
                            uniform_up_to: None,
                            why: Error::NoEffect,
                        })
                    ),
                    "{d:e}: {note:?}"
                );
            }
            // or refused as at the middle
            (along, middle) => assert_eq!(along, middle, "{d:e}"),
        }
    }
}
