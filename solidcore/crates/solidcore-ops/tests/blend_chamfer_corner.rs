//! SolidCraft #14244, the kernel half: where chamfers meet at a corner, ops builds the mitre
//! (what it always built) or, asked, the chamfered corner: the kernel's Facet, the plane through
//! the chamfers' rail crossings. Closed forms on a box corner and a pyramid's apex.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::float_arithmetic,
    clippy::disallowed_methods
)] // test: the pyramid's setback is a square root
use solidcore::math::det;

mod common;

use common::{all_fixes, built, edge_at, kernel_copy};
use solidcore::boolean::api_brep::{boolean_difference, boolean_intersection, boolean_union};
use solidcore::kernel::Kernel;
use solidcore::math::Point3;
use solidcore::primitive::api_primitives::{create_box, create_cone, create_cylinder};
use solidcore::Brep;
use solidcore_ops::session;
use solidcore_ops::sweep::{extrude, loft_to_point, revolve, Curve, DraftCorner};
use solidcore_ops::{
    blend, blend_ordered, blend_with, chamfer_sides_facing, fill_past_rim_ordered, make_box, shell,
    Blend, BlendOptions, Body, ChamferCorner, ChamferSecond, CheckLevel, Corners, Error, FitKind,
    Order, RimBound,
};

/// The record's edge indices (the order `blend_ordered` reads) of the edges from `a` to `b`, each
/// pair either way round.
fn edges(body: &Body, pairs: &[([f64; 3], [f64; 3])]) -> (Order, Vec<usize>) {
    let (record, order) = body.to_record().unwrap();
    let at = |i: u32, p: [f64; 3]| {
        let q = record.vertices[i as usize].point;
        (q[0] - p[0]).abs() + (q[1] - p[1]).abs() + (q[2] - p[2]).abs() < 1e-9
    };
    let picked = pairs
        .iter()
        .map(|&(a, b)| {
            record
                .edges
                .iter()
                .position(|e| {
                    let [s, t] = e.vertices;
                    (at(s, a) && at(t, b)) || (at(s, b) && at(t, a))
                })
                .unwrap()
        })
        .collect();
    (order, picked)
}

/// The 40 x 30 x 20 box's corner (40, 30, 20): its three edges.
fn box_corner() -> (Body, Order, Vec<usize>) {
    let b = make_box([0.0; 3], [40.0, 30.0, 20.0]).unwrap();
    let c = [40.0, 30.0, 20.0];
    let (order, e) = edges(
        &b,
        &[
            ([0.0, 30.0, 20.0], c),
            ([40.0, 0.0, 20.0], c),
            ([40.0, 30.0, 0.0], c),
        ],
    );
    (b, order, e)
}

fn chamfer(
    body: &Body,
    order: &Order,
    e: &[usize],
    d: f64,
    corner: ChamferCorner,
) -> Result<(), Error> {
    blend_ordered(
        body,
        order,
        Blend::Chamfer,
        e,
        &[d],
        &[],
        Corners::Filled,
        BlendOptions {
            chamfer_corner: corner,
            ..BlendOptions::default()
        },
    )
    .map(|_| ())
}

/// The box's corner chamfered d = 2 on its three edges. In the corner's frame (`u = 40 - x`,
/// `v = 30 - y`, `w = 20 - z`) the chamfers take `v + w < d` along x, `u + w < d` along y and
/// `u + v < d` along z, each a prism `d^2 / 2` times its edge, `45 d^2` in all. Two of them
/// overlap in `int_0^d (d - w)^2 dw = d^3 / 3` (three pairs), all three in `d^3 / 4` (each
/// slice `(d - w)^2`, less `(d - 2 w)^2 / 2` below `w = d / 2`). The mitre, the three chamfers'
/// union, removes `45 d^2 - d^3 + d^3 / 4 = 174` and adds three faces. The Facet cuts the
/// corner by the plane `u + v + w = 2 d` through the crossings `(d, d, 0)`, `(0, d, d)`,
/// `(d, 0, d)`, a triangle of side `d sqrt 2`; it removes the mitre's and the tetrahedron
/// between the mitre point `(d / 2, d / 2, d / 2)` and those crossings, `d^3 / 12`:
/// `174 + 2 / 3`, and adds a fourth face. Asked nothing, ops builds the mitre, as it always did.
#[test]
fn a_box_corner_s_three_chamfers_mitre_or_take_the_facet() {
    all_fixes();
    let d = 2.0_f64;
    let mitre = 45.0 * d * d - 3.0 * d * d * d / 4.0;
    let facet = mitre + d * d * d / 12.0;
    for (corner, removed, faces) in [
        (None, mitre, 9),
        (Some(ChamferCorner::Mitre), mitre, 9),
        (Some(ChamferCorner::Facet), facet, 10),
    ] {
        let (b, order, e) = box_corner();
        let r = match corner {
            Some(c) => chamfer(&b, &order, &e, d, c),
            None => blend_ordered(
                &b,
                &order,
                Blend::Chamfer,
                &e,
                &[d],
                &[],
                Corners::Filled,
                BlendOptions::default(),
            )
            .map(|_| ()),
        };
        r.unwrap();
        let v = b.volume(1e-10).unwrap();
        let want = 24000.0 - removed;
        assert!((v - want).abs() <= 1e-9 * want, "{corner:?}: {v} vs {want}");
        assert_eq!(b.counts().unwrap()[0], faces, "{corner:?}");
    }
}

/// Eight chamfers on a 20 mm cube remove eight prisms of volume 20 * 2^2 / 2.
/// At each top corner, inclusion-exclusion adds back 3 * 2^3 / 3 - 2^3 / 4 = 6.
/// The remaining volume is 8000 - 8 * 40 + 4 * 6 = 7704, with eight added faces.
#[test]
fn top_and_vertical_chamfers_build_in_either_order() {
    all_fixes();
    let top = [
        [10.0, 0.0, 20.0],
        [10.0, 20.0, 20.0],
        [0.0, 10.0, 20.0],
        [20.0, 10.0, 20.0],
    ];
    let vertical = [
        [0.0, 0.0, 9.0],
        [20.0, 0.0, 9.0],
        [0.0, 20.0, 9.0],
        [20.0, 20.0, 9.0],
    ];
    for picks in [&[vertical, top][..], &[top, vertical][..]] {
        let b = make_box([0.0; 3], [20.0; 3]).unwrap();
        for points in picks {
            let picked: Vec<_> = points.iter().map(|&p| edge_at(&b, p)).collect();
            blend(&b, Blend::Chamfer, &picked, &[2.0], &[], Corners::Filled).unwrap();
        }
        assert!(b.check(CheckLevel::All).unwrap().is_valid());
        assert_eq!(b.counts().unwrap(), [14, 36, 24]);
        let v = b.volume(1e-10).unwrap();
        assert!((v - 7704.0).abs() <= 1e-9 * 7704.0, "{v} vs 7704");
    }
}

/// Before the top chamfers meet, each horizontal slice takes four disjoint strips from
/// the vertically chamfered octagon. At width t their area is 4 * (16 t + t^2), so a
/// top setback s removes 32 s^2 + 4 s^3 / 3 from 7840. At s = 1 the short top edges
/// of the vertical chamfers collapse; beyond that size the new chamfers need shared edges.
#[test]
fn top_chamfers_before_the_end_collision_match_the_octagon_slices() {
    all_fixes();
    let vertical = [
        [0.0, 0.0, 9.0],
        [20.0, 0.0, 9.0],
        [0.0, 20.0, 9.0],
        [20.0, 20.0, 9.0],
    ];
    let top = [
        [10.0, 0.0, 20.0],
        [10.0, 20.0, 20.0],
        [0.0, 10.0, 20.0],
        [20.0, 10.0, 20.0],
    ];
    for (s, want, counts) in [
        (0.5, 46991.0 / 6.0, [14, 36, 24]),
        (1.0, 23420.0 / 3.0, [14, 32, 20]),
    ] {
        let b = make_box([0.0; 3], [20.0; 3]).unwrap();
        for (points, distance) in [(vertical, 2.0), (top, s)] {
            let picked: Vec<_> = points.iter().map(|&p| edge_at(&b, p)).collect();
            blend(
                &b,
                Blend::Chamfer,
                &picked,
                &[distance],
                &[],
                Corners::Filled,
            )
            .unwrap();
        }
        assert!(b.check(CheckLevel::All).unwrap().is_valid());
        assert_eq!(b.counts().unwrap(), counts);
        let v = b.volume(1e-10).unwrap();
        assert!((v - want).abs() <= 1e-9 * want, "s={s}: {v} vs {want}");
    }
}

/// The middles of the four top edges of the `l` x `w` x `h` box at the origin.
fn top_edges(l: f64, w: f64, h: f64) -> [[f64; 3]; 4] {
    [
        [l / 2.0, 0.0, h],
        [l, w / 2.0, h],
        [l / 2.0, w, h],
        [0.0, w / 2.0, h],
    ]
}

/// One chamfer call: its edges, each named by a point on it, and one distance for all of them
/// or one each.
type Group<'a> = (&'a [[f64; 3]], &'a [f64]);

/// `b` chamfered one call per group of edges, checked valid: its volume and face count.
fn chamfered(b: &Body, groups: &[Group]) -> (f64, usize) {
    for &(points, sizes) in groups {
        let picked: Vec<_> = points.iter().map(|&p| edge_at(b, p)).collect();
        blend(b, Blend::Chamfer, &picked, sizes, &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{groups:?}: {e:?}"));
    }
    assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{groups:?}");
    (b.volume(1e-10).unwrap(), b.counts().unwrap()[0])
}

/// The `l` x `w` x `h` box at the origin chamfered at `d`, one call per group of edges (each
/// edge named by a point on it), checked valid: its volume and face count.
fn chamfered_box(l: f64, w: f64, h: f64, groups: &[&[[f64; 3]]], d: f64) -> (f64, usize) {
    let b = make_box([0.0; 3], [l, w, h]).unwrap();
    let d = [d];
    let sized: Vec<Group> = groups.iter().map(|&g| (g, &d[..])).collect();
    chamfered(&b, &sized)
}

/// The prism of height `h` over the polygon `corners` (anticlockwise) in z = 0, one side face
/// per side of the polygon.
fn prism(corners: &[[f64; 2]], h: f64) -> Body {
    let n = corners.len();
    let sides: Vec<Curve> = (0..n)
        .map(|i| {
            let (a, b) = (corners[i], corners[(i + 1) % n]);
            Curve::Line {
                start: [a[0], a[1], h],
                end: [b[0], b[1], h],
            }
        })
        .collect();
    extrude(
        &sides,
        [0.0, 0.0, -1.0],
        h,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap()
}

/// What two chamfers of distances `a` and `b` meeting square at a box corner both take:
/// `int_0^s (s - w)(l - w) dw = s^2 (3 l - s) / 6`, `s` the smaller distance and `l` the larger
/// (the `P` of [`a_box_corner_s_unequal_chamfers_mitre_or_take_the_facet`]).
fn pair(a: f64, b: f64) -> f64 {
    let (s, l) = (a.min(b), a.max(b));
    s * s * (3.0 * l - s) / 6.0
}

/// The union's correction at a box corner whose three edges are chamfered at `a`, `b` and `c`,
/// mitred: `-P(s1, s3) - P(s2, s3) - (s1 + s2 - s3)^3 / 12`, the distances sorted, for
/// `s3 < s1 + s2`. Sliced across the edge of `s3`, at depth `w` the other two take a rectangle
/// `(s1 - w)(s2 - w)` (their pair, `P(s1, s2)`), of which the third takes all but the corner
/// triangle past `s1 + s2 - 2 w > s3`; so the three share `P(s1, s2) - (s1 + s2 - s3)^3 / 12`,
/// and inclusion and exclusion leave the above. Equal distances give `-d^3 + d^3 / 4`.
fn corner_of_three(a: f64, b: f64, c: f64) -> f64 {
    let mut s = [a, b, c];
    s.sort_by(f64::total_cmp);
    let k = s[0] + s[1] - s[2];
    -pair(s[0], s[2]) - pair(s[1], s[2]) - k * k * k / 12.0
}

/// What the cube's upright chamfer at (20, 0) of distance `a` and its top chamfers of
/// distances `[front, right, back, left]` take off: five prisms `s^2 / 2` times 20, less the
/// pairs at the three top corners with no upright chamfer, with the corner of three at
/// (20, 0, 20).
fn upright_and_tops_take(a: f64, [f, r, bk, l]: [f64; 4]) -> f64 {
    10.0 * (a * a + f * f + r * r + bk * bk + l * l) - pair(f, l) - pair(l, bk) - pair(bk, r)
        + corner_of_three(f, r, a)
}

/// What chamfers of distance `d` on a box's edges remove, where the edges chamfered have
/// total length `length`, `pairs` pairs of them meet at a corner and `triples` corners have
/// all three edges chamfered, each corner mitred. Each chamfer is a prism `d^2 / 2` times its
/// edge; two meeting at right angles overlap in `int_0^d (d - w)^2 dw = d^3 / 3`, three in
/// `d^3 / 4` (`a_box_corner_s_three_chamfers_mitre_or_take_the_facet`): the union by
/// inclusion and exclusion. Exact for `d` below half the shortest edge.
fn chamfers_take(d: f64, length: f64, pairs: f64, triples: f64) -> f64 {
    d * d * length / 2.0 - pairs * d * d * d / 3.0 + triples * d * d * d / 4.0
}

/// SolidCraft #16831: a 20 mm cube's upright edge chamfered first, then its four top edges.
/// The top chamfers run as a chain from one end of the upright chamfer's short top edge round
/// the top to the other, and the chain's two ends meet across that edge; this was refused
/// with SMLib status 1001. Each order, and all five edges at once, build the same solid: five
/// prisms (length 100), six pairs meeting (three at the corner of three, one at each other
/// top corner) and one corner of three, so `8000 - 50 d^2 + 2 d^3 - d^3 / 4`: 7814 at d = 2,
/// 7951.75 at d = 1, 7597.25 at d = 3, with eleven faces. The top edges picked in another
/// order (which of the two meeting picks is built alone follows the order) build the same.
#[test]
fn top_chamfers_after_one_upright_chamfer_build_as_all_at_once() {
    all_fixes();
    let top = top_edges(20.0, 20.0, 20.0);
    let turned = [top[2], top[1], top[3], top[0]];
    let upright = [[20.0, 0.0, 10.0]];
    let all = [upright[0], top[0], top[1], top[2], top[3]];
    for (d, want) in [(2.0, 7814.0), (1.0, 7951.75), (3.0, 7597.25)] {
        assert!((want - (8000.0 - chamfers_take(d, 100.0, 6.0, 1.0))).abs() <= 1e-12 * want);
        for groups in [
            &[&upright[..], &top[..]][..],
            &[&upright, &turned],
            &[&top, &upright],
            &[&all],
        ] {
            let (v, faces) = chamfered_box(20.0, 20.0, 20.0, groups, d);
            assert!(
                (v - want).abs() <= 1e-9 * want,
                "{groups:?} at {d}: {v} vs {want}"
            );
            assert_eq!(faces, 11, "{groups:?} at {d}");
        }
    }
}

/// The same on a 30 x 20 x 10 box, edges of three lengths: the upright edge at (30, 0), then
/// the four top edges, in either order and all at once. Five prisms of length
/// `30 + 20 + 30 + 20 + 10 = 110`, six pairs and one corner of three as on the cube:
/// `6000 - 220 + 16 - 2 = 5794` at d = 2, eleven faces.
#[test]
fn a_long_box_s_top_chamfers_after_an_upright_chamfer_build_as_all_at_once() {
    all_fixes();
    let top = top_edges(30.0, 20.0, 10.0);
    let upright = [[30.0, 0.0, 5.0]];
    let all = [upright[0], top[0], top[1], top[2], top[3]];
    let want = 6000.0 - chamfers_take(2.0, 110.0, 6.0, 1.0);
    assert!((want - 5794.0).abs() <= 1e-12 * want);
    for groups in [&[&upright[..], &top[..]][..], &[&top, &upright], &[&all]] {
        let (v, faces) = chamfered_box(30.0, 20.0, 10.0, groups, 2.0);
        assert!((v - want).abs() <= 1e-9 * want, "{groups:?}: {v} vs {want}");
        assert_eq!(faces, 11, "{groups:?}");
    }
}

/// One top edge chamfered after the upright edge it meets: the top chamfer ends on the upright
/// chamfer's face, its rail on the top face reaching the far end of that face's short top edge.
/// Two prisms of 40 overlapping in `8 / 3`: `8000 - 80 + 8 / 3 = 23768 / 3`, eight faces, as
/// both at once and in the other order.
#[test]
fn one_top_chamfer_after_the_upright_one_builds_as_both_at_once() {
    all_fixes();
    let top = [[10.0, 0.0, 20.0]];
    let upright = [[20.0, 0.0, 10.0]];
    let both = [upright[0], top[0]];
    let want = 8000.0 - chamfers_take(2.0, 40.0, 1.0, 0.0);
    assert!((want - 23768.0 / 3.0).abs() <= 1e-12 * want);
    for groups in [&[&upright[..], &top[..]][..], &[&top, &upright], &[&both]] {
        let (v, faces) = chamfered_box(20.0, 20.0, 20.0, groups, 2.0);
        assert!((v - want).abs() <= 1e-9 * want, "{groups:?}: {v} vs {want}");
        assert_eq!(faces, 8, "{groups:?}");
    }
}

/// Unequal distances after an earlier chamfer: the upright edge at (20, 0) chamfered at 2, then
/// the top edge along x at 2 on the top face and 1 on the front face. The top chamfer takes
/// `y / 2 + w < 1` (`w = 20 - z`), a prism of `20`; the upright one `u + y < 2`
/// (`u = 20 - x`). They overlap in `int_0^2 (2 - y)(1 - y / 2) dy = 4 / 3`:
/// `8000 - 40 - 20 + 4 / 3 = 23824 / 3`, eight faces.
#[test]
fn a_two_distance_top_chamfer_after_the_upright_one_builds() {
    all_fixes();
    let b = make_box([0.0; 3], [20.0; 3]).unwrap();
    blend(
        &b,
        Blend::Chamfer,
        &[edge_at(&b, [20.0, 0.0, 10.0])],
        &[2.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    let e = [edge_at(&b, [10.0, 0.0, 20.0])];
    chamfer_sides_facing(&b, &e, 2.0, ChamferSecond::Distance(1.0), [0.0, 0.0, 1.0]).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let v = b.volume(1e-10).unwrap();
    let want = 23824.0 / 3.0;
    assert!((v - want).abs() <= 1e-9 * want, "{v} vs {want}");
    assert_eq!(b.counts().unwrap()[0], 8);
}

/// Two upright edges of one side chamfered first, then the four top edges, and all six at
/// once. Six prisms (length 120), two corners of three (three pairs each), two corners of two:
/// `8000 - 240 + 64 / 3 - 4 = 23332 / 3`, twelve faces.
#[test]
fn top_chamfers_after_two_adjacent_upright_chamfers_build_as_all_at_once() {
    all_fixes();
    let top = top_edges(20.0, 20.0, 20.0);
    let upright = [[20.0, 0.0, 10.0], [20.0, 20.0, 10.0]];
    let all = [upright[0], upright[1], top[0], top[1], top[2], top[3]];
    let want = 8000.0 - chamfers_take(2.0, 120.0, 8.0, 2.0);
    assert!((want - 23332.0 / 3.0).abs() <= 1e-12 * want);
    for groups in [&[&upright[..], &top[..]][..], &[&top, &upright], &[&all]] {
        let (v, faces) = chamfered_box(20.0, 20.0, 20.0, groups, 2.0);
        assert!((v - want).abs() <= 1e-9 * want, "{groups:?}: {v} vs {want}");
        assert_eq!(faces, 12, "{groups:?}");
    }
}

/// Three upright edges chamfered first, then the four top edges: the top chamfers' Ends meet
/// across all three upright chamfers, a ring of three, built in three passes. Seven prisms
/// (length 140), three corners of three and one of two (ten pairs):
/// `8000 - 280 + 80 / 3 - 6 = 23222 / 3`, thirteen faces, as all seven at once. The top edges
/// picked in another order (which run takes which pass follows the order) build the same.
#[test]
fn top_chamfers_after_three_upright_chamfers_build_as_all_at_once() {
    all_fixes();
    let top = top_edges(20.0, 20.0, 20.0);
    let turned = [top[2], top[1], top[3], top[0]];
    let upright = [[20.0, 0.0, 10.0], [20.0, 20.0, 10.0], [0.0, 20.0, 10.0]];
    let all = [
        upright[0], upright[1], upright[2], top[0], top[1], top[2], top[3],
    ];
    let want = 8000.0 - chamfers_take(2.0, 140.0, 10.0, 3.0);
    assert!((want - 23222.0 / 3.0).abs() <= 1e-12 * want);
    for groups in [
        &[&upright[..], &top[..]][..],
        &[&upright, &turned],
        &[&top, &upright],
        &[&all],
    ] {
        let (v, faces) = chamfered_box(20.0, 20.0, 20.0, groups, 2.0);
        assert!((v - want).abs() <= 1e-9 * want, "{groups:?}: {v} vs {want}");
        assert_eq!(faces, 13, "{groups:?}");
    }
}

/// A top edge that goes alone onto a corner whose three edges are all chamfered: the cube's
/// upright edge at (20, 0) chamfered first, then in one call the four top edges and the upright
/// edge at (20, 20). The right top edge, picked after the front one, goes alone; its far end
/// lands where the back top chamfer and the upright one at (20, 20) were mitred the pass
/// before. Mirrored: the upright edge at (0, 0) in the call and the front top edge picked last,
/// so it goes alone onto the left top chamfer and that upright one. Both are the solid of
/// [`top_chamfers_after_two_adjacent_upright_chamfers_build_as_all_at_once`]: `23332 / 3`,
/// twelve faces.
#[test]
fn a_top_edge_built_alone_ends_on_a_corner_of_three_chamfers() {
    all_fixes();
    let top = top_edges(20.0, 20.0, 20.0);
    let first = [[20.0, 0.0, 10.0]];
    let want = 8000.0 - chamfers_take(2.0, 120.0, 8.0, 2.0);
    let back_corner = [top[0], top[1], top[2], top[3], [20.0, 20.0, 10.0]];
    let front_corner = [top[1], top[2], top[3], [0.0, 0.0, 10.0], top[0]];
    for second in [&back_corner, &front_corner] {
        let (v, faces) = chamfered_box(20.0, 20.0, 20.0, &[&first, second], 2.0);
        assert!((v - want).abs() <= 1e-9 * want, "{second:?}: {v} vs {want}");
        assert_eq!(faces, 12, "{second:?}");
    }
}

/// The same two calls asked for the Facet corner (#14244). At (20, 20, 20) in `back_corner`
/// (at (0, 0, 20) in `front_corner`) all three edges are in the second call, so that corner is
/// the Facet: the pick that goes alone is the other meeting top edge, whose far corner has an
/// unpicked upright edge, so the corner of three stays in one pass. The corner at (20, 0, 20)
/// meets the first call's chamfer and stays the mitre. So the solid is the Mitre one's less the
/// Facet's tetrahedron `d^3 / 12` ([`a_box_corner_s_three_chamfers_mitre_or_take_the_facet`]):
/// `23332 / 3 - 2 / 3 = 23330 / 3`, and the facet's face: thirteen faces. (Splitting that
/// corner across passes gave the mitred solid, `23332 / 3` with twelve faces.)
#[test]
fn a_facet_corner_of_three_chamfers_is_not_split_across_passes() {
    all_fixes();
    let top = top_edges(20.0, 20.0, 20.0);
    let want = 8000.0 - chamfers_take(2.0, 120.0, 8.0, 2.0) - 8.0 / 12.0;
    assert!((want - 23330.0 / 3.0).abs() <= 1e-12 * want);
    let back_corner = [top[0], top[1], top[2], top[3], [20.0, 20.0, 10.0]];
    let front_corner = [top[1], top[2], top[3], [0.0, 0.0, 10.0], top[0]];
    let facet = BlendOptions {
        chamfer_corner: ChamferCorner::Facet,
        ..BlendOptions::default()
    };
    for second in [back_corner, front_corner] {
        let b = make_box([0.0; 3], [20.0; 3]).unwrap();
        let first = [edge_at(&b, [20.0, 0.0, 10.0])];
        blend(&b, Blend::Chamfer, &first, &[2.0], &[], Corners::Filled).unwrap();
        let e: Vec<_> = second.iter().map(|&p| edge_at(&b, p)).collect();
        blend_with(&b, Blend::Chamfer, &e, &[2.0], &[], Corners::Filled, facet).unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{second:?}");
        let v = b.volume(1e-10).unwrap();
        assert!((v - want).abs() <= 1e-9 * want, "{second:?}: {v} vs {want}");
        assert_eq!(b.counts().unwrap()[0], 13, "{second:?}");
    }
}

/// The repro's top edges at distances other than the upright chamfer's 2, so the two meeting
/// top chamfers' rails land inside the upright chamfer's short top edge (`L = 2 sqrt 2`) or
/// past it, not on its far end: each reaches `b sqrt 2` along it. At 1.5 they overlap by
/// `sqrt 2`, at 3 each passes the whole edge, at 1.001 they overlap by `2.8e-3`, just past the
/// edge's collapse at 1; and at 2, 1, 2, 1 (front, right, back, left) the two meeting ones
/// differ. In each pick order, and all at once, the solid is the union of the five chamfers
/// ([`upright_and_tops_take`]): `8000 - 739 / 6 = 47261 / 6` at 1.5, `8000 - 1076 / 3 =
/// 22924 / 3` at 3 and `8000 - 1607 / 12 = 94393 / 12` at 2, 1, 2, 1, with eleven faces. (At
/// 1.0001, an overlap of `2.8e-4`, the passes are refused, "a blend past its faces lies on the
/// body's boundary"; the joint construction refused it too, as it refuses every size here.)
#[test]
fn top_chamfers_of_other_distances_after_an_upright_chamfer_build_as_all_at_once() {
    all_fixes();
    let top = top_edges(20.0, 20.0, 20.0);
    let upright = [[20.0, 0.0, 10.0]];
    let all = [upright[0], top[0], top[1], top[2], top[3]];
    let turned = [top[2], top[1], top[3], top[0]];
    for (sizes, want) in [
        ([1.5; 4], Some(47261.0 / 6.0)),
        ([3.0; 4], Some(22924.0 / 3.0)),
        ([2.0, 1.0, 2.0, 1.0], Some(94393.0 / 12.0)),
        ([1.001; 4], None),
    ] {
        let closed = 8000.0 - upright_and_tops_take(2.0, sizes);
        let want = want.unwrap_or(closed);
        assert!((closed - want).abs() <= 1e-12 * want, "{sizes:?}");
        let all_sizes = [2.0, sizes[0], sizes[1], sizes[2], sizes[3]];
        let turned_sizes = [sizes[2], sizes[1], sizes[3], sizes[0]];
        let orders: [&[Group]; 4] = [
            &[(&upright[..], &[2.0][..]), (&top[..], &sizes[..])],
            &[(&upright[..], &[2.0][..]), (&turned[..], &turned_sizes[..])],
            &[(&top[..], &sizes[..]), (&upright[..], &[2.0][..])],
            &[(&all[..], &all_sizes[..])],
        ];
        for groups in orders {
            let b = make_box([0.0; 3], [20.0; 3]).unwrap();
            let (v, faces) = chamfered(&b, groups);
            assert!((v - want).abs() <= 1e-9 * want, "{groups:?}: {v} vs {want}");
            assert_eq!(faces, 11, "{groups:?}");
        }
    }
}

/// An L prism 20 high over (0, 0) (20, 0) (20, 10) (10, 10) (10, 20) (0, 20): the upright edge
/// at its outer corner (20, 10) chamfered at 2, then its six top edges. The top chamfers along
/// x = 20 and along y = 10 meet across the upright chamfer's short top edge and the chain of the
/// six links them, so the later of the two goes alone. Picked first, the one along x = 20
/// stays and the one along y = 10 goes alone, so its corner with the chain at the inner corner
/// (10, 10, 20), where the upright edge is concave, is built in turns; picked the other way
/// round, the one along x = 20 goes alone and that inner corner is built jointly. Both, and
/// the other orders, build the same solid: prisms `2 (20 + 80) = 200`, less seven pairs (the
/// four outer top corners and three at (20, 10, 20)), plus that corner's `d^3 / 4`, plus at the
/// inner corner the square of side `2 - w` at depth `w` both top chamfers take (the corner of
/// [`an_l_block_s_inner_corner_of_three_chamfers_is_mitred`] without its concave chamfer),
/// `d^3 / 3`: `6000 - 200 + 56 / 3 - 2 - 8 / 3 = 5814`, fifteen faces.
#[test]
fn top_chamfers_after_an_upright_chamfer_of_an_l_prism_do_not_follow_the_pick_order() {
    all_fixes();
    let section = [
        [0.0, 0.0],
        [20.0, 0.0],
        [20.0, 10.0],
        [10.0, 10.0],
        [10.0, 20.0],
        [0.0, 20.0],
    ];
    let upright = [[20.0, 10.0, 10.0]];
    // the top edges with the one along x = 20 picked first (the one along y = 10 goes alone),
    // then with the one along y = 10 first (the one along x = 20 goes alone)
    let x_first = [
        [10.0, 0.0, 20.0],
        [20.0, 5.0, 20.0],
        [15.0, 10.0, 20.0],
        [10.0, 15.0, 20.0],
        [5.0, 20.0, 20.0],
        [0.0, 10.0, 20.0],
    ];
    let y_first = [
        x_first[0], x_first[2], x_first[1], x_first[3], x_first[4], x_first[5],
    ];
    let all = [
        upright[0], x_first[0], x_first[1], x_first[2], x_first[3], x_first[4], x_first[5],
    ];
    let want = 6000.0 - chamfers_take(2.0, 100.0, 7.0, 1.0) - 8.0 / 3.0;
    assert!((want - 5814.0).abs() <= 1e-12 * want);
    for groups in [
        &[&upright[..], &x_first[..]][..],
        &[&upright, &y_first],
        &[&x_first, &upright],
        &[&all],
    ] {
        let b = prism(&section, 20.0);
        let sized: Vec<Group> = groups.iter().map(|&g| (g, &[2.0][..])).collect();
        let (v, faces) = chamfered(&b, &sized);
        assert!((v - want).abs() <= 1e-9 * want, "{groups:?}: {v} vs {want}");
        assert_eq!(faces, 15, "{groups:?}");
    }
}

/// A 20 mm cube whose side x = 20 is two faces (its section drawn with a corner at (20, 10) on
/// that straight side), so its top edge along x = 20 is two edges in line meeting at
/// M = (20, 10, 20). The upright edge at (20, 0) chamfered first, then the five top edges with
/// the front one first: the front edge and the half from (20, 0) meet across the upright
/// chamfer's short top edge, and that half runs straight on at M. Taken out of its chain it
/// was chamfered apart from the other half, its chamfer two faces in one plane (thirteen
/// faces); it stays, and the front edge goes alone. In every order the solid is the repro's,
/// `7814`, with the cube's eleven faces and the side's extra one: twelve.
#[test]
fn a_meeting_top_edge_that_runs_straight_on_stays_in_its_chain() {
    all_fixes();
    let section = [
        [0.0, 0.0],
        [20.0, 0.0],
        [20.0, 10.0],
        [20.0, 20.0],
        [0.0, 20.0],
    ];
    let upright = [[20.0, 0.0, 10.0]];
    let tops = [
        [10.0, 0.0, 20.0],
        [20.0, 5.0, 20.0],
        [20.0, 15.0, 20.0],
        [10.0, 20.0, 20.0],
        [0.0, 10.0, 20.0],
    ];
    let half_first = [tops[1], tops[0], tops[2], tops[3], tops[4]];
    let all = [upright[0], tops[0], tops[1], tops[2], tops[3], tops[4]];
    assert_eq!(prism(&section, 20.0).counts().unwrap()[0], 7);
    let want = 7814.0;
    for groups in [
        &[&upright[..], &tops[..]][..],
        &[&upright, &half_first],
        &[&tops, &upright],
        &[&all],
    ] {
        let b = prism(&section, 20.0);
        let sized: Vec<Group> = groups.iter().map(|&g| (g, &[2.0][..])).collect();
        let (v, faces) = chamfered(&b, &sized);
        assert!((v - want).abs() <= 1e-9 * want, "{groups:?}: {v} vs {want}");
        assert_eq!(faces, 12, "{groups:?}");
    }
}

/// The square pyramid of base 20 about the origin and apex (0, 0, 10), its four apex edges
/// chamfered at the distance `2 sqrt(2 / 3)` (the kernel's `pyramid_apex_of_four_equal_chamfers_
/// is_a_facet`: radius `2 sqrt 2` across the 120 degree edges, `r / sqrt 3` along each face). The
/// crossings `(+-2, 0, 8)`, `(0, +-2, 8)` lie in the plane `z = 8`, so the Facet builds; the
/// solid left is `3776 / 3`. Four chamfers' mitre is not designed: asked for it (ops' default
/// corner), the corner is the same facet (tangency-labs/solidcore#2345: four or more chamfers
/// close in the patch through their crossings whichever type was asked, flat here).
#[test]
fn a_pyramid_apex_s_four_chamfers_take_the_facet() {
    all_fixes();
    let square = [[10.0, 10.0], [-10.0, 10.0], [-10.0, -10.0], [10.0, -10.0]];
    let section: Vec<Curve> = (0..4)
        .map(|i| {
            let (a, b) = (square[i], square[(i + 1) % 4]);
            Curve::Line {
                start: [a[0], a[1], 0.0],
                end: [b[0], b[1], 0.0],
            }
        })
        .collect();
    let apex = [0.0, 0.0, 10.0];
    let pyramid = || loft_to_point(&section, apex).unwrap();
    let pick = |b: &Body| edges(b, &square.map(|c| ([c[0], c[1], 0.0], apex)));
    let d = 2.0 * (2.0_f64 / 3.0).sqrt();
    let b = pyramid();
    let (order, e) = pick(&b);
    chamfer(&b, &order, &e, d, ChamferCorner::Facet).unwrap();
    let v = b.volume(1e-10).unwrap();
    let want = 3776.0 / 3.0;
    assert!((v - want).abs() <= 1e-9 * want, "{v} vs {want}");
    let b = pyramid();
    let (order, e) = pick(&b);
    chamfer(&b, &order, &e, d, ChamferCorner::Mitre).unwrap();
    let v = b.volume(1e-10).unwrap();
    assert!(
        (v - want).abs() <= 1e-9 * want,
        "mitre asked: {v} vs {want}"
    );
    assert_eq!(
        b.counts().unwrap()[0],
        10,
        "five faces, four chamfers and the facet"
    );
}

/// brep-bench `chamfer/octahedron-all-edges` (MIT OR Apache-2.0): the octahedron
/// `|x| + |y| + |z| <= 10` (the square through its waist lofted to each of its other corners,
/// the two pyramids united), its twelve edges chamfered `sqrt 6` back along both faces at once,
/// as ops chamfers with no corner type asked (the Mitre). The chamfer of the edge from
/// (10, 0, 0) to (0, 10, 0) is the plane `x + y = 8`: across the face `x + y + z = 10` the
/// line `z = 2` is `sqrt 6` from the edge (the face's in-plane normal to the edge,
/// (-1, -1, 2) / sqrt 6, from the edge's middle (5, 5, 0) reaches (4, 4, 2)). The four
/// chamfers at a corner cross the four faces there at (6, +-2, +-2), in the plane `x = 6`, so
/// the corner is the facet, a square of side 4. The solid is the octahedron cut by
/// `|x| + |y| <= 8` (and the other two pairs) and `|x| <= 6` (and y, z): in each octant the
/// three wedges past the chamfers, `3 int_8^10 s (10 - s) ds = 3 (52 / 3) = 52`, overlap
/// pairwise in `k^3 = 8` (`k = 2`, three pairs), and each of the six corners loses
/// `(4 / 3) k^3` more past its facet (the brep-bench case's own derivation). So
/// `V = 4000 / 3 - 8 (3 * 52 / 3 - 8) - 6 (4 / 3) 8 = 4000 / 3 - 352 - 64 = 2752 / 3`, as the
/// bench derives. Area: eight triangles of side `4 sqrt 2`, twelve rectangles `4 sqrt 2` by 4,
/// six squares of side 4: `64 sqrt 3 + 192 sqrt 2 + 96`. 26 faces.
#[test]
fn an_octahedron_s_twelve_chamfers_close_each_corner_of_four_with_a_square() {
    all_fixes();
    let a = 10.0_f64;
    let waist = [[a, 0.0, 0.0], [0.0, a, 0.0], [-a, 0.0, 0.0], [0.0, -a, 0.0]];
    let section: Vec<Curve> = (0..4)
        .map(|i| Curve::Line {
            start: waist[i],
            end: waist[(i + 1) % 4],
        })
        .collect();
    let upper = loft_to_point(&section, [0.0, 0.0, a]).unwrap();
    let lower = loft_to_point(&section, [0.0, 0.0, -a]).unwrap();
    let octahedron =
        solidcore_ops::boolean::boolean(upper, lower, solidcore_ops::boolean::BooleanOp::Union)
            .unwrap()
            .unwrap();
    let (record, _) = octahedron.to_record().unwrap();
    let (b, order) = Body::from_record(&record, true).unwrap();
    let e: Vec<usize> = (0..order.edges.len()).collect();
    assert_eq!(e.len(), 12);
    chamfer(&b, &order, &e, 6.0_f64.sqrt(), ChamferCorner::Mitre).unwrap();
    let v = b.volume(1e-10).unwrap();
    let want = 2752.0 / 3.0;
    assert!((v - want).abs() <= 1e-9 * want, "{v} vs {want}");
    let area = b.area(1e-10).unwrap();
    let want_area = 64.0 * 3.0_f64.sqrt() + 192.0 * 2.0_f64.sqrt() + 96.0;
    assert!(
        (area - want_area).abs() <= 1e-9 * want_area,
        "{area} vs {want_area}"
    );
    assert_eq!(b.counts().unwrap()[0], 26);
}

/// The blend corner's chamfer event is the only chamfer corner: with no fix turned on, the box
/// corner's mitre and Facet are the closed forms of
/// [`a_box_corner_s_three_chamfers_mitre_or_take_the_facet`] (the Facet once needed a fix and was
/// refused without it).
#[test]
fn the_box_corner_s_mitre_and_facet_need_no_fix() {
    session::set_thread_fixes(std::iter::empty()).unwrap();
    let d = 2.0_f64;
    let mitre = 45.0 * d * d - 3.0 * d * d * d / 4.0;
    let facet = mitre + d * d * d / 12.0;
    for (corner, removed, faces) in [
        (ChamferCorner::Mitre, mitre, 9),
        (ChamferCorner::Facet, facet, 10),
    ] {
        let (b, order, e) = box_corner();
        chamfer(&b, &order, &e, d, corner).unwrap();
        let v = b.volume(1e-10).unwrap();
        let want = 24000.0 - removed;
        assert!((v - want).abs() <= 1e-9 * want, "{corner:?}: {v} vs {want}");
        assert_eq!(b.counts().unwrap()[0], faces, "{corner:?}");
    }
    all_fixes();
}

/// The Facet is the chamfers' corner type: on a round it is an argument error.
#[test]
fn the_facet_on_a_round_is_refused() {
    all_fixes();
    let (b, order, e) = box_corner();
    let r = blend_ordered(
        &b,
        &order,
        Blend::Round,
        &e,
        &[2.0],
        &[],
        Corners::Filled,
        BlendOptions {
            chamfer_corner: ChamferCorner::Facet,
            ..BlendOptions::default()
        },
    );
    assert_eq!(r.err(), Some(Error::Argument));
}

/// The closed form of 3.1 for unequal distances: sizes 2, 3 and 4 on the box's edges along x,
/// y and z at the corner (40, 30, 20), so the sorted sizes are `a = 2` (edge 40), `b = 3` (edge
/// 30), `c = 4` (edge 20). The prisms give `(a^2 L_a + b^2 L_b + c^2 L_c) / 2 = 375`; the pair
/// overlaps are `P(a, c) = 20/3` and `P(b, c) = 27/2`, and `(a + b - c)^3 / 12 = 1/12`. The
/// mitre removes `375 - 20/3 - 27/2 - 1/12 = 354.75` and adds three faces (nine in all). The
/// facet adds `(b + c - a)(a + c - b)(a + b - c) / 12 = 5 * 3 * 1 / 12 = 5/4`, for `356`, and a
/// fourth face (ten in all).
#[test]
fn a_box_corner_s_unequal_chamfers_mitre_or_take_the_facet() {
    all_fixes();
    for (corner, removed, faces) in [
        (ChamferCorner::Mitre, 354.75, 9),
        (ChamferCorner::Facet, 356.0, 10),
    ] {
        let (b, order, e) = box_corner();
        blend_ordered(
            &b,
            &order,
            Blend::Chamfer,
            &e,
            &[2.0, 3.0, 4.0],
            &[],
            Corners::Filled,
            BlendOptions {
                chamfer_corner: corner,
                ..BlendOptions::default()
            },
        )
        .unwrap();
        let v = b.volume(1e-10).unwrap();
        let want = 24000.0 - removed;
        assert!((v - want).abs() <= 1e-9 * want, "{corner:?}: {v} vs {want}");
        assert_eq!(b.counts().unwrap()[0], faces, "{corner:?}");
    }
}

/// The closed form of 3.1 for two-distance chamfers: distance 2 along the face facing +z and 3
/// along the other face, on each of the box's three edges at the corner (40, 30, 20). The
/// planes are `v/2 + w/3 = 1`, `u/2 + w/3 = 1` and `u/2 + v/3 = 1` (the corner's frame of the
/// test above). A slice at depth `w` is strips of width `a = 2 (1 - w/3)` with area `70 a - a^2`,
/// plus the triangle of the third chamfer (area 3) less its part under the strips, which shows
/// outside the strips only for `a < 6/5`, by `(3 - 5 a / 2)^2 / 3`. Removed: `206 + 51 + 9/5 =
/// 258.8`. The result has nine faces, twenty-one edges and fourteen vertices.
#[test]
fn a_box_corner_s_two_distance_chamfers_mitre() {
    all_fixes();
    let b = make_box([0.0; 3], [40.0, 30.0, 20.0]).unwrap();
    let e = [[20.0, 30.0, 20.0], [40.0, 15.0, 20.0], [40.0, 30.0, 10.0]].map(|p| edge_at(&b, p));
    chamfer_sides_facing(&b, &e, 2.0, ChamferSecond::Distance(3.0), [0.0, 0.0, 1.0]).unwrap();
    let v = b.volume(1e-10).unwrap();
    let want = 24000.0 - 258.8;
    assert!((v - want).abs() <= 1e-9 * want, "{v} vs {want}");
    assert_eq!(b.counts().unwrap(), [9, 21, 14]);
}

/// Sizes 1, 2 and 3 on the box's corner: the mitre point of the three planes would lie outside
/// the corner, since 3 = 1 + 2 (the chamfer along z is as wide as the other two together). The
/// refusal names the largest size that builds, 3 less the fit margin (1000 edge tolerances, so
/// just under 3), and the edge's middle `(40, 30, 10)`. The body is unchanged by the refusal.
#[test]
fn a_chamfer_as_wide_as_the_other_two_together_is_refused_with_its_fit() {
    all_fixes();
    for corner in [ChamferCorner::Mitre, ChamferCorner::Facet] {
        let (b, order, e) = box_corner();
        let err = blend_ordered(
            &b,
            &order,
            Blend::Chamfer,
            &e,
            &[1.0, 2.0, 3.0],
            &[],
            Corners::Filled,
            BlendOptions {
                chamfer_corner: corner,
                ..BlendOptions::default()
            },
        )
        .err();
        match err {
            Some(Error::TooLarge {
                size,
                kind: FitKind::Distance,
                at: Some(at),
                ..
            }) => {
                assert!(size < 3.0 && size > 2.98, "{corner:?}: fit {size}");
                assert_eq!(at, [40.0, 30.0, 10.0], "{corner:?}");
            }
            other => panic!("{corner:?}: refused as {other:?}"),
        }
        let v = b.volume(1e-10).unwrap();
        assert!((v - 24000.0).abs() <= 1e-9 * 24000.0, "{corner:?}: {v}");
        assert_eq!(b.counts().unwrap(), [6, 12, 8], "{corner:?}");
    }
}

/// The round of radius 2 on the box's edge along x, then the chamfers of distance 2 on the
/// edges along y and z together. Expected: the union of the three removed regions,
/// `130.10753002` (`docs/generic-blend.md` section 3.4), nine faces.
#[test]
#[ignore = "#17893, a later PR: two blends that end on an earlier blend's end cross and are not mitred; fails with 'the trim leaks'"]
fn two_chamfers_made_after_a_round_at_their_corner_mitre_on_it() {
    all_fixes();
    let b = make_box([0.0; 3], [40.0, 30.0, 20.0]).unwrap();
    blend(
        &b,
        Blend::Round,
        &[edge_at(&b, [20.0, 30.0, 20.0])],
        &[2.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    let e = [[40.0, 15.0, 20.0], [40.0, 30.0, 10.0]].map(|p| edge_at(&b, p));
    blend(&b, Blend::Chamfer, &e, &[2.0], &[], Corners::Filled).unwrap();
    let v = b.volume(1e-10).unwrap();
    let want = 24000.0 - 130.107_530_022_738;
    assert!((v - want).abs() <= 1e-8 * want, "{v} vs {want}");
    assert_eq!(b.counts().unwrap()[0], 9);
}

/// The 40 x 30 x 10 plate with its top edge over x = 0 and its bottom edge at y = 30 rounded at
/// `r`, and the upright edge (0, 30) between them, which runs on smoothly into both rounds,
/// chamfered `d`, at least `r`. The chamfer's face runs past the plate at both ends, so both its
/// rails are cut twice, and each rail was then followed on one piece only: on this plate that was
/// a piece past its end for both, and the chamfer took nothing off and was reported as made; on
/// its mirror image it was cut. Both now take off the corner's prism, `10 d^2 / 2`, less what
/// the two rounds had already taken from it. Each is `g(x) = r - sqrt(2 r x - x^2)` deep at `x`
/// from its wall, so it took the integral of `(d - x) g(x)` from 0 to `r`,
/// `d r^2 (1 - pi / 4) - r^3 (5 / 6 - pi / 4)`.
#[test]
fn an_upright_edge_between_two_smaller_rounds_is_chamfered() {
    all_fixes();
    let r = 1.25;
    let quarter = std::f64::consts::FRAC_PI_4;
    let mirror = [
        [-1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    for mirrored in [false, true] {
        for d in [1.26, 1.5, 1.75, 3.0, 5.0] {
            let b = make_box([0.0; 3], [40.0, 30.0, 10.0]).unwrap();
            let rounded = [[0.0, 15.0, 10.0], [20.0, 30.0, 0.0]].map(|p| edge_at(&b, p));
            blend(&b, Blend::Round, &rounded, &[r; 2], &[], Corners::Filled).unwrap();
            if mirrored {
                b.transform(&mirror).unwrap();
            }
            let before = b.volume(1e-12).unwrap();
            let upright = edge_at(&b, [0.0, 30.0, 5.0]);
            blend(&b, Blend::Chamfer, &[upright], &[d], &[], Corners::Filled).unwrap();
            assert!(b.check(CheckLevel::All).unwrap().is_valid());
            let taken = d * r * r * (1.0 - quarter) - r * r * r * (5.0 / 6.0 - quarter);
            let want = 5.0 * d * d - 2.0 * taken;
            let got = before - b.volume(1e-12).unwrap();
            assert!(
                (got - want).abs() <= 1e-8 * want,
                "{d}, mirrored {mirrored}: {got} vs {want}"
            );
            assert_eq!(b.counts().unwrap()[0], 9, "{d}, mirrored {mirrored}");
        }
    }
}

/// The chamfer of distance 2 on the box's edge along x, then the chamfers of distance 2 on the
/// edges along y and z together. Expected: the mitre of three equal chamfers, `174`, nine faces.
#[test]
#[ignore = "#17893, a later PR: as the round's case, fails with status 1001 (boolean::topology_intersector::p3::merge_curve_classes)"]
fn two_chamfers_made_after_a_chamfer_at_their_corner_are_the_corner_s_mitre() {
    all_fixes();
    let b = make_box([0.0; 3], [40.0, 30.0, 20.0]).unwrap();
    blend(
        &b,
        Blend::Chamfer,
        &[edge_at(&b, [20.0, 30.0, 20.0])],
        &[2.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    let e = [[40.0, 15.0, 20.0], [40.0, 30.0, 10.0]].map(|p| edge_at(&b, p));
    blend(&b, Blend::Chamfer, &e, &[2.0], &[], Corners::Filled).unwrap();
    let v = b.volume(1e-10).unwrap();
    let want = 24000.0 - 174.0;
    assert!((v - want).abs() <= 1e-9 * want, "{v} vs {want}");
    assert_eq!(b.counts().unwrap()[0], 9);
}

/// The 40 x 30 x 20 block with its top edges over x = 40 and y = 30 chamfered 0.5 together, then
/// the first chamfer's upper edge rounded at `r`, alone and with the block's lower edge at
/// y = 0, far from it. The round's contact lies `L = r tan(pi / 8) + 1/2` in from the wall
/// x = 40, and above `r = 1.7071` it runs past the chamfer: at 1.75 it meets the wall 0.0001
/// below the chamfer's lower edge. Where the second chamfer ends the round, that leaves an edge
/// as short on the wall y = 30, and the round was refused there at some of these sizes and built
/// at others.
///
/// With `J` the integral of `sqrt(r^2 - w^2)` from 0 to `L` and `c = 1/2 - r`, the round takes
/// the section `r L - J - 1/8` over 30, less where the second chamfer had cut the block: the
/// integral of the depth above that chamfer's lower edge over the section. The other round takes
/// `40 r^2 (1 - pi / 4)`. Alone, a round over about 1.723 rolls onto the chamfer's lower edge
/// instead, another solid, which was never refused; with the other round 1.745 still is.
#[test]
fn a_round_a_little_past_a_chamfer_builds_where_another_chamfer_ends_it() {
    all_fixes();
    let alone = [1.7, 1.708, 1.715, 1.72].map(|r| (r, 1));
    let with_the_lower = [1.7, 1.708, 1.72, 1.73, 1.75, 1.755, 1.77, 1.78, 1.85].map(|r| (r, 2));
    for (r, rounds) in alone.into_iter().chain(with_the_lower) {
        let b = make_box([0.0; 3], [40.0, 30.0, 20.0]).unwrap();
        let tops = [[40.0, 15.0, 20.0], [20.0, 30.0, 20.0]].map(|p| edge_at(&b, p));
        blend(&b, Blend::Chamfer, &tops, &[0.5; 2], &[], Corners::Filled).unwrap();
        let before = b.volume(1e-12).unwrap();
        let picked = [[39.5, 14.75, 20.0], [20.0, 0.0, 0.0]].map(|p| edge_at(&b, p));
        blend(
            &b,
            Blend::Round,
            &picked[..rounds],
            &vec![r; rounds],
            &[],
            Corners::Filled,
        )
        .unwrap_or_else(|e| panic!("{r}, {rounds}: {e:?}"));
        assert!(
            b.check(CheckLevel::All).unwrap().is_valid(),
            "{r}, {rounds}"
        );
        if r > 1.7071 {
            let a = r * std::f64::consts::FRAC_PI_8.tan();
            let (l, c) = (a + 0.5, 0.5 - r);
            let j = 0.5 * (l * (r * r - l * l).sqrt() + r * r * (l / r).asin());
            let section = r * l - j - 0.125;
            let above = a / 8.0 + 1.0 / 48.0
                - 0.5 * (c * c * l + 2.0 * c * j + r * r * l - l * l * l / 3.0);
            let other = (rounds - 1) as f64 * 40.0 * r * r * (1.0 - std::f64::consts::FRAC_PI_4);
            let (want, got) = (
                30.0 * section - above + other,
                before - b.volume(1e-12).unwrap(),
            );
            assert!(
                (got - want).abs() <= 1e-6 * want,
                "{r}, {rounds}: {got} vs {want}"
            );
        }
    }
}

/// The round of radius 2 on the box's edge along x, then the chamfer of distance 2 on the edge
/// along y, then on the edge along z: expected the same solid as the round and the two chamfers
/// together, nine faces.
#[test]
#[ignore = "#17893, a later PR: the third blend fails with 'Fillet Corner Error: Unable to Make Topology'"]
fn chamfers_made_one_at_a_time_after_a_round_are_the_same_solid() {
    all_fixes();
    let b = make_box([0.0; 3], [40.0, 30.0, 20.0]).unwrap();
    blend(
        &b,
        Blend::Round,
        &[edge_at(&b, [20.0, 30.0, 20.0])],
        &[2.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    blend(
        &b,
        Blend::Chamfer,
        &[edge_at(&b, [40.0, 15.0, 20.0])],
        &[2.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    blend(
        &b,
        Blend::Chamfer,
        &[edge_at(&b, [40.0, 30.0, 10.0])],
        &[2.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    let v = b.volume(1e-10).unwrap();
    let want = 24000.0 - 130.107_530_022_738;
    assert!((v - want).abs() <= 1e-8 * want, "{v} vs {want}");
    assert_eq!(b.counts().unwrap()[0], 9);
}

/// Unequal chamfers at a vertex where a cylinder cuts the box: the two planes and the cylinder
/// meet at the corner (40, y, 20), y = sqrt(45^2 - 40^2). Sizes 1, 2 and 1 on its three edges.
/// Expected: ten faces (seven before) and a valid body.
#[test]
#[ignore = "#17893, the curved-face PR: the pinned bevel does not find the chamfers' common point; fails with 'Vertex Computation Failure'"]
fn unequal_chamfers_at_a_vertex_beside_a_cylinder_build() {
    all_fixes();
    let b = built(|k| {
        let block = create_box(k, Point3::new(0.0, 0.0, 0.0), 40.0, 30.0, 20.0)?;
        let cyl = create_cylinder(k, Point3::new(0.0, 0.0, -5.0), 45.0, 30.0)?;
        boolean_intersection(k, block, cyl)
    });
    let y = (det::powi(45.0_f64, 2) - 1600.0).sqrt();
    let e = [
        [40.0, y, 10.0],
        [40.0, y / 2.0, 20.0],
        [45.0 * det::cos(0.55_f64), 45.0 * det::sin(0.55_f64), 20.0],
    ]
    .map(|p| edge_at(&b, p));
    blend(
        &b,
        Blend::Chamfer,
        &e,
        &[1.0, 2.0, 1.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    assert_eq!(b.counts().unwrap()[0], 10);
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
}

/// A notch in a 28 x 28 x 12 block between a flat wall (`y = 0`) and a hollow cone wall (about
/// the z line through (18, 0), radius 18 at the top face, half-angle 15 degrees, so
/// `tan = 2 - sqrt 3`), the concave edge between the walls chamfered 1.
fn cone_notch() -> Body {
    let tan = 2.0 - 3.0_f64.sqrt();
    let b = built(|k| {
        let block = create_box(k, Point3::new(-14.0, -14.0, -12.0), 28.0, 28.0, 12.0)?;
        let base = Point3::new(18.0, 0.0, -20.0);
        let cone = create_cone(k, base, 18.0 + 20.0 * tan, 18.0 - 15.0 * tan, 35.0)?;
        let half = create_box(k, Point3::new(-60.0, 0.0, -40.0), 120.0, 60.0, 60.0)?;
        let notch = boolean_intersection(k, cone, half)?;
        boolean_difference(k, block, notch)
    });
    let concave = edge_at(&b, [-5.0 * tan, 0.0, -5.0]);
    let sizes = [1.0];
    blend(&b, Blend::Chamfer, &[concave], &sizes, &[], Corners::Filled).unwrap();
    b
}

/// [`cone_notch`], then the cone's top edge, convex, also chamfered 1. At the corner they share,
/// the concave chamfer's face is extended past its edge; its straight rows' weights grow so fast
/// that their length saturates, and the net grew past 30 GB. The second chamfer is a valid
/// solid with less volume, or it is refused and the body is as it was.
#[test]
fn a_hollow_cone_s_top_chamfer_after_the_concave_one_stays_within_memory() {
    all_fixes();
    let b = cone_notch();
    let before = b.volume(1e-8).unwrap();
    // on the circle of radius 18 in the top face, at y = 6
    let e = edge_at(&b, [18.0 - 288.0_f64.sqrt(), 6.0, 0.0]);
    let second = blend(&b, Blend::Chamfer, &[e], &[1.0], &[], Corners::Filled);
    let after = b.volume(1e-8).unwrap();
    match second {
        Ok(_) => assert!(after < before, "{after} vs {before}"),
        Err(e) => assert!((after - before).abs() < 1e-6, "{e}: {after} vs {before}"),
    }
    b.check_solid().unwrap();
}

/// [`cone_notch`], then the flat wall's top edge chamfered `d`: it ends on the concave chamfer's
/// face, continued along its straight rows. The prism it takes has the section `d^2 / 2` and
/// runs from that face to the block's side at `x = 14`. The edge starts where the concave
/// chamfer leaves it, 1 to 1.1 from the notch's corner at `x = 0` (the chamfer's width on the
/// flat wall, measured square to the edge, which leans 15 degrees: at most `1 / cos 15` and the
/// cone's bend), and the face leaves the edge at less than 45 degrees on either hand, so the
/// prism's mean length is within `d` of the edge's, 12.9 to 13. One face is added.
#[test]
fn a_flat_wall_s_top_chamfer_ends_on_the_concave_chamfer_beside_a_cone() {
    all_fixes();
    for d in [0.1, 0.25, 0.5, 1.0] {
        let b = cone_notch();
        let (before, faces) = (b.volume(1e-10).unwrap(), b.counts().unwrap()[0]);
        let e = edge_at(&b, [6.0, 0.0, 0.0]);
        blend(&b, Blend::Chamfer, &[e], &[d], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{d}: {e}"));
        let length = (before - b.volume(1e-10).unwrap()) / (0.5 * d * d);
        assert!((12.9 - d..=13.0 + d).contains(&length), "{d}: {length}");
        assert_eq!(b.counts().unwrap()[0], faces + 1, "{d}");
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{d}");
    }
}

/// The pyramid of base 20 about (0, 0, 10): three of its four apex edges chamfered 1.5. The
/// expected result is a solid; the brief gives no volume to pin, so only that it is one.
#[test]
#[ignore = "#17893 names this as a separate issue (apex of three of four edges): fails with NotSolid, a body of volume 0"]
fn three_chamfers_of_a_pyramid_s_apex_build_a_solid() {
    all_fixes();
    let square = [[10.0, 10.0], [-10.0, 10.0], [-10.0, -10.0], [10.0, -10.0]];
    let section: Vec<Curve> = (0..4)
        .map(|i| {
            let (a, b) = (square[i], square[(i + 1) % 4]);
            Curve::Line {
                start: [a[0], a[1], 0.0],
                end: [b[0], b[1], 0.0],
            }
        })
        .collect();
    let apex = [0.0, 0.0, 10.0];
    let b = loft_to_point(&section, apex).unwrap();
    let (order, e) = edges(&b, &square.map(|c| ([c[0], c[1], 0.0], apex)));
    blend_ordered(
        &b,
        &order,
        Blend::Chamfer,
        &e[..3],
        &[1.5],
        &[],
        Corners::Filled,
        BlendOptions::default(),
    )
    .unwrap();
    b.check_solid().unwrap();
}

/// The L block: the 40 x 30 x 20 box less the notch `x > 20, y > 15`, volume 18000, 8 faces.
fn l_block() -> Body {
    built(|k| {
        let block = create_box(k, Point3::new(0.0, 0.0, 0.0), 40.0, 30.0, 20.0)?;
        let cut = create_box(k, Point3::new(20.0, 15.0, -1.0), 21.0, 16.0, 22.0)?;
        boolean_difference(k, block, cut)
    })
}

/// The L block, its inner top vertex V = (20, 15, 20) where the upright is concave and the two
/// top edges convex: three chamfers of both convexities, mitred (SolidCraft #23136).
///
/// In V's frame (`u = x - 20`, `v = y - 15`, `w = 20 - z`) the material is `u < 0` or `v < 0`,
/// the top face its reflex face. The concave chamfer adds the wedge `u, v > 0, u + v < s` the
/// whole height: `20 s^2 / 2`. The convex chamfers' planes `v = w - s` and `u = w - s` run on
/// over that wedge and take everything above both: at depth `w < s` the part `u > w - s,
/// v > w - s` of the L (the strips along the top edges, of lengths 20 and 15, the square between
/// them at V and the wedge's whole section): `(s - w) (35 + s - w) + s^2 / 2`, `35 s^2 / 2 +
/// 5 s^3 / 6` in all; at depth `s < w < 3 s / 2` what is left of the wedge between the planes,
/// `(3 s - 2 w)^2 / 2`, `s^3 / 12` in all, down to the mitre point `(s / 2, s / 2, 3 s / 2)`.
/// So the solid is `18000 - 15 s^2 / 2 - 11 s^3 / 12`, with three more faces. The mitre is the
/// corner whether asked or not; a Facet asked there is refused, naming the vertex, and leaves
/// the body as it was.
#[test]
fn an_l_block_s_inner_corner_of_three_chamfers_is_mitred() {
    all_fixes();
    let s = 2.0_f64;
    let want = 18000.0 - 7.5 * s * s - 11.0 * s * s * s / 12.0;
    for corner in [None, Some(ChamferCorner::Mitre)] {
        let b = l_block();
        let e =
            [[20.0, 15.0, 10.0], [30.0, 15.0, 20.0], [20.0, 22.0, 20.0]].map(|p| edge_at(&b, p));
        match corner {
            None => blend(&b, Blend::Chamfer, &e, &[s], &[], Corners::Filled).map(|_| ()),
            Some(corner) => blend_with(
                &b,
                Blend::Chamfer,
                &e,
                &[s],
                &[],
                Corners::Filled,
                BlendOptions {
                    chamfer_corner: corner,
                    ..BlendOptions::default()
                },
            )
            .map(|_| ()),
        }
        .unwrap();
        let v = b.volume(1e-10).unwrap();
        assert!((v - want).abs() <= 1e-9 * want, "{corner:?}: {v} vs {want}");
        assert_eq!(b.counts().unwrap()[0], 11, "{corner:?}");
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{corner:?}");
    }

    let b = l_block();
    let e = [[20.0, 15.0, 10.0], [30.0, 15.0, 20.0], [20.0, 22.0, 20.0]].map(|p| edge_at(&b, p));
    let r = blend_with(
        &b,
        Blend::Chamfer,
        &e,
        &[s],
        &[],
        Corners::Filled,
        BlendOptions {
            chamfer_corner: ChamferCorner::Facet,
            ..BlendOptions::default()
        },
    );
    match r {
        Err(Error::CornerUnsupported {
            why: Some(why),
            at: Some(at),
        }) if why.contains("a facet of chamfers of convex and of concave edges is not built")
            && at == [20.0, 15.0, 20.0] => {}
        other => panic!("the facet: refused as {other:?}"),
    }
    let v = b.volume(1e-10).unwrap();
    assert!((v - 18000.0).abs() <= 1e-9 * 18000.0, "the facet: {v}");
    assert_eq!(b.counts().unwrap()[0], 8, "the facet");
}

/// The L block's upright chamfered with the top edges and the bottom edges at both its ends:
/// two corners of both convexities that share the concave chamfer. The top and the bottom each
/// take the strips and the corner of
/// [`an_l_block_s_inner_corner_of_three_chamfers_is_mitred`], and the wedge is added once:
/// `18000 + 10 s^2 - 2 (35 s^2 / 2 + 11 s^3 / 12)`, with five more faces.
#[test]
fn an_l_block_s_inner_corners_at_the_top_and_the_bottom_are_mitred_together() {
    all_fixes();
    let s = 2.0_f64;
    let want = 18000.0 + 10.0 * s * s - 2.0 * (17.5 * s * s + 11.0 * s * s * s / 12.0);
    let b = l_block();
    let e = [
        [20.0, 15.0, 10.0],
        [30.0, 15.0, 20.0],
        [20.0, 22.0, 20.0],
        [30.0, 15.0, 0.0],
        [20.0, 22.0, 0.0],
    ]
    .map(|p| edge_at(&b, p));
    blend(&b, Blend::Chamfer, &e, &[s], &[], Corners::Filled).unwrap();
    let v = b.volume(1e-10).unwrap();
    assert!((v - want).abs() <= 1e-9 * want, "{v} vs {want}");
    assert_eq!(b.counts().unwrap()[0], 13);
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
}

/// A pillar 20 x 20 x 20 on a plate 40 x 40 x 4, at the plate's corner: at V = (20, 20, 4) the
/// pillar's upright edge is convex and its two foot edges concave, the plate's top the reflex
/// face. The material's complement there is the L block's corner, so the three chamfers' mitre
/// is that corner with material and space exchanged: the foot chamfers add `s^2 / 2` times
/// their lengths (20 each), the upright's takes `s^2 / 2` times its length (20), and the corner
/// adds `11 s^3 / 12`: `14400 + 10 s^2 + 11 s^3 / 12`, with three more faces.
#[test]
fn a_pillar_s_foot_corner_of_three_chamfers_is_mitred() {
    all_fixes();
    let s = 2.0_f64;
    let want = 14400.0 + 10.0 * s * s + 11.0 * s * s * s / 12.0;
    let b = built(|k| {
        let plate = create_box(k, Point3::new(0.0, 0.0, 0.0), 40.0, 40.0, 4.0)?;
        let pillar = create_box(k, Point3::new(0.0, 0.0, 4.0), 20.0, 20.0, 20.0)?;
        boolean_union(k, plate, pillar)
    });
    let faces = b.counts().unwrap()[0];
    let e = [[20.0, 20.0, 14.0], [10.0, 20.0, 4.0], [20.0, 10.0, 4.0]].map(|p| edge_at(&b, p));
    blend(&b, Blend::Chamfer, &e, &[s], &[], Corners::Filled).unwrap();
    let v = b.volume(1e-10).unwrap();
    assert!((v - want).abs() <= 1e-9 * want, "{v} vs {want}");
    assert_eq!(b.counts().unwrap()[0], faces + 3);
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
}

/// The L block's inner top corner with the concave chamfer 0.5 and the convex ones 1 and 2.
/// The mitre point lies between the concave chamfer's rails only while the convex chamfers'
/// sizes differ by less than the concave one's (in V's frame of
/// [`an_l_block_s_inner_corner_of_three_chamfers_is_mitred`] the planes `u + v = c`,
/// `v = w - a` and `u = w - b` meet at `u = (c + a - b) / 2`, which is positive for
/// `b < a + c`). So the chamfer of 2 is too wide and builds up to 1.5, less the fit margin,
/// asked a corner type or not; the refusal names its edge's middle and leaves the body as it
/// was. With 1.4 in its place the corner builds, a valid body of three more faces.
#[test]
fn unequal_convex_chamfers_at_an_l_block_s_inner_corner_are_refused_past_their_fit() {
    all_fixes();
    for corner in [None, Some(ChamferCorner::Mitre)] {
        let b = l_block();
        let e =
            [[20.0, 15.0, 10.0], [30.0, 15.0, 20.0], [20.0, 22.5, 20.0]].map(|p| edge_at(&b, p));
        let options = BlendOptions {
            chamfer_corner: corner.unwrap_or(ChamferCorner::Mitre),
            ..BlendOptions::default()
        };
        let r = match corner {
            None => blend(
                &b,
                Blend::Chamfer,
                &e,
                &[0.5, 1.0, 2.0],
                &[],
                Corners::Filled,
            )
            .map(|_| ()),
            Some(_) => blend_with(
                &b,
                Blend::Chamfer,
                &e,
                &[0.5, 1.0, 2.0],
                &[],
                Corners::Filled,
                options,
            )
            .map(|_| ()),
        };
        match r {
            Err(Error::TooLarge {
                size,
                kind: FitKind::Distance,
                at: Some(at),
                ..
            }) => {
                assert!(size < 1.5 && size > 1.48, "{corner:?}: fit {size}");
                // the middle of the edge from (20, 15, 20) to (20, 30, 20), to rounding
                let off = (at[0] - 20.0).abs() + (at[1] - 22.5).abs() + (at[2] - 20.0).abs();
                assert!(off < 1e-9, "{corner:?}: at {at:?}");
            }
            other => panic!("{corner:?}: refused as {other:?}"),
        }
        let v = b.volume(1e-10).unwrap();
        assert!((v - 18000.0).abs() <= 1e-9 * 18000.0, "{corner:?}: {v}");
        assert_eq!(b.counts().unwrap()[0], 8, "{corner:?}");
    }

    let b = l_block();
    let e = [[20.0, 15.0, 10.0], [30.0, 15.0, 20.0], [20.0, 22.5, 20.0]].map(|p| edge_at(&b, p));
    blend(
        &b,
        Blend::Chamfer,
        &e,
        &[0.5, 1.0, 1.4],
        &[],
        Corners::Filled,
    )
    .unwrap();
    assert_eq!(b.counts().unwrap()[0], 11);
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
}

/// The L block's upright (concave, size c) chamfered with one top edge at its top end (convex,
/// size s), the other top edge there left sharp (SolidCraft #23136, case 2). In V's frame of
/// [`an_l_block_s_inner_corner_of_three_chamfers_is_mitred`], with the convex edge along u, the
/// concave chamfer adds the wedge `u, v > 0, u + v < c` the whole height, `20 c^2 / 2`, and the
/// convex one takes the strip `v > w - s` along its edge, `L s^2 / 2` (L the edge's length). Its
/// rail on the top meets the sharp edge's line at `P = (0, -s, 0)`, the concave chamfer's rail
/// on the wall `u = 0` meets the sharp edge at `R = (0, c, 0)`, and the two rails on the wall
/// `v = 0` cross at `X = (c, 0, s)`. The corner's face is the triangle P X R, in the plane
/// `w = s u / c`. Over `v < 0` the strip ends on that plane, which leaves the tetrahedron P V X
/// and the point s below V of it, `c s^2 / 6`; over `v > 0` the plane takes the tetrahedron
/// V X R and that point's foot (c, 0, 0) of the wedge, `s c^2 / 6`. So the solid is
/// `18000 + 10 c^2 - L s^2 / 2 + c s (s - c) / 6`, with three more faces. The same holds with
/// the other top edge chamfered (L = 15).
#[test]
fn an_l_block_s_concave_chamfer_and_one_convex_chamfer_at_its_top_are_closed_by_a_plane() {
    all_fixes();
    for (convex_at, length, c, s) in [
        ([30.0, 15.0, 20.0], 20.0, 2.0, 2.0),
        ([20.0, 22.5, 20.0], 15.0, 1.5, 1.0),
        ([30.0, 15.0, 20.0], 20.0, 0.5, 2.0),
    ] {
        let want = 18000.0 + 10.0 * c * c - length * s * s / 2.0 + c * s * (s - c) / 6.0;
        let b = l_block();
        let e = [[20.0, 15.0, 10.0], convex_at].map(|p| edge_at(&b, p));
        blend(&b, Blend::Chamfer, &e, &[c, s], &[], Corners::Filled)
            .unwrap_or_else(|err| panic!("{convex_at:?} c {c} s {s}: {err:?}"));
        let v = b.volume(1e-10).unwrap();
        assert!(
            (v - want).abs() <= 1e-9 * want,
            "{convex_at:?} c {c} s {s}: {v} vs {want}"
        );
        assert_eq!(b.counts().unwrap()[0], 11, "{convex_at:?} c {c} s {s}");
        assert!(
            b.check(CheckLevel::All).unwrap().is_valid(),
            "{convex_at:?} c {c} s {s}"
        );
    }
}

/// The L block's upright chamfered (size c) with the top edge along x at both its ends, the
/// top edge at z = 20 and the bottom edge at z = 0: two corners of
/// [`an_l_block_s_concave_chamfer_and_one_convex_chamfer_at_its_top_are_closed_by_a_plane`]
/// that share the concave chamfer, the bottom one its mirror image in `z = 10`:
/// `18000 + 10 c^2 - 2 (20 s^2 / 2 - c s (s - c) / 6)`, with five more faces.
#[test]
fn an_l_block_s_concave_chamfer_meets_a_convex_chamfer_at_both_its_ends() {
    all_fixes();
    let (c, s) = (2.0_f64, 1.5_f64);
    let want = 18000.0 + 10.0 * c * c - 2.0 * (10.0 * s * s - c * s * (s - c) / 6.0);
    let b = l_block();
    let e = [[20.0, 15.0, 10.0], [30.0, 15.0, 20.0], [30.0, 15.0, 0.0]].map(|p| edge_at(&b, p));
    blend(&b, Blend::Chamfer, &e, &[c, s, s], &[], Corners::Filled).unwrap();
    let v = b.volume(1e-10).unwrap();
    assert!((v - want).abs() <= 1e-9 * want, "{v} vs {want}");
    assert_eq!(b.counts().unwrap()[0], 13);
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
}

/// The pillar's foot of [`a_pillar_s_foot_corner_of_three_chamfers_is_mitred`] with its upright
/// (convex, size c) and one foot edge (concave, size s) chamfered, the other foot edge left
/// sharp: the L block's corner of
/// [`an_l_block_s_concave_chamfer_and_one_convex_chamfer_at_its_top_are_closed_by_a_plane`]
/// with material and space exchanged, the upright the L's upright and the foot edge its top
/// edge (both 20 long). So the volume moves by the opposite of the L's:
/// `14400 - 10 c^2 + 10 s^2 - c s (s - c) / 6`, with three more faces.
#[test]
fn a_pillar_s_upright_chamfer_and_one_foot_chamfer_are_closed_by_a_plane() {
    all_fixes();
    for (c, s) in [(2.0_f64, 2.0_f64), (1.5, 1.0), (0.5, 2.0)] {
        let want = 14400.0 - 10.0 * c * c + 10.0 * s * s - c * s * (s - c) / 6.0;
        let b = built(|k| {
            let plate = create_box(k, Point3::new(0.0, 0.0, 0.0), 40.0, 40.0, 4.0)?;
            let pillar = create_box(k, Point3::new(0.0, 0.0, 4.0), 20.0, 20.0, 20.0)?;
            boolean_union(k, plate, pillar)
        });
        let faces = b.counts().unwrap()[0];
        let e = [[20.0, 20.0, 14.0], [10.0, 20.0, 4.0]].map(|p| edge_at(&b, p));
        blend(&b, Blend::Chamfer, &e, &[c, s], &[], Corners::Filled)
            .unwrap_or_else(|err| panic!("c {c} s {s}: {err:?}"));
        let v = b.volume(1e-10).unwrap();
        assert!(
            (v - want).abs() <= 1e-9 * want,
            "c {c} s {s}: {v} vs {want}"
        );
        assert_eq!(b.counts().unwrap()[0], faces + 3, "c {c} s {s}");
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "c {c} s {s}");
    }
}

/// A plate h thick with a slot 24 x 14 through it, the four edges of the slot's end wall
/// chamfered at d = 1: four corners of
/// [`an_l_block_s_concave_chamfer_and_one_convex_chamfer_at_its_top_are_closed_by_a_plane`]
/// (tangency-labs/solidcore#3456). The uprights add `2 h d^2 / 2`, the top and the bottom edge
/// take `2 * 14 d^2 / 2`, and with one size the corners add nothing: `864 h + h - 14`, with
/// eight more faces. The uprights' chamfers keep their height h on the side walls, so a plate
/// thinner than 4 d is no other case; past h = 2 d the end wall has no height left.
#[test]
fn a_slot_s_end_wall_is_chamfered_on_its_four_edges_in_a_thin_plate() {
    all_fixes();
    for h in [5.0, 4.0, 3.0, 2.2] {
        let want = 864.0 * h + h - 14.0;
        let b = built(|k| {
            let plate = create_box(k, Point3::new(0.0, 0.0, 0.0), 40.0, 30.0, h)?;
            let slot = create_box(k, Point3::new(8.0, 8.0, -1.0), 24.0, 14.0, h + 2.0)?;
            boolean_difference(k, plate, slot)
        });
        let faces = b.counts().unwrap()[0];
        let e = [
            [8.0, 8.0, h / 2.0],
            [8.0, 22.0, h / 2.0],
            [8.0, 15.0, 0.0],
            [8.0, 15.0, h],
        ]
        .map(|p| edge_at(&b, p));
        blend(&b, Blend::Chamfer, &e, &[1.0], &[], Corners::Filled)
            .unwrap_or_else(|err| panic!("h {h}: {err:?}"));
        let v = b.volume(1e-10).unwrap();
        assert!((v - want).abs() <= 1e-9 * want, "h {h}: {v} vs {want}");
        assert_eq!(b.counts().unwrap()[0], faces + 8, "h {h}");
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "h {h}");
    }
}

/// Past s = 1 the bands of two top chamfers reach past each other across the short top edge
/// of the vertical chamfer between them, and their planes meet that chamfer's plane at
/// (1, 1, 21 - s), joined to their rails' crossing (s, s, 20) by a new edge. The four
/// vertical prisms remove 160; the four top prisms 40 s^2, less their four pairwise corner
/// overlaps s^3 / 3; each top prism shares s^2 - s^3 / 6 with each of the two vertical
/// prisms at its ends, and each corner's three-way overlap is s^3 / 3 - 2 (s - 1)^3 / 3
/// (each slice of side a = s - w of the two strips, less the corner x + y < 2 cuts off
/// past a = 1). So the solid is 7840 - 32 s^2 - 4 s^3 / 3 + 8 (s - 1)^3 / 3 for 1 <= s <= 2,
/// 7704 at s = 2 as in the eight-edge chamfer, with 14 faces, 36 edges and 24 vertices.
#[test]
fn top_chamfers_past_the_end_collision_meet_on_the_vertical_chamfers() {
    all_fixes();
    let vertical = [
        [0.0, 0.0, 9.0],
        [20.0, 0.0, 9.0],
        [0.0, 20.0, 9.0],
        [20.0, 20.0, 9.0],
    ];
    let top = [
        [10.0, 0.0, 20.0],
        [10.0, 20.0, 20.0],
        [0.0, 10.0, 20.0],
        [20.0, 10.0, 20.0],
    ];
    for s in [1.2, 1.5, 2.0] {
        let want = 7840.0 - 32.0 * s * s - 4.0 * s * s * s / 3.0
            + 8.0 * (s - 1.0) * (s - 1.0) * (s - 1.0) / 3.0;
        let b = make_box([0.0; 3], [20.0; 3]).unwrap();
        for (points, distance) in [(vertical, 2.0), (top, s)] {
            let picked: Vec<_> = points.iter().map(|&p| edge_at(&b, p)).collect();
            blend(
                &b,
                Blend::Chamfer,
                &picked,
                &[distance],
                &[],
                Corners::Filled,
            )
            .unwrap();
        }
        assert!(b.check(CheckLevel::All).unwrap().is_valid());
        assert_eq!(b.counts().unwrap(), [14, 36, 24], "s={s}");
        let v = b.volume(1e-10).unwrap();
        assert!((v - want).abs() <= 1e-9 * want, "s={s}: {v} vs {want}");
    }
}

/// A trapezoid prism (top face z = 10, corners (-1, 0), (1, 0), (3, 10), (-3, 10)), its two
/// sloping top edges chamfered at 1.2. Their bands reach past each other across the short top
/// edge but not the long one, so which connector is tried first, which follows the edges'
/// orientations, must not matter: the profile drawn either way round (every edge reversed)
/// chamfers to the same valid solid.
#[test]
fn sloping_top_chamfers_do_not_depend_on_the_edges_orientation() {
    all_fixes();
    let corners = [[-1.0, 0.0], [1.0, 0.0], [3.0, 10.0], [-3.0, 10.0]];
    let mut results = Vec::new();
    for reversed in [false, true] {
        let sides: Vec<Curve> = (0..4)
            .map(|i| {
                let (a, b) = (corners[i], corners[(i + 1) % 4]);
                let (a, b) = if reversed { (b, a) } else { (a, b) };
                Curve::Line {
                    start: [a[0], a[1], 10.0],
                    end: [b[0], b[1], 10.0],
                }
            })
            .collect();
        let b = extrude(
            &sides,
            [0.0, 0.0, -1.0],
            10.0,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap();
        let picked: Vec<_> = [[2.0, 5.0, 10.0], [-2.0, 5.0, 10.0]]
            .iter()
            .map(|&p| edge_at(&b, p))
            .collect();
        blend(&b, Blend::Chamfer, &picked, &[1.2], &[], Corners::Filled).unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid());
        results.push((b.counts().unwrap(), b.volume(1e-10).unwrap()));
    }
    assert_eq!(results[0].0, results[1].0);
    let (v, w) = (results[0].1, results[1].1);
    assert!((v - w).abs() <= 1e-9 * v, "{v} vs {w}");
}

/// SolidCraft #22797: a 60 x 40 x 25 block with a 4.8 x 4.8 notch 12.5 deep centred on its top's
/// +Y edge, the top's whole outer loop chamfered `a` across the top and `b` down the walls. The
/// notch's side edges on the top are 2.4 long, shorter than `a` here, and the chamfer builds
/// past them: in plan each side edge's chamfer is a parallelogram between the parallel mitres
/// from the notch's mouth and inner corners. At depth `d <= b` below the top every chamfer plane
/// has moved in by `t = a (1 - d / b)`, so the section is the top's outline offset by `t` with
/// sharp corners: the rectangle shrunk by `t` on each side, less the notch grown by `t` on its
/// three sides (still 2.4 deep), `A(t) = (60 - 2t)(40 - 2t) - 2.4 (4.8 + 2t)`. The notch is
/// deeper than `b`, so below the slab nothing changes: `V = 59856 - 2388.48 b + (b / a)
/// int_0^a A = 59856 - b (102.4 a - 4 a^2 / 3)`. The result has the block's ten faces (the +Y
/// side split by the notch) and eight chamfers.
fn notched_block() -> Body {
    built(|k| {
        let block = create_box(k, Point3::new(-30.0, -20.0, 0.0), 60.0, 40.0, 25.0)?;
        let cut = create_box(k, Point3::new(-2.4, 17.6, 12.5), 4.8, 4.8, 12.5)?;
        boolean_difference(k, block, cut)
    })
}

fn notched_loop(b: &Body) -> Vec<usize> {
    [
        [0.0, -20.0, 25.0],
        [30.0, 0.0, 25.0],
        [-30.0, 0.0, 25.0],
        [-15.0, 20.0, 25.0],
        [15.0, 20.0, 25.0],
        [0.0, 17.6, 25.0],
        [-2.4, 18.8, 25.0],
        [2.4, 18.8, 25.0],
    ]
    .iter()
    .map(|&p| edge_at(b, p))
    .collect()
}

fn notched_volume(a: f64, b: f64) -> f64 {
    59856.0 - b * (102.4 * a - 4.0 * a * a / 3.0)
}

#[test]
fn a_notched_loop_s_chamfer_wider_than_the_notch_s_side_edges_builds() {
    all_fixes();
    // (across the top, down the walls): the first fits beside the 2.4-long side edges, the
    // others are wider than them; 4 x 2 is the issue's repro (59079 + 7/15)
    for (a, b) in [(2.0, 1.0), (4.0, 2.0), (3.0, 3.0), (2.8, 2.8), (4.0, 4.0)] {
        let body = notched_block();
        let e = notched_loop(&body);
        let r = chamfer_sides_facing(&body, &e, a, ChamferSecond::Distance(b), [0.0, 0.0, 1.0]);
        assert!(r.is_ok(), "{a} x {b}: {r:?}");
        let v = body.volume(1e-10).unwrap();
        let want = notched_volume(a, b);
        assert!((v - want).abs() <= 1e-9 * want, "{a} x {b}: {v} vs {want}");
        assert_eq!(body.counts().unwrap()[0], 18, "{a} x {b}");
    }
}

/// solidcore#3496 (SolidCraft T-3700): a 7 x 7 x 29 block whose foot is bevelled 4 x 4 on its
/// +X and +Y sides, the bevels' corner cut by the facet `x + y - 2 z = 14 - 2 (4 + 0.612)`
/// (its apex 0.612 above the bevels, on the block's vertical +X+Y edge), held at `tolerance`:
/// the piece of an imported part's foot the issue's chamfer runs onto (its STEP gave 0.01).
fn bevelled_foot(tolerance: f64) -> Body {
    let cut = |b: &Body, origin: [f64; 3], u_axis: [f64; 3], v_axis: [f64; 3]| {
        let tool = solidcore_ops::split::Tool {
            surface: solidcore_record::brep::Surface::Plane {
                origin,
                u_axis,
                v_axis,
            },
            domain: [[-100.0, 100.0], [-100.0, 100.0]],
        };
        // the part behind the plane: its normal u x v points out of what is kept
        solidcore_ops::split::split_body(b, &tool)
            .unwrap()
            .unwrap()
            .0
    };
    let b = make_box([0.0; 3], [7.0, 7.0, 29.0]).unwrap();
    let b = cut(&b, [7.0, 7.0, 4.0], [0.0, 1.0, 0.0], [1.0, 0.0, 1.0]);
    let b = cut(&b, [7.0, 7.0, 4.0], [0.0, 1.0, 1.0], [1.0, 0.0, 0.0]);
    let b = cut(&b, [7.0, 7.0, 4.612], [1.0, 1.0, 1.0], [1.0, -1.0, 0.0]);
    held_at(&b, tolerance)
}

/// `b` with its edges and vertices held no finer than `tolerance`, as an imported part's are.
fn held_at(b: &Body, tolerance: f64) -> Body {
    let (mut record, _) = b.to_record().unwrap();
    record.tolerance = tolerance;
    for e in &mut record.edges {
        e.tolerance = e.tolerance.max(tolerance);
    }
    for v in &mut record.vertices {
        v.tolerance = v.tolerance.max(tolerance);
    }
    Body::from_record(&record, true).unwrap().0
}

/// The block's vertical +X+Y edge chamfered `d = 2`, wider than the facet's 1.224 on each wall,
/// so the chamfer's foot runs past the facet onto both bevels. The chamfer takes off what lies
/// past the plane `x + y = 14 - d`; with `s = x + y`, its section at height z is the corner's
/// triangle `d^2 / 2 = 2` where the corner is whole (z >= 4.612), less what the facet
/// (`s <= 4.776 + 2 z`) and below z = 4 the bevels (`x, y <= 3 + z`) took first: `2 - (9.224 -
/// 2 z)^2 / 2` on [4, 4.612] and `(2 z - 6)^2 / 2 - 1.224^2 / 2` on [3.612, 4]. In all
/// `2 x 24.388 + (1.224 - 1.224^3 / 12) + ((8 - 1.224^3) / 12 - 0.388 x 1.224^2 / 2)`, about
/// 50.0704, and one face more. 0.52.0 built it at the imported part's 0.01; #23101's exact chamfer
/// plane refused it from 0.53.0 ("a blend past its faces lies on the body's boundary away from
/// its creases") once the part's tolerance reached about 0.0075.
#[test]
fn a_chamfer_past_a_bevelled_foot_s_corner_facet_builds_at_an_imported_tolerance() {
    all_fixes();
    let e3: f64 = 1.224 * 1.224 * 1.224;
    let want =
        2.0 * 24.388 + (1.224 - e3 / 12.0) + ((8.0 - e3) / 12.0 - 0.388 * 1.224 * 1.224 / 2.0);
    for tolerance in [1e-5, 0.01, 0.02] {
        let b = bevelled_foot(tolerance);
        let before = b.volume(1e-10).unwrap();
        let faces = b.counts().unwrap()[0];
        let e = edge_at(&b, [7.0, 7.0, 16.5]);
        let r = blend(&b, Blend::Chamfer, &[e], &[2.0], &[], Corners::Filled);
        assert!(r.is_ok(), "tolerance {tolerance}: {r:?}");
        assert!(
            b.check(CheckLevel::All).unwrap().is_valid(),
            "tolerance {tolerance}"
        );
        let removed = before - b.volume(1e-10).unwrap();
        assert!(
            (removed - want).abs() <= 1e-6 * want,
            "tolerance {tolerance}: {removed} vs {want}"
        );
        assert_eq!(b.counts().unwrap()[0], faces + 1, "tolerance {tolerance}");
    }
}

/// #25628's notch: a 0.48 x 0.48 notch 0.5 deep cut down through a top rim rounded 0.2, its back
/// wall 0.24 inside the rim's outline, which runs along x at `rim` (the outline's y at the
/// notch's walls, x = +-0.24). The notch's top edges chamfered 0.4 along the face facing up most
/// and 0.198 down the other, each side wall's edge with its tangent chain: the top face's 0.04
/// stretch, the quarter round, the side's 0.3 down to the notch's floor. The picks in the order
/// SolidCraft gave them (back, the two arcs, then the rest) and in the order of the chains.
fn notch_picks(rim: f64) -> [Vec<[f64; 3]>; 2] {
    let a = std::f64::consts::FRAC_PI_4;
    let back = [0.0, 89.76, 1.0];
    let top = |s: f64| [0.24 * s, 89.78, 1.0];
    let arc = |s: f64| {
        [
            0.24 * s,
            rim - 0.2 + 0.2 * det::sin(a),
            0.8 + 0.2 * det::cos(a),
        ]
    };
    let side = |s: f64| [0.24 * s, rim, 0.65];
    [
        vec![
            back,
            arc(-1.0),
            arc(1.0),
            top(-1.0),
            side(-1.0),
            top(1.0),
            side(1.0),
        ],
        vec![
            back,
            top(-1.0),
            arc(-1.0),
            side(-1.0),
            top(1.0),
            arc(1.0),
            side(1.0),
        ],
    ]
}

/// What the notch's chamfers take off a rim straight along x at `rim`, in closed form. The
/// chamfer's section is the triangle `a = 0.4 x 0.198 / 2`. It runs 0.48 along the back wall,
/// and along each side wall's chain the top stretch `rim - 0.2 - 89.76` and 0.3 down the side,
/// both straight, and the quarter round between, which sweeps the triangle about the round's
/// axis at its centroid's radius `0.2 - 0.198 / 3` (Pappus). At each of the notch's inner
/// corners, a reflex corner of the top face, the back wall's and the side wall's chamfers run
/// on past it and meet in their mitre: with `u` and `v` the distances back from the two walls,
/// the part above both planes, `0.198 (1 - max(u, v) / 0.4)` deep on the 0.4 square, which is
/// `0.198 x 0.4^2 / 3`.
fn notch_chamfers_take(rim: f64) -> f64 {
    let a = 0.4 * 0.198 / 2.0;
    let mitre = 0.198 * 0.4 * 0.4 / 3.0;
    let round = a * (0.2 - 0.198 / 3.0) * std::f64::consts::FRAC_PI_2;
    let chain = a * (rim - 0.2 - 89.76) + round + a * 0.3;
    a * 0.48 + 2.0 * mitre + 2.0 * chain
}

/// Chamfers the notch's edges at `picks` on `b`, checked; what they took off and the counts.
fn chamfer_notch(b: &Body, picks: &[[f64; 3]]) -> (f64, [usize; 3]) {
    let before = b.volume(1e-12).unwrap();
    let e = solidcore_ops::pick::edges(b, picks, 1e-3).unwrap().unwrap();
    let r = chamfer_sides_facing(b, &e, 0.4, ChamferSecond::Distance(0.198), [0.0, 0.0, 1.0]);
    assert!(r.is_ok(), "{e:?}: {r:?}");
    assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{e:?}");
    (before - b.volume(1e-12).unwrap(), b.counts().unwrap())
}

/// `issue_25628_notched_spline_rim.record.json.gz`.
fn notched_spline_rim() -> solidcore_record::brep::Brep {
    use std::io::Read as _;
    let case = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/issue_25628_notched_spline_rim.record.json.gz"
    );
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(case).unwrap())
        .read_to_string(&mut text)
        .unwrap();
    serde_json::from_str(&text).unwrap()
}

/// #25628 (stress corpus S4162): a closed spline 1000 x 200 extruded 1, its top rim rounded 0.2,
/// the notch cut through the round where the outline runs along x at its top, as SolidCraft
/// 0.54.0 builds it (`issue_25628_notched_spline_rim.record.json.gz`, the chamfer's operand
/// exported by the kernel rig). The chamfers ([`notch_picks`]) in SolidCraft's order failed:
/// "Fillet Corner Error: Unable to Compute Geometry". Listed with an arc first, the side wall's
/// chain was traced from it, so it left the inner corner by its 0.04 top stretch, a line on a
/// B-spline curve whose curvature there evaluated to rounding noise (-2.3e-25 per mm). The
/// guess of the corner's rail crossing (#17511) took that rail as a circle and its second
/// crossing with the back wall's rail, 8.6e24 mm on, which drops onto no face. Both orders now
/// build the same solid. The outline is `y = 90 + 111.5 t^2`, `x = -342.5 t` near its top (its
/// Bezier span from (0, 90)), so it stands at 90.0000547 at the notch's walls, and the closed
/// form for a straight rim there ([`notch_chamfers_take`]) holds to within what the outline's
/// bulge beyond the walls moves: by x = +-0.64, where the chamfers' far rails run, it stands
/// out `9.5e-4 (0.64^2 - 0.24^2) = 3.35e-4` more, and that turns each side's chamfer face
/// (about 0.29 mm^2) about its near rail, sweeping at most `0.29 x 3.35e-4 / 2 = 4.9e-5`.
#[test]
fn chamfers_of_a_notch_through_a_rounded_spline_rim_build_in_either_order() {
    all_fixes();
    let record = notched_spline_rim();
    let rim = 90.000_054_7;
    let want = notch_chamfers_take(rim);
    let [app, chain] = notch_picks(rim).map(|picks| {
        let (b, _) = Body::from_record(&record, true).unwrap();
        chamfer_notch(&b, &picks)
    });
    assert_eq!(app.1, chain.1);
    assert!((app.0 - chain.0).abs() <= 1e-6, "{} vs {}", app.0, chain.0);
    assert!((app.0 - want).abs() <= 1e-4, "{} vs {want}", app.0);
}

/// #25628: the edge at (0, -110, 1) of the notched rim, where the round runs on into the top
/// face, is one a blend refuses as smooth, and the test says so before the blend is tried; the
/// notch's back edge, its walls square, is not. An index past the order is refused.
#[test]
fn a_rounds_edge_with_the_top_face_is_smooth_to_a_blend() {
    use solidcore_ops::tangent::blend_finds_smooth_ordered;
    all_fixes();
    let record = notched_spline_rim();
    let (b, order) = Body::from_record(&record, true).unwrap();
    let at = [[0.0, -109.8, 1.0], [0.0, 89.76, 1.0]];
    let picked = solidcore_ops::pick::edges(&b, &at, 1e-2).unwrap().unwrap();
    assert_eq!(
        blend_finds_smooth_ordered(&b, &order, &picked).unwrap(),
        [true, false]
    );
    assert!(blend_finds_smooth_ordered(&b, &order, &[record.edges.len()]).is_err());
}

/// [`chamfers_of_a_notch_through_a_rounded_spline_rim_build_in_either_order`]'s notch through
/// the rounded rim of a block 1000 x 20 x 1, its rim straight along x at y = 90: in either
/// order the chamfers take off the closed form ([`notch_chamfers_take`]).
#[test]
fn chamfers_of_a_notch_through_a_rounded_straight_rim_take_the_closed_form() {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::BooleanOp;
    all_fixes();
    let want = notch_chamfers_take(90.0);
    for picks in notch_picks(90.0) {
        let b = make_box([-500.0, 70.0, 0.0], [1000.0, 20.0, 1.0]).unwrap();
        let rim = edge_at(&b, [0.0, 90.0, 1.0]);
        blend(&b, Blend::Round, &[rim], &[0.2], &[], Corners::Filled).unwrap();
        let notch = make_box([-0.24, 89.76, 0.5], [0.48, 0.48, 0.5]).unwrap();
        let b = boolean(b, notch, BooleanOp::Subtract).unwrap().unwrap();
        let (removed, _) = chamfer_notch(&b, &picks);
        assert!((removed - want).abs() <= 1e-7, "{removed} vs {want}");
    }
}

/// A 16.8 x 16 x 10 block (2688) less a notch in its side `x = 16.8`, 2620.8 in all: the
/// notch's apex edge is the z line through (12, 0) and its two walls leave it along
/// (24, 7) / 25 and (24, -7) / 25, each 5 long, so the notch is 2 atan(7 / 24) = 32.5 degrees
/// wide and takes the prism on the triangle of base 2.8 and height 4.8. Each wall is two
/// faces, the first `first` long from the apex. With `splines` the four wall faces are B-spline
/// surfaces: each plane written as its biquadratic patch over its own parameters, every row
/// of control points collinear and evenly spaced, as the walls of an extruded outline of
/// quadratic Beziers are kept. They are the same planes, point for point and parameter for
/// parameter, so every volume a chamfer takes off them is a polyhedron's.
fn v_notched_block(first: f64, splines: bool) -> Body {
    use solidcore_record::brep::Surface;
    let at = |l: f64, side: f64| [12.0 + l * 0.96, side * l * 0.28];
    let corners = [
        [0.0, -8.0],
        [16.8, -8.0],
        at(5.0, -1.0),
        at(first, -1.0),
        at(0.0, 1.0),
        at(first, 1.0),
        at(5.0, 1.0),
        [16.8, 8.0],
        [0.0, 8.0],
    ];
    let profile: Vec<Curve> = (0..corners.len())
        .map(|i| {
            let (p, q) = (corners[i], corners[(i + 1) % corners.len()]);
            Curve::Line {
                start: [p[0], p[1], 0.0],
                end: [q[0], q[1], 0.0],
            }
        })
        .collect();
    let block = extrude(
        &profile,
        [0.0, 0.0, 1.0],
        10.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    if !splines {
        return block;
    }
    let (mut record, _) = block.to_record().unwrap();
    let mut walls = 0;
    for face in &mut record.faces {
        let Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } = face.surface
        else {
            panic!("the block's faces are planes: {:?}", face.surface)
        };
        // the notch's walls are the upright faces that lean in both x and y
        let normal = [
            u_axis[1] * v_axis[2] - u_axis[2] * v_axis[1],
            u_axis[2] * v_axis[0] - u_axis[0] * v_axis[2],
        ];
        if normal[0].abs() < 1e-6 || normal[1].abs() < 1e-6 {
            continue;
        }
        let [[u0, u1], [v0, v1]] = face.domain;
        let point = |u: f64, v: f64| [0, 1, 2].map(|k| origin[k] + u * u_axis[k] + v * v_axis[k]);
        let us = [u0, (u0 + u1) / 2.0, u1];
        let vs = [v0, (v0 + v1) / 2.0, v1];
        face.surface = Surface::Spline {
            u_knots: vec![u0, u0, u0, u1, u1, u1],
            v_knots: vec![v0, v0, v0, v1, v1, v1],
            points: us
                .iter()
                .map(|&u| vs.iter().map(|&v| point(u, v)).collect())
                .collect(),
        };
        walls += 1;
    }
    assert_eq!(walls, 4, "the notch has two walls of two faces each");
    let (body, _) = Body::from_record(&record, false).unwrap();
    // the walls are still B-splines once read: not taken for the planes they lie in
    let (read, _) = body.to_record().unwrap();
    let kept = read
        .faces
        .iter()
        .filter(|f| matches!(f.surface, Surface::Spline { .. }))
        .count();
    assert_eq!(kept, 4, "the walls read back as B-splines");
    body
}

/// SolidCraft #28112 (the top edges of an extruded letter R, chamfered 0.2, refused where its
/// bowl meets its leg): two chamfers `d` on the top edges of a notch's walls
/// ([`v_notched_block`]). The top face is all round the apex but for the notch, so neither
/// chamfer ends at the apex: each runs on behind it, over its wall's plane continued, to
/// where it meets the other, on the notch's bisector plane `y = 0` (the body is mirrored in
/// it). Their rails on the top face cross at (12 - 25 d / 7, 0, 10), `d / sin(a / 2)` from the
/// apex and `d / tan(a / 2)` = 24 d / 7 behind it along each wall, and the crease runs from
/// there down to the apex edge at (12, 0, 10 - d).
///
/// Each chamfer takes the prism of section `d^2 / 2` along its wall's top edge, cut by
/// `y = 0` behind the apex and by the block's side `x = 16.8` at the far end. A prism cut by
/// planes has its section's area times its length through the section's centroid, which is
/// `d / 3` in from the wall: that line meets `y = 0` (d / 3)(24 / 7) behind the apex and
/// `x = 16.8` (d / 3)(7 / 24) past the edge's end (the wall leans 7 in 24 against both). So
/// each takes `d^2 / 2 (5 + (d / 3)(24 / 7 + 7 / 24))` and the two
/// `5 d^2 + 625 d^3 / 504`.
///
/// On plane walls this built at every size. On B-spline walls the corner looked for the
/// rails' crossing only as far past each wall as half its own length, 0.375 on the first
/// faces 0.75 long: 24 d / 7 is past that from d = 0.11, and the blend failed with a
/// bare status (the rails' crossing not converged).
#[test]
fn chamfers_in_a_notch_run_on_behind_its_apex_to_their_crossing() {
    all_fixes();
    let first = 0.75;
    for splines in [false, true] {
        for d in [0.1, 0.2, 0.5, 1.0] {
            let b = v_notched_block(first, splines);
            let before = b.volume(1e-10).unwrap();
            assert!((before - 2620.8).abs() < 1e-9, "{before}");
            let picks: Vec<usize> = [1.0, -1.0]
                .iter()
                .flat_map(|&side| {
                    [first / 2.0, (first + 5.0) / 2.0]
                        .map(|l| edge_at(&b, [12.0 + l * 0.96, side * l * 0.28, 10.0]))
                })
                .collect();
            let sizes = vec![d; picks.len()];
            blend(&b, Blend::Chamfer, &picks, &sizes, &[], Corners::Filled)
                .unwrap_or_else(|e| panic!("splines {splines}, {d}: {e}"));
            assert!(
                b.check(CheckLevel::All).unwrap().is_valid(),
                "splines {splines}, {d}"
            );
            let removed = before - b.volume(1e-10).unwrap();
            let want = 5.0 * d * d + 625.0 * d.powi(3) / 504.0;
            // the result is a polyhedron and its volume exact: what is left is the rounding
            // of two volumes near 2620.8 (4.5e-13 a unit in the last place), 3.3e-13 at most
            // here
            assert!(
                (removed - want).abs() <= 1e-11,
                "splines {splines}, {d}: {removed} vs {want}"
            );
            // the crease's two ends are vertices of the result
            let (record, _) = b.to_record().unwrap();
            for end in [[12.0 - 25.0 * d / 7.0, 0.0, 10.0], [12.0, 0.0, 10.0 - d]] {
                let near = record.vertices.iter().any(|v| {
                    let q = v.point;
                    (q[0] - end[0]).abs() + (q[1] - end[1]).abs() + (q[2] - end[2]).abs() < 1e-7
                });
                assert!(near, "splines {splines}, {d}: no vertex at {end:?}");
            }
        }
    }
}

/// [`v_notched_block`] with its walls bowed: each of the four wall faces is the extrusion of a
/// quadratic Bezier over its chord, the middle control point `bow` off the chord's middle
/// towards the notch's inside, so the two walls of the notch bend apart behind its apex
/// (a letter's outline is such arcs). The apex stays at (12, 0) and the body mirrored in
/// `y = 0`. A wall leaves the apex along `(first / 2)(24, +-7) / 25 + bow (7, -+24) / 25`.
fn bowed_notched_block(first: f64, bow: f64) -> Body {
    let (c, s) = (0.96, 0.28);
    let at = |l: f64, side: f64| [12.0 + l * c, side * l * s];
    let arc = |p: [f64; 2], q: [f64; 2], side: f64| {
        let m = [
            (p[0] + q[0]) / 2.0 + bow * s,
            (p[1] + q[1]) / 2.0 - side * bow * c,
        ];
        Curve::Nurbs {
            degree: 2,
            points: vec![
                [p[0], p[1], 0.0, 1.0],
                [m[0], m[1], 0.0, 1.0],
                [q[0], q[1], 0.0, 1.0],
            ],
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        }
    };
    let line = |p: [f64; 2], q: [f64; 2]| Curve::Line {
        start: [p[0], p[1], 0.0],
        end: [q[0], q[1], 0.0],
    };
    let profile = vec![
        line([0.0, -8.0], [16.8, -8.0]),
        line([16.8, -8.0], at(5.0, -1.0)),
        arc(at(5.0, -1.0), at(first, -1.0), -1.0),
        arc(at(first, -1.0), at(0.0, -1.0), -1.0),
        arc(at(0.0, 1.0), at(first, 1.0), 1.0),
        arc(at(first, 1.0), at(5.0, 1.0), 1.0),
        line(at(5.0, 1.0), [16.8, 8.0]),
        line([16.8, 8.0], [0.0, 8.0]),
        line([0.0, 8.0], [0.0, -8.0]),
    ];
    extrude(
        &profile,
        [0.0, 0.0, 1.0],
        10.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap()
}

/// As [`chamfers_in_a_notch_run_on_behind_its_apex_to_their_crossing`], on walls that bend
/// apart behind the apex ([`bowed_notched_block`]). An extruded arc continued past its end
/// runs on straight along its tangent there, so behind the apex each chamfer runs over its
/// wall's tangent plane at the apex edge and the two meet as on plane walls: their crease
/// ends on the apex edge at (12, 0, 10 - d) and on the top face at (12 - d / sin(h), 0, 10),
/// for walls leaving the apex at the angle `h` to `y = 0`.
///
/// The corner sized its search for that crossing from the rails' osculating circles at the
/// apex. Circles that bend apart stop meeting at a size the rails still cross at (here every
/// size), and the search then stayed within half a wall face of the apex and failed.
#[test]
fn chamfers_in_a_notch_of_walls_bending_apart_still_meet_behind_its_apex() {
    all_fixes();
    let first = 0.75;
    for (bow, d) in [(0.04, 0.2), (0.04, 0.3), (0.01, 0.5)] {
        let b = bowed_notched_block(first, bow);
        let picks: Vec<usize> = [1.0, -1.0]
            .iter()
            .flat_map(|&side: &f64| {
                // each arc's middle: its chord's middle moved half the bow
                [first / 2.0, (first + 5.0) / 2.0].map(|l| {
                    edge_at(
                        &b,
                        [
                            12.0 + l * 0.96 + bow / 2.0 * 0.28,
                            side * (l * 0.28 - bow / 2.0 * 0.96),
                            10.0,
                        ],
                    )
                })
            })
            .collect();
        let sizes = vec![d; picks.len()];
        blend(&b, Blend::Chamfer, &picks, &sizes, &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("bow {bow}, {d}: {e}"));
        assert!(
            b.check(CheckLevel::All).unwrap().is_valid(),
            "bow {bow}, {d}"
        );
        let (record, _) = b.to_record().unwrap();
        let low = record.vertices.iter().any(|v| {
            let q = v.point;
            (q[0] - 12.0).abs() + q[1].abs() + (q[2] - (10.0 - d)).abs() < 1e-7
        });
        assert!(low, "bow {bow}, {d}: no vertex at the crease's low end");
        // the wall's direction leaving the apex, and its tangents' crossing
        let (tx, ty) = (
            first / 2.0 * 0.96 + bow * 0.28,
            first / 2.0 * 0.28 - bow * 0.96,
        );
        let lines = 12.0 - d * tx.hypot(ty) / ty;
        let top = record.vertices.iter().any(|v| {
            let q = v.point;
            (q[0] - lines).abs() + q[1].abs() + (q[2] - 10.0).abs() < 1e-7
        });
        assert!(top, "bow {bow}, {d}: no vertex at ({lines}, 0, 10)");
    }
}

/// The middles of the octahedron's edges, in the order they are chamfered.
const OCTAHEDRON_EDGES: [[f64; 3]; 12] = [
    [5.0, 5.0, 0.0],
    [-5.0, 5.0, 0.0],
    [-5.0, -5.0, 0.0],
    [5.0, -5.0, 0.0],
    [5.0, 0.0, 5.0],
    [0.0, 5.0, 5.0],
    [-5.0, 0.0, 5.0],
    [0.0, -5.0, 5.0],
    [5.0, 0.0, -5.0],
    [0.0, 5.0, -5.0],
    [-5.0, 0.0, -5.0],
    [0.0, -5.0, -5.0],
];

/// The octahedron |x| + |y| + |z| <= 10.
fn octahedron() -> Body {
    let a = 10.0_f64;
    let waist = [[a, 0.0, 0.0], [0.0, a, 0.0], [-a, 0.0, 0.0], [0.0, -a, 0.0]];
    let section: Vec<Curve> = (0..4)
        .map(|i| Curve::Line {
            start: waist[i],
            end: waist[(i + 1) % 4],
        })
        .collect();
    let upper = loft_to_point(&section, [0.0, 0.0, a]).unwrap();
    let lower = loft_to_point(&section, [0.0, 0.0, -a]).unwrap();
    solidcore_ops::boolean::boolean(upper, lower, solidcore_ops::BooleanOp::Union)
        .unwrap()
        .unwrap()
}

/// brep-bench `chamfer/octahedron-all-edges-mitered`: the octahedron |x| + |y| + |z| <= 10, its 12
/// edges chamfered one at a time, sqrt 6 back along both faces. Each chamfer between two of the
/// octahedron's planes (normals (1, 1, 1) / sqrt 3 and its kin) takes the half-space beyond the
/// plane its contact lines span: for the edge from (10, 0, 0) to (0, 10, 0) the plane x + y = 8
/// (the contact lines lie sqrt 6 in along each face, at a depth of 2 / sqrt 2 = sqrt 2 along the
/// normal (1, 1, 0) / sqrt 2 from the edge at x + y = 10). Where an edge's ends already lie on
/// earlier chamfers, its plane runs on into them, trimming them: the executives refused that
/// (the rail leaves its face and the blend ends on more than one face), and it is cut as the
/// half-space ([`solidcore_ops::chamfer_sides`]'s run-out cut). After all twelve the solid is the
/// octahedron cut by |x| + |y| <= 8, |y| + |z| <= 8 and |z| + |x| <= 8. At height z its section
/// is the diamond |x| + |y| <= m, m = min(10 - |z|, 8), within the square |x|, |y| <= k = 8 - |z|:
/// `128 - 4 z^2` for |z| <= 2 (the diamond's four tips, (m - k)^2 each, cut off),
/// `2 (10 - |z|)^2 - 16` for 2 <= |z| <= 6, and the square `4 k^2` for 6 <= |z| <= 8.
/// Integrated: `2 (256 - 32/3 + 704/3 + 32/3) = 2944 / 3`. Its faces are the octahedron's 8,
/// trimmed to triangles (64 sqrt 3 in all), and the 12 cuts' rectangles (288 sqrt 2): 20.
#[test]
fn an_octahedron_s_edges_chamfered_one_at_a_time_cut_their_half_spaces() {
    all_fixes();
    let mut body = octahedron();
    let d = 6.0_f64.sqrt();
    for (i, p) in OCTAHEDRON_EDGES.iter().enumerate() {
        let (record, _) = body.to_record().unwrap();
        let (b, _) = Body::from_record(&record, true).unwrap();
        let e = edge_at(&b, *p);
        let [(face, _), _] = solidcore_ops::edge_faces_along(&b, e, [0.0, 0.0, 1.0]).unwrap();
        solidcore_ops::chamfer_sides(&b, &[e], &[face], d, ChamferSecond::Distance(d))
            .unwrap_or_else(|e| panic!("step {i} at {p:?}: {e:?}"));
        body = b;
    }
    let report = body.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");
    assert_eq!(body.counts().unwrap()[0], 20);
    let v = body.volume(1e-12).unwrap();
    let want = 2944.0 / 3.0;
    assert!((v - want).abs() < 1e-9 * want, "volume {v} vs {want}");
    let area = body.area(1e-12).unwrap();
    let want_area = 64.0 * det::sqrt(3.0) + 288.0 * det::sqrt(2.0);
    assert!(
        (area - want_area).abs() < 1e-9 * want_area,
        "area {area} vs {want_area}"
    );
}

/// The octahedron's sixth chamfer, the first that only the half-space cut builds, on the
/// octahedron with something joined to it that the chamfer does not reach: it takes what it takes
/// of the octahedron alone, and nothing of what was joined. The parts are not convex: a post on the
/// lower tip, one on the tip at y = -10, and an arm past a gap that stands on the chamfered edge's
/// line, held by a bridge below it. A post on the chamfer's own band is refused, the body as it
/// was.
#[test]
fn a_chamfer_cut_as_its_half_space_leaves_what_it_does_not_reach() {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::BooleanOp;
    all_fixes();
    let d = det::sqrt(6.0);
    let chamfer = |b: &Body, p: [f64; 3]| {
        let e = edge_at(b, p);
        let [(face, _), _] = solidcore_ops::edge_faces_along(b, e, [0.0, 0.0, 1.0]).unwrap();
        solidcore_ops::chamfer_sides(b, &[e], &[face], d, ChamferSecond::Distance(d))
    };
    let mut body = octahedron();
    for p in &OCTAHEDRON_EDGES[..5] {
        let (record, _) = body.to_record().unwrap();
        body = Body::from_record(&record, true).unwrap().0;
        chamfer(&body, *p).unwrap();
    }
    let joined = |parts: &[([f64; 3], [f64; 3])]| {
        let mut b = body.copy().unwrap();
        for (corner, size) in parts {
            let part = make_box(*corner, *size).unwrap();
            b = boolean(b, part, BooleanOp::Union).unwrap().unwrap();
        }
        b
    };
    let taken = |what: &str, b: &Body| {
        let before = b.volume(1e-12).unwrap();
        chamfer(b, OCTAHEDRON_EDGES[5]).unwrap_or_else(|e| panic!("{what}: {e:?}"));
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{what}");
        assert_eq!(b.to_record().unwrap().0.shells.len(), 1, "{what}");
        before - b.volume(1e-12).unwrap()
    };
    let want = taken("alone", &joined(&[]));
    for (what, parts) in [
        ("lower post", &[([-0.3, -0.3, -14.0], [0.6, 0.6, 8.0])][..]),
        ("side post", &[([-0.3, -14.0, -0.3], [0.6, 8.0, 0.6])][..]),
        (
            "arm",
            &[
                ([-1.0, -1.0, -9.0], [2.0, 16.0, 2.0]),
                ([-1.0, 13.0, -9.0], [2.0, 2.0, 6.0]),
            ][..],
        ),
    ] {
        let got = taken(what, &joined(parts));
        assert!(
            (got - want).abs() < 1e-9 * 1000.0,
            "{what}: {got} vs {want}"
        );
    }
    let b = joined(&[([-0.15, 4.7, 4.7], [0.3, 0.3, 6.0])]);
    let (before, _) = b.to_record().unwrap();
    let r = chamfer(&b, OCTAHEDRON_EDGES[5]);
    assert!(r.is_err(), "a post on the band: {r:?}");
    assert!(
        b.to_record().unwrap().0 == before,
        "a post on the band: changed"
    );
}

/// The first face of `body` that is not one of edge `e`'s two.
fn face_off_edge(body: &Body, e: usize) -> usize {
    let [(f, _), (g, _)] = solidcore_ops::edge_faces_along(body, e, [0.0, 0.0, 1.0]).unwrap();
    (0..body.counts().unwrap()[0])
        .find(|&x| x != f && x != g)
        .unwrap()
}

/// `chamfer_sides` of edge `e` by `d` both ways, along a face that is not the edge's, is refused
/// as invalid input and leaves the body as it was.
fn refused_off_its_faces(body: &Body, e: usize, d: f64, what: &str) {
    let face = face_off_edge(body, e);
    let (before, _) = body.to_record().unwrap();
    let r = solidcore_ops::chamfer_sides(body, &[e], &[face], d, ChamferSecond::Distance(d));
    assert!(
        matches!(
            r,
            Err(Error::BlendFailed {
                class: solidcore::error::ErrorKind::InvalidInput,
                ..
            })
        ),
        "{what}: {r:?}"
    );
    let (after, _) = body.to_record().unwrap();
    assert!(before == after, "{what}: the body changed");
}

/// A chamfer of equal distances along a face that is not one of its edge's is the caller's
/// mistake, not a chamfer without room: it is not retried as the half-space cut, which is not told
/// the face. On a 10 mm box's edge the executives build the chamfer along either of the edge's own
/// faces (1 mm: the box less a prism of 1 * 1 / 2 * 10 = 5).
#[test]
fn an_equal_chamfer_along_a_face_not_its_edge_s_is_refused() {
    all_fixes();
    let cube = || make_box([0.0; 3], [10.0; 3]).unwrap();
    let at = [5.0, 0.0, 10.0];
    let b = cube();
    refused_off_its_faces(&b, edge_at(&b, at), 1.0, "the box");
    for side in 0..2 {
        let b = cube();
        let e = edge_at(&b, at);
        let (face, _) = solidcore_ops::edge_faces_along(&b, e, [0.0, 0.0, 1.0]).unwrap()[side];
        solidcore_ops::chamfer_sides(&b, &[e], &[face], 1.0, ChamferSecond::Distance(1.0)).unwrap();
        let v = b.volume(1e-12).unwrap();
        assert!((v - 995.0).abs() < 1e-9 * 995.0, "side {side}: volume {v}");
    }
}

/// The same at every step of the octahedron's chamfers one at a time: also where only the cut
/// builds the chamfer, the face is asked first; along the edge's own face each step builds.
#[test]
fn an_octahedron_s_chamfers_along_a_face_not_their_edge_s_are_refused() {
    all_fixes();
    let mut body = octahedron();
    let d = det::sqrt(6.0);
    for (i, p) in OCTAHEDRON_EDGES.iter().enumerate() {
        let (record, _) = body.to_record().unwrap();
        let (b, _) = Body::from_record(&record, true).unwrap();
        let e = edge_at(&b, *p);
        refused_off_its_faces(&b, e, d, &format!("step {i}"));
        let [(face, _), _] = solidcore_ops::edge_faces_along(&b, e, [0.0, 0.0, 1.0]).unwrap();
        solidcore_ops::chamfer_sides(&b, &[e], &[face], d, ChamferSecond::Distance(d))
            .unwrap_or_else(|e| panic!("step {i} at {p:?}: {e:?}"));
        body = b;
    }
}

/// A box of length `l`, 10 wide and 10 high at the origin, `other` joined to or cut from it, its
/// upright edge at the origin and its top edge along x = 0 chamfered 0.8, one after the other. Both
/// run into the end of its long top edge along y = 0, chamfered next.
fn block_with(l: f64, other: Option<(Body, solidcore_ops::BooleanOp)>) -> Body {
    let mut b = make_box([0.0; 3], [l, 10.0, 10.0]).unwrap();
    if let Some((other, op)) = other {
        b = solidcore_ops::boolean::boolean(b, other, op)
            .unwrap()
            .unwrap();
    }
    for p in [[0.0, 0.0, 5.0], [0.0, 5.0, 10.0]] {
        let e = edge_at(&b, p);
        let (d, up) = (0.8, [0.0, 0.0, 1.0]);
        chamfer_sides_facing(&b, &[e], d, ChamferSecond::Distance(d), up).unwrap();
    }
    b
}

/// The long edge of [`block_with`] chamfered 2, by `chamfer_sides` and by `blend`, each on its own
/// copy.
fn long_edge_chamfered(b: &Body) -> [(Body, Result<(), Error>); 2] {
    let at = [5.0, 0.0, 10.0];
    let one = b.copy().unwrap();
    let e = edge_at(&one, at);
    let up = [0.0, 0.0, 1.0];
    let r = chamfer_sides_facing(&one, &[e], 2.0, ChamferSecond::Distance(2.0), up);
    let two = b.copy().unwrap();
    let e = edge_at(&two, at);
    let s = blend(&two, Blend::Chamfer, &[e], &[2.0], &[], Corners::Filled).map(|_| ());
    [(one, r), (two, s)]
}

/// The long edge's chamfer, which the executives build: with y and u = 10 - z it takes
/// y + u <= 2 along the block, 2 x 20 = 40, less what the two earlier chamfers had taken of that,
/// x <= 0.8 - min(y, u): `4 (the integral over m from 0 to 0.8 of (1 - m)(0.8 - m))`, 0.938667.
///
/// It takes the same of a part that is not convex where the chamfer does not reach: a U, whose
/// other arm has an edge on the same line past a gap 5 deep, which stays as it is, a block with a
/// wall standing on it 5 back from the edge, and one with a round post touching the chamfer's far
/// line from outside. Nor does it take more where the edge ends at a step down, or at a groove,
/// lower or deeper than the chamfer reaches or not: it ends on the step's wall carried on down, as
/// it does with no earlier chamfers at its other end, and the edge past the step or the groove
/// stays. Where the executives refuse the chamfer, the half-space cut takes the same
/// ([`a_chamfer_cut_as_its_half_space_leaves_what_it_does_not_reach`]).
#[test]
fn a_chamfer_running_into_two_earlier_ones_takes_what_lies_beyond_it() {
    use solidcore_ops::BooleanOp;
    all_fixes();
    let gap = make_box([20.0, -1.0, 5.0], [3.0, 12.0, 6.0]).unwrap();
    let wall = make_box([5.0, 5.0, 10.0], [15.0, 5.0, 10.0]).unwrap();
    let post = solidcore_ops::make_cylinder([10.0, 2.2, 9.0], 0.2, 6.0).unwrap();
    let groove = |depth: f64| make_box([20.0, -1.0, 10.0 - depth], [3.0, 12.0, 2.0]).unwrap();
    let step = make_box([20.0, -1.0, 9.5], [11.0, 12.0, 2.0]).unwrap();
    let want = 40.0 - 4.0 * (0.64 - 0.576 + 0.512 / 3.0);
    for (what, b) in [
        ("block", block_with(20.0, None)),
        ("U", block_with(30.0, Some((gap, BooleanOp::Subtract)))),
        ("wall", block_with(20.0, Some((wall, BooleanOp::Union)))),
        ("post", block_with(20.0, Some((post, BooleanOp::Union)))),
        ("step", block_with(30.0, Some((step, BooleanOp::Subtract)))),
        (
            "groove 0.5",
            block_with(30.0, Some((groove(0.5), BooleanOp::Subtract))),
        ),
        (
            "groove 1.5",
            block_with(30.0, Some((groove(1.5), BooleanOp::Subtract))),
        ),
    ] {
        let before = b.volume(1e-12).unwrap();
        let shells = b.to_record().unwrap().0.shells.len();
        for (i, (made, r)) in long_edge_chamfered(&b).into_iter().enumerate() {
            r.unwrap_or_else(|e| panic!("{what} {i}: {e:?}"));
            assert!(
                made.check(CheckLevel::All).unwrap().is_valid(),
                "{what} {i}"
            );
            let took = before - made.volume(1e-12).unwrap();
            assert!(
                (took - want).abs() < 1e-9 * before,
                "{what} {i}: {took} vs {want}"
            );
            assert_eq!(
                made.to_record().unwrap().0.shells.len(),
                shells,
                "{what} {i}"
            );
        }
    }
}

/// The half-space cut takes only what the picked edge's chamfer takes, so it is not made where the
/// part is not convex all along the edge's line, and the executives' refusal stands, the body as it
/// was: under a post on the chamfer's band, square or round, which the cut left floating as a piece
/// of its own, a round one also half on the band, which the cut left overhanging: refused naming
/// the size that stays clear of that post, which stands 1.8 from the edge.
#[test]
fn a_chamfer_is_not_cut_as_its_half_space_under_a_post() {
    use solidcore_ops::BooleanOp;
    all_fixes();
    let square = make_box([10.0, 0.4, 9.0], [0.3, 0.3, 6.0]).unwrap();
    let pin = |y: f64| solidcore_ops::make_cylinder([10.0, y, 9.0], 0.2, 6.0).unwrap();
    for (what, b) in [
        (
            "square post",
            block_with(20.0, Some((square, BooleanOp::Union))),
        ),
        (
            "round post",
            block_with(20.0, Some((pin(0.5), BooleanOp::Union))),
        ),
        (
            "round post across the chamfer's far line",
            block_with(20.0, Some((pin(2.0), BooleanOp::Union))),
        ),
    ] {
        let (before, _) = b.copy().unwrap().to_record().unwrap();
        for (i, (made, r)) in long_edge_chamfered(&b).into_iter().enumerate() {
            assert!(
                matches!(
                    r,
                    Err(Error::NoRoom
                        | Error::NoRoomBecause { .. }
                        | Error::TooLarge { .. }
                        | Error::BlendFailed { .. })
                ),
                "{what} {i}: {r:?}, {} shells, {} mm3",
                made.to_record().unwrap().0.shells.len(),
                made.volume(1e-12).unwrap()
            );
            if let Err(Error::TooLarge { size, .. }) = r {
                assert!((1.78..1.8).contains(&size), "{what} {i}: {size}");
            } else {
                assert!(!what.contains("across"), "{what} {i}: {r:?} names no size");
            }
            assert!(made.to_record().unwrap().0 == before, "{what} {i}: changed");
        }
    }
}

/// #33634: chamfering the three bottom edges of a slot-ended tab whose 45-degree bevel step
/// (`w = 3`) is narrower than the chamfer size (`d = 8`) must stop at the bevel's far edge
/// (`x = -63`) rather than extending the bevel plane past it into `x < -63` (which took an
/// extra `2 * (d - w)^3 / 6 = 2 * 125/6 = 41.6667 mm^3`).
///
/// Closed-form removed volume for chamfer size `d` on the `L = 60` straight legs, `R = 10`
/// half-disc, and `w = 3` 45-degree end bevels:
/// - two straight legs: `60 * d^2`
/// - half-disc: `(pi / 2) * d^2 * (R - d / 3)`
/// - two end bevels:
///   - for `d <= w`: `2 * d^3 / 6 = d^3 / 3`
///   - for `d > w`: `2 * (w * d^2 / 2 - w^2 * d / 2 + w^3 / 6)` (bevel triangle plus
///     rectangular prism stopped at `x = -63`)
#[test]
fn issue_33634_chamfer_past_narrow_end_face_caps_at_end_edge() {
    use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
    use std::f64::consts::FRAC_PI_2;

    all_fixes();

    let closed_form_removed = |d: f64| -> f64 {
        let straight = 60.0 * d * d;
        let half_disc = FRAC_PI_2 * d * d * (10.0 - d / 3.0);
        let w = 3.0_f64;
        let ends = if d <= w {
            d * d * d / 3.0
        } else {
            w * d * d - w * w * d + w * w * w / 3.0
        };
        straight + half_disc + ends
    };

    let profile = [
        Curve::Line {
            start: [-73.0, -7.0, 0.0],
            end: [-63.0, -7.0, 0.0],
        },
        Curve::Line {
            start: [-63.0, -7.0, 0.0],
            end: [-60.0, -10.0, 0.0],
        },
        Curve::Line {
            start: [-60.0, -10.0, 0.0],
            end: [0.0, -10.0, 0.0],
        },
        Curve::Arc {
            center: [0.0, 0.0, 0.0],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: 10.0,
            start: -FRAC_PI_2,
            end: FRAC_PI_2,
        },
        Curve::Line {
            start: [0.0, 10.0, 0.0],
            end: [-60.0, 10.0, 0.0],
        },
        Curve::Line {
            start: [-60.0, 10.0, 0.0],
            end: [-63.0, 7.0, 0.0],
        },
        Curve::Line {
            start: [-63.0, 7.0, 0.0],
            end: [-73.0, 7.0, 0.0],
        },
        Curve::Line {
            start: [-73.0, 7.0, 0.0],
            end: [-73.0, -7.0, 0.0],
        },
    ];

    for d in [2.0, 3.0, 5.0, 8.0] {
        let body = extrude(
            &profile,
            [0.0, 0.0, 1.0],
            20.0,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap();
        let v0 = common::volume(&body);
        let edges = [
            edge_at(&body, [-30.0, -10.0, 0.0]),
            edge_at(&body, [10.0, 0.0, 0.0]),
            edge_at(&body, [-30.0, 10.0, 0.0]),
        ];
        blend(
            &body,
            Blend::Chamfer,
            &edges,
            &[d, d, d],
            &[],
            Corners::Filled,
        )
        .unwrap();
        let report = body.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "d={d}: {}", report.text);
        let removed = v0 - common::volume(&body);
        let want = closed_form_removed(d);
        assert!(
            (removed - want).abs() <= 1e-4,
            "d={d}: removed={removed:.6} want={want:.6} diff={:.6}",
            removed - want
        );
    }

    // Without the shank behind x = -63 (convex back corners at (-63, +-7)), the back wall
    // x = -63 clips the chamfer at the same plane and must remove the identical closed-form
    // volume at d = 5 and d = 8.
    let no_shank = [
        Curve::Line {
            start: [-63.0, -7.0, 0.0],
            end: [-60.0, -10.0, 0.0],
        },
        Curve::Line {
            start: [-60.0, -10.0, 0.0],
            end: [0.0, -10.0, 0.0],
        },
        Curve::Arc {
            center: [0.0, 0.0, 0.0],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: 10.0,
            start: -FRAC_PI_2,
            end: FRAC_PI_2,
        },
        Curve::Line {
            start: [0.0, 10.0, 0.0],
            end: [-60.0, 10.0, 0.0],
        },
        Curve::Line {
            start: [-60.0, 10.0, 0.0],
            end: [-63.0, 7.0, 0.0],
        },
        Curve::Line {
            start: [-63.0, 7.0, 0.0],
            end: [-63.0, -7.0, 0.0],
        },
    ];
    for d in [5.0, 8.0] {
        let body = extrude(
            &no_shank,
            [0.0, 0.0, 1.0],
            20.0,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap();
        let v0 = common::volume(&body);
        let edges = [
            edge_at(&body, [-30.0, -10.0, 0.0]),
            edge_at(&body, [10.0, 0.0, 0.0]),
            edge_at(&body, [-30.0, 10.0, 0.0]),
        ];
        blend(
            &body,
            Blend::Chamfer,
            &edges,
            &[d, d, d],
            &[],
            Corners::Filled,
        )
        .unwrap();
        let report = body.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "no_shank d={d}: {}", report.text);
        let removed = v0 - common::volume(&body);
        let want = closed_form_removed(d);
        assert!(
            (removed - want).abs() <= 1e-4,
            "no_shank d={d}: removed={removed:.6} want={want:.6} diff={:.6}",
            removed - want
        );
    }
}

/// #35737's part: the quarter cylinder (radius 30, z from -27.5 to 0, x and y positive)
/// hollowed 2 with its end on the plane y = 0 opened.
fn hollow_quarter_cylinder() -> Body {
    let p = [
        [0.0, 0.0, 0.0],
        [30.0, 0.0, 0.0],
        [30.0, 0.0, -27.5],
        [0.0, 0.0, -27.5],
    ];
    let profile: Vec<Curve> = (0..4)
        .map(|i| Curve::Line {
            start: p[i],
            end: p[(i + 1) % 4],
        })
        .collect();
    let b = revolve(
        &profile,
        [0.0; 3],
        [0.0, 0.0, 1.0],
        std::f64::consts::FRAC_PI_2,
        true,
    )
    .unwrap();
    let (record, order) = b.to_record().unwrap();
    let open = (0..record.faces.len())
        .find(|&f| solidcore_ops::pick::stored_face(&record, f, [15.0, 0.0, -14.25]).unwrap())
        .unwrap();
    shell(&b, &order, &[open], -2.0).unwrap();
    b
}

/// #35737's edges at the inner corner (28, 0, -2): the concave arc of the cavity's wall with
/// its ceiling, the convex upright line of the wall with the open end's rim, and the convex
/// line of the ceiling with the rim.
const HOLLOW_ARC: [f64; 3] = [19.798_989_873_223_33, 19.798_989_873_223_33, -2.0];
const HOLLOW_UPRIGHT: [f64; 3] = [28.0, 0.0, -13.75];
const HOLLOW_CEILING_LINE: [f64; 3] = [15.0, 0.0, -2.0];

/// Chamfers the edges at `picks` of #35737's part 0.5 in one blend; the result, the volume the
/// body gained, its counts and whether it checks.
fn chamfer_hollow(picks: &[[f64; 3]]) -> (Result<(), Error>, f64, [usize; 3], bool) {
    let b = hollow_quarter_cylinder();
    let before = b.volume(1e-10).unwrap();
    let edges: Vec<_> = picks.iter().map(|&p| edge_at(&b, p)).collect();
    let r = blend(&b, Blend::Chamfer, &edges, &[0.5], &[], Corners::Filled).map(|_| ());
    (
        r,
        b.volume(1e-10).unwrap() - before,
        b.counts().unwrap(),
        b.check(CheckLevel::All).unwrap().is_valid(),
    )
}

/// What the chamfer 0.5 of the cavity's arc (radius 28, concave, from the rim y = 0 to the
/// wall x = 2) adds, `ARC_ADDS`: the triangle with the corners (28, -2), (27.5, -2) and
/// (28, -2.5) in (r, z), swept at the radius r through the angle acos(2 / r), which is the
/// integral of (r - 27.5) r acos(2 / r) over r from 27.5 to 28.
/// What the upright's chamfer (convex, from z = -25.5 to -2) takes, `UPRIGHT_TAKES`: 23.5
/// times its section in (x, y), the triangle with the corners (28, 0), (28.5, 0) and
/// (27.995535714285715, 0.4999800697558466) less the segment of the circle on its chord.
const ARC_ADDS: f64 = 5.214_846_568_607_018;
const UPRIGHT_TAKES: f64 = 2.928_640_141_197_417_4;
/// Both together, their corner closed by the plane through (27.5, 0, -2), (28.5, 0, -2) and
/// (27.995535714285715, 0.4999800697558466, -2.5), where the rails cross on the wall: the
/// arc's wedge above that plane less the upright's prism below it.
/// A numeric integration of the three forms gives the three values within 1e-13.
const ARC_AND_UPRIGHT_ADD: f64 = 2.286_113_083_610_301_6;

/// A regular ring with inner apothem 6, outer apothem 10 and height 4. Vertex 0
/// lies on +x; foot and upright picks lie on straight edges, away from ends.
fn mitred_foot_ring(n: u32) -> (Body, Vec<[f64; 3]>, Vec<[f64; 3]>) {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::BooleanOp;
    let beta = std::f64::consts::PI / f64::from(n);
    let polygon = |apothem: f64| -> Vec<[f64; 2]> {
        (0..n)
            .map(|i| {
                let theta = 2.0 * beta * f64::from(i);
                [
                    apothem * det::cos(theta) / det::cos(beta),
                    apothem * det::sin(theta) / det::cos(beta),
                ]
            })
            .collect()
    };
    let inner = polygon(6.0);
    let body = boolean(
        prism(&polygon(10.0), 4.0),
        prism(&inner, 4.0),
        BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    let feet = inner
        .iter()
        .zip(inner.iter().cycle().skip(1))
        .map(|(a, b)| [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0, 0.0])
        .collect();
    let uprights = inner.iter().map(|p| [p[0], p[1], 2.0]).collect();
    (body, feet, uprights)
}

/// For beta = pi/n the round's plan R has area A = r^2 (tan beta - beta). Both chamfer faces
/// run on under the round, so its foot is at z = c + min(s1, s2), s1 and s2 the distances from
/// the two walls; it adds (h - c) A - m, m the integral of min(s1, s2) over R.
/// In bisector coordinates the upper half of R is 0 <= v <= r sin beta,
/// v tan beta <= u <= r sec beta - sqrt(r^2 - v^2), and min = u cos beta - |v| sin beta, so
/// m = r^3 [(tan beta + 2 sin beta) / 3 - beta]. For a square m/r^3 = 1/3 + sqrt(2)/3 - pi/4.
fn mitred_foot_round_integrals(n: u32, r: f64) -> (f64, f64) {
    let beta = std::f64::consts::PI / f64::from(n);
    (
        r * r * (det::tan(beta) - beta),
        r * r * r * ((det::tan(beta) + 2.0 * det::sin(beta)) / 3.0 - beta),
    )
}

/// Areas of the chamfer planes (outward normal down at 45 degrees) and the top.
fn mitred_foot_areas(body: &Body) -> (Vec<f64>, f64) {
    let order = body.own_order();
    let mut chamfers = Vec::new();
    let mut top = 0.0;
    for face in 0..order.faces.len() {
        let Some(normal) = body.face_plane_normal(&order, face).unwrap() else {
            continue;
        };
        let [_, _, nz] = normal.value;
        if (nz + std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-9 {
            chamfers.push(body.face_area(&order, face, 1e-12).unwrap());
        }
        if (nz - 1.0).abs() < 1e-9 {
            top += body.face_area(&order, face, 1e-12).unwrap();
        }
    }
    (chamfers, top)
}

/// #41234: both lower end planes continue under an inside corner round. Each
/// chamfer gains half R, with area A/sqrt(2) on its sloping plane; the top gains
/// all A, exactly as with no bottom chamfers. Reversing the picks changes nothing.
#[test]
fn an_inside_corner_round_ends_on_both_mitred_foot_chamfers() {
    all_fixes();
    for (n, c, r) in [
        (4, 0.5, 2.0),
        (4, 1.0, 1.0),
        (6, 0.5, 2.0),
        (6, 1.0, 3.0),
        (6, 0.5, 4.0),
    ] {
        let (area, moment) = mitred_foot_round_integrals(n, r);
        for reverse in [false, true] {
            let (body, feet, uprights) = mitred_foot_ring(n);
            let mut picks = [
                edge_at(&body, feet[0]),
                edge_at(&body, *feet.last().unwrap()),
            ];
            if reverse {
                picks.reverse();
            }
            blend(&body, Blend::Chamfer, &picks, &[c], &[], Corners::Filled).unwrap();
            let before = body.volume(1e-12).unwrap();
            let (old_chamfers, old_top) = mitred_foot_areas(&body);
            let old_faces = body.own_order().faces.len();
            assert_eq!(old_chamfers.len(), 2);
            let picked = edge_at(&body, uprights[0]);
            blend(&body, Blend::Round, &[picked], &[r], &[], Corners::Filled).unwrap();
            let report = body.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "n={n}, c={c}, r={r}: {report}");
            let added = body.volume(1e-12).unwrap() - before;
            let want = (4.0 - c) * area - moment;
            assert!(
                (added - want).abs() < 1e-7,
                "n={n}, c={c}, r={r}: {added} vs {want}"
            );
            // the round's own face, and nothing beside the chamfers it ends on
            assert_eq!(body.own_order().faces.len(), old_faces + 1);
            let (chamfers, top) = mitred_foot_areas(&body);
            assert_eq!(chamfers.len(), 2);
            for got in chamfers {
                let want = old_chamfers[0] + area * std::f64::consts::FRAC_1_SQRT_2;
                assert!((got - want).abs() < 1e-7, "chamfer: {got} vs {want}");
            }
            assert!(
                (top - old_top - area).abs() < 1e-7,
                "top: {top} vs {}",
                old_top + area
            );
        }
    }
}

/// Three and four wall corners in one call have disjoint plans, so their
/// volumes add. Each chamfer gains A/sqrt(2) at each of its two ends.
#[test]
fn three_and_four_inside_corners_end_on_all_their_foot_chamfers_together() {
    all_fixes();
    for n in [3, 4] {
        for c in [0.5, 1.0] {
            let r = 1.0;
            let (area, moment) = mitred_foot_round_integrals(n, r);
            for reverse in [false, true] {
                let (body, feet, uprights) = mitred_foot_ring(n);
                let mut picks: Vec<_> = feet.iter().map(|&p| edge_at(&body, p)).collect();
                if reverse {
                    picks.reverse();
                }
                blend(&body, Blend::Chamfer, &picks, &[c], &[], Corners::Filled).unwrap();
                let before = body.volume(1e-12).unwrap();
                let (old_chamfers, old_top) = mitred_foot_areas(&body);
                let mut picks: Vec<_> = uprights.iter().map(|&p| edge_at(&body, p)).collect();
                if reverse {
                    picks.reverse();
                }
                blend(&body, Blend::Round, &picks, &[r], &[], Corners::Filled).unwrap();
                assert!(body.check(CheckLevel::All).unwrap().is_valid());
                let added = body.volume(1e-12).unwrap() - before;
                let want = f64::from(n) * ((4.0 - c) * area - moment);
                assert!(
                    (added - want).abs() < 1e-7,
                    "n={n}, c={c}: {added} vs {want}"
                );
                let (chamfers, top) = mitred_foot_areas(&body);
                assert_eq!(chamfers.len(), n as usize);
                for got in chamfers {
                    let want = old_chamfers[0] + area * std::f64::consts::SQRT_2;
                    assert!((got - want).abs() < 1e-7, "chamfer: {got} vs {want}");
                }
                assert!((top - old_top - f64::from(n) * area).abs() < 1e-7);
            }
        }
    }
}

/// Convex control: the two planes already cut a box's bottom corner round.
/// For r=1, min(s1,s2) <= 1-1/sqrt(2) < c, so the removed height is
/// h-c+min(s1,s2). Its moment is r^3 (1/3-pi/4+sqrt(2)/3), from the two
/// coordinate moments r^3 (5/6-pi/4) less the max moment above.
#[test]
fn an_outside_corner_round_keeps_its_two_chamfer_end_and_top() {
    all_fixes();
    let pi = std::f64::consts::PI;
    let area = 1.0 - pi / 4.0;
    let moment = 1.0 / 3.0 - pi / 4.0 + std::f64::consts::SQRT_2 / 3.0;
    for c in [0.5, 1.0] {
        for reverse in [false, true] {
            let body = make_box([0.0; 3], [20.0, 20.0, 4.0]).unwrap();
            let mut picks = [
                edge_at(&body, [10.0, 0.0, 0.0]),
                edge_at(&body, [0.0, 10.0, 0.0]),
            ];
            if reverse {
                picks.reverse();
            }
            blend(&body, Blend::Chamfer, &picks, &[c], &[], Corners::Filled).unwrap();
            let before = body.volume(1e-12).unwrap();
            let (_, old_top) = mitred_foot_areas(&body);
            let picked = edge_at(&body, [0.0, 0.0, 2.0]);
            blend(&body, Blend::Round, &[picked], &[1.0], &[], Corners::Filled).unwrap();
            assert!(body.check(CheckLevel::All).unwrap().is_valid());
            let removed = before - body.volume(1e-12).unwrap();
            let want = (4.0 - c) * area + moment;
            assert!((removed - want).abs() < 1e-7, "c={c}: {removed} vs {want}");
            let (_, top) = mitred_foot_areas(&body);
            assert!((old_top - top - area).abs() < 1e-7);
        }
    }
}

/// #35737: each of the two edges alone is chamfered, with the volumes above.
#[test]
fn a_hollow_quarter_cylinder_s_arc_and_upright_are_chamfered_alone() {
    all_fixes();
    let (r, dv, counts, valid) = chamfer_hollow(&[HOLLOW_ARC]);
    assert!(r.is_ok() && valid, "{r:?}");
    assert!((dv - ARC_ADDS).abs() <= 1e-9, "{dv}");
    assert_eq!(counts, [10, 21, 14]);
    let (r, dv, counts, valid) = chamfer_hollow(&[HOLLOW_UPRIGHT]);
    assert!(r.is_ok() && valid, "{r:?}");
    assert!((dv + UPRIGHT_TAKES).abs() <= 1e-9, "{dv}");
    assert_eq!(counts, [10, 21, 14]);
}

/// #35737: the concave arc and the convex upright, chamfered together, failed where they meet
/// (`NotFound`): the wall between them is a cylinder, and the corner's face was made between
/// planes only. The other two faces at the corner are planes; the volume gained is
/// `ARC_AND_UPRIGHT_ADD` within 1e-9.
#[test]
fn a_concave_arc_and_a_convex_line_are_chamfered_together_across_a_cylinder() {
    all_fixes();
    for picks in [[HOLLOW_ARC, HOLLOW_UPRIGHT], [HOLLOW_UPRIGHT, HOLLOW_ARC]] {
        let (r, dv, counts, valid) = chamfer_hollow(&picks);
        assert!(r.is_ok() && valid, "{r:?}");
        assert_eq!(counts, [12, 26, 17]);
        assert!((dv - ARC_AND_UPRIGHT_ADD).abs() <= 1e-9, "{dv}");
    }
}

/// What the arc (radius 28, concave, size `c`) and the ceiling's line with the rim (convex,
/// size `s`) add together at one corner of #35737's part, less what the arc's chamfer adds
/// alone; `x0` is where the line's other end is. In the plan (x, y) the corner's face is the
/// upright line through (28, 0) and P = (sqrt((28 - c)^2 - s^2), s), where the rails cross on
/// the ceiling, so x = 28 - m y with m = (28 - P.x) / s. Between it and the rim:
/// - the line's prism, of the height s - y, runs from x0 to that face: the integral of
///   (s - y) (28 - m y - x0) over y from 0 to s, taken off;
/// - the arc's wedge, of the height r - (28 - c), is not there: the integral of
///   (r - (28 - c)) r t(r) over r from 28 - c to 28 (Simpson's rule), t the angle at which the
///   face meets the radius r, atan(m) - acos(28 / (r sqrt(1 + m^2))).
fn arc_and_ceiling_corner(c: f64, s: f64, x0: f64) -> f64 {
    let px = ((28.0 - c) * (28.0 - c) - s * s).sqrt();
    let m = (28.0 - px) / s;
    let prism = (28.0 - x0) * s * s / 2.0 - m * s * s * s / 6.0;
    let wedge = |r: f64| {
        let t = det::atan2(m, 1.0) - det::acos((28.0 / (r * (1.0 + m * m).sqrt())).min(1.0));
        (r - (28.0 - c)) * r * t
    };
    -prism - simpson(wedge, 28.0 - c, 28.0)
}

/// Simpson's rule over 2000 steps.
fn simpson(f: impl Fn(f64) -> f64, a: f64, b: f64) -> f64 {
    let h = (b - a) / 2000.0;
    let inner: f64 = (1..2000)
        .map(|i| f64::from(2 + 2 * (i % 2)) * f(a + h * f64::from(i)))
        .sum();
    (f(a) + inner + f(b)) * h / 3.0
}

/// Chamfers the arc `c` and the line `s` of `b` in one blend, in both orders: the body checks,
/// has two more faces and `corners` corner faces, and its volume changes by `want`.
fn chamfer_arc_and_line(
    b: &Body,
    arc: [f64; 3],
    line: [f64; 3],
    c: f64,
    s: f64,
    corners: usize,
    want: f64,
) {
    let (faces, before) = (b.counts().unwrap()[0], b.volume(1e-10).unwrap());
    for (picks, sizes) in [([arc, line], [c, s]), ([line, arc], [s, c])] {
        let b = b.copy().unwrap();
        let e = picks.map(|p| edge_at(&b, p));
        let r = blend(&b, Blend::Chamfer, &e, &sizes, &[], Corners::Filled);
        assert!(r.is_ok(), "arc {c} line {s}: {r:?}");
        assert!(
            b.check(CheckLevel::All).unwrap().is_valid(),
            "arc {c} line {s}"
        );
        assert_eq!(
            b.counts().unwrap()[0],
            faces + 2 + corners,
            "arc {c} line {s}"
        );
        let dv = b.volume(1e-10).unwrap() - before;
        assert!(
            (dv - want).abs() <= 1e-8,
            "arc {c} line {s}: {dv} vs {want}"
        );
    }
}

/// #35737's third pair: the same corner's arc and its ceiling's line with the rim. The edge
/// left sharp is then the upright, a line of the cylinder; the corner was refused
/// (`NotFound`) because one of that edge's faces is no plane.
#[test]
fn a_concave_arc_and_a_convex_line_are_chamfered_together_across_a_plane() {
    all_fixes();
    let b = hollow_quarter_cylinder();
    for (c, s) in [(0.2, 0.2), (0.5, 0.5), (1.0, 1.0), (1.5, 0.5), (0.5, 1.5)] {
        // the arc's chamfer alone, `ARC_ADDS` at c = 0.5
        let arc = simpson(
            |r| (r - (28.0 - c)) * r * det::acos(2.0 / r),
            28.0 - c,
            28.0,
        );
        let want = arc + arc_and_ceiling_corner(c, s, 2.0);
        chamfer_arc_and_line(&b, HOLLOW_ARC, HOLLOW_CEILING_LINE, c, s, 1, want);
    }
}

/// What the half cylinder's arc and line add together, where they meet at both their ends.
fn arc_and_line_of_the_half(c: f64, s: f64) -> f64 {
    let arc = simpson(|r| (r - (28.0 - c)) * r, 28.0 - c, 28.0) * std::f64::consts::PI;
    arc + 2.0 * arc_and_ceiling_corner(c, s, 0.0)
}

/// #35737's part revolved through 180 degrees.
fn hollow_half_cylinder(k: &mut Kernel) -> solidcore::Result<Brep> {
    let outer = create_cylinder(k, Point3::new(0.0, 0.0, -27.5), 30.0, 27.5)?;
    let cavity = create_cylinder(k, Point3::new(0.0, 0.0, -25.5), 28.0, 23.5)?;
    let hollow = boolean_difference(k, outer, cavity)?;
    let front = create_box(k, Point3::new(-40.0, -40.0, -40.0), 80.0, 40.0, 80.0)?;
    boolean_difference(k, hollow, front)
}

/// The same edges of the half cylinder, where they meet at both their ends.
#[test]
fn an_arc_and_the_line_between_its_ends_are_chamfered_together() {
    all_fixes();
    let half = built(hollow_half_cylinder);
    let part = std::f64::consts::FRAC_PI_2 * (30.0 * 30.0 * 27.5 - 28.0 * 28.0 * 23.5);
    assert!((half.volume(1e-10).unwrap() - part).abs() <= 1e-8);
    for (c, s) in [(0.2, 0.2), (0.5, 0.5), (1.0, 1.0), (1.5, 0.5), (0.5, 1.5)] {
        let want = arc_and_line_of_the_half(c, s);
        chamfer_arc_and_line(&half, [0.0, 28.0, -2.0], [0.0, 0.0, -2.0], c, s, 2, want);
    }
}

/// The half cylinder's complement, a cylinder of radius 28 with one half of its top cut lower:
/// there the arc is convex, the line concave and the sharp edges run on into the cylinder, and
/// what the half cylinder gains the stepped one loses.
#[test]
fn a_convex_arc_and_a_concave_line_are_chamfered_together_on_a_stepped_cylinder() {
    all_fixes();
    let stepped = stepped_cylinder();
    for (c, s) in [(0.2, 0.2), (0.5, 0.5), (1.0, 1.0), (1.5, 0.5), (0.5, 1.5)] {
        let want = -arc_and_line_of_the_half(c, s);
        chamfer_arc_and_line(&stepped, [-28.0, 0.0, 0.0], [0.0, 0.0, 0.0], c, s, 2, want);
    }
}

/// The cylinder of radius 28 from z = -20 to 10, cut down to z = 0 where x is negative.
fn stepped_cylinder() -> Body {
    built(|k| {
        let cyl = create_cylinder(k, Point3::new(0.0, 0.0, -20.0), 28.0, 30.0)?;
        let cut = create_box(k, Point3::new(-40.0, -40.0, 0.0), 40.0, 80.0, 20.0)?;
        boolean_difference(k, cyl, cut)
    })
}

/// What the concave line and the convex upright of a step on a cylinder (#42911) gain together,
/// chamfered `c` and `s`, where the edge left sharp is the arc of the low top. In the frame of
/// the stepped cylinder (radius `r` about the z axis, the riser on x = 0 with the high part, 10
/// high, at x > 0 and the low top on z = 0 at x < 0, the upright at y = r):
/// - the concave chamfer's rails are z = c on the riser and x = -c on the low top, the convex
///   one's y = r - s on the riser and the upright line through P, at the chord s from the
///   corner V = (0, r, 0) on the cylinder; the rails cross on the riser at X = (0, r - s, c);
/// - the corner's face is the cone from X over the arc from P through V to R = (-c, sqrt(r^2 -
///   c^2)), where the concave chamfer's rail on the low top meets it: above the plan point a
///   fraction t of the way from X's foot to the circle its height is c (1 - t). In polar
///   coordinates about X's foot, out to the circle at the distance rho, the material it holds
///   above z = 0 is the integral of c rho^2 / 6 over the angle from P's direction to R's;
/// - the high part's 10 above the same sector at x > 0 (from P's direction to the riser's) is
///   gone: 10 times the integral of rho^2 / 2;
/// - beside the sector the concave chamfer's wedge, of the height c + x, runs from the line X R
///   to `y_far` (none: to the cylinder).
fn step_corner_gains(r: f64, c: f64, s: f64, y_far: Option<f64>) -> f64 {
    let xh = r - s;
    let half = det::asin(s / (2.0 * r));
    let p = [r * det::sin(2.0 * half), r * det::cos(2.0 * half)];
    let rp = [-c, det::sqrt(r * r - c * c)];
    let towards = |q: [f64; 2]| det::atan2(q[1] - xh, q[0]);
    let rho = |f: f64| {
        let b = xh * det::sin(f);
        -b + det::sqrt(b * b - (xh * xh - r * r))
    };
    let cone = simpson(|f| c * rho(f) * rho(f) / 6.0, towards(p), towards(rp));
    let high = 10.0
        * simpson(
            |f| rho(f) * rho(f) / 2.0,
            towards(p),
            std::f64::consts::FRAC_PI_2,
        );
    let line = |x: f64| xh + x / -c * (rp[1] - xh);
    let far = |x: f64| y_far.unwrap_or_else(|| -det::sqrt(r * r - x * x));
    let wedge = simpson(|x| (c + x) * (line(x) - far(x)), -c, 0.0);
    wedge + cone - high
}

/// The stepped cylinder's concave line and its upright, a convex line of the cylinder: the
/// edge left sharp is then the arc, which no plane through the corner's points holds (#42911).
/// The corner's face is the cone from the rails' crossing over the arc, and the arc keeps its
/// place on the cylinder.
#[test]
fn a_mixed_chamfer_corner_whose_sharp_edge_is_an_arc_is_closed_by_a_cone() {
    all_fixes();
    let b = stepped_cylinder();
    for (c, s) in [
        (0.2, 0.2),
        (0.5, 0.5),
        (1.0, 1.0),
        (2.0, 2.0),
        (1.5, 0.5),
        (0.5, 1.5),
    ] {
        let want = step_corner_gains(28.0, c, s, None);
        chamfer_arc_and_line(&b, [0.0, 0.0, 0.0], [0.0, 28.0, 5.0], c, s, 1, want);
    }
}

/// #42911's part: the 40 x 40 x 10 plate with the 20 x 40 x 10 block on its half x < 20, cut by
/// the cylinder of radius 60 about the upright through (20, 60), whose front touches y = 0 at x
/// = 20 only. Its step's concave line and the convex upright at the front, chamfered together:
/// the stepped cylinder's corner, turned about the upright through (10, 30) and raised 10, with
/// the radius 60 and the concave chamfer running to the back face y = 40 (y = 20 there).
#[test]
fn the_step_of_an_l_block_cut_by_a_cylinder_is_chamfered_at_its_front() {
    all_fixes();
    let b = built(|k| {
        let plate = create_box(k, Point3::new(0.0, 0.0, 0.0), 40.0, 40.0, 10.0)?;
        let block = create_box(k, Point3::new(0.0, 0.0, 10.0), 20.0, 40.0, 10.0)?;
        let l = boolean_union(k, plate, block)?;
        let round = create_cylinder(k, Point3::new(20.0, 60.0, 0.0), 60.0, 20.0)?;
        boolean_intersection(k, l, round)
    });
    for (c, s) in [(0.5, 0.5), (1.0, 1.0), (2.0, 2.0), (1.5, 0.5)] {
        let want = step_corner_gains(60.0, c, s, Some(20.0));
        chamfer_arc_and_line(&b, [20.0, 20.0, 10.0], [20.0, 0.0, 15.0], c, s, 1, want);
    }
}

/// What the chamfers `c` of a pocket's floor add, where the pocket (radius 10, its axis 24 from
/// the disc's, here along x) runs out through the wall of a disc (radius 30 about the origin):
/// the concave one with the pocket's wall adds, the convex one with the disc's takes. In the
/// plan (x, y) the two circles cross at V, the rails (each circle's radius less `c`) at X, and
/// each corner's face is the upright line through V and X. Each chamfer's wedge, of the height
/// `c - u` at the radius less `u`, runs from the x axis to that line, once on either side of the
/// axis: twice the integral of `(c - u)` times the radius times the angle over u from 0 to `c`.
fn pocket_floor_adds(c: f64) -> f64 {
    let cross = |disc: f64, pocket: f64| {
        let x = (disc * disc - pocket * pocket + 24.0 * 24.0) / 48.0;
        [x, (disc * disc - x * x).sqrt()]
    };
    let (v, x) = (cross(30.0, 10.0), cross(30.0 - c, 10.0 - c));
    let d = [x[0] - v[0], x[1] - v[1]];
    // where the line V + t d meets the circle of radius `r` about (cx, 0), seen from its centre
    let meet = |cx: f64, r: f64| {
        let w = [v[0] - cx, v[1]];
        let b = w[0] * d[0] + w[1] * d[1];
        let q = w[0] * w[0] + w[1] * w[1] - r * r;
        let root = (b * b - (d[0] * d[0] + d[1] * d[1]) * q).sqrt();
        let t = -q / (b + b.signum() * root);
        [w[0] + t * d[0], w[1] + t * d[1]]
    };
    let wedges = |u: f64| {
        let (p, q) = (meet(24.0, 10.0 - u), meet(0.0, 30.0 - u));
        let adds = (10.0 - u) * det::atan2(p[1], -p[0]);
        let takes = (30.0 - u) * det::atan2(q[1], q[0]);
        (c - u) * (adds - takes)
    };
    2.0 * simpson(wedges, 0.0, c)
}

/// The edges left sharp are lines between two cylinders, no plane among their faces: a pocket's
/// floor chamfered with the pocket's wall and with the disc's, which meet at both ends. The
/// pocket's axis is at (19.2, 14.4), 24 from the disc's, so that neither cylinder's seam
/// (at +x of its axis) ends on one of the two arcs.
#[test]
fn a_concave_and_a_convex_arc_are_chamfered_together_where_two_cylinders_meet() {
    all_fixes();
    let b = built(|k| {
        let disc = create_cylinder(k, Point3::new(0.0, 0.0, 0.0), 30.0, 20.0)?;
        let pocket = create_cylinder(k, Point3::new(19.2, 14.4, 10.0), 10.0, 20.0)?;
        boolean_difference(k, disc, pocket)
    });
    for c in [0.2, 0.5, 1.0] {
        let want = pocket_floor_adds(c);
        chamfer_arc_and_line(&b, [11.2, 8.4, 10.0], [24.0, 18.0, 10.0], c, c, 2, want);
    }
}

/// `b` with the line through `at` replaced by the quadratic spline with the control points at 0,
/// 0.3 and 1 of it, as a file may bring it: the same points run at an uneven speed, which
/// `Curve::is_line` takes for no line.
fn with_an_uneven_line(k: &mut Kernel, mut b: Brep, at: [f64; 3]) -> solidcore::Result<Brep> {
    use solidcore::curve::curve::Curve;
    use solidcore::math::Vec3;
    use solidcore::nurbs::{b_spline_curve::BSplineCurve, math::CPoint};
    use solidcore::query::api_queries::edge_closest_point;
    use solidcore::topology::{brep::p3::edit_brep, edge, vertex};
    edit_brep(k, &mut b, |k, b, scope| {
        let at = Vec3::new(at[0], at[1], at[2]);
        let on = |e| edge_closest_point(k, b, e, at).unwrap();
        let mut edges = b.edge_list().iter().copied();
        let e = edges.find(|&e| on(e).closest.distance < 1e-9).unwrap();
        let (s, t) = edge::start_end_vertices(b, e)?;
        let (p, q) = (vertex::point(b, s.unwrap())?, vertex::point(b, t.unwrap())?);
        let net = [p, p + (q - p) * 0.3, q].map(CPoint::from_point);
        let spline = BSplineCurve::from_data(3, 2, 5, 2, &net, &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
        let c = Curve::from(spline?);
        assert!(c.is_line(k, 10, 1e-6)?.is_none());
        let interval = c.natural_interval();
        let options = edge::SetCurveOptions::default();
        edge::set_curve(b, e, Some(c), options, scope.env, [None, None])?;
        edge::set_interval(b, e, &interval)
    })?;
    Ok(b)
}

/// The corner's face does not hang on how the sharp edge's curve is written. Between two planes:
/// the 40 x 40 x 20 block less the notch `x > 20, y < 20, z > 10`, where the concave chamfer adds
/// what the convex one takes, both 20 long.
#[test]
fn a_sharp_edge_of_uneven_speed_between_two_planes_gets_the_corner_s_face() {
    all_fixes();
    let b = built(|k| {
        let block = create_box(k, Point3::new(0.0, 0.0, 0.0), 40.0, 40.0, 20.0)?;
        let cut = create_box(k, Point3::new(20.0, -5.0, 10.0), 30.0, 25.0, 20.0)?;
        let b = boolean_difference(k, block, cut)?;
        with_an_uneven_line(k, b, [20.0, 0.0, 15.0])
    });
    assert_eq!(b.counts().unwrap()[0], 9);
    assert!((b.volume(1e-10).unwrap() - 28000.0).abs() <= 1e-9);
    chamfer_arc_and_line(&b, [20.0, 10.0, 10.0], [30.0, 0.0, 10.0], 0.2, 0.2, 1, 0.0);
}

/// The same on a cylinder: the half cylinder with one of its two uprights written as such a
/// spline, the other a line.
#[test]
fn a_sharp_edge_of_uneven_speed_on_a_cylinder_gets_the_corner_s_face() {
    all_fixes();
    let half = built(|k| {
        let b = hollow_half_cylinder(k)?;
        with_an_uneven_line(k, b, [28.0, 0.0, -13.75])
    });
    let want = arc_and_line_of_the_half(0.5, 0.5);
    chamfer_arc_and_line(
        &half,
        [0.0, 28.0, -2.0],
        [0.0, 0.0, -2.0],
        0.5,
        0.5,
        2,
        want,
    );
}

/// Part of tangency-labs/solidcraft#33620: picking an existing round's end arc explicitly (either
/// alongside the adjoining upright edge or on its own) builds the spherical corner ball via the
/// open degenerate-pole handling in `fillet_geom/p6.rs`, while picking only the upright edge keeps
/// the clean mitre so downstream chamfers and shells continue to build.
#[test]
fn issue_33620_explicit_end_arc_builds_corner_ball_while_upright_alone_keeps_mitre() {
    use solidcore_ops::offset::shell;
    use std::f64::consts::{FRAC_PI_4, PI};

    all_fixes();

    let r = 2.0_f64;
    let arc_mid = [
        20.0,
        r - r * std::f64::consts::FRAC_1_SQRT_2,
        20.0 - r + r * std::f64::consts::FRAC_1_SQRT_2,
    ];
    let make_first_round = || {
        let bx = make_box([0.0, 0.0, 0.0], [20.0, 20.0, 20.0]).unwrap();
        let e1 = edge_at(&bx, [10.0, 0.0, 20.0]);
        blend(&bx, Blend::Round, &[e1], &[r], &[], Corners::Filled).unwrap();
        bx
    };

    // 1. Explicit upright + end arc: builds the corner ball (7965.2861 mm³, 10 faces).
    let bx_both = make_first_round();
    let e_up = edge_at(&bx_both, [20.0, 0.0, 10.0]);
    let e_arc = edge_at(&bx_both, arc_mid);
    blend(
        &bx_both,
        Blend::Round,
        &[e_up, e_arc],
        &[r, r],
        &[],
        Corners::Filled,
    )
    .unwrap();
    let rep = bx_both.check(CheckLevel::All).unwrap();
    assert!(rep.is_valid(), "upright+arc invalid:\n{}", rep.text);
    assert_eq!(bx_both.counts().unwrap()[0], 10);
    let want_both = 8000.0 - (1.0 - FRAC_PI_4) * r * r * 36.0 - (1.0 - PI / 6.0) * r * r * r;
    let got_both = common::volume(&bx_both);
    assert!(
        (got_both - want_both).abs() < 1e-6,
        "upright+arc: got={got_both:.9} want={want_both:.9}"
    );

    // 2. Explicit end arc alone: builds the spherical ball on the arc (7980.7375 mm³).
    let bx_arc = make_first_round();
    let e_arc_only = edge_at(&bx_arc, arc_mid);
    blend(
        &bx_arc,
        Blend::Round,
        &[e_arc_only],
        &[r],
        &[],
        Corners::Filled,
    )
    .unwrap();
    let rep = bx_arc.check(CheckLevel::All).unwrap();
    assert!(rep.is_valid(), "arc alone invalid:\n{}", rep.text);
    let want_arc = 8000.0 - (1.0 - FRAC_PI_4) * r * r * 18.0 - (1.0 - PI / 6.0) * r * r * r;
    let got_arc = common::volume(&bx_arc);
    assert!(
        (got_arc - want_arc).abs() < 1e-6,
        "arc alone: got={got_arc:.9} want={want_arc:.9}"
    );

    // 3. Upright alone keeps the clean mitre (7966.4307 mm³, 8 faces), and both a subsequent
    //    2 mm chamfer on the top right edge and a 1 mm open-bottom shell build cleanly.
    let make_mitre = || {
        let bx = make_first_round();
        let e_up = edge_at(&bx, [20.0, 0.0, 10.0]);
        blend(&bx, Blend::Round, &[e_up], &[r], &[], Corners::Filled).unwrap();
        bx
    };
    let bx_mitre = make_mitre();
    let rep = bx_mitre.check(CheckLevel::All).unwrap();
    assert!(rep.is_valid(), "mitre invalid:\n{}", rep.text);
    assert_eq!(bx_mitre.counts().unwrap()[0], 8);
    let want_mitre = want_both + (2.0 / 3.0 - PI / 6.0) * r * r * r;
    let got_mitre = common::volume(&bx_mitre);
    assert!(
        (got_mitre - want_mitre).abs() < 1e-6,
        "mitre: got={got_mitre:.9} want={want_mitre:.9}"
    );

    // Downstream 2 mm chamfer on the top right edge.
    let e_top_right = edge_at(&bx_mitre, [20.0, 10.0, 20.0]);
    blend(
        &bx_mitre,
        Blend::Chamfer,
        &[e_top_right],
        &[r],
        &[],
        Corners::Filled,
    )
    .unwrap();
    let rep = bx_mitre.check(CheckLevel::All).unwrap();
    assert!(rep.is_valid(), "mitre + chamfer invalid:\n{}", rep.text);

    // Downstream 1 mm shell open at the bottom face (z = 0).
    let bx_shell = make_mitre();
    let (rec, order) = bx_shell.to_record().unwrap();
    let bottom_face = rec
        .faces
        .iter()
        .enumerate()
        .find(|(_, f)| match f.parameters() {
            solidcore_record::brep::Surface::Plane {
                origin,
                u_axis,
                v_axis,
            } => origin[2].abs() < 1e-6 && u_axis[2].abs() < 1e-6 && v_axis[2].abs() < 1e-6,
            _ => false,
        })
        .expect("bottom face")
        .0;
    shell(&bx_shell, &order, &[bottom_face], -1.0).unwrap();
    let rep = bx_shell.check(CheckLevel::All).unwrap();
    assert!(rep.is_valid(), "mitre + shell invalid:\n{}", rep.text);
    assert_eq!(bx_shell.solid_count().unwrap(), 1);
}

/// tangency-labs/solidcraft#34350: chamfering the circular end arc of a Ø3 mm rod (radius 1.5,
/// length 10 along X) with a flat cut 1.0 mm from the axis over the last 8 mm must build past
/// 0.5 mm (e.g. d = 1.0 mm) and match the exact closed-form integral (61.451073487 mm³, 6 faces)
/// and the chamfer-before-flat order.
#[test]
#[allow(clippy::disallowed_methods)] // exact closed-form trigonometric/log oracle
fn issue_34350_chamfer_end_arc_of_rod_with_flat_past_flat_depth() {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::{make_cylinder, BooleanOp};
    use std::f64::consts::PI;

    all_fixes();

    let a_seg = |r: f64, h: f64| r * r * (h / r).acos() - h * (r * r - h * h).sqrt();
    let f_int = |r: f64, h: f64| {
        let s = (r * r - h * h).max(0.0).sqrt();
        (r * r * r / 3.0) * (h / r).acos() - (2.0 * h / 3.0) * r * s
            + (h * h * h / 3.0) * ((r + s) / h).ln()
    };
    let closed_form = |r: f64, h: f64, l: f64, l_flat: f64, d: f64| {
        let r0 = (r - d).max(h);
        let v_tip = (PI / 3.0) * (r * r * r - (r - d).powi(3)) - (f_int(r, h) - f_int(r0, h));
        (l - d) * PI * r * r - (l_flat - d) * a_seg(r, h) + v_tip
    };

    let make_rod_with_flat = || {
        // Rod along +Z: z in [0, 10], radius 1.5; flat cut x >= 1.0 over z in [2, 10]
        // (also removes the cylinder's +X seam, leaving one unbroken end arc through (-1.5, 0, 10)).
        let rod = make_cylinder([0.0, 0.0, 0.0], 1.5, 10.0).unwrap();
        let flat = make_box([1.0, -3.0, 2.0], [2.0, 6.0, 9.0]).unwrap();
        boolean(rod, flat, BooleanOp::Subtract).unwrap().unwrap()
    };

    for d in [1.0_f64, 0.5, 0.501, 1.25, 0.4] {
        let b = make_rod_with_flat();
        let arc = edge_at(&b, [-1.5, 0.0, 10.0]);
        blend(&b, Blend::Chamfer, &[arc], &[d], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("d={d} failed: {e:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "d={d} invalid:\n{}", report.text);
        assert_eq!(b.solid_count().unwrap(), 1, "d={d}");
        if d > 0.5 {
            assert_eq!(b.counts().unwrap()[0], 6, "d={d}: expected 6 faces");
        }
        let got = common::volume(&b);
        let want = closed_form(1.5, 1.0, 10.0, 8.0, d);
        assert!(
            (got - want).abs() < 1e-6,
            "d={d}: got={got:.9} want={want:.9} diff={:.9}",
            got - want
        );
    }

    // Order-invariance check for both chamfer (d = 1.0) and round (r = 1.0): blending the full
    // rod circle first and cutting the flat afterwards must match cutting the flat first and
    // blending the remaining arc.
    for kind in [Blend::Chamfer, Blend::Round] {
        let rod_first = make_cylinder([0.0, 0.0, 0.0], 1.5, 10.0).unwrap();
        let full_rim = edge_at(&rod_first, [-1.5, 0.0, 10.0]);
        blend(&rod_first, kind, &[full_rim], &[1.0], &[], Corners::Filled).unwrap();
        let flat = make_box([1.0, -3.0, 2.0], [2.0, 6.0, 9.0]).unwrap();
        let oracle = boolean(rod_first, flat, BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let oracle_vol = common::volume(&oracle);

        let after_flat = make_rod_with_flat();
        let arc = edge_at(&after_flat, [-1.5, 0.0, 10.0]);
        blend(&after_flat, kind, &[arc], &[1.0], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{kind:?} failed: {e:?}"));
        let rep = after_flat.check(CheckLevel::All).unwrap();
        assert!(rep.is_valid(), "{kind:?} invalid:\n{}", rep.text);
        assert_eq!(after_flat.solid_count().unwrap(), 1);
        let got = common::volume(&after_flat);
        assert!(
            (got - oracle_vol).abs() < 1e-6,
            "{kind:?}: got={got:.9} oracle={oracle_vol:.9}"
        );
    }

    // Seam-on-arc check: flat cut at y >= 1.0 leaves the cylinder's +X seam splitting the arc
    // into two distinct co-circular edges; picking both builds the exact same 61.451073487 mm³ solid.
    {
        let rod = make_cylinder([0.0, 0.0, 0.0], 1.5, 10.0).unwrap();
        let flat = make_box([-3.0, 1.0, 2.0], [6.0, 2.0, 9.0]).unwrap();
        let b = boolean(rod, flat, BooleanOp::Subtract).unwrap().unwrap();
        let e1 = edge_at(&b, [0.0, -1.5, 10.0]);
        let e2 = edge_at(&b, [1.5 * 0.2_f64.cos(), 1.5 * 0.2_f64.sin(), 10.0]);
        assert_ne!(
            e1, e2,
            "flat at y >= 1.0 must leave the +X seam splitting the remaining arc into two edges"
        );
        blend(
            &b,
            Blend::Chamfer,
            &[e1, e2],
            &[1.0, 1.0],
            &[],
            Corners::Filled,
        )
        .unwrap();
        let rep = b.check(CheckLevel::All).unwrap();
        assert!(rep.is_valid(), "seam-on-arc invalid:\n{}", rep.text);
        let got = common::volume(&b);
        let want = closed_form(1.5, 1.0, 10.0, 8.0, 1.0);
        assert!((got - want).abs() < 1e-6, "seam-on-arc {got} vs {want}");
    }

    // Opposite ends of a short 2 mm flat-sided rod chamfered 0.6 mm in one call: disjoint axial
    // cutter bands succeed and match chamfer-before-flat order invariance.
    {
        let rod = make_cylinder([0.0, 0.0, 0.0], 1.5, 2.0).unwrap();
        let flat = make_box([1.0, -3.0, -1.0], [2.0, 6.0, 4.0]).unwrap();
        let b = boolean(rod, flat, BooleanOp::Subtract).unwrap().unwrap();
        let e_bot = edge_at(&b, [-1.5, 0.0, 0.0]);
        let e_top = edge_at(&b, [-1.5, 0.0, 2.0]);
        blend(
            &b,
            Blend::Chamfer,
            &[e_bot, e_top],
            &[0.6, 0.6],
            &[],
            Corners::Filled,
        )
        .unwrap();
        let rep = b.check(CheckLevel::All).unwrap();
        assert!(rep.is_valid(), "short-rod both-ends invalid:\n{}", rep.text);

        let oracle = make_cylinder([0.0, 0.0, 0.0], 1.5, 2.0).unwrap();
        let ob = edge_at(&oracle, [-1.5, 0.0, 0.0]);
        let ot = edge_at(&oracle, [-1.5, 0.0, 2.0]);
        blend(
            &oracle,
            Blend::Chamfer,
            &[ob, ot],
            &[0.6, 0.6],
            &[],
            Corners::Filled,
        )
        .unwrap();
        let flat = make_box([1.0, -3.0, -1.0], [2.0, 6.0, 4.0]).unwrap();
        let oracle = boolean(oracle, flat, BooleanOp::Subtract).unwrap().unwrap();
        let got = common::volume(&b);
        let want = common::volume(&oracle);
        assert!(
            (got - want).abs() < 1e-6,
            "short-rod both-ends {got:.9} vs {want:.9}"
        );
    }

    // Double-D rod: two opposite flats x >= 1.0 and x <= -1.0, both remaining arcs chamfered 1.0.
    {
        let rod = make_cylinder([0.0, 0.0, 0.0], 1.5, 10.0).unwrap();
        let f1 = make_box([1.0, -3.0, 2.0], [2.0, 6.0, 9.0]).unwrap();
        let f2 = make_box([-3.0, -3.0, 2.0], [2.0, 6.0, 9.0]).unwrap();
        let b = boolean(rod, f1, BooleanOp::Subtract).unwrap().unwrap();
        let b = boolean(b, f2, BooleanOp::Subtract).unwrap().unwrap();
        let e1 = edge_at(&b, [0.0, 1.5, 10.0]);
        let e2 = edge_at(&b, [0.0, -1.5, 10.0]);
        blend(
            &b,
            Blend::Chamfer,
            &[e1, e2],
            &[1.0, 1.0],
            &[],
            Corners::Filled,
        )
        .unwrap();
        let rep = b.check(CheckLevel::All).unwrap();
        assert!(rep.is_valid(), "double-D invalid:\n{}", rep.text);

        let rod_oracle = make_cylinder([0.0, 0.0, 0.0], 1.5, 10.0).unwrap();
        let rim = edge_at(&rod_oracle, [-1.5, 0.0, 10.0]);
        blend(
            &rod_oracle,
            Blend::Chamfer,
            &[rim],
            &[1.0],
            &[],
            Corners::Filled,
        )
        .unwrap();
        let f1 = make_box([1.0, -3.0, 2.0], [2.0, 6.0, 9.0]).unwrap();
        let f2 = make_box([-3.0, -3.0, 2.0], [2.0, 6.0, 9.0]).unwrap();
        let o = boolean(rod_oracle, f1, BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let o = boolean(o, f2, BooleanOp::Subtract).unwrap().unwrap();
        assert!((common::volume(&b) - common::volume(&o)).abs() < 1e-6);
    }

    // Refusal non-regressions: d >= R (1.5) and a central bore larger than R - d stay refused.
    {
        let b = make_rod_with_flat();
        let arc = edge_at(&b, [-1.5, 0.0, 10.0]);
        assert!(blend(&b, Blend::Chamfer, &[arc], &[1.5], &[], Corners::Filled).is_err());

        let hole = make_cylinder([0.0, 0.0, -1.0], 0.8, 12.0).unwrap();
        let holed = boolean(make_rod_with_flat(), hole, BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let arc = edge_at(&holed, [-1.5, 0.0, 10.0]);
        assert!(blend(&holed, Blend::Chamfer, &[arc], &[1.0], &[], Corners::Filled).is_err());
    }

    // #34410 review: a boss standing on the end face flush with the flat cut must not be cut
    // through or nicked by `plan_revolved` (refused, as main does).
    {
        let rod = make_cylinder([0.0, 0.0, 0.0], 5.0, 20.0).unwrap();
        let flat = make_box([4.0, -6.0, -1.0], [3.0, 12.0, 22.0]).unwrap();
        let cut_rod = boolean(rod, flat, BooleanOp::Subtract).unwrap().unwrap();
        let boss = make_box([3.0, -1.0, 18.0], [1.0, 2.0, 5.0]).unwrap();
        let with_boss = boolean(cut_rod, boss, BooleanOp::Union).unwrap().unwrap();
        let arc = edge_at(&with_boss, [-5.0, 0.0, 20.0]);
        assert!(
            blend(
                &with_boss,
                Blend::Chamfer,
                &[arc],
                &[2.2],
                &[],
                Corners::Filled
            )
            .is_err(),
            "chamfer 2.2 must not cut through flush box boss"
        );
        assert!(
            blend(
                &with_boss,
                Blend::Round,
                &[arc],
                &[2.2],
                &[],
                Corners::Filled
            )
            .is_err(),
            "round 2.2 must not cut through flush box boss"
        );
        assert!(
            blend(
                &with_boss,
                Blend::Chamfer,
                &[arc],
                &[1.0],
                &[],
                Corners::Filled
            )
            .is_err(),
            "chamfer 1.0 must not nick flush box boss"
        );

        // Same with a round boss flush with the flat at x = 4.
        let rod2 = make_cylinder([0.0, 0.0, 0.0], 5.0, 20.0).unwrap();
        let flat2 = make_box([4.0, -6.0, -1.0], [3.0, 12.0, 22.0]).unwrap();
        let cut_rod2 = boolean(rod2, flat2, BooleanOp::Subtract).unwrap().unwrap();
        let rboss = make_cylinder([3.0, 0.0, 18.0], 1.0, 5.0).unwrap();
        let with_rboss = boolean(cut_rod2, rboss, BooleanOp::Union).unwrap().unwrap();
        let arc2 = edge_at(&with_rboss, [-5.0, 0.0, 20.0]);
        assert!(
            blend(
                &with_rboss,
                Blend::Chamfer,
                &[arc2],
                &[2.2],
                &[],
                Corners::Filled
            )
            .is_err(),
            "chamfer 2.2 must not cut through flush round boss"
        );
    }
}

/// SolidCraft #36730: a bar along x, 16 wide, whose top is one spline surface, flat from its side
/// at y = -8 to y = 0.79 (the spline's first three control points lie on z = 8) and bent up from
/// there; its end leans `lean` off square, and the end's top edge has a round of 2.
fn bar_with_a_leaning_rounded_end(lean: f64) -> Body {
    leaning_rounded_bar(lean, 2.0, -20.0, 11.0, false)
}

/// [`bar_with_a_leaning_rounded_end`], or the same shape with its top drawn as two curves
/// (`two_curves`): a line where the spline is flat, then the spline's second half by its Bezier
/// points, from the knot at the middle of its second and third points.
fn bar_with_a_leaning_rounded_end_drawn(lean: f64, two_curves: bool) -> Body {
    leaning_rounded_bar(lean, 2.0, -20.0, 11.0, two_curves)
}

/// [`bar_with_a_leaning_rounded_end_drawn`] with an end round of `round`, the bar from x = `from`
/// on and its top bent up to z = `high` at y = 8.
fn leaning_rounded_bar(lean: f64, round: f64, from: f64, high: f64, two_curves: bool) -> Body {
    let at = |y: f64, z: f64| [from, y, z];
    let line = |start, end| Curve::Line { start, end };
    let top = Curve::Nurbs {
        degree: 2,
        points: [(-8.0, 8.0), (-3.686, 8.0), (5.271, 8.0), (8.0, high)]
            .iter()
            .map(|&(y, z)| [from, y, z, 1.0])
            .collect(),
        knots: vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0],
    };
    let mut profile = if two_curves {
        let bend = Curve::Nurbs {
            degree: 2,
            points: [(0.7925, 8.0), (5.271, 8.0), (8.0, high)]
                .iter()
                .map(|&(y, z)| [from, y, z, 1.0])
                .collect(),
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        };
        vec![line(at(-8.0, 8.0), at(0.7925, 8.0)), bend]
    } else {
        vec![top]
    };
    profile.extend([
        line(at(8.0, high), at(8.0, 0.0)),
        line(at(8.0, 0.0), at(-8.0, 0.0)),
        line(at(-8.0, 0.0), at(-8.0, 8.0)),
    ]);
    let bar = along_x(&profile, 20.0 - from);
    cut_and_rounded(bar, lean, round, -3.644875)
}

/// `profile` extruded by `length` along x.
fn along_x(profile: &[Curve], length: f64) -> Body {
    let x = [1.0, 0.0, 0.0];
    extrude(profile, x, length, 0.0, DraftCorner::Curvature, true).unwrap()
}

/// `bar`, along x and flat at z = 8 about `y`, cut off by an upright plane through the z axis that
/// leans `lean` off square, with a round of `round` on the end's top edge.
fn cut_and_rounded(bar: Body, lean: f64, round: f64, y: f64) -> Body {
    use solidcore_ops::BooleanOp;
    let line = |start, end| Curve::Line { start, end };
    let x = |y: f64| y * det::sin(lean) / det::cos(lean);
    let foot = |x: f64, y: f64| [x, y, -5.0];
    let ends = [
        foot(x(-30.0), -30.0),
        foot(60.0, -30.0),
        foot(60.0, 30.0),
        foot(x(30.0), 30.0),
    ];
    let sides: Vec<Curve> = (0..4).map(|i| line(ends[i], ends[(i + 1) % 4])).collect();
    let past = extrude(
        &sides,
        [0.0, 0.0, 1.0],
        40.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let b = solidcore_ops::boolean::boolean(bar, past, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let e = edge_at(&b, [x(y), y, 8.0]);
    blend(&b, Blend::Round, &[e], &[round], &[], Corners::Filled).unwrap();
    b
}

/// The side from `a` to `b` of a profile in the plane at `x`, run counterclockwise in (y, z): an
/// arc that stands `rise` out of the profile at its middle (into it, below 0).
fn bulged(x: f64, a: [f64; 2], b: [f64; 2], rise: f64) -> Curve {
    let (dy, dz) = (b[0] - a[0], b[1] - a[1]);
    let chord = det::hypot(dy, dz);
    let radius = (chord * chord / 4.0 + rise * rise) / (2.0 * rise.abs());
    let side = rise.signum();
    // from the chord's middle to the centre, along the left of the way from `a` to `b`
    let off = side * (radius - rise.abs()) / chord;
    let (y, z) = (
        (a[0] + b[0]) / 2.0 - dz * off,
        (a[1] + b[1]) / 2.0 + dy * off,
    );
    Curve::Arc {
        center: [x, y, z],
        axis: [side, 0.0, 0.0],
        reference: [0.0, (a[0] - y) / radius, (a[1] - z) / radius],
        radius,
        start: 0.0,
        end: 2.0 * det::asin(chord / 2.0 / radius),
    }
}

/// SolidCraft #38782: a bar along x from -40 to 20, 16 wide and 8 high, whose side at y = -8 is an
/// arc in its section, `rise` out at its middle (in, below 0).
fn arc_sided_bar(rise: f64) -> Body {
    let line = |a: [f64; 2], b: [f64; 2]| Curve::Line {
        start: [-40.0, a[0], a[1]],
        end: [-40.0, b[0], b[1]],
    };
    let corners = [[-8.0, 0.0], [8.0, 0.0], [8.0, 8.0], [-8.0, 8.0]];
    let profile = [
        line(corners[0], corners[1]),
        line(corners[1], corners[2]),
        line(corners[2], corners[3]),
        bulged(-40.0, corners[3], corners[0], rise),
    ];
    along_x(&profile, 60.0)
}

/// The top edge along the bar's side runs on into the round's end arc and the end's upright edge,
/// all three one chamfer. Its faces meet square, the upright's at 90 degrees less the lean, so
/// each needs an offset of its own: the chamfer took the upright's along the whole chain, and was
/// 0.444 deep along the top for the 0.4 asked at 3 degrees. The size asked holds on both: across
/// the top edge it takes the triangle d^2 / 2, across the upright d^2 / 2 sin(wedge), by the mm.
#[test]
fn a_chamfer_running_on_into_a_leaning_end_keeps_its_size_beside_a_curved_face() {
    use solidcore_ops::BooleanOp;
    all_fixes();
    let d = 0.4;
    for lean in [-3.0_f64, -0.5, 0.0, 0.5, 1.0, 3.0].map(f64::to_radians) {
        let before = bar_with_a_leaning_rounded_end(lean);
        for by_sides in [true, false] {
            let after = before.copy().unwrap();
            let picked = edge_at(&after, [-10.0, -8.0, 8.0]);
            let chain = solidcore_ops::tangent_chain(&after, None, &[picked], &[], 0.17).unwrap();
            assert_eq!(chain.members.len(), 3, "{lean}: the chain");
            if by_sides {
                let second = ChamferSecond::Distance(d);
                chamfer_sides_facing(&after, &chain.members, d, second, [0.0, 0.0, 1.0]).unwrap();
            } else {
                blend(
                    &after,
                    Blend::Chamfer,
                    &chain.members,
                    &[d; 3],
                    &[],
                    Corners::Filled,
                )
                .unwrap();
            }
            assert!(after.check(CheckLevel::All).unwrap().is_valid(), "{lean}");
            let taken = |corner: [f64; 3], size: [f64; 3]| {
                let within = |b: &Body| {
                    let slab = make_box(corner, size).unwrap();
                    let part = solidcore_ops::boolean::boolean(
                        b.copy().unwrap(),
                        slab,
                        BooleanOp::Intersect,
                    );
                    part.unwrap().unwrap().volume(1e-12).unwrap()
                };
                within(&before) - within(&after)
            };
            let what = format!("lean {lean}, by sides {by_sides}");
            let top = taken([-15.0, -9.0, 6.0], [10.0, 3.0, 3.0]);
            let want = d * d / 2.0 * 10.0;
            assert!((top - want).abs() < 1e-6, "{what}: top {top} vs {want}");
            let upright = taken([-6.0, -9.0, 1.0], [12.0, 3.0, 4.0]);
            let want = d * d / 2.0 * det::cos(lean) * 4.0;
            assert!(
                (upright - want).abs() < 1e-6,
                "{what}: upright {upright} vs {want}"
            );
        }
    }
}

/// Whether `e` is a refusal of a chamfer that cannot be built at its size: no room for it, a size too
/// large, offsets an edge cannot take, a surface not certified, a corner that does not build, or a
/// chain held to its size that does not, which says so. Not a wrong pick, or a body that fails its
/// check.
fn refused_at_its_size(e: &Error) -> bool {
    match e {
        Error::NoRoom
        | Error::NoRoomBecause { .. }
        | Error::TooLarge { .. }
        | Error::BlendNotCertified { .. } => true,
        Error::BlendFailed { phrase, .. } => {
            phrase.contains("Fillet Corner Error")
                || phrase.contains("the chamfer size is not one the edge can take")
                || phrase.contains("its size is held on into the next edge")
        }
        _ => false,
    }
}

/// SolidCraft #37207: the chamfer of
/// [`a_chamfer_running_on_into_a_leaning_end_keeps_its_size_beside_a_curved_face`] on an end that
/// leans further, where it cannot always be held round the end's arc. It was then built with the
/// upright's offset along the whole chain: at 45 degrees a 0.4 chamfer took 4.663 from 10 mm of the
/// top edge for 0.8, and at -30 degrees one of 0.4 x 0.2, whose offset at the upright's wedge of 60
/// degrees is 0 (0.2 - 0.4 cos 60), took nothing. It has the size asked, the triangle d1 d2 / 2 by
/// the mm along the top and d1 d2 / 2 sin(wedge) along the upright, or is refused with the body as
/// it was. A quarter of each triangle lies past half of d1 from the edge, as it would not with the
/// distances the other way round. The rows that must build are smaller and hold their size.
#[test]
fn a_chamfer_into_a_strongly_leaning_end_has_its_size_or_is_refused() {
    use solidcore_ops::BooleanOp;
    all_fixes();
    for (lean, round, [d1, d2], must_build) in [
        (12.0_f64, 1.0, [0.8, 0.8], false),
        (-30.0, 1.0, [0.4, 0.2], false),
        (-30.0, 2.0, [0.2, 0.4], false),
        (45.0, 1.0, [0.4, 0.4], false),
        (45.0, 2.0, [0.8, 0.8], false),
        (60.0, 2.0, [0.4, 0.4], false),
        (45.0, 1.0, [0.3, 0.3], true),
        (-30.0, 1.0, [0.4, 0.3], true),
        // One offset for the whole chain would be 3.5 % off at 1 degree and 7 % at 2, within the
        // 10 % it may be. Each edge can be held here, and has its own size.
        (1.0, 1.0, [0.4, 0.2], true),
        (-1.0, 1.0, [0.4, 0.2], true),
        (2.0, 1.0, [0.2, 0.4], false),
    ] {
        let what = format!("lean {lean}, round {round}, {d1} x {d2}");
        let lean = lean.to_radians();
        let before = leaning_rounded_bar(lean, round, -40.0, 8.5, false);
        let after = before.copy().unwrap();
        let picked = edge_at(&after, [-30.0, -8.0, 8.0]);
        let chain = solidcore_ops::tangent_chain(&after, None, &[picked], &[], 0.17).unwrap();
        assert_eq!(chain.members.len(), 3, "{what}: the chain");
        let (untouched, _) = after.to_record().unwrap();
        let made = if d1 == d2 {
            blend(
                &after,
                Blend::Chamfer,
                &chain.members,
                &[d1; 3],
                &[],
                Corners::Filled,
            )
            .map(|_| ())
        } else {
            let second = ChamferSecond::Distance(d2);
            chamfer_sides_facing(&after, &chain.members, d1, second, [0.0, 0.0, 1.0])
        };
        if let Err(e) = made {
            assert!(!must_build && refused_at_its_size(&e), "{what}: {e:?}");
            assert!(
                after.to_record().unwrap().0 == untouched,
                "{what}: refused, but the body changed"
            );
            continue;
        }
        assert!(after.check(CheckLevel::All).unwrap().is_valid(), "{what}");
        let within = |b: &Body, corner: [f64; 3], size: [f64; 3]| {
            let slab = make_box(corner, size).unwrap();
            let part =
                solidcore_ops::boolean::boolean(b.copy().unwrap(), slab, BooleanOp::Intersect);
            part.unwrap().unwrap().volume(1e-12).unwrap()
        };
        let taken = |corner, size| within(&before, corner, size) - within(&after, corner, size);
        let triangle = d1 * d2 / 2.0;
        let top = taken([-35.0, -9.0, 6.0], [10.0, 3.0, 3.0]);
        let want = triangle * 10.0;
        assert!((top - want).abs() < 1e-6, "{what}: top {top} vs {want}");
        let past = taken([-35.0, -8.0 + d1 / 2.0, 6.0], [10.0, 2.0, 3.0]);
        assert!((past - want / 4.0).abs() < 1e-6, "{what}: top, past {past}");
        let end = -8.0 * det::sin(lean) / det::cos(lean);
        let upright = taken([end - 6.0, -9.0, 1.0], [12.0, 3.0, 4.0]);
        let want = triangle * det::cos(lean) * 4.0;
        assert!(
            (upright - want).abs() < 1e-6,
            "{what}: upright {upright} vs {want}"
        );
        // along the end, which leans away from the y axis
        let half = d1 * det::cos(lean) / 2.0;
        let past = taken([end - 6.0, -8.0 + half, 1.0], [12.0, 2.0, 4.0]);
        assert!(
            (past - want / 4.0).abs() < 1e-6,
            "{what}: upright, past {past}"
        );
    }
}

/// SolidCraft #37207 on a square end: a bar 60 long and 16 wide whose top is an arc across it, up
/// `rise` at its middle, its end's top edge rounded 2 and the straight top edge along its side
/// chamfered on round the end. The arc meets the bar's side at more than a right angle, the end at
/// a right one, so the straight edge and the upright one need offsets of their own, and 0.2 took
/// the upright's: 53 % too little along the top at a rise of 1.5. It takes what the same chamfer takes
/// from the bar without the round, or is refused with the body as it was. Its feet are where the
/// round's chamfer has them, whose distances are measured from where the faces' tangent planes at
/// the feet meet: on an arc of radius `R` that is `d1^2 / 2R` below the edge, so much of `d2`
/// (and less than half as much again for the wedge). All but the one on the top that rises 3 must build.
#[test]
fn a_chamfer_beside_an_arc_top_has_its_size_round_a_square_end_or_is_refused() {
    all_fixes();
    for (rise, [d1, d2], must_build) in [
        (0.5_f64, [0.2, 0.2], true),
        (1.5, [0.2, 0.2], true),
        (3.0, [0.2, 0.2], false),
        (0.5, [0.05, 0.05], true),
        (1.5, [0.05, 0.05], true),
        (0.034, [0.4, 0.2], true),
    ] {
        let what = format!("rise {rise}, chamfer {d1} x {d2}");
        let chamfer = |b: &Body, edges: &[usize]| {
            if d1 == d2 {
                let sizes = vec![d1; edges.len()];
                blend(b, Blend::Chamfer, edges, &sizes, &[], Corners::Filled).map(|_| ())
            } else {
                chamfer_sides_facing(b, edges, d1, ChamferSecond::Distance(d2), [0.0, 0.0, 1.0])
            }
        };
        let radius = (64.0 + rise * rise) / (2.0 * rise);
        let half = det::asin(8.0 / radius);
        let line = |start, end| Curve::Line { start, end };
        let profile = [
            Curve::Arc {
                center: [0.0, 0.0, 8.0 + rise - radius],
                axis: [1.0, 0.0, 0.0],
                reference: [0.0, 1.0, 0.0],
                radius,
                start: std::f64::consts::FRAC_PI_2 - half,
                end: std::f64::consts::FRAC_PI_2 + half,
            },
            line([0.0, -8.0, 8.0], [0.0, -8.0, 0.0]),
            line([0.0, -8.0, 0.0], [0.0, 8.0, 0.0]),
            line([0.0, 8.0, 0.0], [0.0, 8.0, 8.0]),
        ];
        let along = [1.0, 0.0, 0.0];
        let plain = extrude(&profile, along, 60.0, 0.0, DraftCorner::Curvature, true).unwrap();
        let before = plain.copy().unwrap();
        let end = edge_at(&before, [60.0, 0.0, 8.0 + rise]);
        blend(&before, Blend::Round, &[end], &[2.0], &[], Corners::Filled).unwrap();
        let after = before.copy().unwrap();
        let picked = edge_at(&after, [20.0, -8.0, 8.0]);
        let chain = solidcore_ops::tangent_chain(&after, None, &[picked], &[], 0.17).unwrap();
        assert_eq!(chain.members.len(), 3, "{what}: the chain");
        let (untouched, _) = after.to_record().unwrap();
        if let Err(e) = chamfer(&after, &chain.members) {
            assert!(!must_build && refused_at_its_size(&e), "{what}: {e:?}");
            assert!(
                after.to_record().unwrap().0 == untouched,
                "{what}: refused, but the body changed"
            );
            continue;
        }
        assert!(after.check(CheckLevel::All).unwrap().is_valid(), "{what}");
        let within = |b: &Body| {
            let slab = make_box([20.0, -9.0, 7.0], [10.0, 3.0, 3.0]).unwrap();
            let intersect = solidcore_ops::BooleanOp::Intersect;
            let part = solidcore_ops::boolean::boolean(b.copy().unwrap(), slab, intersect);
            part.unwrap().unwrap().volume(1e-12).unwrap()
        };
        let whole = within(&plain);
        let edge = edge_at(&plain, [20.0, -8.0, 8.0]);
        chamfer(&plain, &[edge]).unwrap();
        let (top, want) = (whole - within(&after), whole - within(&plain));
        let off = 0.75 * d1 * d1 / (radius * d2);
        assert!(
            (top - want).abs() < off * want,
            "{what}: top {top} vs {want}, may be {off} off"
        );
    }
}

/// A bar along x whose top is an arc up `rise` at its middle (below 0: hollow) between sides `half`
/// off the z axis and `high`, cut off by an upright plane through the z axis that leans `lean` off
/// square, a round of `round` on the end's top edge.
fn arc_topped_bar([half, high]: [f64; 2], rise: f64, lean: f64, round: f64) -> Body {
    use solidcore_ops::BooleanOp;
    let line = |a: [f64; 2], b: [f64; 2]| Curve::Line {
        start: [-40.0, a[0], a[1]],
        end: [-40.0, b[0], b[1]],
    };
    let corners = [[-half, 0.0], [half, 0.0], [half, high], [-half, high]];
    let profile = [
        line(corners[0], corners[1]),
        line(corners[1], corners[2]),
        bulged(-40.0, corners[2], corners[3], rise),
        line(corners[3], corners[0]),
    ];
    let x = |y: f64| y * det::sin(lean) / det::cos(lean);
    let ends = [
        [x(-30.0), -30.0, -5.0],
        [60.0, -30.0, -5.0],
        [60.0, 30.0, -5.0],
        [x(30.0), 30.0, -5.0],
    ];
    let sides: Vec<Curve> = (0..4)
        .map(|i| Curve::Line {
            start: ends[i],
            end: ends[(i + 1) % 4],
        })
        .collect();
    let up = [0.0, 0.0, 1.0];
    let past = extrude(&sides, up, 60.0, 0.0, DraftCorner::Curvature, true).unwrap();
    let bar = along_x(&profile, 60.0);
    let bar = solidcore_ops::boolean::boolean(bar, past, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let end = edge_at(&bar, [0.0, 0.0, high + rise]);
    blend(&bar, Blend::Round, &[end], &[round], &[], Corners::Filled).unwrap();
    bar
}

/// SolidCraft #38782: a bar 23.08 wide and 12.833 high whose top rises 0.331, its end's top edge
/// rounded 1.667 and the straight top edge along its flat side chamfered 0.387 on round the end.
/// With the upright's offset for all of it that took 10.6 % too little along the top. Held, it did not
/// close where the straight edge runs on into the round (the two chamfers ended 0.0004 apart), and
/// was refused, as it was on every such bar at more than about 0.18. So for a hollow top, an end that
/// leans, and two distances either way round.
///
/// The top's radius is `R = (h^2 + r^2) / 2r` for half the width `h` and the rise `r`, and it meets
/// the side at `w = 90 degrees + asin(h / R)`, taken off for a hollow top. The size takes the
/// triangle between the edge and its two feet, and the sliver between the arc and its chord:
/// `d1 d2 sin(w - t / 2) / 2 + R^2 (t - sin t) / 2` by the mm, `t = 2 asin(d1 / 2R)` the arc to the
/// foot, both the other way for a hollow top. `d2` is `d1^2 / 2R` off, as
/// [`a_chamfer_beside_an_arc_top_has_its_size_round_a_square_end_or_is_refused`] says. The upright
/// lies between planes, and takes its triangle `d1 d2 cos(lean) / 2` exactly.
#[test]
fn a_chamfer_beside_a_nearly_flat_arc_top_has_its_size_into_a_rounded_end() {
    all_fixes();
    let (wide, bar) = ([11.54, 12.833], [8.0, 8.0]);
    for ([half, high], rise, lean, round, [d1, d2]) in [
        (wide, 0.331_f64, 0.0_f64, 1.667, [0.387, 0.387]),
        (wide, 0.331, 0.0, 1.667, [0.2, 0.2]),
        (wide, -0.331, 0.0, 1.667, [0.387, 0.387]),
        (bar, 0.5, 10.0, 2.0, [0.2, 0.4]),
        (bar, 0.5, -10.0, 2.0, [0.4, 0.2]),
        (bar, -0.5, 30.0, 2.0, [0.384, 0.384]),
    ] {
        let what = format!("{half} x {high} up {rise}, lean {lean}, {d1} x {d2}");
        let lean = lean.to_radians();
        let before = arc_topped_bar([half, high], rise, lean, round);
        let after = before.copy().unwrap();
        let picked = edge_at(&after, [-30.0, -half, high]);
        let chain = solidcore_ops::tangent_chain(&after, None, &[picked], &[], 0.17).unwrap();
        assert_eq!(chain.members.len(), 3, "{what}: the chain");
        if d1 == d2 {
            let sizes = [d1; 3];
            let filled = Corners::Filled;
            blend(&after, Blend::Chamfer, &chain.members, &sizes, &[], filled).map(|_| ())
        } else {
            let second = ChamferSecond::Distance(d2);
            chamfer_sides_facing(&after, &chain.members, d1, second, [0.0, 0.0, 1.0])
        }
        .unwrap_or_else(|e| panic!("{what}: {e:?}"));
        assert!(after.check(CheckLevel::All).unwrap().is_valid(), "{what}");
        let within = |b: &Body, corner: [f64; 3], size: [f64; 3]| {
            let slab = make_box(corner, size).unwrap();
            let intersect = solidcore_ops::BooleanOp::Intersect;
            let part = solidcore_ops::boolean::boolean(b.copy().unwrap(), slab, intersect);
            part.unwrap().unwrap().volume(1e-12).unwrap()
        };
        let taken = |corner, size| within(&before, corner, size) - within(&after, corner, size);
        let radius = (half * half + rise * rise) / (2.0 * rise.abs());
        let side = rise.signum();
        let wedge = std::f64::consts::FRAC_PI_2 + side * det::asin(half / radius);
        let arc = 2.0 * det::asin(d1 / (2.0 * radius));
        let triangle = d1 * d2 * det::sin(wedge - side * arc / 2.0) / 2.0;
        let sliver = radius * radius * (arc - det::sin(arc)) / 2.0;
        let want = 10.0 * (triangle + side * sliver);
        let top = taken([-35.0, -half - 1.0, high - 2.0], [10.0, 4.0, 4.0]);
        let off = 0.75 * d1 * d1 / (radius * d2);
        assert!(
            (top - want).abs() < off * want,
            "{what}: top {top} vs {want}, may be {off} off"
        );
        let end = -half * det::sin(lean) / det::cos(lean);
        let upright = taken([end - 6.0, -half - 1.0, 1.0], [12.0, 3.0, 4.0]);
        let want = 4.0 * d1 * d2 * det::cos(lean) / 2.0;
        assert!(
            (upright - want).abs() < 1e-6,
            "{what}: upright {upright} vs {want}"
        );
    }
}

/// SolidCraft #38782: a chamfer too wide for its chain beside an arc top, or round a notch in a rounded
/// rim, is refused with a size that builds after a few tries. Near the largest that fits a try takes
/// up to a hundred times as long as the refusal itself, and the search made eleven on each bar.
/// The tries halve what is left up to the size asked, so the third is 7/8 of it where all build. In
/// the notch 1/2 is refused, and the next go down from 1 by the square root of 1/2 on the search's
/// grid of thousandths: 0.707 and 0.499 are refused, and the fourth, 0.352, builds.
///
/// One try is limited too: on a bar whose side bulges 1.296, its end's top edge rounded 0.911, the
/// proof of 0.57 went on for over 78,000 pieces and that of 0.5556 for two times 16,000 or more, of a
/// dearer kind, to a body that is not closed. Both stop at 13,000: of 0.5556 the step fails, not the
/// body, and 0.57 makes a check or two of the kernel's (`fuel`) a piece where it made over 100,000.
/// Which size is slow depends on the last digits of the bar, so its end is cut with two tools.
#[test]
fn a_chamfer_too_wide_beside_an_arc_top_names_a_size_in_a_few_tries() {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::{largest_that_fits, with_estimated_sizes, FitRefusal, FIT_CANDIDATES};
    all_fixes();
    let bar = |lean: f64| arc_topped_bar([11.328, 6.259], 1.229, lean, 2.279);
    let (radius, high) = (20.001, 18.529);
    let drum = |center: [f64; 3], radius: f64, high: f64| {
        let turn = 2.0 * std::f64::consts::PI;
        let circle = Curve::Arc {
            center,
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius,
            start: 0.6131,
            end: 0.6131 + turn,
        };
        let up = [0.0, 0.0, 1.0];
        extrude(&[circle], up, high, 0.0, DraftCorner::Curvature, true).unwrap()
    };
    let post = drum([0.0; 3], radius, high);
    let rim = edge_at(&post, [0.0, radius, high]);
    blend(&post, Blend::Round, &[rim], &[1.013], &[], Corners::Filled).unwrap();
    let tool = drum([0.0, radius, 0.3 * high], 0.4 * radius, 2.0 * high);
    let notched = boolean(post, tool, solidcore_ops::BooleanOp::Subtract);
    let notched = notched.unwrap().unwrap();
    let along = [-30.0, -11.328, 6.259];
    for (what, part, at, [d1, d2], least, wanted) in [
        (
            "bar, leaning end",
            bar(f64::atan(7.5876 / 80.0)),
            along,
            [1.966, 1.966],
            0.87,
            3,
        ),
        ("bar, square end", bar(0.0), along, [1.966, 1.966], 0.87, 3),
        (
            "round notch",
            notched,
            [0.0, 0.6 * radius, high],
            [1.2, 1.564],
            0.35,
            4,
        ),
    ] {
        let picked = edge_at(&part, at);
        let chain = solidcore_ops::tangent_chain(&part, None, &[picked], &[], 0.17).unwrap();
        let chamfered = |scale: f64| {
            let after = part.copy()?;
            if d1 == d2 {
                let sizes = [scale * d1];
                let filled = Corners::Filled;
                blend(&after, Blend::Chamfer, &chain.members, &sizes, &[], filled)?;
            } else {
                let second = ChamferSecond::Distance(scale * d2);
                chamfer_sides_facing(&after, &chain.members, scale * d1, second, [0.0, 0.0, 1.0])?;
            }
            Ok(after)
        };
        assert!(chamfered(1.0).is_err(), "{what}: built as asked");
        let tries = std::cell::Cell::new(0);
        let search = with_estimated_sizes(|| {
            largest_that_fits(
                1.0,
                None,
                FIT_CANDIDATES,
                |scale| {
                    tries.set(tries.get() + 1);
                    chamfered(scale)
                },
                |e: &Error| match e {
                    Error::TooLarge { .. } => FitRefusal::TooLarge { named: None },
                    _ => FitRefusal::Failed,
                },
            )
        })
        .unwrap();
        assert_eq!((search.tried, tries.get()), (wanted, wanted), "{what}");
        let (scale, built) = search.found.unwrap();
        assert!(scale >= least && scale < 1.0, "{what}: {scale} named");
        assert!(built.check(CheckLevel::All).unwrap().is_valid(), "{what}");
    }
    let line = |a: [f64; 2], b: [f64; 2]| Curve::Line {
        start: [-60.0, a[0], a[1]],
        end: [-60.0, b[0], b[1]],
    };
    let (half, high) = (12.407, 9.455);
    let corners = [[-half, 0.0], [half, 0.0], [half, high], [-half, high]];
    let profile = [
        line(corners[0], corners[1]),
        line(corners[1], corners[2]),
        line(corners[2], corners[3]),
        bulged(-60.0, corners[3], corners[0], 1.296),
    ];
    let base = [[10.0, -40.0], [300.0, -40.0], [300.0, 40.0], [10.0, 40.0]];
    let base = base.map(|[x, y]| [x, y, -20.0]);
    let base: Vec<Curve> = (0..4)
        .map(|i| Curve::Line {
            start: base[i],
            end: base[(i + 1) % 4],
        })
        .collect();
    let curvature = DraftCorner::Curvature;
    let drawn = extrude(&base, [0.0, 0.0, 1.0], 90.0, 0.0, curvature, true).unwrap();
    let boxed = make_box([10.0, -40.0, -20.0], [290.0, 80.0, 90.0]).unwrap();
    for (size, past, counted) in [(0.5556, boxed, false), (0.57, drawn, true)] {
        let subtract = solidcore_ops::BooleanOp::Subtract;
        let bar = boolean(along_x(&profile, 120.0), past, subtract);
        let bar = bar.unwrap().unwrap();
        let end = edge_at(&bar, [10.0, 2.4814, high]);
        blend(&bar, Blend::Round, &[end], &[0.911], &[], Corners::Filled).unwrap();
        let picked = edge_at(&bar, [-30.0, -half, high]);
        let chain = solidcore_ops::tangent_chain(&bar, None, &[picked], &[], 0.17).unwrap();
        let (edges, filled) = (&chain.members, Corners::Filled);
        let chamfer = || blend(&bar, Blend::Chamfer, edges, &[size], &[], filled).map(|_| ());
        // counting takes the proof's pieces one at a time: too slow for the dear ones
        let (made, checks) = if counted {
            solidcore_ops::fuel::counting(chamfer)
        } else {
            (chamfer(), 0)
        };
        let stopped = matches!(made, Err(Error::BlendFailed { .. }));
        assert!(stopped, "{size}: {made:?}");
        assert!(checks < 40_000, "{size}: {checks} checks");
    }
}

/// SolidCraft #38782: a bar whose side is an arc ([`arc_sided_bar`]), its end cut off at `lean` (below
/// 0: sharp where it meets that side) with a round of `round` along its top edge, and the straight
/// top edge beside the arc chamfered `d1` on the top and `d2` on the side, on round the end. No
/// edge of the chain lies between planes, and all of it took the offsets of its sharpest: at 43
/// degrees 0.115 times what the size takes from the straight edge, and round a square end 0.6 of
/// the size along the upright where the straight edge is the sharpest (the side bending in).
///
/// Along the straight edge the size takes the triangle between the edge and its two feet, and the
/// sliver between the arc and its chord: `d1 d2 sin(w - t / 2) / 2 + R^2 (t - sin t) / 2` by the mm,
/// `w` the angle between the top and the arc and `t = 2 asin(d2 / 2R)` the arc to the foot, both
/// taken the other way where it bends in. Held along its chain it takes just that. With the chain's
/// one offset each distance is within 1 % of the one asked, the size within 2 %, and the end's
/// distance is told of: of `d` at the wedge `w` it leaves `d tan(w / 2) / tan(60 degrees)` on an
/// end that leans 30 degrees out.
///
/// Held, the end has the setbacks that put the feet there: from where the top meets the tangent
/// plane at the arc's foot, by the sines in the triangle of that line, the edge and the foot
/// `d1 + d2 sin(t / 2) / sin(w - t)` along the top and `d2 sin(w - t / 2) / sin(w - t)` along the
/// side. A square end is a right angle all along the arc: half their product by the mm of it,
/// which is `2 h (1 + (h / R)^2 / 6)` long between `h` below and above its middle, to `d / R` of
/// the last term. Where the end's distance would be more than 5 % off the chamfer is refused
/// (beside `R` = 16.25, `d2^2 / 2R` is that for 0.2 x 0.7 and 0.5 x 2), with the body as it was.
#[test]
fn a_chamfer_beside_an_arc_side_has_its_size_into_a_rounded_end_or_is_refused() {
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Is {
        Held,
        One,
        HeldOrRefused,
        Refused,
    }
    use Is::{Held, HeldOrRefused, One, Refused};
    all_fixes();
    for (rise, lean, round, [d1, d2], is) in [
        // the issue's bar and others whose straight edge is not the sharpest
        (0.5_f64, -43.0_f64, 0.5, [0.384, 0.384], Held),
        (0.5, -30.0, 2.0, [0.2, 0.2], Held),
        (0.5, 0.0, 0.5, [0.384, 0.384], Held),
        (0.5, 0.0, 2.0, [0.2, 0.4], Held),
        (1.5, 0.0, 2.0, [0.2, 0.2], Held),
        (1.5, -10.0, 0.5, [0.05, 0.05], Held),
        (0.5, 10.0, 2.0, [0.2, 0.2], Held),
        (-0.5, -30.0, 2.0, [0.2, 0.2], Held),
        (-1.5, 0.0, 2.0, [0.4, 0.2], HeldOrRefused),
        // one distance 2.5 to 10 times the other
        (0.5, 0.0, 2.0, [0.2, 0.5], Held),
        (0.5, 0.0, 2.0, [0.2, 0.7], Refused),
        (-0.5, 30.0, 2.0, [0.2, 0.7], Refused),
        (0.05, -1.0, 2.0, [0.1, 0.7], Held),
        (0.05, 1.0, 2.0, [0.1, 1.0], Held),
        (0.5, 10.0, 2.0, [2.0, 0.2], Held),
        (0.5, 0.0, 2.0, [0.2, 0.8], Refused),
        (0.5, 0.0, 2.0, [0.2, 2.0], Refused),
        (0.5, 0.0, 2.0, [0.5, 2.0], Refused),
        // no offset of 0.4 x 0.2 at the end's 60 degrees is positive
        (0.5, -30.0, 0.5, [0.4, 0.2], Refused),
        // the straight edge is the sharpest of its chain
        (0.5, 30.0, 2.0, [0.05, 0.05], Held),
        (-0.5, 0.0, 2.0, [0.05, 0.05], Held),
        (-0.5, 0.0, 2.0, [0.384, 0.384], Held),
        (-1.5, 0.0, 2.0, [0.2, 0.2], Held),
        // one offset is within 1 % on the straight edge: held all the same, and where that does
        // not build, built with one offset
        (0.05, 1.0, 2.0, [0.384, 0.384], Held),
        (0.05, 30.0, 0.5, [0.384, 0.384], One),
    ] {
        let what = format!("rise {rise}, lean {lean}, round {round}, {d1} x {d2}");
        let before = cut_and_rounded(arc_sided_bar(rise), lean.to_radians(), round, -2.0);
        let after = before.copy().unwrap();
        let picked = edge_at(&after, [-30.0, -8.0, 8.0]);
        let chain = solidcore_ops::tangent_chain(&after, None, &[picked], &[], 0.17).unwrap();
        assert_eq!(chain.members.len(), 3, "{what}: the chain");
        let (untouched, _) = after.to_record().unwrap();
        let _ = blend::take_narrow_rim_chamfer();
        let made = if d1 == d2 {
            let filled = Corners::Filled;
            blend(
                &after,
                Blend::Chamfer,
                &chain.members,
                &[d1; 3],
                &[],
                filled,
            )
            .map(|_| ())
        } else {
            let second = ChamferSecond::Distance(d2);
            chamfer_sides_facing(&after, &chain.members, d1, second, [0.0, 0.0, 1.0])
        };
        if let Err(e) = made {
            let may_be = matches!(is, Refused | HeldOrRefused);
            assert!(may_be && refused_at_its_size(&e), "{what}: {e:?}");
            assert!(
                after.to_record().unwrap().0 == untouched,
                "{what}: refused, but the body changed"
            );
            continue;
        }
        assert!(is != Refused, "{what}: built");
        assert!(after.check(CheckLevel::All).unwrap().is_valid(), "{what}");
        let within = |b: &Body, corner: [f64; 3], size: [f64; 3]| {
            let slab = make_box(corner, size).unwrap();
            let intersect = solidcore_ops::BooleanOp::Intersect;
            let part = solidcore_ops::boolean::boolean(b.copy().unwrap(), slab, intersect);
            part.unwrap().unwrap().volume(1e-12).unwrap()
        };
        let taken = |corner, size| within(&before, corner, size) - within(&after, corner, size);
        let radius = (16.0 + rise * rise) / (2.0 * rise.abs());
        let out = rise.signum();
        let wedge = std::f64::consts::FRAC_PI_2 + out * det::asin(4.0 / radius);
        let t = 2.0 * det::asin(d2 / 2.0 / radius);
        let want = 10.0
            * (d1 * d2 * det::sin(wedge - out * t / 2.0) / 2.0
                + out * radius * radius * (t - det::sin(t)) / 2.0);
        let top = taken([-35.0, -11.0, 4.5], [10.0, 7.0, 5.0]);
        let room = if is == One { 0.02 } else { 1e-3 };
        assert!(
            (top - want).abs() < room * want,
            "{what}: straight {top} vs {want}"
        );
        let narrow = blend::take_narrow_rim_chamfer();
        if is == One {
            let [width, asked] = narrow.expect("a narrow end is told of");
            let want = det::sin(wedge / 2.0) / det::cos(wedge / 2.0) / 3.0_f64.sqrt();
            assert!(
                asked == d1 && (width / asked - want).abs() < 0.02 * want,
                "{what}: told of {width}, {want} of {d1}"
            );
        } else {
            assert_eq!(narrow, None, "{what}");
        }
        if lean == 0.0 && is != One {
            let h = 1.0;
            let end = taken([-3.0, -11.0, 4.0 - h], [6.0, 7.0, 2.0 * h]);
            // where the tangent plane at the foot meets the top
            let there = det::sin(wedge - out * t);
            let along_top = d1 + out * d2 * det::sin(t / 2.0) / there;
            let along_side = d2 * det::sin(wedge - out * t / 2.0) / there;
            let want = along_top * along_side * h * (1.0 + (h / radius) * (h / radius) / 6.0);
            assert!(
                (end - want).abs() < 2e-3 * want,
                "{what}: end {end} vs {want}"
            );
            assert!((along_top - d1).abs() < 0.05 * d1, "{what}: {along_top}");
        }
    }
}

/// What the chamfer from `before` to `after` takes in the box of `size` from `corner`.
fn taken_in(before: &Body, after: &Body, corner: [f64; 3], size: [f64; 3]) -> f64 {
    let within = |b: &Body| {
        let slab = make_box(corner, size).unwrap();
        let intersect = solidcore_ops::BooleanOp::Intersect;
        let part = solidcore_ops::boolean::boolean(b.copy().unwrap(), slab, intersect);
        part.unwrap().unwrap().volume(1e-12).unwrap()
    };
    within(before) - within(after)
}

/// A bar along x from -40 to 20, its top flat at z = 8 from y = -8 to 8, and the side that starts at
/// y = -8 an arc of radius `radius` about the line `below` under the top, `turn` radians round to its
/// foot, whence the bottom is flat.
fn round_sided_bar(radius: f64, below: f64, turn: f64) -> Body {
    let line = |a: [f64; 2], b: [f64; 2]| Curve::Line {
        start: [-40.0, a[0], a[1]],
        end: [-40.0, b[0], b[1]],
    };
    let across = (radius * radius - below * below).sqrt();
    let centre = [across - 8.0, 8.0 - below];
    let from = det::asin(below / radius);
    let foot = [
        centre[0] - radius * det::cos(turn - from),
        centre[1] - radius * det::sin(turn - from),
    ];
    let profile = [
        Curve::Arc {
            center: [-40.0, centre[0], centre[1]],
            axis: [1.0, 0.0, 0.0],
            reference: [0.0, -across / radius, below / radius],
            radius,
            start: 0.0,
            end: turn,
        },
        line(foot, [8.0, foot[1]]),
        line([8.0, foot[1]], [8.0, 8.0]),
        line([8.0, 8.0], [-8.0, 8.0]),
    ];
    along_x(&profile, 60.0)
}

/// SolidCraft #38782: a chamfer wider on the flat top than half the radius of the side beside it,
/// into a rounded square end. The side starts square to the top; `t = 2 asin(d2 / 2R)` is its arc to
/// the foot, and the size takes the triangle and the sliver of
/// [`a_chamfer_beside_an_arc_side_has_its_size_into_a_rounded_end_or_is_refused`]. On the end, a
/// right angle, the setback along the top is `d2 sin(t / 2) / cos(t)` more than `d1`, 0.5 to 4.3 %:
/// well held, but it was refused, its feet looked for in steps that ran away. (Beside the radius of 5
/// the end takes no more than 2.69: past `5 - 2 / sin(60)`, where the round of 2 begins, the turn of
/// 60 degrees leaves the end's face no line of the chamfer.)
#[test]
fn a_chamfer_wide_on_the_flat_beside_a_round_side_has_its_size_into_a_rounded_end() {
    all_fixes();
    for (radius, [d1, d2]) in [
        (5.0_f64, [2.4_f64, 1.0_f64]),
        (8.0, [3.0, 0.5]),
        (8.0, [4.0, 1.0]),
    ] {
        let what = format!("radius {radius}, {d1} x {d2}");
        let before = round_sided_bar(radius, 0.0, std::f64::consts::FRAC_PI_3);
        let end = edge_at(&before, [20.0, 2.0, 8.0]);
        blend(&before, Blend::Round, &[end], &[2.0], &[], Corners::Filled).unwrap();
        let after = before.copy().unwrap();
        let picked = edge_at(&after, [-30.0, -8.0, 8.0]);
        let chain = solidcore_ops::tangent_chain(&after, None, &[picked], &[], 0.17).unwrap();
        assert_eq!(chain.members.len(), 3, "{what}: the chain");
        let second = ChamferSecond::Distance(d2);
        chamfer_sides_facing(&after, &chain.members, d1, second, [0.0, 0.0, 1.0])
            .unwrap_or_else(|e| panic!("{what}: {e:?}"));
        assert!(after.check(CheckLevel::All).unwrap().is_valid(), "{what}");
        let t = 2.0 * det::asin(d2 / 2.0 / radius);
        let want =
            10.0 * (d1 * d2 * det::cos(t / 2.0) / 2.0 + radius * radius * (t - det::sin(t)) / 2.0);
        let top = taken_in(&before, &after, [-35.0, -9.0, 2.0], [10.0, 12.0, 7.0]);
        assert!((top - want).abs() < 1e-3 * want, "{what}: {top} vs {want}");
    }
}

/// SolidCraft #38782: a chamfer that one offset for its chain makes within 10 % of its size on every
/// edge is built so where holding the chain would be further off, never refused. A side of radius
/// 11 about a line 0.4 under the top meets it at `w = 90 + asin(0.4 / 11)` = 92.08 degrees, into a
/// square end by a round of 2. Halfway round that the side leans `s = 0.186 / 11` the other way, and
/// the wedge is `90 - asin(s cos(45))` = 89.32 degrees, the narrowest at any edge's middle. For
/// 0.8 x 1.5 its offsets are 1.491 off the top and 0.782 off the side. Beside the arc their point is
/// 1.491 under the top and `11 - 0.782` from the arc's centre: its feet, one straight above it and
/// one on the line from the centre, are within 6 % of the distances. Held on the arc, the end would
/// have `1.5 sin(t / 2) / sin(w - t)` more than the 0.8 on the top, 13 %. The size is the triangle of
/// the edge and the feet, and the sliver between the arc and its chord. It was refused.
#[test]
fn a_chamfer_one_offset_makes_near_its_size_is_not_refused() {
    all_fixes();
    let (radius, below, [d1, d2]) = (11.0_f64, 0.4_f64, [0.8_f64, 1.5_f64]);
    let before = round_sided_bar(radius, below, 0.55);
    let end = edge_at(&before, [20.0, 2.0, 8.0]);
    blend(&before, Blend::Round, &[end], &[2.0], &[], Corners::Filled).unwrap();
    let after = before.copy().unwrap();
    let picked = edge_at(&after, [-30.0, -8.0, 8.0]);
    let chain = solidcore_ops::tangent_chain(&after, None, &[picked], &[], 0.17).unwrap();
    assert_eq!(chain.members.len(), 3, "the chain");
    let second = ChamferSecond::Distance(d2);
    chamfer_sides_facing(&after, &chain.members, d1, second, [0.0, 0.0, 1.0]).unwrap();
    assert!(after.check(CheckLevel::All).unwrap().is_valid());
    // across from the edge and down from the top
    let centre = [(radius * radius - below * below).sqrt(), below];
    let half = std::f64::consts::FRAC_1_SQRT_2;
    // the wedge halfway round the end is a right angle and the angle of the sine `more`
    let more = half * (below - 2.0 * (1.0 - half)) / radius;
    let square = (1.0 - more * more).sqrt();
    let [r1, r2] = [(d2 + d1 * more) / square, (d1 + d2 * more) / square];
    let point = [
        centre[0] - ((radius - r2).powi(2) - (r1 - below).powi(2)).sqrt(),
        r1,
    ];
    let out = radius / (radius - r2);
    let foot = [0, 1].map(|i| centre[i] + out * (point[i] - centre[i]));
    let chord = det::hypot(foot[0], foot[1]);
    let t = 2.0 * det::asin(chord / 2.0 / radius);
    let want = 10.0 * (point[0] * foot[1] / 2.0 + radius * radius * (t - det::sin(t)) / 2.0);
    let near = |made: f64, asked: f64| (made / asked - 1.0).abs() < 0.1;
    assert!(near(point[0], d1) && near(chord, d2), "{point:?} {chord}");
    let top = taken_in(&before, &after, [-35.0, -9.0, 3.0], [10.0, 7.0, 6.0]);
    assert!((top - want).abs() < 1e-3 * want, "{top} vs {want}");
}

/// SolidCraft #38782: the bar of [`arc_sided_bar`], bulging 0.5, whose square end's round starts at a
/// turn of `turn` degrees, not tangent to the top. The chain's edges run on into each other there
/// within 10 degrees, so they are one chamfer, and the unequal setbacks it is held at for equal
/// distances ([`a_chamfer_beside_an_arc_side_has_its_size_into_a_rounded_end_or_is_refused`]:
/// 0.2013 on the top and the end, 0.1997 on the side, for 0.2) stay on their faces past it. The
/// straight edge takes its size; on the end's upright, past 0.18 from the edge along the end, a tip
/// `0.2013 - 0.18` long is left of the chamfer's triangle: 1.17 times what it is with the two the
/// other way round. Over the kink 0.8 does not close up held as the chain comes. It does with its
/// corners solved from their own stations (#39098), so it takes its size from the straight edge too
/// and nothing is told: one offset, taken where that was refused as well, left 0.622 of it there.
#[test]
fn a_chamfer_keeps_its_sides_where_its_edge_turns_a_little_into_the_end() {
    all_fixes();
    let d = 0.2;
    for turn in [3.0_f64, 6.0] {
        let line = |start, end| Curve::Line { start, end };
        let (sin, cos) = (det::sin(turn.to_radians()), det::cos(turn.to_radians()));
        let (x, y, z) = (10.0, -20.0, 8.0 - 2.0 * cos);
        let from = [x + 2.0 * sin, y, 8.0];
        let past = [
            Curve::Arc {
                center: [x, y, z],
                axis: [0.0, 1.0, 0.0],
                reference: [sin, 0.0, cos],
                radius: 2.0,
                start: 0.0,
                end: std::f64::consts::FRAC_PI_2 - turn.to_radians(),
            },
            line([x + 2.0, y, z], [x + 2.0, y, -5.0]),
            line([x + 2.0, y, -5.0], [40.0, y, -5.0]),
            line([40.0, y, -5.0], [40.0, y, 15.0]),
            line([40.0, y, 15.0], [from[0], y, 15.0]),
            line([from[0], y, 15.0], from),
        ];
        let square = DraftCorner::Curvature;
        let past = extrude(&past, [0.0, 1.0, 0.0], 60.0, 0.0, square, true).unwrap();
        let subtract = solidcore_ops::BooleanOp::Subtract;
        let before = solidcore_ops::boolean::boolean(arc_sided_bar(0.5), past, subtract)
            .unwrap()
            .unwrap();
        let after = before.copy().unwrap();
        let picked = edge_at(&after, [-30.0, -8.0, 8.0]);
        let chain = solidcore_ops::tangent_chain(&after, None, &[picked], &[], 0.17).unwrap();
        assert_eq!(chain.members.len(), 3, "{turn} degrees: the chain");
        blend(
            &after,
            Blend::Chamfer,
            &chain.members,
            &[d; 3],
            &[],
            Corners::Filled,
        )
        .unwrap_or_else(|e| panic!("{turn} degrees: {e:?}"));
        assert!(after.check(CheckLevel::All).unwrap().is_valid(), "{turn}");
        let radius = 16.25;
        let wedge = std::f64::consts::FRAC_PI_2 + det::asin(4.0 / radius);
        let takes_its_size = |after: &Body, d: f64| {
            let t = 2.0 * det::asin(d / 2.0 / radius);
            let want = 10.0
                * (d * d * det::sin(wedge - t / 2.0) / 2.0
                    + radius * radius * (t - det::sin(t)) / 2.0);
            let top = taken_in(&before, after, [-35.0, -11.0, 4.5], [10.0, 7.0, 5.0]);
            assert!(
                (top - want).abs() < 1e-3 * want,
                "{turn} degrees, {d}: straight {top} vs {want}"
            );
        };
        takes_its_size(&after, d);
        let t = 2.0 * det::asin(d / 2.0 / radius);
        let there = det::sin(wedge - t);
        let on_end = d + d * det::sin(t / 2.0) / there;
        let on_side = d * det::sin(wedge - t / 2.0) / there;
        let past = 0.9 * d;
        let tip = 0.2 * (on_end - past) * (on_end - past) * on_side / on_end / 2.0;
        let left = taken_in(&before, &after, [10.0, past - 8.5, 3.9], [3.0, 2.0, 0.2]);
        assert!(
            (left - tip).abs() < 0.05 * tip,
            "{turn} degrees: the end's tip {left} vs {tip}"
        );
        let wide = before.copy().unwrap();
        let _ = blend::take_narrow_rim_chamfer();
        blend(
            &wide,
            Blend::Chamfer,
            &chain.members,
            &[0.8; 3],
            &[],
            Corners::Filled,
        )
        .unwrap_or_else(|e| panic!("{turn} degrees, 0.8: {e:?}"));
        assert!(wide.check(CheckLevel::All).unwrap().is_valid(), "{turn}");
        let told = blend::take_narrow_rim_chamfer();
        assert!(told.is_none(), "{turn} degrees, 0.8: {told:?}");
        takes_its_size(&wide, 0.8);
    }
}

/// SolidCraft #38782 beside a curved edge: a ring of 200 degrees about z, from radius 10 to 20 and 8
/// high, whose outside bulges out 0.5, one end's top edge rounded 1 and the rim chamfered `d1` on the
/// top and `d2` down the outside, on round that end. The rim's section is the same all round it, so
/// it is held as a straight edge is; it took the square end's offsets, 0.6 of its size. Across the
/// rim the size takes the section of
/// [`a_chamfer_beside_an_arc_side_has_its_size_into_a_rounded_end_or_is_refused`]: each of its two
/// parts of area `A` about the radius `r`, a slab 10 wide across the ring takes `A r` times the angle
/// `2 asin(5 / r)` it covers there.
#[test]
fn a_chamfer_of_a_barrel_s_rim_has_its_size_into_a_rounded_end() {
    all_fixes();
    let line = |a: [f64; 2], b: [f64; 2]| Curve::Line {
        start: [0.0, a[0], a[1]],
        end: [0.0, b[0], b[1]],
    };
    let corners = [[10.0, 0.0], [20.0, 0.0], [20.0, 8.0], [10.0, 8.0]];
    let profile = [
        line(corners[0], corners[1]),
        bulged(0.0, corners[1], corners[2], 0.5),
        line(corners[2], corners[3]),
        line(corners[3], corners[0]),
    ];
    let turn = 200.0_f64.to_radians();
    let before = revolve(&profile, [0.0; 3], [0.0, 0.0, 1.0], turn, true).unwrap();
    let end = edge_at(&before, [0.0, 15.0, 8.0]);
    blend(&before, Blend::Round, &[end], &[1.0], &[], Corners::Filled).unwrap();
    for [d1, d2] in [[0.2, 0.2], [0.4, 0.4], [0.2, 0.4]] {
        let what = format!("{d1} x {d2}");
        let after = before.copy().unwrap();
        let picked = edge_at(&after, [-20.0, 0.0, 8.0]);
        let chain = solidcore_ops::tangent_chain(&after, None, &[picked], &[], 0.17).unwrap();
        assert_eq!(chain.members.len(), 3, "{what}: the chain");
        if d1 == d2 {
            let filled = Corners::Filled;
            blend(
                &after,
                Blend::Chamfer,
                &chain.members,
                &[d1; 3],
                &[],
                filled,
            )
            .unwrap();
        } else {
            let second = ChamferSecond::Distance(d2);
            chamfer_sides_facing(&after, &chain.members, d1, second, [0.0, 0.0, 1.0]).unwrap();
        }
        assert!(after.check(CheckLevel::All).unwrap().is_valid(), "{what}");
        let within = |b: &Body| {
            let slab = make_box([-22.0, -5.0, 5.0], [7.0, 10.0, 4.0]).unwrap();
            let intersect = solidcore_ops::BooleanOp::Intersect;
            let part = solidcore_ops::boolean::boolean(b.copy().unwrap(), slab, intersect);
            part.unwrap().unwrap().volume(1e-12).unwrap()
        };
        let radius = 16.25;
        let wedge = std::f64::consts::FRAC_PI_2 + det::asin(4.0 / radius);
        let t = 2.0 * det::asin(d2 / 2.0 / radius);
        // how far in from the rim the foot on the outside is (out, below 0)
        let foot = d2 * det::cos(wedge - t / 2.0);
        let triangle = d1 * d2 * det::sin(wedge - t / 2.0) / 2.0;
        let sliver = radius * radius * (t - det::sin(t)) / 2.0;
        let want: f64 = [
            (triangle, 20.0 - (d1 + foot) / 3.0),
            (sliver, 20.0 - foot / 2.0),
        ]
        .iter()
        .map(|(area, r)| area * r * 2.0 * det::asin(5.0 / r))
        .sum();
        let rim = within(&before) - within(&after);
        assert!((rim - want).abs() < 1e-3 * want, "{what}: {rim} vs {want}");
    }
}

/// The chamfer of [`a_chamfer_running_on_into_a_leaning_end_keeps_its_size_beside_a_curved_face`],
/// then a small round `r` along its upper edge and on round the end's arc. The rail on the bar's
/// top turns by a fraction of a degree where the edge runs on into the arc, so the two rounds'
/// shared section is the end of neither: it was refused, "both need adjusting". The round is
/// tangent to the top and to the chamfer, which meet at 135 degrees: along the top it takes
/// `r^2 (tan(pi / 8) - pi / 8)` by the mm.
#[test]
fn a_small_round_after_the_chamfer_into_a_leaning_end_builds() {
    use solidcore_ops::BooleanOp;
    all_fixes();
    let d = 0.4;
    for lean in [-3.0_f64, 0.0, 0.5, 1.0, 3.0].map(f64::to_radians) {
        let before = bar_with_a_leaning_rounded_end(lean);
        let top = edge_at(&before, [-10.0, -8.0, 8.0]);
        let chain = solidcore_ops::tangent_chain(&before, None, &[top], &[], 0.17).unwrap();
        let second = ChamferSecond::Distance(d);
        chamfer_sides_facing(&before, &chain.members, d, second, [0.0, 0.0, 1.0]).unwrap();
        for r in [0.05, 0.1, 0.2] {
            let what = format!("lean {lean}, round {r}");
            let after = before.copy().unwrap();
            let rim = edge_at(&after, [-10.0, d - 8.0, 8.0]);
            let chain = solidcore_ops::tangent_chain(&after, None, &[rim], &[], 0.17).unwrap();
            let radii = vec![r; chain.members.len()];
            blend(
                &after,
                Blend::Round,
                &chain.members,
                &radii,
                &[],
                Corners::Filled,
            )
            .unwrap_or_else(|e| panic!("{what}: {e:?}"));
            assert!(after.check(CheckLevel::All).unwrap().is_valid(), "{what}");
            let within = |b: &Body, corner: [f64; 3], size: [f64; 3]| {
                let slab = make_box(corner, size).unwrap();
                let part =
                    solidcore_ops::boolean::boolean(b.copy().unwrap(), slab, BooleanOp::Intersect);
                part.unwrap().unwrap().volume(1e-12).unwrap()
            };
            let taken = |corner, size| within(&before, corner, size) - within(&after, corner, size);
            let along = taken([-15.0, -9.0, 7.0], [10.0, 3.0, 2.0]);
            let eighth = std::f64::consts::FRAC_PI_8;
            let by_mm = r * r * (det::sin(eighth) / det::cos(eighth) - eighth);
            assert!(
                (along - 10.0 * by_mm).abs() < 1e-7,
                "{what}: {along} along the top"
            );
            // round the end: about as much by the mm, over the rail's straight part from x = -4,
            // the arc's quarter turn of radius 2 and 1 of the upright (which meets the chamfer
            // at up to 1.5 degrees more or less, some 5 percent)
            let end = taken([-4.0, -9.0, 5.0], [5.0, 3.0, 4.0]);
            let straight = 2.0 - (8.0 - d) * det::sin(lean) / det::cos(lean);
            let want = by_mm * (straight + std::f64::consts::PI + 1.0);
            assert!(
                (end - want).abs() < 0.08 * want,
                "{what}: {end} round the end, not about {want}"
            );
        }
    }
}

/// SolidCraft #37076: the chamfer of
/// [`a_chamfer_running_on_into_a_leaning_end_keeps_its_size_beside_a_curved_face`] by a distance
/// and an angle, measured from the top or from the side. The straight edge took the offsets of
/// the end's upright, or, with the top drawn as two curves, the chamfer was refused as too large.
/// Now the distance `d` and the angle `a` hold on both, and at every station of the arc between
/// them: at a wedge `w` the other setback is `d sin a / sin(w + a)`, and by the mm the chamfer
/// takes the triangle of the two setbacks. The wedge is square along the top. Along the upright the
/// faces run from the edge along -x and along (sin lean, cos lean), 90 degrees and the lean apart.
#[test]
fn a_distance_and_angle_chamfer_into_a_leaning_end_keeps_its_size() {
    use solidcore_ops::BooleanOp;
    all_fixes();
    let d = 0.4;
    let angle = 30.0_f64.to_radians();
    for lean in [-3.0_f64, 0.5, 3.0].map(f64::to_radians) {
        for two_curves in [false, true] {
            let before = bar_with_a_leaning_rounded_end_drawn(lean, two_curves);
            for facing in [[0.0, 0.0, 1.0], [0.0, -1.0, 0.0]] {
                let what = format!("lean {lean}, two curves {two_curves}, from {facing:?}");
                let after = before.copy().unwrap();
                let picked = edge_at(&after, [-10.0, -8.0, 8.0]);
                let chain =
                    solidcore_ops::tangent_chain(&after, None, &[picked], &[], 0.17).unwrap();
                assert_eq!(chain.members.len(), 3, "{what}: the chain");
                let second = ChamferSecond::Angle(angle);
                chamfer_sides_facing(&after, &chain.members, d, second, facing)
                    .unwrap_or_else(|e| panic!("{what}: {e:?}"));
                assert!(after.check(CheckLevel::All).unwrap().is_valid(), "{what}");
                let taken = |corner: [f64; 3], size: [f64; 3]| {
                    let within = |b: &Body| {
                        let slab = make_box(corner, size).unwrap();
                        let part = solidcore_ops::boolean::boolean(
                            b.copy().unwrap(),
                            slab,
                            BooleanOp::Intersect,
                        );
                        part.unwrap().unwrap().volume(1e-12).unwrap()
                    };
                    within(&before) - within(&after)
                };
                let by_mm = |wedge: f64| {
                    d * d * det::sin(angle) * det::sin(wedge) / (2.0 * det::sin(wedge + angle))
                };
                let square = std::f64::consts::FRAC_PI_2;
                let top = taken([-15.0, -9.0, 6.0], [10.0, 3.0, 3.0]);
                let want = 10.0 * by_mm(square);
                assert!((top - want).abs() < 1e-6, "{what}: top {top} vs {want}");
                let upright = taken([-6.0, -9.0, 1.0], [12.0, 3.0, 4.0]);
                let want = 4.0 * by_mm(square + lean);
                assert!(
                    (upright - want).abs() < 1e-6,
                    "{what}: upright {upright} vs {want}"
                );
            }
        }
    }
}

/// SolidCraft #29740, #37076: the mouth of a pocket cut at a slant `q` through a slab, a rectangle
/// with rounded corners, chamfered by a distance and an angle. Its four flat walls meet the slab
/// at 90 degrees less `q`, 90 and 90 plus `q`, so no one pair of offsets holds the size on them
/// all: it was refused at every size. The size asked holds on each wall now: by the mm the
/// chamfer takes `d^2 sin a sin w / (2 sin(w + a))` at the wedge `w`. So too for a boss of that
/// section, and for an angle at the slant or below it, where at the sharpest wall the normals at
/// the chamfer's two edges meet on the distance's face or behind it, and where the widest wedge
/// leaves the angle little room.
#[test]
fn a_distance_and_angle_chamfer_round_a_slanted_pocket_s_mouth_keeps_its_size_on_every_wall() {
    use solidcore_ops::{fuel, BooleanOp};
    all_fixes();
    let (half_x, half_y, r) = (7.0, 6.0, 2.5);
    let right = std::f64::consts::FRAC_PI_2;
    for (q, angle, d, boss) in [
        (10.0_f64, 45.0_f64, 0.4_f64, false),
        (30.0, 40.0, 0.4, false),
        (30.0, 40.0, 0.4, true),
        (30.0, 30.0, 0.4, false),
        (30.0, 30.0, 0.4, true),
        (30.0, 29.5, 0.4, false),
        (30.0, 25.0, 0.4, false),
        (30.0, 25.0, 0.4, true),
        (36.0, 10.0, 0.4, false),
        // small beside the slab: the flat walls' offsets are told from 0 by their sign alone
        (30.0, 30.0, 0.02, false),
        (30.0, 25.0, 0.02, true),
        // the widest wedge leaves the angle 2 to 8 degrees, so the far setback is up to 22 times
        // the distance there and changes fast along the corners
        (35.4, 52.6, 0.1, false),
        (42.0, 42.0, 0.8, false),
        (40.0, 45.0, 0.2, true),
    ] {
        let (q, angle) = (q.to_radians(), angle.to_radians());
        let (sin, cos) = (det::sin(q), det::cos(q));
        // the pocket's section square to its axis (0, sin q, cos q), 15 below the mouth's plane
        let at = |x: f64, y: f64| [x, y * cos - 15.0 * sin, -y * sin - 15.0 * cos];
        let line = |start, end| Curve::Line { start, end };
        let arc = |x: f64, y: f64, start: f64| Curve::Arc {
            center: at(x, y),
            axis: [0.0, sin, cos],
            reference: [1.0, 0.0, 0.0],
            radius: r,
            start,
            end: start + right,
        };
        let (ix, iy) = (half_x - r, half_y - r);
        let profile = [
            line(at(half_x, -iy), at(half_x, iy)),
            arc(ix, iy, 0.0),
            line(at(ix, half_y), at(-ix, half_y)),
            arc(-ix, iy, right),
            line(at(-half_x, iy), at(-half_x, -iy)),
            arc(-ix, -iy, 2.0 * right),
            line(at(-ix, -half_y), at(ix, -half_y)),
            arc(ix, -iy, 3.0 * right),
        ];
        let corner = DraftCorner::Curvature;
        let tool = extrude(&profile, [0.0, sin, cos], 60.0, 0.0, corner, true).unwrap();
        let slab = make_box([-30.0, -30.0, 0.0], [60.0, 60.0, 14.0]).unwrap();
        let op = if boss {
            BooleanOp::Intersect
        } else {
            BooleanOp::Subtract
        };
        let before = solidcore_ops::boolean::boolean(slab, tool, op)
            .unwrap()
            .unwrap();
        for facing in [[0.0, 0.0, 1.0], [0.0, 0.0, -1.0]] {
            let what = format!("slant {q}, angle {angle}, by {d}, boss {boss}, from {facing:?}");
            let after = before.copy().unwrap();
            let picked = edge_at(&after, [half_x, 0.0, 0.0]);
            let chain = solidcore_ops::tangent_chain(&after, None, &[picked], &[], 0.17).unwrap();
            assert_eq!(chain.members.len(), 8, "{what}: the chain");
            let second = ChamferSecond::Angle(angle);
            chamfer_sides_facing(&after, &chain.members, d, second, facing)
                .unwrap_or_else(|e| panic!("{what}: {e:?}"));
            assert!(after.check(CheckLevel::All).unwrap().is_valid(), "{what}");
            // a size only tried is sampled, not proved: the same volume to what it is sampled to,
            // for less work
            let made = || {
                let body = before.copy().unwrap();
                chamfer_sides_facing(&body, &chain.members, d, second, facing).unwrap();
                body.volume(1e-12).unwrap()
            };
            let (tried, sampling) = fuel::counting(|| session::trying_sizes(made));
            let apart = tried - after.volume(1e-12).unwrap();
            assert!(apart.abs() < 1e-5, "{what}: tried, {apart} off");
            if q > 0.7 {
                let (_, proving) = fuel::counting(made);
                assert!(sampling < proving, "{what}: {sampling} vs {proving}");
            }
            let taken = |corner: [f64; 3], size: [f64; 3]| {
                let within = |b: &Body| {
                    let slab = make_box(corner, size).unwrap();
                    let b = b.copy().unwrap();
                    let part = solidcore_ops::boolean::boolean(b, slab, BooleanOp::Intersect);
                    part.unwrap().unwrap().volume(1e-12).unwrap()
                };
                within(&before) - within(&after)
            };
            let wall = half_y / cos;
            // up the +y wall runs (0, sin q, cos q), which leans towards the slab beside it: its
            // wedge is the narrower, and a boss's the wider
            let q = if boss { -q } else { q };
            for (corner, size, length, wedge) in [
                ([-2.0, wall - 4.0, 0.0], [4.0, 10.0, 5.0], 4.0, right - q),
                ([-2.0, -wall - 6.0, 0.0], [4.0, 10.0, 5.0], 4.0, right + q),
                ([half_x - 3.0, -1.0, 0.0], [6.0, 2.0, 5.0], 2.0, right),
                ([-half_x - 3.0, -1.0, 0.0], [6.0, 2.0, 5.0], 2.0, right),
            ] {
                let by_mm =
                    d * d * det::sin(angle) * det::sin(wedge) / (2.0 * det::sin(wedge + angle));
                let got = taken(corner, size);
                let want = length * by_mm;
                assert!(
                    (got - want).abs() < 1e-6,
                    "{what}: {got} vs {want} on the wall at {corner:?}"
                );
            }
        }
    }
}

/// The 36 x 26 x 9 block with its bottom edge y = 26 chamfered `old`, then its upright edge
/// (36, 26) rounded `r`.
fn chamfered_then_rounded(old: f64, r: f64) -> Body {
    let b = make_box([0.0; 3], [36.0, 26.0, 9.0]).unwrap();
    let side = edge_at(&b, [18.0, 26.0, 0.0]);
    blend(&b, Blend::Chamfer, &[side], &[old], &[], Corners::Filled).unwrap();
    let upright = edge_at(&b, [36.0, 26.0, 5.0]);
    blend(&b, Blend::Round, &[upright], &[r], &[], Corners::Filled).unwrap();
    b
}

/// The bottom edge x = 36 of [`chamfered_then_rounded`] and the round's rim after it, chamfered
/// `d`; `side` is -1 on the block's mirror image in x = 0. The rim's edge is picked at the angle
/// whose cosine and sine are 0.96 and 0.28, short of the old chamfer.
fn rim_chamfered(b: &Body, r: f64, d: f64, side: f64) -> Result<(), Error> {
    let picks = [
        [side * 36.0, 10.0, 0.0],
        [side * (36.0 - 0.04 * r), 26.0 - 0.72 * r, 0.0],
    ]
    .map(|p| edge_at(b, p));
    blend(b, Blend::Chamfer, &picks, &[d], &[], Corners::Filled).map(|_| ())
}

/// The volume of [`chamfered_then_rounded`] with its rim chamfered `d`, the old chamfer `d + e`,
/// and how far off it the size's difference `e` may leave it.
///
/// `e = 0`: at the height `z < d` both strips stand `a = d - z` inside the block, and the round's
/// strip is a circle of radius `r - a` about the round's own axis, so the section is
/// `(36 - a)(26 - a) - q (r - a)^2`, `q = 1 - pi / 4`. Over `z` from 0 to `d` that is
/// `936 d - 31 d^2 + d^3 / 3 - q (r^3 - (r - d)^3) / 3`; above it, `(936 - q r^2)(9 - d)`.
///
/// `e` moves the old chamfer's plane by `e` in y, over `x` from 0 to the round's axis at `36 - r`
/// and heights 0 to `d`: `-(36 - r) d e`. What is left out: the strip's own width there, which
/// grows with the height (`36 e^2`), and the stretch past the axis up to where the cone and the
/// plane cross, at most `sqrt(2 |e| r)` wide and so at most `2 d |e| sqrt(2 |e| r)`.
fn rim_chamfered_volume(r: f64, d: f64, e: f64) -> (f64, f64) {
    let q = 1.0 - std::f64::consts::FRAC_PI_4;
    let inner = r - d;
    let below =
        936.0 * d - 31.0 * d * d + d * d * d / 3.0 - q * (r * r * r - inner * inner * inner) / 3.0;
    let above = (936.0 - q * r * r) * (9.0 - d);
    let past_axis = 2.0 * d * e.abs() * (2.0 * e.abs() * r).sqrt();
    (below + above - (36.0 - r) * d * e, past_axis + 36.0 * e * e)
}

/// A chamfer of 1 along a rim (the block's bottom edge and the round after it) that ends on an
/// older chamfer of `1 + e`. The strip on the round is the cone of radius `r - 1 + z` at the height
/// `z`; the older chamfer is the plane `r - 1 + z - e` from the round's axis. They cross at
/// `cos(t) = 1 - e / (r - 1 + z)`, `t` the angle from the cone's line nearest the plane:
/// `sqrt(2 e (r - 1 + z))` along the rim. For `e = 0` they touch along that line, and for `e < 0`
/// they come no nearer than `|e|` in the section. A difference that small is within what the body's
/// edges are held to (1e-5), and the size asked is built; before, `1 - 1e-6` was refused and 1 was
/// not.
#[test]
fn a_rim_chamfer_ends_on_an_older_chamfer_of_all_but_its_own_size() {
    all_fixes();
    let mirror = [
        [-1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let steps = [1e-9, 1e-7, 1e-6, 1e-5];
    let sizes = steps.iter().flat_map(|&e| [e, -e]).chain([0.0, 1e-4, 1e-3]);
    for e in sizes {
        for r in [4.0, 6.0] {
            for side in [1.0, -1.0] {
                let what = format!("older chamfer 1 + {e}, round {r}, side {side}");
                let b = chamfered_then_rounded(1.0 + e, r);
                if side < 0.0 {
                    b.transform(&mirror).unwrap();
                }
                let made = rim_chamfered(&b, r, 1.0, side);
                assert!(made.is_ok(), "{what}: {made:?}");
                assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{what}");
                let v = b.volume(1e-12).unwrap();
                let (want, off) = rim_chamfered_volume(r, 1.0, e);
                // 2e-5: what the edges' tolerance leaves beside the line, a sliver
                // `sqrt(2 r 5e-5)` wide and 5e-5 deep, and the measurement
                assert!((v - want).abs() <= off + 2e-5, "{what}: {v} vs {want}");
                assert_eq!(b.counts().unwrap()[0], 10, "{what}");
            }
        }
    }
}

/// The same block held at 1e-3, as a STEP file of that accuracy is read: the older chamfer
/// may then be off by as much, and the new one of 1 builds either way.
#[test]
fn a_rim_chamfer_ends_on_an_equal_chamfer_of_a_body_held_at_a_coarse_tolerance() {
    all_fixes();
    for old in [1.0 + 1e-3, 1.0, 1.0 - 1e-3] {
        let b = held_at(&chamfered_then_rounded(old, 4.0), 1e-3);
        let made = rim_chamfered(&b, 4.0, 1.0, 1.0);
        assert!(made.is_ok(), "older chamfer {old}: {made:?}");
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{old}");
        let v = b.volume(1e-10).unwrap();
        let (want, off) = rim_chamfered_volume(4.0, 1.0, old - 1.0);
        // the sliver of the test above at this tolerance: `sqrt(2 x 4 x 5e-3) = 0.2` wide, at
        // most 5e-3 deep, over the strip's length of `sqrt 2`
        assert!((v - want).abs() <= off + 1.5e-3, "{old}: {v} vs {want}");
        assert_eq!(b.counts().unwrap()[0], 10, "{old}");
    }
}

/// Past the tolerance the strip has no end on a smaller old chamfer: its lower rail, the circle of
/// radius `r - 1` about the round's axis, stays `1 - old` short of that chamfer's edge, which is
/// `r - old` from the axis. It is refused, and the block is as it was.
#[test]
fn a_rim_chamfer_that_runs_past_a_smaller_older_chamfer_is_refused() {
    all_fixes();
    for old in [1.0 - 1e-3, 0.9, 0.5] {
        let b = chamfered_then_rounded(old, 4.0);
        let (before, _) = b.to_record().unwrap();
        let made = rim_chamfered(&b, 4.0, 1.0, 1.0);
        assert!(made.is_err(), "older chamfer {old}: {made:?}");
        assert!(b.to_record().unwrap().0 == before, "{old}: changed");
    }
}

/// SolidCraft #38112's stepped block: 40 x 30 x 10, its back half (`y > 15`) 15 higher, 21000.
fn stepped_block() -> Body {
    built(|k| {
        let block = create_box(k, Point3::new(0.0, 0.0, 0.0), 40.0, 30.0, 10.0)?;
        let step = create_box(k, Point3::new(0.0, 15.0, 10.0), 40.0, 15.0, 15.0)?;
        boolean_union(k, block, step)
    })
}

/// What `groups` of chamfers, one distance each, leave of [`stepped_block`], checked: its volume
/// and its faces, edges and vertices.
fn stepped_block_chamfered(groups: &[(&[[f64; 3]], f64)]) -> (f64, [usize; 3]) {
    let b = stepped_block();
    for &(points, d) in groups {
        let picked: Vec<_> = points.iter().map(|&p| edge_at(&b, p)).collect();
        blend(&b, Blend::Chamfer, &picked, &[d], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{points:?} at {d}: {e:?}"));
    }
    assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{groups:?}");
    (b.volume(1e-12).unwrap(), b.counts().unwrap())
}

/// SolidCraft #38112: at (40, 15, 10) the step's foot (concave, along x) meets the step's upright
/// edge and the front's top edge (both convex, 15 long). One convex edge chamfered c first, the
/// other two edges d in a second call, which each end on the first flat's plane.
///
/// The first takes `15 c^2 / 2`. With the upright first its flat is `x - y = 25 - c`. The fill
/// (section `d^2 / 2`, its centroid at `y = 15 - d / 3`) runs from x = 0 to that plane, `40 - c -
/// d / 3` at its centroid; the front chamfer (centroid at `x = 40 - d / 3`) runs from y = 0 to
/// it, `15 + c - d / 3`. That leaves `21000 - 15 c^2 / 2 + d^2 (25 - 2 c) / 2`, with a notch on
/// the floor beside the fill's end. The three flats `z = y + d - 5`, `x + z = 50 - d` and
/// `x - y = 25 - c` meet `c / 2` above the floor and `d - c / 2` before the wall, and the notch is
/// the tetrahedron below that point: its face on the floor has the legs c and c, so it is
/// `(c^2 / 2) (c / 2) / 3 = c^3 / 12`. Closed, the corner is the mitre the three chamfers make in
/// one call (at c = d = 2, 21012 + 2 / 3), with 11 faces, 27 edges and 18 vertices. The block is
/// its own mirror image in the plane that swaps y - 15 and z - 10, up to its far sides, so with
/// the front edge first it is the same.
#[test]
fn a_stepped_block_s_foot_chamfer_runs_on_past_an_earlier_chamfer_to_the_mitre() {
    all_fixes();
    let (foot, upright, front) = ([20.0, 15.0, 10.0], [40.0, 15.0, 17.5], [40.0, 7.5, 10.0]);
    let c = 2.0_f64;
    for d in [2.0_f64, 1.5, 1.1] {
        let want = 21000.0 - 7.5 * c * c + d * d * (25.0 - 2.0 * c) / 2.0 + c * c * c / 12.0;
        for (first, second) in [
            (upright, [foot, front]),
            (upright, [front, foot]),
            (front, [foot, upright]),
        ] {
            let (v, counts) = stepped_block_chamfered(&[(&[first][..], c), (&second[..], d)]);
            assert!(
                (v - want).abs() <= 1e-9 * want,
                "{first:?} then {second:?} at {d}: {v} vs {want}"
            );
            assert_eq!(counts, [11, 27, 18], "{first:?} then {second:?} at {d}");
        }
    }
    let (v, counts) = stepped_block_chamfered(&[(&[upright, foot, front][..], c)]);
    let want = 21012.0 + 2.0 / 3.0;
    assert!(
        (v - want).abs() <= 1e-9 * want,
        "in one call: {v} vs {want}"
    );
    assert_eq!(counts, [11, 27, 18], "in one call");
}

/// [`a_stepped_block_s_foot_chamfer_runs_on_past_an_earlier_chamfer_to_the_mitre`] at both ends
/// of the foot: the first flats take `15 c^2`, the fill is `40 - 2 c - 2 d / 3` long at its
/// centroid, and each end has a front chamfer and a tetrahedron, so
/// `21000 - 15 c^2 + d^2 (40 - 2 c - 2 d / 3) / 2 - d^2 (15 + c - d / 3) + c^3 / 6`, two faces,
/// six edges and four vertices more.
#[test]
fn a_stepped_block_s_foot_chamfer_runs_on_past_an_earlier_chamfer_at_both_ends() {
    all_fixes();
    let (c, d) = (2.0_f64, 1.5_f64);
    let uprights = [[40.0, 15.0, 17.5], [0.0, 15.0, 17.5]];
    let rest = [[20.0, 15.0, 10.0], [40.0, 7.5, 10.0], [0.0, 7.5, 10.0]];
    let want = 21000.0 - 15.0 * c * c + d * d * (40.0 - 2.0 * c - 2.0 * d / 3.0) / 2.0
        - d * d * (15.0 + c - d / 3.0)
        + c * c * c / 6.0;
    let (v, counts) = stepped_block_chamfered(&[(&uprights[..], c), (&rest[..], d)]);
    assert!((v - want).abs() <= 1e-9 * want, "{v} vs {want}");
    assert_eq!(counts, [13, 33, 22]);
}

/// The same corner with the first flat too wide for the later chamfers, `c >= 2 d`: the three
/// flats meet on the wall's plane or behind it, not on the fill's flat, so there is no mitre and
/// both chamfers end on the first flat's plane: the volume of
/// [`a_stepped_block_s_foot_chamfer_runs_on_past_an_earlier_chamfer_to_the_mitre`] without its
/// tetrahedron.
#[test]
fn a_stepped_block_s_foot_chamfer_ends_on_a_wider_earlier_chamfer() {
    all_fixes();
    let c = 2.0_f64;
    for d in [1.0_f64, 0.5] {
        let want = 21000.0 - 7.5 * c * c + d * d * (25.0 - 2.0 * c) / 2.0;
        let (v, counts) = stepped_block_chamfered(&[
            (&[[40.0, 15.0, 17.5]][..], c),
            (&[[20.0, 15.0, 10.0], [40.0, 7.5, 10.0]][..], d),
        ]);
        assert!((v - want).abs() <= 1e-9 * want, "at {d}: {v} vs {want}");
        assert_eq!(counts, [11, 27, 18], "at {d}");
    }
}

/// Every face that lies on a chamfer made now is in `Blended::made`, the fill's too. On
/// [`stepped_block`] the foot's flat faces along (0, -1, 1), the front's along (1, 0, 1) and the
/// upright's along (1, -1, 0), and no other face does. The fill's tetrahedron has one face on each
/// new flat, sharing an edge with it, so each stays one face.
#[test]
fn a_stepped_block_s_chamfers_past_an_earlier_chamfer_are_all_reported_as_made() {
    all_fixes();
    let foot = ([20.0, 15.0, 10.0], [0.0, -1.0, 1.0]);
    let upright = ([40.0, 15.0, 17.5], [1.0, -1.0, 0.0]);
    let front = ([40.0, 7.5, 10.0], [1.0, 0.0, 1.0]);
    for (first, second) in [(upright, [foot, front]), (front, [foot, upright])] {
        for d in [2.0_f64, 1.5] {
            let b = stepped_block();
            let chamfered = |edges: &[usize], d: f64| {
                blend(&b, Blend::Chamfer, edges, &[d], &[], Corners::Filled).unwrap()
            };
            chamfered(&[edge_at(&b, first.0)], 2.0);
            let picked = second.map(|(p, _)| edge_at(&b, p));
            let made = chamfered(&picked, d).made;
            let order = b.own_order();
            for (p, along) in second {
                let on: Vec<usize> = (0..order.faces.len())
                    .filter(|&f| {
                        let n = b.face_plane_normal(&order, f).unwrap().unwrap().value;
                        let dot = n[0] * along[0] + n[1] * along[1] + n[2] * along[2];
                        // the cosine to `along`, whose square length is 2
                        dot > 0.0 && (dot * dot / 2.0 - 1.0).abs() < 1e-9
                    })
                    .collect();
                assert_eq!(on.len(), 1, "{p:?} at {d}: {on:?}");
                assert!(
                    on.iter().all(|f| made.contains(f)),
                    "{p:?}: {on:?} {made:?}"
                );
            }
        }
    }
}

/// A stop anywhere in the second call of
/// [`a_stepped_block_s_foot_chamfer_runs_on_past_an_earlier_chamfer_to_the_mitre`] leaves the block
/// as it came in, with the first chamfer only.
///
/// The fill is joined on last, by fourteen kernel calls, each polled at least as it starts and as
/// it ends, so the last ten polls of a call that closes the corner fall after the chamfers
/// themselves are made. How many polls that call makes is not the same each time: what one run
/// worked out saves the next ones some. So the last poll is taken from the run itself: one that
/// ends before its stop closes the corner and says how many polls it made, and the next is
/// stopped at the last of those.
#[test]
fn a_stop_while_a_stepped_block_s_corner_is_filled_leaves_the_block_unchanged() {
    use solidcore_ops::cancel::{self, CancelToken};
    all_fixes();
    let run = |token: &CancelToken| {
        let b = stepped_block();
        let upright = edge_at(&b, [40.0, 15.0, 17.5]);
        blend(&b, Blend::Chamfer, &[upright], &[2.0], &[], Corners::Filled).unwrap();
        let picked = [[20.0, 15.0, 10.0], [40.0, 7.5, 10.0]].map(|p| edge_at(&b, p));
        let before = (b.volume(1e-12).unwrap().to_bits(), b.counts().unwrap());
        let made = cancel::within(token, || {
            blend(&b, Blend::Chamfer, &picked, &[2.0], &[], Corners::Filled)
        });
        let after = (b.volume(1e-12).unwrap().to_bits(), b.counts().unwrap());
        (made.map(|_| ()), before, after)
    };
    let want = 21012.0 + 2.0 / 3.0;
    // stopped at poll `at`, the block unchanged: `None`; ended before it, the corner closed: the
    // polls made
    let ended_before = |at: u64| {
        let token = CancelToken::after_polls(at);
        let (made, before, after) = run(&token);
        match made {
            Err(Error::Cancelled) => {
                assert_eq!(after, before, "stopped at poll {at}: changed");
                None
            }
            Ok(()) => {
                let polls = token.polls().unwrap();
                assert!(polls < at, "the stop at poll {at} of {polls} was lost");
                let v = f64::from_bits(after.0);
                assert!((v - want).abs() <= 1e-9 * want, "{v} vs {want}");
                assert_eq!(after.1, [11, 27, 18], "{polls} polls");
                Some(polls)
            }
            Err(e) => panic!("stopped at poll {at}: {e:?}"),
        }
    };
    let mut at = u64::MAX;
    let mut stops = 0;
    while stops < 10 {
        // each turn's `at` is below the one before
        (at, stops) = match ended_before(at) {
            Some(polls) => (polls, 0),
            None => (at - 1, stops + 1),
        };
    }
    // and over the whole call, the chamfers included
    for i in 0..30 {
        ended_before(1 + at * i / 30);
    }
}

/// A plate 2 thick on the outline `at`.
fn plate(at: &[[f64; 2]]) -> Body {
    let corner = |i: usize| [at[i % at.len()][0], at[i % at.len()][1], 0.0];
    let outline: Vec<Curve> = (0..at.len())
        .map(|i| Curve::Line {
            start: corner(i),
            end: corner(i + 1),
        })
        .collect();
    let draft = DraftCorner::default();
    extrude(&outline, [0.0, 0.0, 1.0], 2.0, 0.0, draft, true).unwrap()
}

/// `plate(at)` with its top edges `tops` and uprights `ups` (each by its outline corner, a top
/// edge by its first) chamfered `d`, checked: the volume taken off and the counts.
fn plate_chamfered(at: &[[f64; 2]], tops: &[usize], ups: &[usize], d: f64) -> (f64, [usize; 3]) {
    let b = plate(at);
    let before = b.volume(1e-12).unwrap();
    let mut picked: Vec<usize> = Vec::new();
    for &i in tops {
        let (p, q) = (at[i], at[(i + 1) % at.len()]);
        let middle = [0.5 * (p[0] + q[0]), 0.5 * (p[1] + q[1]), 2.0];
        picked.push(edge_at(&b, middle));
    }
    for &i in ups {
        picked.push(edge_at(&b, [at[i][0], at[i][1], 1.0]));
    }
    let made = blend(&b, Blend::Chamfer, &picked, &[d], &[], Corners::Filled)
        .unwrap_or_else(|e| panic!("{tops:?} {ups:?} at {d}: {e:?}"));
    assert_eq!(made.made.len(), picked.len(), "{tops:?} {ups:?} at {d}");
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{tops:?} {ups:?} at {d}: {report}");
    (before - b.volume(1e-12).unwrap(), b.counts().unwrap())
}

/// A plate's top edges and uprights chamfered together by exactly the plate's thickness: the top
/// edges' chamfers end on the bottom's edges and take the side faces whole at the corner, where
/// the upright's chamfer has no rail left on them. The plate 20 x 20 x 2 at 2, each chamfer taking
/// `d^2 / 2` a unit of its edge, each two that meet `d^3 / 3` of it twice and each three `d^3 / 4`
/// three times over: one top edge and an upright take `40 + 4 - 8/3`, a corner's three edges
/// `84 - 8 + 2 = 78`, and all eight `176 - 32 + 8 = 152`. On other corners the volume runs on from
/// just under the thickness.
#[test]
fn a_plate_s_corner_chamfered_by_its_thickness_is_mitred() {
    all_fixes();
    let square = [[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]];
    for (tops, ups, want, counts) in [
        (&[0][..], &[0][..], 44.0 - 8.0 / 3.0, [7, 14, 9]),
        (&[0, 3], &[0], 78.0, [7, 15, 10]),
        (&[0, 1, 2, 3], &[0, 1, 2, 3], 152.0, [10, 24, 16]),
    ] {
        let (taken, got) = plate_chamfered(&square, tops, ups, 2.0);
        assert!((taken - want).abs() < 1e-9 * want, "{taken} vs {want}");
        assert_eq!(got, counts, "{tops:?} {ups:?}");
    }
    let skew = [[0.0, 0.0], [20.0, 0.0], [27.0, 18.0], [7.0, 18.0]];
    let ell = [
        [0.0, 0.0],
        [30.0, 0.0],
        [30.0, 12.0],
        [12.0, 12.0],
        [12.0, 30.0],
        [0.0, 30.0],
    ];
    for at in [&skew[..], &ell[..]] {
        let (at_it, _) = plate_chamfered(at, &[0, at.len() - 1], &[0], 2.0);
        let (under, _) = plate_chamfered(at, &[0, at.len() - 1], &[0], 1.9999);
        // the chamfers' faces are less than 200 in all
        assert!(
            at_it > under && at_it - under < 200.0 * 1e-4,
            "{at_it} after {under}"
        );
    }
}

/// The corner of [`a_plate_s_corner_chamfered_by_its_thickness_is_mitred`] asked for with the
/// Facet, or by more than the thickness, is not cut as the mitre: it is refused, the plate as it
/// was.
#[test]
fn a_plate_s_corner_past_its_thickness_or_with_a_facet_is_not_cut_as_a_mitre() {
    all_fixes();
    let square = [[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]];
    for (d, chamfer_corner) in [(2.0, ChamferCorner::Facet), (2.001, ChamferCorner::Mitre)] {
        let b = plate(&square);
        let picked = [[10.0, 0.0, 2.0], [0.0, 10.0, 2.0], [0.0, 0.0, 1.0]].map(|p| edge_at(&b, p));
        let (before, _) = b.to_record().unwrap();
        let options = BlendOptions {
            chamfer_corner,
            ..BlendOptions::default()
        };
        let kind = Blend::Chamfer;
        let made = blend_with(&b, kind, &picked, &[d], &[], Corners::Filled, options);
        assert!(made.is_err(), "{chamfer_corner:?} at {d}: {made:?}");
        assert!(
            b.to_record().unwrap().0 == before,
            "{chamfer_corner:?} at {d}: changed"
        );
    }
}

/// #41791: chamfering the upright edge of an inside corner whose two foot edges are already
/// chamfered must extend both foot chamfers under the upright chamfer until they meet, rather
/// than leaving a notch over one foot chamfer.
///
/// For an inside corner of angle `theta`, equal foot chamfers of size `c`, upright chamfer of
/// size `d`, and height `h`: in oblique coordinates `(u, v)` along the two walls (`u, v >= 0`,
/// `u + v <= d`, Jacobian `sin theta`), the distances to the walls are `v sin theta` and
/// `u sin theta`, so the lower of the two 45-degree foot planes is `z = c + min(u, v) sin theta`.
/// Integrating `h - z` over the triangle gives:
/// `added = (h - c) * (d^2 / 2) * sin(theta) - (d^3 / 12) * sin(theta)^2`.
#[test]
fn upright_chamfer_in_inside_corner_between_two_foot_chamfers_meets_both() {
    all_fixes();

    // 1. The three reported square-corner cases (90 deg).
    let l_block = |height: f64| -> Body {
        prism(
            &[
                [0.0, 0.0],
                [160.0, 0.0],
                [160.0, -100.0],
                [-100.0, -100.0],
                [-100.0, 160.0],
                [0.0, 160.0],
            ],
            height,
        )
    };
    for (c, d, h) in [(3.0, 80.0, 160.0), (5.0, 60.0, 120.0), (4.0, 40.0, 90.0)] {
        let b = l_block(h);
        let feet = [edge_at(&b, [80.0, 0.0, 0.0]), edge_at(&b, [0.0, 80.0, 0.0])];
        blend(&b, Blend::Chamfer, &feet, &[c], &[], Corners::Filled).unwrap();
        let before = common::volume(&b);
        let upright = edge_at(&b, [0.0, 0.0, h / 2.0]);
        blend(&b, Blend::Chamfer, &[upright], &[d], &[], Corners::Filled).unwrap();
        assert!(
            b.check(CheckLevel::All).unwrap().is_valid(),
            "c={c} d={d} h={h} invalid"
        );
        let added = common::volume(&b) - before;
        let want = (h - c) * (d * d / 2.0) - (d * d * d / 12.0);
        assert!(
            (added - want).abs() < 1e-3,
            "c={c} d={d} h={h}: added {added:.4}, want {want:.4}"
        );
    }

    // 2. Non-square inside corners from 60 to 150 degrees.
    for deg in [60.0_f64, 120.0, 150.0] {
        let theta = deg.to_radians();
        let (st, ct) = det::sin_cos(theta);
        let (c, d, h) = (3.0, 30.0, 80.0);
        let arm = 120.0;
        let back = 80.0;
        // Inside corner at origin: wall 1 along +x, wall 2 along (cos theta, sin theta).
        // Outer boundary goes around the back of the two walls so the polygon stays simple.
        let p1 = [arm, 0.0];
        let p2 = [arm, -back];
        let p3 = [-back, -back];
        let p4 = [arm * ct - back * st, arm * st + back * ct];
        let p5 = [arm * ct, arm * st];
        let b = prism(&[[0.0, 0.0], p1, p2, p3, p4, p5], h);
        let feet = [
            edge_at(&b, [0.5 * arm, 0.0, 0.0]),
            edge_at(&b, [0.5 * arm * ct, 0.5 * arm * st, 0.0]),
        ];
        blend(&b, Blend::Chamfer, &feet, &[c], &[], Corners::Filled).unwrap();
        let before = common::volume(&b);
        let upright = edge_at(&b, [0.0, 0.0, h / 2.0]);
        blend(&b, Blend::Chamfer, &[upright], &[d], &[], Corners::Filled).unwrap();
        assert!(
            b.check(CheckLevel::All).unwrap().is_valid(),
            "theta={deg} deg invalid"
        );
        let added = common::volume(&b) - before;
        let want = (h - c) * (d * d / 2.0) * st - (d * d * d / 12.0) * st * st;
        assert!(
            (added - want).abs() < 1e-2,
            "theta={deg} deg: added {added:.4}, want {want:.4}"
        );
    }

    // 3. Unequal two-distance upright chamfer (d1 = 50, d2 = 30) on the 90-degree corner.
    // Over x/d1 + y/d2 <= 1, integral of min(x, y) is d1^2 * d2^2 / (6 * (d1 + d2)).
    {
        use solidcore_ops::blend::{chamfer_sides_facing, ChamferSecond};
        let (c, d1, d2, h) = (3.0, 50.0, 30.0, 160.0);
        let b = l_block(h);
        let feet = [edge_at(&b, [80.0, 0.0, 0.0]), edge_at(&b, [0.0, 80.0, 0.0])];
        blend(&b, Blend::Chamfer, &feet, &[c], &[], Corners::Filled).unwrap();
        let before = common::volume(&b);
        let upright = edge_at(&b, [0.0, 0.0, h / 2.0]);
        chamfer_sides_facing(
            &b,
            &[upright],
            d1,
            ChamferSecond::Distance(d2),
            [1.0, 0.0, 0.0],
        )
        .unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid());
        let added = common::volume(&b) - before;
        let want = (h - c) * (d1 * d2 / 2.0) - (d1 * d1 * d2 * d2) / (6.0 * (d1 + d2));
        assert!(
            (added - want).abs() < 1e-3,
            "two-distance ({d1}, {d2}): added {added:.4}, want {want:.4}"
        );
    }
}

/// The two extrusions in #19967 case 3. Their outlines change slope at slightly different
/// y coordinates, leaving a short side edge at the foot of each of the four sloped ridges.
pub(super) fn sloped_edges_with_narrow_ends() -> (Body, [[f64; 3]; 4]) {
    let end_y = 0.4681645887845223;
    let end_z = 1.675561720794196;
    let side_x = 4.121267812518166;
    let side_y = 0.48507125007266594;
    let profile = |points: &[[f64; 3]], direction| {
        let lines: Vec<_> = points
            .iter()
            .zip(points.iter().cycle().skip(1))
            .map(|(&start, &end)| Curve::Line { start, end })
            .collect();
        extrude(&lines, direction, 5.0, 0.0, DraftCorner::default(), true).unwrap()
    };
    let silhouette = profile(
        &[
            [0.0, 0.0, 0.0],
            [0.0, 10.0, 0.0],
            [0.0, 10.0, 1.0],
            [0.0, 10.0 - end_y, end_z],
            [0.0, 6.0, 3.0],
            [0.0, 4.0, 3.0],
            [0.0, end_y, end_z],
            [0.0, 0.0, 1.0],
        ],
        [1.0, 0.0, 0.0],
    );
    let outline = profile(
        &[
            [1.5, 0.0, -1.0],
            [3.5, 0.0, -1.0],
            [side_x, side_y, -1.0],
            [5.0, 4.0, -1.0],
            [5.0, 6.0, -1.0],
            [side_x, 10.0 - side_y, -1.0],
            [3.5, 10.0, -1.0],
            [1.5, 10.0, -1.0],
            [5.0 - side_x, 10.0 - side_y, -1.0],
            [0.0, 6.0, -1.0],
            [0.0, 4.0, -1.0],
            [5.0 - side_x, side_y, -1.0],
        ],
        [0.0, 0.0, 1.0],
    );
    let body =
        solidcore_ops::boolean::boolean(silhouette, outline, solidcore_ops::BooleanOp::Intersect)
            .unwrap()
            .unwrap();
    let x = (side_x + 5.0) / 2.0;
    let y = (side_y + 4.0) / 2.0;
    let z = end_z + (3.0 - end_z) * (y - end_y) / (4.0 - end_y);
    let picks = [
        [x, y, z],
        [x, 10.0 - y, z],
        [5.0 - x, y, z],
        [5.0 - x, 10.0 - y, z],
    ];
    (body, picks)
}

/// Each chamfer plane contains the two setback points in a perpendicular section and
/// extends along the original ridge. At the right front ridge, `dx/dy = 1/4` and
/// `dz/dy = 3/8`. Reflections supply the directions for the other three ridges.
fn check_sloped_chamfer_planes(
    record: &solidcore_record::brep::Brep,
    picks: &[[f64; 3]],
    distance: f64,
) {
    use solidcore::math::Vec3;
    use solidcore_record::brep::Surface;

    let along = Vec3::new(0.25, 1.0, 0.375);
    let into_wall = along.cross(Vec3::new(1.0, -0.25, 0.0)).unitize().unwrap();
    let into_top = Vec3::new(0.0, -0.375, 1.0).cross(along).unitize().unwrap();
    for &[x, y, z] in picks {
        let reflect = |v: Vec3| {
            Vec3::new(
                if x < 2.5 { -v.x } else { v.x },
                if y > 5.0 { -v.y } else { v.y },
                v.z,
            )
        };
        let pick = Point3::new(x, y, z);
        let wall = pick + reflect(into_wall) * distance;
        let top = pick + reflect(into_top) * distance;
        let face_count = record
            .faces
            .iter()
            .filter(|f| {
                let Surface::Plane {
                    origin,
                    u_axis,
                    v_axis,
                } = f.surface
                else {
                    return false;
                };
                let origin = Point3::from_array(origin);
                let normal = Vec3::from_array(u_axis)
                    .cross(Vec3::from_array(v_axis))
                    .unitize()
                    .unwrap();
                [wall, top, wall + reflect(along)]
                    .iter()
                    .all(|p| (*p - origin).dot(normal).abs() < 1e-8)
            })
            .count();
        assert_eq!(
            face_count, 1,
            "chamfer plane at {pick:?}, distance {distance}"
        );
    }
}

/// At fixed `y`, the original section has width `2 x_right(y) - 5` and height `h(y)`.
/// For the right front ridge, the cut plane `n·p = c` lies at the asked setback on both supports.
/// It removes a triangle of area `max(0, n·(x_right, y, h) - c)^2 / (2 n_x n_z)`.
/// Integrate this quadratic between profile breaks and crossings of the cut plane. Reflections
/// give the other three equal cuts. Each adds one plane, four edges and three vertices.
#[test]
fn separate_chamfers_run_past_narrow_end_faces_together() {
    all_fixes();
    for (distance, one, four) in [
        (0.25, 102.554_735_720, 102.175_210_683),
        (0.5, 102.150_394_673, 100.557_846_496),
    ] {
        for (count, volume, counts) in [(1, one, [19, 48, 31]), (4, four, [22, 60, 40])] {
            let (body, picks) = sloped_edges_with_narrow_ends();
            let picked = picks.map(|p| edge_at(&body, p));
            let made = blend(
                &body,
                Blend::Chamfer,
                &picked[..count],
                &[distance],
                &[],
                Corners::Filled,
            )
            .unwrap_or_else(|e| panic!("{count} edges at {distance}: {e:?}"));
            assert_eq!(made.made.len(), count);
            let report = body.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{report}");
            assert_eq!(body.counts().unwrap(), counts);
            let (record, _) = body.to_record().unwrap();
            assert_eq!(record.shells.len(), 1);
            assert!(record
                .faces
                .iter()
                .all(|f| matches!(f.surface, solidcore_record::brep::Surface::Plane { .. })));
            check_sloped_chamfer_planes(&record, &picks[..count], distance);
            let measured = body.volume(1e-12).unwrap();
            assert!((measured - volume).abs() < 1e-8, "{measured} vs {volume}");
        }
    }
}

/// A 45-degree rotation makes the front and back cuts' axis-aligned boxes overlap. Their
/// actual pieces remain separate, and the same four chamfer planes remove the same volume.
#[test]
fn separate_chamfers_past_narrow_end_faces_build_after_rotation() {
    all_fixes();
    let (body, picks) = sloped_edges_with_narrow_ends();
    let turn =
        solidcore_ops::affine::rotation([0.0; 3], [0.0, 0.0, 1.0], std::f64::consts::FRAC_PI_4)
            .unwrap();
    body.transform(&turn).unwrap();
    let picked = picks.map(|p| edge_at(&body, solidcore_ops::affine::apply_point(&turn, p)));
    let made = blend(&body, Blend::Chamfer, &picked, &[0.5], &[], Corners::Filled).unwrap();
    assert_eq!(made.made.len(), 4);
    assert_eq!(body.counts().unwrap(), [22, 60, 40]);
    assert_eq!(body.to_record().unwrap().0.shells.len(), 1);
    let report = body.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");
    let measured = body.volume(1e-12).unwrap();
    assert!((measured - 100.557_846_496).abs() < 1e-8, "{measured}");
}

/// The front and rear cuts touch beyond a setback of about 0.596 mm, when their planes
/// reach the same point on the top at y = 5. The separate-cut construction must refuse.
#[test]
fn chamfers_that_meet_past_narrow_end_faces_leave_the_body_unchanged() {
    all_fixes();
    let (body, picks) = sloped_edges_with_narrow_ends();
    let picked = picks.map(|p| edge_at(&body, p));
    let (before, _) = body.to_record().unwrap();
    let made = blend(&body, Blend::Chamfer, &picked, &[0.6], &[], Corners::Filled);
    assert!(made.is_err(), "{made:?}");
    assert_eq!(body.to_record().unwrap().0, before);
}

/// The cylinder `b` of radius 60 and height 30 about z, the rim of its top rounded `ends` at (60, 0)
/// and `middle` across from there, less `tool`.
fn notched_variable_round(b: Body, [ends, middle]: [f64; 2], tool: Body) -> Body {
    use solidcore_ops::BooleanOp;
    let (big, high) = (60.0, 30.0);
    let rim = edge_at(&b, [0.0, big, high]);
    let (knots, radii) = ([0.0, 0.0, 0.5, 1.0, 1.0], [ends, middle, ends]);
    blend::fillet_variable_from(&b, rim, [big, 0.0, high], 1, &knots, &radii).unwrap();
    solidcore_ops::boolean::boolean(b, tool, BooleanOp::Subtract)
        .unwrap()
        .unwrap()
}

/// SolidCraft #38782: a chamfer of 0.5 on the edge of a notch that runs on over a variable round
/// and down the cylinder, as in the part of `variable-round-notched-0.73.0.sc`. No held chamfer is
/// built on that round, whose net is further from it than the chamfer's tolerance, so refusing one
/// offset for the chain refused every size.
///
/// With a flat wall at `x` the offset is that of the top's edge, a right angle: 0.5 off the wall and
/// off the cylinder. Its section at the upright edge has its centre `C` at `x - 0.5`, `R - 0.5` from
/// the axis, one foot level with `C` on the wall and the other on the cylinder in line with `C`,
/// and takes the triangle of the edge and the feet and the sliver of the cylinder over its chord:
/// 1.26 times the size asked at `x` = -6.6, and 0.81 at 6.6, which is told of as narrow, the setback
/// `0.5 cot(w / 2)` where the faces meet at `w = 90 degrees + asin(x / R)`.
///
/// In a round notch of radius 15 whose axis lies on the rim the upright is the sharper edge, at
/// `w = acos(15 / 2R)`, and has its size; the top's keeps `0.5 tan(w / 2)`, which is told of.
#[test]
fn a_chamfer_over_a_round_no_held_one_is_built_on_keeps_one_offset() {
    all_fixes();
    let (big, high, d) = (60.0_f64, 30.0, 0.5);
    let chamfered = |b: &Body, at: [f64; 3], what: &str| {
        let chain = solidcore_ops::tangent_chain(b, None, &[edge_at(b, at)], &[], 0.17).unwrap();
        let _ = blend::take_narrow_rim_chamfer();
        let sizes = vec![d; chain.members.len()];
        let filled = Corners::Filled;
        blend(b, Blend::Chamfer, &chain.members, &sizes, &[], filled)
            .unwrap_or_else(|e| panic!("{what}: {e:?}"));
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{what}");
        blend::take_narrow_rim_chamfer()
    };
    for x in [-6.6_f64, 6.6] {
        let what = format!("wall at {x}");
        let tool = make_box([x, 49.8, 9.0], [13.2, 60.0, 60.0]).unwrap();
        let drum = solidcore_ops::make_cylinder([0.0; 3], big, high).unwrap();
        let b = notched_variable_round(drum, [1.405, 1.605], tool);
        let out = (big * big - x * x).sqrt();
        let within = |b: &Body| {
            let slab = make_box([x - 6.0, 55.0, 12.0], [6.5, 20.0, 2.0]).unwrap();
            let intersect = solidcore_ops::BooleanOp::Intersect;
            let part = solidcore_ops::boolean::boolean(b.copy().unwrap(), slab, intersect);
            part.unwrap().unwrap().volume(1e-12).unwrap()
        };
        let before = within(&b);
        let narrow = chamfered(&b, [x, 54.0, high], &what);
        let level = ((big - d).powi(2) - (x - d).powi(2)).sqrt();
        let foot = [(x - d) * big / (big - d), level * big / (big - d)];
        let chord = det::hypot(foot[0] - x, foot[1] - out);
        let arc = 2.0 * det::asin(chord / (2.0 * big));
        let triangle = (out - level) * (x - foot[0]) / 2.0;
        let want = 2.0 * (triangle + big * big * (arc - det::sin(arc)) / 2.0);
        let taken = before - within(&b);
        assert!((taken - want).abs() < 1e-5, "{what}: {taken}, not {want}");
        let wedge = std::f64::consts::FRAC_PI_2 + det::asin(x / big);
        let left = d * det::cos(wedge / 2.0) / det::sin(wedge / 2.0);
        match narrow {
            None => assert!(x < 0.0, "{what}: narrow and not told of"),
            Some([width, asked]) => assert!(
                x > 0.0 && asked == d && (width - left).abs() < 1e-6,
                "{what}: {width} of {asked}, not {left}"
            ),
        }
    }
    let tool = solidcore_ops::make_cylinder([0.0, big, 9.0], 15.0, 60.0).unwrap();
    let drum = solidcore_ops::make_cylinder([0.0; 3], big, high).unwrap();
    let b = notched_variable_round(drum, [1.405, 1.605], tool);
    let half = det::acos(15.0 / (2.0 * big)) / 2.0;
    let left = d * det::sin(half) / det::cos(half);
    let [width, asked] = chamfered(&b, [0.0, big - 15.0, high], "round notch").unwrap();
    assert!(
        asked == d && (width - left).abs() < 1e-6,
        "round notch: {width} of {asked}, not {left}"
    );
}

/// SolidCraft #38782: a round notch of radius 15 whose axis lies on the rim of a variable round. Its
/// two upright edges end at different heights, so beside the higher one's top lies the lower one's,
/// where the notch's wall meets the cylinder again. The largest chamfer that fits was read there as
/// 0, and every size refused, where one offset had left 0.88 of it along the top.
///
/// Held, the band along the top's edge is a triangle of 0.5 by 0.5 turned about the notch's axis: at
/// the radius `15 + s` it is `0.5 - s` high, and within 2 of the middle `2 (15 + s) asin(2 / (15 + s))`
/// long. The upright edges are mirror images, and take the same.
#[test]
fn a_round_notch_in_a_variable_round_with_ends_at_two_heights_is_chamfered() {
    all_fixes();
    let (big, high, wall) = (60.0_f64, 30.0, 15.0);
    let tool = solidcore_ops::make_cylinder([0.0, big, 9.0], wall, 60.0).unwrap();
    // extruded from a circle that starts away from the round's, as a sketch's is: a round is stored
    // near enough to its shape there for a held chamfer to be built on it
    let circle = Curve::Arc {
        center: [0.0; 3],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius: big,
        start: 0.6131,
        end: 0.6131 + 2.0 * std::f64::consts::PI,
    };
    let up = [0.0, 0.0, 1.0];
    let drum = extrude(&[circle], up, high, 0.0, DraftCorner::Curvature, true).unwrap();
    let whole = notched_variable_round(drum, [3.0, 3.1], tool);
    let within = |b: &Body, at: [f64; 3], size: [f64; 3]| {
        let slab = make_box(at, size).unwrap();
        let intersect = solidcore_ops::BooleanOp::Intersect;
        let part = solidcore_ops::boolean::boolean(b.copy().unwrap(), slab, intersect);
        part.unwrap().unwrap().volume(1e-12).unwrap()
    };
    for d in [0.2, 0.5] {
        let b = whole.copy().unwrap();
        let top = edge_at(&b, [0.0, big - wall, high]);
        let chain = solidcore_ops::tangent_chain(&b, None, &[top], &[], 0.17).unwrap();
        let sizes = vec![d; chain.members.len()];
        blend(
            &b,
            Blend::Chamfer,
            &chain.members,
            &sizes,
            &[],
            Corners::Filled,
        )
        .unwrap_or_else(|e| panic!("{d}: {e:?}"));
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{d}");
        let taken = |at, size| within(&whole, at, size) - within(&b, at, size);
        let across = |s: f64| (d - s) * 2.0 * (wall + s) * det::asin(2.0 / (wall + s));
        // Simpson's rule: what is integrated is a parabola to 1e-6 of itself
        let want = d / 6.0 * (across(0.0) + 4.0 * across(d / 2.0) + across(d));
        let along_top = taken([-2.0, 42.0, 29.0], [4.0, 4.0, 2.0]);
        assert!(
            (along_top - want).abs() < 1e-5,
            "{d}: {along_top}, not {want}"
        );
        let left = taken([-20.0, 53.0, 12.0], [10.0, 10.0, 2.0]);
        let right = taken([10.0, 53.0, 12.0], [10.0, 10.0, 2.0]);
        let flat = d * d * det::sin(det::acos(wall / (2.0 * big)));
        assert!((left - right).abs() < 1e-6, "{d}: {left} and {right}");
        assert!(
            (left / flat - 1.0).abs() < 0.05,
            "{d}: {left} against {flat}"
        );
    }
}

/// SolidCraft #41706's wedge: the block 30 x 10 x 10 less what lies above the plane at 45 degrees
/// through its top at x = 20, with a
/// chamfer 0.6 wide along the slope's front edge. The chamfer's flat ends at (20, 0.6, 10) on the
/// top and at (20 + 0.6 sqrt 2, 0, 10) on the front.
fn chamfered_wedge() -> Body {
    let at = [[10.0, 0.0], [30.0, 0.0], [30.0, 10.0], [20.0, 10.0]];
    let corner = |i: usize| [at[i % 4][0], 0.0, at[i % 4][1]];
    let outline: Vec<Curve> = (0..4)
        .map(|i| Curve::Line {
            start: corner(i),
            end: corner(i + 1),
        })
        .collect();
    let draft = DraftCorner::default();
    let b = extrude(&outline, [0.0, 1.0, 0.0], 10.0, 0.0, draft, true).unwrap();
    let slope = edge_at(&b, [15.0, 0.0, 5.0]);
    blend(&b, Blend::Chamfer, &[slope], &[0.6], &[], Corners::Filled).unwrap();
    b
}

/// What a blend of size `d >= 0.6` along the top's front edge takes off [`chamfered_wedge`], where
/// it is `h(y)` deep at `y` from the front: `x` runs from the wedge's side at `y` and the depth
/// `w` below the top to 30. That side is the slope `x = 20 - w`, and in front of y = 0.6 the
/// chamfer's flat, `sqrt 2 (0.6 - y)` further on. So it takes `10 A + M - sqrt 2 N`, with `A` the
/// blend's section, `M` the moment of the section about the top, and `N` the integral of
/// `(0.6 - y) h(y)` from 0 to 0.6.
fn taken_off_the_wedge(kind: Blend, d: f64) -> f64 {
    use std::f64::consts::{FRAC_PI_4, SQRT_2};
    // from the section's far end, `u = d - y`, the chamfer's flat ends at `p`
    let p = d - 0.6;
    let (section, moment, beside) = if kind == Blend::Chamfer {
        // h = u
        let beside = (d * d * d - p * p * p) / 3.0 - p * (d * d - p * p) / 2.0;
        (d * d / 2.0, d * d * d / 6.0, beside)
    } else {
        // h = d - sqrt(d^2 - u^2)
        let q = det::sqrt(d * d - p * p);
        let under_arc = (d * d * det::acos(p / d) - p * q) / 2.0;
        (
            d * d * (1.0 - FRAC_PI_4),
            d * d * d * (5.0 / 6.0 - FRAC_PI_4),
            d * 0.6 * 0.6 / 2.0 - (q * q * q / 3.0 - p * under_arc),
        )
    };
    10.0 * section + moment - SQRT_2 * beside
}

/// Blends the top's front edge of `b`, [`chamfered_wedge`] or a copy of it, by each of `past` more
/// than 0.6 and checks what it takes off.
fn blended_past_the_flat(b: impl Fn() -> Body, kind: Blend, past: &[f64]) {
    for &past in past {
        let b = b();
        let (before, d) = (b.volume(1e-12).unwrap(), 0.6 + past);
        let edge = edge_at(&b, [25.0, 0.0, 10.0]);
        blend(&b, kind, &[edge], &[d], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{kind:?} {past:e} past the flat: {e:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{kind:?} {past:e}: {report}");
        let taken = before - b.volume(1e-12).unwrap();
        let want = taken_off_the_wedge(kind, d);
        assert!(
            (taken - want).abs() < 1e-6,
            "{kind:?} {past:e} past the flat takes {taken}, not {want}"
        );
        // the flat's end on the top and the blend's are two vertices, `past` apart
        assert_eq!(b.counts().unwrap(), [8, 18, 12], "{kind:?} {past:e}");
    }
}

/// SolidCraft #41706: a round or chamfer 0.00002 to 0.008 mm wider than the chamfer's flat it runs
/// past is built as smaller and larger ones are, the piece of the top's outline past the flat's
/// corner an edge of its own.
#[test]
fn a_blend_a_few_micrometres_past_a_chamfer_s_corner_builds() {
    all_fixes();
    let past = [2e-5, 3e-5, 4e-5, 5e-5, 6e-5, 7e-5, 1e-4, 3e-4, 8e-3];
    blended_past_the_flat(chamfered_wedge, Blend::Round, &past);
    blended_past_the_flat(chamfered_wedge, Blend::Chamfer, &past);
}

/// The same on a body known to 0.0005 only, as a STEP file can state it: the band of sizes that
/// was refused is as much wider.
#[test]
fn a_blend_a_little_past_a_chamfer_s_corner_builds_on_a_body_known_coarsely() {
    all_fixes();
    let coarse = || {
        let (_, mut b) = kernel_copy(&chamfered_wedge());
        b.set_tolerance(5e-4);
        built(|_| Ok(b))
    };
    let past = [1e-4, 3e-4, 6e-4, 1e-3, 2e-3, 3e-3, 5e-3, 1e-2];
    blended_past_the_flat(coarse, Blend::Round, &past);
}

/// An L-shaped block 21 long: a floor 27 wide in front of a wall 5 thick and 11 high (y), with
/// the blocks `tabs` (each by two corners) joined to it, its inside edge along z through the
/// origin chamfered by `distance`: the volume added.
fn block_with_tabs_chamfered(tabs: &[([f64; 3], [f64; 3])], distance: f64) -> Result<f64, Error> {
    let part = |low: [f64; 3], high: [f64; 3]| {
        make_box(low, [0, 1, 2].map(|i: usize| high[i] - low[i])).unwrap()
    };
    let mut block = part([-27.0, -6.0, 0.0], [5.0, 0.0, 21.0]);
    for &(low, high) in [([0.0, -6.0, 0.0], [5.0, 11.0, 21.0])].iter().chain(tabs) {
        block = solidcore_ops::boolean::boolean(
            block,
            part(low, high),
            solidcore_ops::BooleanOp::Union,
        )
        .unwrap()
        .unwrap();
    }
    inside_edge_chamfered(&block, distance)
}

/// The volume a chamfer by `distance` of `block`'s edge through (0, 0, 10.5) adds, the body valid;
/// or its refusal, the body as it was.
fn inside_edge_chamfered(block: &Body, distance: f64) -> Result<f64, Error> {
    let before = block.volume(1e-10).unwrap();
    let (record, _) = block.to_record().unwrap();
    let edge = edge_at(block, [0.0, 0.0, 10.5]);
    let made = blend(
        block,
        Blend::Chamfer,
        &[edge],
        &[distance],
        &[],
        Corners::Filled,
    );
    if let Err(e) = made {
        assert_eq!(block.to_record().unwrap().0, record);
        return Err(e);
    }
    let report = block.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");
    Ok(block.volume(1e-10).unwrap() - before)
}

/// A tab under the wall, flush with it, carries the wall's face on past the end of the inside
/// edge. A chamfer as wide as the wall is high ends at the edge's ends all the same: it adds the
/// prism `d^2 / 2 * 21` and leaves the tab as it was (tangency-labs/solidcraft#42144). A chamfer
/// wider than the wall stays refused.
#[test]
fn a_chamfer_as_wide_as_its_wall_ends_beside_a_tab_that_carries_the_wall_on() {
    all_fixes();
    let below = |from: f64, to: f64| ([0.0, from, -2.0], [5.0, to, 0.0]);
    let above = ([0.0, 3.0, 21.0], [5.0, 11.0, 24.0]);
    for (tabs, distance) in [
        (vec![below(3.0, 11.0)], 11.0),
        (vec![below(3.0, 14.0)], 11.0),
        (vec![below(3.0, 9.0)], 11.0),
        (vec![below(3.0, 9.0)], 10.9),
        (vec![below(3.0, 11.0), above], 11.0),
        // one tab on the wall, one on the floor
        (vec![above, ([-9.0, -6.0, -2.0], [-4.0, 0.0, 0.0])], 11.0),
    ] {
        let added = block_with_tabs_chamfered(&tabs, distance)
            .unwrap_or_else(|e| panic!("{tabs:?} at {distance}: {e:?}"));
        let want = distance * distance / 2.0 * 21.0;
        assert!(
            (added - want).abs() < 1e-7,
            "{tabs:?} at {distance}: {added} vs {want}"
        );
    }
    assert!(block_with_tabs_chamfered(&[below(3.0, 11.0)], 11.5).is_err());
}

/// The same chamfer where a cut left the ends it stops on: a cut's faces lie on the tool's planes,
/// which face the other way, and are open ends all the same, no walls across the edge.
#[test]
fn a_chamfer_as_wide_as_its_wall_ends_on_faces_a_cut_left() {
    all_fixes();
    let boolean = |block, low: [f64; 3], high: [f64; 3], op| {
        let part = make_box(low, [0, 1, 2].map(|i: usize| high[i] - low[i])).unwrap();
        solidcore_ops::boolean::boolean(block, part, op)
            .unwrap()
            .unwrap()
    };
    let (join, cut) = (
        solidcore_ops::BooleanOp::Union,
        solidcore_ops::BooleanOp::Subtract,
    );
    let floor = make_box([-27.0, -6.0, -2.0], [32.0, 6.0, 26.0]).unwrap();
    let block = boolean(floor, [0.0, -6.0, -2.0], [5.0, 11.0, 24.0], join);
    // back to 21 long, but for a tab on the wall at either end
    let block = boolean(block, [-30.0, -9.0, -5.0], [9.0, 3.0, 0.0], cut);
    let block = boolean(block, [-30.0, -9.0, 21.0], [9.0, 3.0, 30.0], cut);
    let added = inside_edge_chamfered(&block, 11.0).unwrap();
    assert!((added - 11.0 * 11.0 / 2.0 * 21.0).abs() < 1e-7, "{added}");
}

/// A chamfer that fills past a wall's rim is built on the body with its walls carried on in a box,
/// cut back to the planes the chamfer ends on. A side of a tab low on one of the edge's faces is
/// none: that face, and the chamfer on it, go on past it. The chamfer was cut off there.
#[test]
fn a_tab_beside_the_edge_does_not_end_a_chamfer_past_a_rim() {
    all_fixes();
    let part = |low: [f64; 3], high: [f64; 3]| {
        make_box(low, [0, 1, 2].map(|i: usize| high[i] - low[i])).unwrap()
    };
    let mut block = part([0.0; 3], [16.0, 5.0, 15.0]);
    for (low, high) in [
        ([0.0; 3], [5.0, 10.0, 15.0]),
        // a tab at the wall's end, from half a millimetre above the edge to one
        ([0.0, 5.5, 15.0], [5.0, 6.0, 17.0]),
    ] {
        let union = solidcore_ops::BooleanOp::Union;
        block = solidcore_ops::boolean::boolean(block, part(low, high), union)
            .unwrap()
            .unwrap();
    }
    let (order, picked) = edges(&block, &[([5.0, 5.0, 0.0], [5.0, 5.0, 15.0])]);
    let plan = fill_past_rim_ordered(&block, &order, &picked, 5.0)
        .unwrap()
        .unwrap();
    let mut planes: Vec<[f64; 3]> = plan
        .ends
        .iter()
        .map(|end| match *end {
            RimBound::Prism { origin, x, y, .. } => {
                let normal = [
                    x[1] * y[2] - x[2] * y[1],
                    x[2] * y[0] - x[0] * y[2],
                    x[0] * y[1] - x[1] * y[0],
                ];
                [0, 1, 2].map(|i: usize| (origin[i] * normal[i]).round())
            }
            RimBound::Cylinder { .. } => panic!("{end:?}"),
        })
        .collect();
    planes.sort_by(|a, b| a.partial_cmp(b).unwrap());
    // the edge's two ends, the wall's top, and the tab's top, which all of the chamfer lies
    // under; not the tab's sides, which cut it
    assert_eq!(
        planes,
        [
            [0.0; 3],
            [0.0, 0.0, 15.0],
            [0.0, 0.0, 17.0],
            [0.0, 10.0, 0.0]
        ],
        "{:?}",
        plan.ends
    );
}

/// A bar 16 wide with sides 8 high along x, from -20 to its turned ends, whose top is an arc that
/// meets the sides at `corner` degrees (hollow below 90), with a round of `radius` on the turned
/// end's top edge. The end is turned so that it meets the side at the same angle. With `both`, the
/// other end is turned and rounded as well. And the arc's radius, negative where it is hollow.
fn bar_turned_by_its_top_s_angle(corner: f64, radius: f64, both: bool) -> (Body, f64) {
    use solidcore_ops::BooleanOp;
    let line = |start, end| Curve::Line { start, end };
    let slope = (corner - 90.0).to_radians();
    let r = 8.0 / det::sin(slope);
    let centre = 8.0 - r * det::cos(slope);
    let top = |x: f64| [x, 0.0, centre + r];
    let at = |y: f64, z: f64| [-40.0, y, z];
    let middle = if r > 0.0 { 0.5 } else { -0.5 } * std::f64::consts::PI;
    let sides = [[-8.0, 8.0], [-8.0, 0.0], [8.0, 0.0], [8.0, 8.0]].map(|[y, z]| at(y, z));
    let mut profile = vec![Curve::Arc {
        center: at(0.0, centre),
        axis: [1.0, 0.0, 0.0],
        reference: [0.0, 1.0, 0.0],
        radius: r.abs(),
        start: middle - slope.abs(),
        end: middle + slope.abs(),
    }];
    for i in 0..3 {
        // on from the arc's end: at y = -8 for an arched top, at y = 8 for a hollow one
        let [a, b] = if r > 0.0 { [i, i + 1] } else { [3 - i, 2 - i] };
        profile.push(line(sides[a], sides[b]));
    }
    let along = [1.0, 0.0, 0.0];
    let bar = extrude(&profile, along, 80.0, 0.0, DraftCorner::Curvature, true).unwrap();
    // what is past an end through (`x`, 0), on the side `away`
    let past = |b: Body, x: f64, away: f64| {
        let shift = 30.0 * det::sin(slope) / det::cos(slope) * away;
        let feet = [
            [x - shift, -30.0, -5.0],
            [x + 90.0 * away, -30.0, -5.0],
            [x + 90.0 * away, 30.0, -5.0],
            [x + shift, 30.0, -5.0],
        ];
        let outline: Vec<Curve> = (0..4).map(|i| line(feet[i], feet[(i + 1) % 4])).collect();
        let up = [0.0, 0.0, 1.0];
        let cut = extrude(&outline, up, 40.0, 0.0, DraftCorner::Curvature, true).unwrap();
        solidcore_ops::boolean::boolean(b, cut, BooleanOp::Subtract)
            .unwrap()
            .unwrap()
    };
    let mut b = past(bar, 0.0, 1.0);
    if both {
        b = past(b, -36.0, -1.0);
    }
    for x in [0.0, -36.0].into_iter().take(if both { 2 } else { 1 }) {
        let e = edge_at(&b, top(x));
        blend(&b, Blend::Round, &[e], &[radius], &[], Corners::Filled).unwrap();
    }
    (b, r)
}

/// SolidCraft #41158: a chamfer whose straight edge lies beside an arched top and runs on into a
/// round at an end turned by the angle between top and side. The faces then meet at one angle all
/// along the chain, and the whole chain took the straight section's offsets: the straight edge came
/// out up to 11.6 % too large. By the mm it takes the triangle of its chords `top` and `side`, which
/// meet at `90 + f - d` degrees (`f` the arc's slope at the edge, `sin d = top / 2 r`), and the piece
/// between chord and arc, as it does with no round; the end's upright edge takes the plain
/// triangle.
#[test]
fn a_chamfer_beside_an_arched_top_has_its_size_where_the_rounded_end_has_the_same_angle() {
    use solidcore_ops::BooleanOp;
    all_fixes();
    let within = |b: &Body, corner: [f64; 3], size: [f64; 3]| {
        let slab = make_box(corner, size).unwrap();
        solidcore_ops::boolean::boolean(b.copy().unwrap(), slab, BooleanOp::Intersect)
            .unwrap()
            .unwrap()
            .volume(1e-12)
            .unwrap()
    };
    for (corner, top, side, radius, top_first, both) in [
        // the issue's six
        (100.39_f64, 1.0_f64, 0.1_f64, 1.0, true, false),
        (106.7, 1.5, 0.6, 1.5, true, false),
        (102.9, 1.0, 0.2, 1.0, true, false),
        (97.0, 1.0, 0.1, 1.0, true, false),
        (99.8, 1.5, 0.6, 1.0, true, false),
        (104.2, 1.0, 0.5, 1.0, true, false),
        // given from the side, a round at both ends, a hollow top
        (104.2, 1.0, 0.5, 1.0, false, false),
        (100.39, 1.0, 0.1, 1.0, true, true),
        (70.9, 0.71, 0.66, 1.4, true, false),
    ] {
        let what = format!("{top} x {side} at {corner}, round {radius}, both ends: {both}");
        let (before, r) = bar_turned_by_its_top_s_angle(corner, radius, both);
        let after = before.copy().unwrap();
        let picked = edge_at(&after, [-16.0, -8.0, 8.0]);
        let chain = solidcore_ops::tangent_chain(&after, None, &[picked], &[], 0.17).unwrap();
        assert_eq!(chain.members.len(), if both { 5 } else { 3 }, "{what}");
        let (first, second, facing) = if top_first {
            (top, side, [0.0, 0.0, 1.0])
        } else {
            (side, top, [0.0, -1.0, 0.0])
        };
        let second = ChamferSecond::Distance(second);
        chamfer_sides_facing(&after, &chain.members, first, second, facing)
            .unwrap_or_else(|e| panic!("{what}: {e:?}"));
        assert!(after.check(CheckLevel::All).unwrap().is_valid(), "{what}");

        let slope = (corner - 90.0).to_radians();
        let d = det::asin(top / 2.0 / r);
        let wants = [
            top * side / 2.0 * det::cos(slope - d) + r * r / 2.0 * (2.0 * d - det::sin(2.0 * d)),
            top * side / 2.0 * det::cos(slope),
        ];
        // 5 mm of the straight edge, 3 mm of the upright one below the round
        let slabs = [
            ([-20.0, -9.0, 0.0], [5.0, 18.0, 20.0], 5.0),
            ([-12.0, -9.0, 1.0], [30.0, 5.0, 3.0], 3.0),
        ];
        for (want, (at, size, length)) in wants.into_iter().zip(slabs) {
            let taken = (within(&before, at, size) - within(&after, at, size)) / length;
            assert!(
                (taken / want - 1.0).abs() < 1e-6,
                "{what}: {taken} by the mm, not {want}"
            );
        }
    }
}

/// A slot with round ends (sides 2 long, 1 wide) cut 1 deep into a cylinder of radius 22 along its
/// axis: chamfered round its rim or its floor, the chamfer has its size on the sides and in the
/// middle of the round ends. The cylinder bends across the sides and not across the ends' middles,
/// so the sides' offsets are too small there: taken all along the round ends they left it 3 to 6 %
/// too small.
#[test]
fn a_chamfer_round_a_slot_in_a_cylinder_has_its_size_in_the_middle_of_the_round_ends() {
    use solidcore_ops::BooleanOp;
    all_fixes();
    let (y, half, pi) = (15.0, 0.5, std::f64::consts::PI);
    let line = |start, end| Curve::Line { start, end };
    let end = |z: f64, start: f64| Curve::Arc {
        center: [0.0, y, z],
        axis: [0.0, -1.0, 0.0],
        reference: [1.0, 0.0, 0.0],
        radius: half,
        start,
        end: start + pi,
    };
    let outline = [
        line([half, y, 6.0], [half, y, 8.0]),
        end(8.0, 0.0),
        line([-half, y, 8.0], [-half, y, 6.0]),
        end(6.0, pi),
    ];
    let combine =
        |a: Body, b: Body, op| solidcore_ops::boolean::boolean(a, b, op).unwrap().unwrap();
    let up = [0.0, 1.0, 0.0];
    let tool = extrude(&outline, up, 15.0, 0.0, DraftCorner::Curvature, true).unwrap();
    let core = solidcore_ops::make_cylinder([0.0, 0.0, -9.0], 21.0, 40.0).unwrap();
    let tool = combine(tool, core, BooleanOp::Subtract);
    let cylinder = solidcore_ops::make_cylinder([0.0; 3], 22.0, 20.0).unwrap();
    let before = combine(cylinder, tool, BooleanOp::Subtract);
    let within = |b: &Body, corner: [f64; 3], size: [f64; 3]| {
        let slab = make_box(corner, size).unwrap();
        combine(b.copy().unwrap(), slab, BooleanOp::Intersect)
            .volume(1e-10)
            .unwrap()
    };
    for (r, size) in [(22.0_f64, 0.2_f64), (22.0, 0.1), (21.0, 0.2), (21.0, 0.1)] {
        let what = format!("{size} on the edge at radius {r}");
        let after = before.copy().unwrap();
        let picked = edge_at(&after, [-half, det::sqrt(r * r - half * half), 7.0]);
        let chain = solidcore_ops::tangent_chain(&after, None, &[picked], &[], 0.17).unwrap();
        assert_eq!(chain.members.len(), 4, "{what}");
        let second = ChamferSecond::Distance(size);
        chamfer_sides_facing(&after, &chain.members, size, second, up)
            .unwrap_or_else(|e| panic!("{what}: {e:?}"));
        assert!(after.check(CheckLevel::All).unwrap().is_valid(), "{what}");

        // taken off at the rim, filled in at the floor; on a side the triangle of the two chords
        // and, off or on, the piece between the cylinder's chord and its arc
        let off = if r > 21.5 { 1.0 } else { -1.0 };
        let (f, d) = (det::asin(half / r), det::asin(size / 2.0 / r));
        let plain = size * size / 2.0;
        let on_a_side =
            plain * det::cos(f + off * d) + off * r * r / 2.0 * (2.0 * d - det::sin(2.0 * d));
        let thin = 0.02;
        for (want, at, slab, length, close) in [
            (on_a_side, [-3.0, 20.0, 6.5], [3.0, 5.0, 1.0], 1.0, 6e-3),
            (
                plain,
                [-thin / 2.0, 20.0, 8.2],
                [thin, 5.0, 3.0],
                thin,
                2e-4,
            ),
        ] {
            let taken = off * (within(&before, at, slab) - within(&after, at, slab)) / length;
            assert!(
                (taken / want - 1.0).abs() < close,
                "{what}: {taken} by the mm, not {want}"
            );
        }
    }
}

/// A slot that runs out at the end of a cylinder, as deep as the chamfer round its rim: the sides
/// keep the size by offsets that leave the middle of the round end 6 to 18 % too small, where the
/// cylinder does not bend across it. Such a chamfer is refused with a size that fits, picked with
/// both sides or with one, and never built too small. A smaller one is built.
#[test]
fn a_chamfer_as_deep_as_a_slot_that_runs_out_is_refused_not_built_too_small() {
    use solidcore_ops::BooleanOp;
    all_fixes();
    for (r, width, depth) in [
        (22.0_f64, 1.0_f64, 0.2_f64),
        (50.0, 2.284, 0.9387),
        (22.0, 2.9931, 0.9943),
    ] {
        let half = width / 2.0;
        let y = r - depth - 5.0;
        let line = |start, end| Curve::Line { start, end };
        let outline = [
            line([half, y, -5.0], [half, y, 8.0]),
            Curve::Arc {
                center: [0.0, y, 8.0],
                axis: [0.0, -1.0, 0.0],
                reference: [1.0, 0.0, 0.0],
                radius: half,
                start: 0.0,
                end: std::f64::consts::PI,
            },
            line([-half, y, 8.0], [-half, y, -5.0]),
            line([-half, y, -5.0], [half, y, -5.0]),
        ];
        let combine =
            |a: Body, b: Body, op| solidcore_ops::boolean::boolean(a, b, op).unwrap().unwrap();
        let up = [0.0, 1.0, 0.0];
        let tool = extrude(&outline, up, 15.0, 0.0, DraftCorner::Curvature, true).unwrap();
        let core = solidcore_ops::make_cylinder([0.0, 0.0, -9.0], r - depth, 60.0).unwrap();
        let tool = combine(tool, core, BooleanOp::Subtract);
        let cylinder = solidcore_ops::make_cylinder([0.0; 3], r, 30.0).unwrap();
        let slotted = combine(cylinder, tool, BooleanOp::Subtract);
        let side = |x: f64| edge_at(&slotted, [x, det::sqrt(r * r - half * half), 4.0]);
        let chain = solidcore_ops::tangent_chain(&slotted, None, &[side(-half)], &[], 0.17)
            .unwrap()
            .members;
        assert_eq!(chain.len(), 3, "{r} {width}");
        let one_side: Vec<_> = chain.iter().copied().filter(|e| *e != side(half)).collect();
        assert_eq!(one_side.len(), 2, "{r} {width}");
        for picked in [&chain, &one_side] {
            let what = format!("radius {r}, width {width}, {} picked", picked.len());
            let chamfered = |size: f64| {
                let b = slotted.copy().unwrap();
                let second = ChamferSecond::Distance(size);
                chamfer_sides_facing(&b, picked, size, second, up).map(|()| b)
            };
            match chamfered(depth) {
                Err(Error::TooLarge { size, .. }) => {
                    assert!(size > 0.9 * depth && size < depth, "{what}: {size}");
                }
                other => panic!("{what}: {:?}", other.map(|_| "built")),
            }
            let b = chamfered(depth / 2.0).unwrap_or_else(|e| panic!("{what}: {e:?}"));
            assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{what}");
        }
    }
}

/// The same where the slot ends in one quarter round, from one side to the other's line, or in a
/// point of two arcs: with one side picked, its arc is the chain's end. The offsets of the side left
/// the arc up to 22 % too small, the more so the further it turns. As deep as the slot such a
/// chamfer is refused with a size that fits. A smaller one is built.
#[test]
fn a_chamfer_of_a_slot_that_ends_in_a_point_is_not_built_too_small_along_its_arc() {
    use solidcore_ops::BooleanOp;
    all_fixes();
    let combine =
        |a: Body, b: Body, op| solidcore_ops::boolean::boolean(a, b, op).unwrap().unwrap();
    let up = [0.0, 1.0, 0.0];
    let (r, depth, half, top) = (22.0_f64, 1.4747_f64, 1.64649_f64, 26.4_f64);
    let y = r - depth - 5.0;
    let line = |start, end| Curve::Line { start, end };
    let arc = |x: f64, radius: f64, start: f64, end: f64| Curve::Arc {
        center: [x, y, top],
        axis: [0.0, -1.0, 0.0],
        reference: [1.0, 0.0, 0.0],
        radius,
        start,
        end,
    };
    let quarter = std::f64::consts::FRAC_PI_2;
    let wide = 2.0 * half;
    // two arcs of twice the width meet in the middle, each round a centre 3 half widths out
    let turn = det::acos(0.75);
    let bottom = [
        line([-half, y, -5.0], [half, y, -5.0]),
        line([half, y, -5.0], [half, y, top]),
    ];
    let quarter_round = [
        arc(-half, wide, 0.0, quarter),
        line([-half, y, top + wide], [-half, y, -5.0]),
    ];
    let point = [
        arc(-3.0 * half, 2.0 * wide, 0.0, turn),
        arc(3.0 * half, 2.0 * wide, 2.0 * quarter - turn, 2.0 * quarter),
        line([-half, y, top], [-half, y, -5.0]),
    ];
    for (name, end) in [("quarter round", &quarter_round[..]), ("point", &point[..])] {
        let outline = [&bottom[..], end].concat();
        let tool = extrude(&outline, up, 15.0, 0.0, DraftCorner::Curvature, true).unwrap();
        let core = solidcore_ops::make_cylinder([0.0, 0.0, -9.0], r - depth, 60.0).unwrap();
        let tool = combine(tool, core, BooleanOp::Subtract);
        let cylinder = solidcore_ops::make_cylinder([0.0; 3], r, 44.0).unwrap();
        let slotted = combine(cylinder, tool, BooleanOp::Subtract);
        let side = edge_at(&slotted, [half, det::sqrt(r * r - half * half), 12.0]);
        let chain = solidcore_ops::tangent_chain(&slotted, None, &[side], &[], 0.17)
            .unwrap()
            .members;
        assert_eq!(chain.len(), 2, "{name}");
        let chamfered = |size: f64| {
            let b = slotted.copy().unwrap();
            let second = ChamferSecond::Distance(size);
            chamfer_sides_facing(&b, &chain, size, second, up).map(|()| b)
        };
        match chamfered(depth) {
            Err(Error::TooLarge { size, .. }) => {
                assert!(size > 0.9 * depth && size < depth, "{name}: {size}");
            }
            other => panic!("{name}: {:?}", other.map(|_| "built")),
        }
        let b = chamfered(depth / 2.0).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{name}");
    }
}

/// The L of solidcraft#41764, 12 high, its inside corner's edge upright at the origin and its
/// walls 30 long, with the wall `y = 0`'s foot chamfered `first`, then the wall `x = 0`'s
/// `second`, each its height up the wall and its width along the floor.
fn ell_with_chamfered_feet(first: [f64; 2], second: [f64; 2]) -> Body {
    let ell = [
        [0.0, 0.0],
        [30.0, 0.0],
        [30.0, -10.0],
        [-10.0, -10.0],
        [-10.0, 30.0],
        [0.0, 30.0],
    ];
    let b = prism(&ell, 12.0);
    for (at, [up, along]) in [([15.0, 0.0, 0.0], first), ([0.0, 15.0, 0.0], second)] {
        let e = [edge_at(&b, at)];
        let second = ChamferSecond::Distance(up);
        chamfer_sides_facing(&b, &e, along, second, [0.0, 0.0, -1.0]).unwrap();
    }
    b
}

/// What a round `r` of a square inside corner `h` high adds where the feet of its walls are
/// chamfered `first` and `second` ([up the wall, along the floor], the first no lower), worked out
/// by hand. The chamfers' planes run on under the round until they meet, so its foot is at
/// `min(a + s y, b + t x)`, `x` and `y` the distances from the walls, `a` and `b` the chamfers'
/// heights and `s` and `t` their slopes: over the round's section `x < X(y) = r - sqrt(r^2 -
/// (r - y)^2)` each strip across is a triangle's and a rectangle's area. Beside it, between the
/// walls' planes and the two chamfers', the same planes close the tetrahedron with its corner on
/// the walls' edge: `a - b` high on a right triangle with the sides `(a - b) / s` and
/// `(a - b) / t`.
fn round_down_to_both(h: f64, r: f64, first: [f64; 2], second: [f64; 2]) -> f64 {
    let ([a, along], [b, across]) = (first, second);
    let (s, t) = (a / along, b / across);
    let n = 20_000;
    let mut added = 0.0;
    for i in 0..n {
        // y = r u^2: X(y) is smooth in u
        let u = (f64::from(i) + 0.5) / f64::from(n);
        let y = r * u * u;
        let x = r - (r * r - (r - y) * (r - y)).sqrt();
        let foot = a + s * y;
        let meet = ((foot - b) / t).clamp(0.0, x);
        let strip = h * x - (b * meet + t * meet * meet / 2.0 + foot * (x - meet));
        added += strip * 2.0 * r * u / f64::from(n);
    }
    let gap = a - b;
    added + gap * gap * gap / (6.0 * s * t)
}

/// SolidCraft #41764: an inside corner's round whose foot stands on two chamfers of different
/// sizes, or of one steep size, ends on both, each run on under the round until they meet; it
/// ended on the first alone. The issue's five cases, then a round of 0.4 beside chamfers of 1 and
/// 0.5, whose foot lies on the lower chamfer's plane all over. The round adds its own face and no
/// other, and the plane of each chamfer has one face.
#[test]
fn an_inside_corner_s_round_ends_on_two_unlike_foot_chamfers_where_they_meet() {
    all_fixes();
    for (first, second, r) in [
        ([1.0, 1.0], [0.9, 0.9], 3.0),
        ([1.0, 1.0], [0.8, 0.8], 3.0),
        ([1.0, 1.0], [0.5, 0.5], 3.0),
        ([1.0, 0.7], [1.0, 0.7], 3.0),
        ([1.0, 0.5], [1.0, 0.5], 3.0),
        ([1.0, 1.0], [0.5, 0.5], 0.4),
    ] {
        let b = ell_with_chamfered_feet(first, second);
        let before = b.volume(1e-12).unwrap();
        let faces = b.counts().unwrap()[0];
        let e = [edge_at(&b, [0.0, 0.0, 6.5])];
        let made = blend(&b, Blend::Round, &e, &[r], &[], Corners::Filled).unwrap();
        assert_eq!(made.dropped, [false]);
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{first:?} {second:?} {r}: {report}");
        let added = b.volume(1e-12).unwrap() - before;
        let want = round_down_to_both(12.0, r, first, second);
        assert!(
            (added - want).abs() < 1e-6,
            "{first:?} {second:?} {r}: {added} vs {want}"
        );
        assert_eq!(b.counts().unwrap()[0], faces + 1, "{first:?} {second:?}");
        // the two chamfers' outward normals: down, and out of their wall
        let order = b.own_order();
        for ([up, along], wall) in [(first, 1), (second, 0)] {
            let down = -along / (up * up + along * along).sqrt();
            let on_flat = (0..order.faces.len())
                .filter_map(|f| b.face_plane_normal(&order, f).unwrap())
                .filter(|n| (n.value[2] - down).abs() < 1e-9 && n.value[wall] > 1e-9)
                .count();
            assert_eq!(on_flat, 1, "{first:?} {second:?} {r}");
        }
    }
}

/// The uprights of a 20 x 16 window, its four walls' feet chamfered 1.5, 0.6, 1.2 and 0.8 in the
/// order of the walls round it, rounded 2.5 in one call: each round ends on its own two chamfers
/// where they meet, and the volumes add up.
#[test]
fn a_window_s_four_rounds_each_end_on_their_own_two_foot_chamfers() {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::BooleanOp;
    all_fixes();
    let plate = make_box([-10.0, -10.0, 0.0], [40.0, 36.0, 12.0]).unwrap();
    let hole = make_box([0.0, 0.0, -1.0], [20.0, 16.0, 14.0]).unwrap();
    let b = boolean(plate, hole, BooleanOp::Subtract).unwrap().unwrap();
    let feet = [
        ([10.0, 0.0, 0.0], 1.5),
        ([10.0, 16.0, 0.0], 1.2),
        ([0.0, 8.0, 0.0], 0.8),
        ([20.0, 8.0, 0.0], 0.6),
    ];
    for (at, d) in feet {
        let e = [edge_at(&b, at)];
        blend(&b, Blend::Chamfer, &e, &[d], &[], Corners::Filled).unwrap();
    }
    let before = b.volume(1e-12).unwrap();
    let faces = b.counts().unwrap()[0];
    let uprights = [[0.0, 0.0], [20.0, 0.0], [20.0, 16.0], [0.0, 16.0]];
    let picked = uprights.map(|[x, y]| edge_at(&b, [x, y, 7.0]));
    blend(&b, Blend::Round, &picked, &[2.5], &[], Corners::Filled).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let want: f64 = [(1.5, 0.8), (1.5, 0.6), (1.2, 0.6), (1.2, 0.8)]
        .map(|(a, c)| round_down_to_both(12.0, 2.5, [a; 2], [c; 2]))
        .iter()
        .sum();
    let added = b.volume(1e-12).unwrap() - before;
    assert!((added - want).abs() < 4e-6, "{added} vs {want}");
    assert_eq!(b.counts().unwrap()[0], faces + 4);
}

/// The hopper of solidcraft#43921: a 24 x 24 outlet 16 high, its walls running on into sloping
/// ones that open to 40 x 40 at 48.
fn hopper() -> Body {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::BooleanOp;
    let block = make_box([-30.0, -30.0, 0.0], [60.0, 60.0, 48.0]).unwrap();
    let outlet = make_box([-12.0, -12.0, -1.0], [24.0, 24.0, 50.0]).unwrap();
    let b = boolean(block, outlet, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let rim = [[12.0, 0.0], [-12.0, 0.0], [0.0, 12.0], [0.0, -12.0]]
        .map(|[x, y]| edge_at(&b, [x, y, 48.0]));
    // 32 down the outlet's walls and 8 along the top
    chamfer_sides_facing(
        &b,
        &rim,
        8.0,
        ChamferSecond::Distance(32.0),
        [0.0, 0.0, 1.0],
    )
    .unwrap();
    b
}

/// SolidCraft #43921: the upright edge of a hopper's outlet and the sloping one above it, two
/// inside edges end to end at a corner, rounded in one call as in two. In one, the upright's round
/// stopped short on one of the two sloping walls (80.9541 of 87.9679 mm^3 at 3 in
/// SolidCraft 0.77.0).
///
/// By hand: the air is the outlet's prism, run on upwards, and the pyramid above it together,
/// each with its corner rounded by a ball of radius `r` against its own two walls. The rounds add
/// what that air lacks of the sharp one, integrated numerically layer by layer apart from the
/// kernel (Gauss, 20 to 60 points a piece, which agree within 3e-4 at 3 and 1e-5 at 1).
#[test]
fn a_hopper_s_sloping_edge_and_its_outlet_s_are_rounded_in_one_call_as_in_two() {
    all_fixes();
    for (r, want, close) in [(3.0, 87.9679, 4e-4), (1.0, 9.77485, 2e-5)] {
        for together in [true, false] {
            let b = hopper();
            let before = b.volume(1e-12).unwrap();
            let [upright, sloping] = [[12.0, 12.0, 8.0], [16.0, 16.0, 32.0]];
            if together {
                let both = [upright, sloping].map(|p| edge_at(&b, p));
                let made = blend(&b, Blend::Round, &both, &[r], &[], Corners::Filled).unwrap();
                assert_eq!(made.dropped, [false; 2]);
            } else {
                for p in [upright, sloping] {
                    let e = [edge_at(&b, p)];
                    blend(&b, Blend::Round, &e, &[r], &[], Corners::Filled).unwrap();
                }
            }
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{r} {together}: {report}");
            let added = b.volume(1e-12).unwrap() - before;
            assert!(
                (added - want).abs() < close,
                "{r}, together {together}: {added} vs {want}"
            );
        }
    }
}

/// The L with the issue's chamfers 1 and 0.8, the wall `x = 0` with a duct `wide` in `y` and
/// `high` in `z` through it; `slotted`, a slot high up in the other wall too.
fn ell_with_a_duct(wide: [f64; 2], high: [f64; 2], slotted: bool) -> Body {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::BooleanOp;
    let b = ell_with_chamfered_feet([1.0; 2], [0.8; 2]);
    let size = [12.0, wide[1] - wide[0], high[1] - high[0]];
    let duct = make_box([-11.0, wide[0], high[0]], size).unwrap();
    let b = boolean(b, duct, BooleanOp::Subtract).unwrap().unwrap();
    if !slotted {
        return b;
    }
    let slot = make_box([3.5, -11.0, 5.0], [3.0, 12.0, 2.0]).unwrap();
    boolean(b, slot, BooleanOp::Subtract).unwrap().unwrap()
}

/// A duct through the wall `x = 0` whose mouth lies between the two chamfers' planes, where the
/// lower one runs on under the round: on that wall the round's foot falls from `z = 1 + y` to
/// `z = 0.8`. The round's end can't be run on over the mouth, and on the first chamfer alone the
/// whole piece between the planes is left out, 0.98 mm^3 at a radius of 3, of which the duct's own
/// room is a small part: the round is refused, and the part stays as it was. So it is with a
/// slot in the other wall, clear of the round.
#[test]
fn an_inside_corner_s_round_is_refused_where_a_duct_opens_between_its_foot_chamfers() {
    all_fixes();
    for slotted in [false, true] {
        let b = ell_with_a_duct([1.5, 1.9], [1.3, 1.7], slotted);
        let before = b.to_record().unwrap().0;
        let e = [edge_at(&b, [0.0, 0.0, 6.5])];
        let refused = blend(&b, Blend::Round, &e, &[3.0], &[], Corners::Filled).unwrap_err();
        assert!(
            refused.to_string().contains("then cut the opening"),
            "slotted {slotted}: {refused}"
        );
        assert_eq!(b.to_record().unwrap().0, before);
    }
}

/// A duct past the round's contact with its wall: the round ends on both, and is
/// what it is without the duct.
#[test]
fn an_inside_corner_s_round_ends_on_both_chamfers_beside_a_duct_past_its_contact() {
    all_fixes();
    let b = ell_with_a_duct([3.5, 3.9], [1.3, 1.7], false);
    let before = b.volume(1e-12).unwrap();
    let e = [edge_at(&b, [0.0, 0.0, 6.5])];
    blend(&b, Blend::Round, &e, &[3.0], &[], Corners::Filled).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let want = round_down_to_both(12.0, 3.0, [1.0; 2], [0.8; 2]);
    let added = b.volume(1e-12).unwrap() - before;
    assert!((added - want).abs() < 1e-6, "{added} vs {want}");
}

/// Requesting `ChamferCorner::Facet` on a 6x6x6 cube's 12 edges at `d = 3.0` (the limit that
/// consumes all 6 original faces) must never silently return the 12-face mitred rhombic
/// dodecahedron via `taken_whole::at_limit_apart` — at `d = 3.0`, the eight facet planes
/// `|x| + |y| + |z| <= 3` collapse the 12 chamfer strips to edges, leaving an octahedron
/// (8 faces, volume 36), so it must either build that faceted octahedron or refuse leaving
/// the body unchanged.
#[test]
fn taken_whole_chamfer_never_silently_drops_facet_corners() {
    all_fixes();
    let body = make_box([0.0; 3], [6.0; 3]).unwrap();
    let edges: Vec<usize> = (0..body.counts().unwrap()[1]).collect();
    let (before, _) = body.to_record().unwrap();
    let options = BlendOptions {
        chamfer_corner: ChamferCorner::Facet,
        ..BlendOptions::default()
    };
    match blend_with(
        &body,
        Blend::Chamfer,
        &edges,
        &[3.0],
        &[],
        Corners::Filled,
        options,
    ) {
        Ok(_) => {
            let faces = body.counts().unwrap()[0];
            let vol = body.volume(1e-9).unwrap();
            assert_eq!(
                faces, 8,
                "ChamferCorner::Facet silently returned {faces} faces (vol {vol}) instead of 8 faceted octahedron faces"
            );
            assert!((vol - 36.0).abs() < 1e-6, "expected volume 36.0, got {vol}");
        }
        Err(_) => {
            assert_eq!(body.to_record().unwrap().0, before);
        }
    }
}

/// When no vertex has three or more incident edges all picked, `ChamferCorner::Facet` has no
/// facet corner to build and must behave identically to `ChamferCorner::Mitre` — including on a
/// boss rim wider than the boss is high and on a 4-edge roof at half the block's width.
#[test]
fn facet_chamfer_without_all_picked_corner_matches_mitre_on_boss_rim_and_roof() {
    use solidcore_ops::boolean::{boolean, BooleanOp};
    use solidcore_ops::make_cylinder;
    all_fixes();
    let facet = BlendOptions {
        chamfer_corner: ChamferCorner::Facet,
        ..BlendOptions::default()
    };

    // 1. Boss rim wider than the boss is high (no 3-edge all-picked vertex).
    let make_boss = || {
        let base = make_box([0.0, 0.0, 0.0], [46.424, 18.289, 13.015]).unwrap();
        let boss = make_cylinder([23.212, 9.1445, 13.015], 3.052, 0.895).unwrap();
        let body = boolean(base, boss, BooleanOp::Union).unwrap().unwrap();
        let rim = edge_at(&body, [23.212, 9.1445 + 3.052, 13.91]);
        (body, rim)
    };
    let (b_mitre, rim_m) = make_boss();
    blend(
        &b_mitre,
        Blend::Chamfer,
        &[rim_m],
        &[1.291],
        &[],
        Corners::Filled,
    )
    .expect("boss rim mitre should build");
    let (b_facet, rim_f) = make_boss();
    blend_with(
        &b_facet,
        Blend::Chamfer,
        &[rim_f],
        &[1.291],
        &[],
        Corners::Filled,
        facet,
    )
    .expect("boss rim facet should build identically to mitre");
    let vol_m = b_mitre.volume(1e-9).unwrap();
    let vol_f = b_facet.volume(1e-9).unwrap();
    assert!(
        (vol_f - vol_m).abs() < 1e-6,
        "boss rim facet vol {vol_f} vs mitre {vol_m}"
    );

    // 2. Four top edges of a 30 x 20 x 15 block at half its width (d = 10, a roof): each top
    // corner has 3 edges, only 2 picked, so Facet must match Mitre.
    let make_roof = || {
        let body = make_box([0.0, 0.0, 0.0], [30.0, 20.0, 15.0]).unwrap();
        let picks = [
            edge_at(&body, [15.0, 0.0, 15.0]),
            edge_at(&body, [15.0, 20.0, 15.0]),
            edge_at(&body, [0.0, 10.0, 15.0]),
            edge_at(&body, [30.0, 10.0, 15.0]),
        ];
        (body, picks)
    };
    let (r_mitre, picks_m) = make_roof();
    blend(
        &r_mitre,
        Blend::Chamfer,
        &picks_m,
        &[10.0],
        &[],
        Corners::Filled,
    )
    .expect("roof mitre should build");
    let (r_facet, picks_f) = make_roof();
    blend_with(
        &r_facet,
        Blend::Chamfer,
        &picks_f,
        &[10.0],
        &[],
        Corners::Filled,
        facet,
    )
    .expect("roof facet should build identically to mitre");
    let rvol_m = r_mitre.volume(1e-9).unwrap();
    let rvol_f = r_facet.volume(1e-9).unwrap();
    assert!(
        (rvol_f - rvol_m).abs() < 1e-6,
        "roof facet vol {rvol_f} vs mitre {rvol_m}"
    );
}

/// What of the polygon `at` (convex, anticlockwise) lies on the side of the line from `p` to `q`
/// that is on its left.
fn left_of(at: &[[f64; 2]], p: [f64; 2], q: [f64; 2]) -> Vec<[f64; 2]> {
    let side = |a: [f64; 2]| (q[0] - p[0]) * (a[1] - p[1]) - (q[1] - p[1]) * (a[0] - p[0]);
    let mut kept = Vec::new();
    for (i, &a) in at.iter().enumerate() {
        let b = at[(i + 1) % at.len()];
        let (da, db) = (side(a), side(b));
        if da >= 0.0 {
            kept.push(a);
        }
        if da * db < 0.0 {
            let t = da / (da - db);
            kept.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
        }
    }
    kept
}

/// The area of the polygon `at`, and its integral of the distance from the line through `p` with
/// unit normal `n`, by the triangles from its first corner.
fn area_and_moment(at: &[[f64; 2]], p: [f64; 2], n: [f64; 2]) -> (f64, f64) {
    let off = |a: [f64; 2]| (a[0] - p[0]) * n[0] + (a[1] - p[1]) * n[1];
    at.windows(2).skip(1).fold((0.0, 0.0), |(area, moment), w| {
        let (o, a, b) = (at[0], w[0], w[1]);
        let t = 0.5 * ((a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]));
        (area + t, moment + t * (off(o) + off(a) + off(b)) / 3.0)
    })
}

/// What chamfers `d` of the upright at corner `up` and of the top edge from corner `top` take off
/// the prism of height `h` over `at` (convex, anticlockwise), as the two flats they are: the first
/// passes `d` from the corner on both sides' planes and takes the outline past that line over the
/// whole height, the second takes `d - s` of the height at `s` from its edge off what is left.
fn upright_and_top_flats_take(at: &[[f64; 2]], h: f64, up: usize, top: usize, d: f64) -> f64 {
    let n = at.len();
    let toward = |a: [f64; 2], b: [f64; 2]| {
        let l = det::sqrt((b[0] - a[0]) * (b[0] - a[0]) + (b[1] - a[1]) * (b[1] - a[1]));
        [(b[0] - a[0]) / l, (b[1] - a[1]) / l]
    };
    let (c, before, after) = (at[up], at[(up + n - 1) % n], at[(up + 1) % n]);
    let along = |to: [f64; 2]| {
        let u = toward(c, to);
        [c[0] + u[0] * d, c[1] + u[1] * d]
    };
    let left = left_of(at, along(before), along(after));
    let (p, q) = (at[top], at[(top + 1) % n]);
    let u = toward(p, q);
    let inward = [-u[1], u[0]];
    let shift = |a: [f64; 2]| [a[0] + inward[0] * d, a[1] + inward[1] * d];
    let strip = left_of(&left, shift(q), shift(p));
    let whole = area_and_moment(at, p, inward).0;
    let (area, moment) = area_and_moment(&strip, p, inward);
    h * (whole - area_and_moment(&left, p, inward).0) + d * area - moment
}

/// The prism of height `h` over `at` (convex, anticlockwise) as a block whose sides are cut off one
/// after another: a face such a cut leaves lies on a plane whose own normal can point into the part.
fn cut_from_a_block(at: &[[f64; 2]], h: f64) -> Body {
    let n = at.len();
    let mut b = make_box([-60.0, -60.0, 0.0], [120.0, 120.0, h]).unwrap();
    for i in 0..n {
        let (p, q) = (at[i], at[(i + 1) % n]);
        let l = det::sqrt((q[0] - p[0]) * (q[0] - p[0]) + (q[1] - p[1]) * (q[1] - p[1]));
        let u = [(q[0] - p[0]) / l, (q[1] - p[1]) / l];
        // the point `along` the side from its start and `out` from it
        let on = |along: f64, out: f64| {
            [
                p[0] + along * u[0] + out * u[1],
                p[1] + along * u[1] - out * u[0],
                h + 1.0,
            ]
        };
        let ring = [
            on(-200.0, 0.0),
            on(-200.0, 200.0),
            on(200.0, 200.0),
            on(200.0, 0.0),
        ];
        let lines: Vec<Curve> = (0..4)
            .map(|k| Curve::Line {
                start: ring[k],
                end: ring[(k + 1) % 4],
            })
            .collect();
        let down = [0.0, 0.0, -1.0];
        let tool = extrude(&lines, down, h + 2.0, 0.0, DraftCorner::Curvature, true).unwrap();
        b = solidcore_ops::boolean::boolean(b, tool, solidcore_ops::boolean::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
    }
    b
}

/// solidcraft#40536: a chamfer of an upright edge wider than the side beside it (1.43 past a side
/// 1.4232 wide), with one of a top edge that meets it at the corner. The next side turns by 4.7
/// degrees, within the tolerance the executives take for smooth, so the chamfer was rolled over the
/// crease as a round and took 31.3061 of the first part for 29.3327. The other parts: a wider
/// chamfer of the same one, refused; a next side that turns by 21.8 degrees, refused; and the narrow
/// side under the top edge that is picked too. Each cut is the flat asked for, so their volume is
/// that of the two planes. The first part is made twice, drawn and cut from a block.
#[test]
fn a_chamfer_wider_than_the_side_beside_it_is_mitred_with_a_top_edge_s() {
    all_fixes();
    let slight = [
        [34.2287, 24.7481],
        [33.4542, 26.6321],
        [27.2470, 33.1332],
        [22.4516, 34.7983],
        [5.5152, 23.8976],
        [5.2110, 22.5073],
        [5.0736, 21.4844],
        [9.7319, 9.0654],
    ];
    let sharper = [
        [24.9791, 3.4163],
        [19.7798, 10.6188],
        [-10.4157, 15.3486],
        [-17.0881, 12.4846],
        [-25.0144, 2.5981],
        [-25.4496, 1.1681],
        [-19.8218, -10.5847],
        [-14.4666, -13.8491],
        [9.7994, -15.5239],
    ];
    let first = upright_and_top_flats_take(&slight, 12.0, 4, 3, 1.43);
    assert!((first - 29.3327).abs() < 1e-4, "{first}");
    for (at, h, up, top, d) in [
        (&slight[..], 12.0, 4, 3, 1.43),
        (&slight[..], 12.0, 4, 3, 1.6),
        (&slight[..], 12.0, 4, 4, 1.6),
        (&sharper[..], 7.231, 5, 4, 1.6),
        (&sharper[..], 7.231, 4, 3, 1.6),
    ] {
        let mut bodies = vec![(prism(at, h), "drawn")];
        // (past the sharper turn cut sides are refused with the size that fits, which stands)
        if at.len() == slight.len() {
            bodies.push((cut_from_a_block(at, h), "cut"));
        }
        for (b, sides) in bodies {
            let what = format!("upright {up}, top {top} at {d}, {sides}");
            let before = b.volume(1e-12).unwrap();
            let (p, q) = (at[top], at[(top + 1) % at.len()]);
            let picked = [
                edge_at(&b, [at[up][0], at[up][1], 0.5 * h]),
                edge_at(&b, [0.5 * (p[0] + q[0]), 0.5 * (p[1] + q[1]), h]),
            ];
            let made = blend(&b, Blend::Chamfer, &picked, &[d], &[], Corners::Filled)
                .unwrap_or_else(|e| panic!("{what}: {e:?}"));
            assert_eq!(made.made.len(), 2, "{what}");
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{what}: {report}");
            let taken = before - b.volume(1e-12).unwrap();
            let want = upright_and_top_flats_take(at, h, up, top, d);
            assert!(
                (taken - want).abs() < 1e-8 * want,
                "{what}: {taken} vs {want}"
            );
        }
    }
}

/// An edge named twice, or a size past the largest one, is refused as an argument also where a
/// chamfer is wider than the side beside it (the part of the test above), and the part is left as
/// it was.
#[test]
fn a_chamfer_wider_than_the_side_beside_it_still_needs_valid_arguments() {
    all_fixes();
    let at = [
        [34.2287, 24.7481],
        [33.4542, 26.6321],
        [27.2470, 33.1332],
        [22.4516, 34.7983],
        [5.5152, 23.8976],
        [5.2110, 22.5073],
        [5.0736, 21.4844],
        [9.7319, 9.0654],
    ];
    let b = prism(&at, 12.0);
    let before = b.volume(1e-12).unwrap();
    let up = edge_at(&b, [at[4][0], at[4][1], 6.0]);
    let top = edge_at(
        &b,
        [
            0.5 * (at[3][0] + at[4][0]),
            0.5 * (at[3][1] + at[4][1]),
            12.0,
        ],
    );
    for (edges, sizes) in [
        (&[up, up][..], &[1.43][..]),
        (&[up, top, up][..], &[1.43][..]),
        (&[up, top, top][..], &[1.43, 1.43, 1.43][..]),
        (&[up, top][..], &[1.43, 2.0 * blend::MAX_SIZE][..]),
        (&[up, top][..], &[1.43, 0.0][..]),
        (&[up, top][..], &[1.43, f64::NAN][..]),
    ] {
        let made = blend(&b, Blend::Chamfer, edges, sizes, &[], Corners::Filled);
        assert_eq!(made.err(), Some(Error::Argument), "{edges:?} at {sizes:?}");
        assert_eq!(b.volume(1e-12).unwrap(), before);
    }
}

/// One pick whose two rounds each lack a piece of their own: the inside corner of the L, its feet
/// chamfered 1 and 0.5 (#41764), and the corner between its wall `y = -10` and an arm whose top is
/// level with the L's for 3 mm and then rises at 45 degrees (#41953). Both pieces are joined on, so
/// the volumes add up: at `x` from the wall, past 3, the second round's top is `x - 3` higher.
#[test]
fn rounds_over_two_foot_chamfers_and_up_a_rising_arm_in_one_pick_are_both_filled() {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::BooleanOp;
    all_fixes();
    let arm = prism(
        &[
            [-3.0, 0.0],
            [15.0, 0.0],
            [15.0, 24.0],
            [3.0, 12.0],
            [-3.0, 12.0],
        ],
        6.0,
    );
    // out from the wall, the profile's height upright
    arm.transform(&[
        [0.0, -1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [-1.0, 0.0, 0.0, 0.0],
        [16.0, -10.0, 0.0, 1.0],
    ])
    .unwrap();
    let ell = ell_with_chamfered_feet([1.0; 2], [0.5; 2]);
    let b = boolean(ell, arm, BooleanOp::Union).unwrap().unwrap();
    let before = b.volume(1e-12).unwrap();
    let picked = [[0.0, 0.0, 6.5], [10.0, -10.0, 6.5]].map(|p| edge_at(&b, p));
    blend(&b, Blend::Round, &picked, &[3.0, 5.0], &[], Corners::Filled).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let level = 12.0 * 25.0 * (1.0 - std::f64::consts::FRAC_PI_4);
    let n = 20_000;
    let mut risen = 0.0;
    for i in 0..n {
        let x = 3.0 + 2.0 * (f64::from(i) + 0.5) / f64::from(n);
        let out = 5.0 - (25.0 - (5.0 - x) * (5.0 - x)).sqrt();
        risen += (x - 3.0) * out * 2.0 / f64::from(n);
    }
    let want = round_down_to_both(12.0, 3.0, [1.0; 2], [0.5; 2]) + level + risen;
    let added = b.volume(1e-12).unwrap() - before;
    assert!((added - want).abs() < 1e-6, "{added} vs {want}");
}
