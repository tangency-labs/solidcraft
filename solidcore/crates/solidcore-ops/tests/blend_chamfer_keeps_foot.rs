//! An equal chamfer wider than the step it is on, asked to keep edges: it ends on the step's foot. What
//! lies past the ends of its edge stays as it is (tangency-labs/solidcraft#46121), and what stands
//! against the step's side keeps its material (tangency-labs/solidcraft#46291).
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)] // test helpers

mod common;

use common::*;
use solidcore::curve::curve::Curve;
use solidcore::math::det;
use solidcore::primitive::api_curves::create_line_segment;
use solidcore::sweep::api_brep::create_taper_extrude;
use solidcore::Vec3;
use solidcore_ops::boolean::boolean;
use solidcore_ops::split::{split_faces, Tool};
use solidcore_ops::EdgeOverflow::{KeepEdges, RollPast};
use solidcore_ops::PointClass::{Inside, Outside};
use solidcore_ops::*;
use solidcore_record::brep::Surface;

/// A plane: its origin, x and y directions.
type Plane = [[f64; 3]; 3];

/// The prism of the polygon `pts` drawn in `plane`, `from` to `from + h` along the plane's normal.
fn prism_in(plane: Plane, pts: &[(f64, f64)], from: f64, h: f64) -> Body {
    let pts = pts.to_vec();
    built(move |k| {
        let [o, x, y] = plane.map(|v| Vec3::new(v[0], v[1], v[2]));
        let up = Vec3::new(
            x.y * y.z - x.z * y.y,
            x.z * y.x - x.x * y.z,
            x.x * y.y - x.y * y.x,
        );
        let o = o + up * from;
        let at = |(u, v): (f64, f64)| o + x * u + y * v;
        let mut curves = Vec::new();
        for (i, &p) in pts.iter().enumerate() {
            let q = pts[(i + 1) % pts.len()];
            curves.push(Curve::from(create_line_segment(at(p), at(q))?));
        }
        let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
        create_taper_extrude(k, &refs, h, 0.0, 3, false)
    })
}

/// A box: its low corner and its size. Each reaches into what it stands on or against, so that no two
/// faces only touch.
type Box3 = ([f64; 3], [f64; 3]);

const PLATE: [f64; 3] = [40., 30., 10.];
/// A step 3 high and 10 deep across the plate, its foot at y = 10.
const STEP: Box3 = ([0., 10., 5.], [40., 10., 8.]);
/// The same, 20 long.
const PAD: Box3 = ([10., 10., 5.], [20., 10., 8.]);

/// The union of `a` and `b`.
fn joined(a: Body, b: Body) -> Body {
    boolean(a, b, BooleanOp::Union).unwrap().unwrap()
}

/// `a` less the box `b`.
fn less(a: Body, (corner, size): Box3) -> Body {
    boolean(a, make_box(corner, size).unwrap(), BooleanOp::Subtract)
        .unwrap()
        .unwrap()
}

/// The box `plate` from the origin, with `boxes` joined to it in turn.
fn plate_with(plate: [f64; 3], boxes: &[Box3]) -> Body {
    let plate = make_box([0.; 3], plate).unwrap();
    boxes.iter().fold(plate, |b, &(corner, size)| {
        joined(b, make_box(corner, size).unwrap())
    })
}

/// A plate with a step from y = 10 to 20 across it, its outline drawn in x and z.
fn plate_with_outline(boxes: &[Box3], outline: &[(f64, f64)]) -> Body {
    let step = prism_in(
        [[0., 20., 0.], [1., 0., 0.], [0., 0., 1.]],
        outline,
        0.,
        10.,
    );
    joined(plate_with(PLATE, boxes), step)
}

/// A leg on the plate at `x`, `w` wide, and an arm 0.5 over the plate from it to the step's side: the
/// foot runs on under it.
fn bracket(x: f64, w: f64) -> [Box3; 2] {
    [([x, 2., 5.], [w, 2., 7.]), ([x, 3., 10.5], [w, 8., 1.5])]
}

/// `b` with its face at `at` split in two where `plane` meets it.
fn split_at(b: &Body, at: [f64; 3], [origin, u_axis, v_axis]: Plane) -> Body {
    let (_, order) = b.to_record().unwrap();
    let on = |&f: &usize| b.point_on_face(&order, f, at, 1e-6).unwrap().is_some();
    let face = (0..order.faces.len()).find(on).unwrap();
    let surface = Surface::Plane {
        origin,
        u_axis,
        v_axis,
    };
    let domain = [[-100., 100.]; 2];
    let split = split_faces(b, &order, &[face], &[Tool { surface, domain }]);
    let (split, more) = split.unwrap().unwrap();
    assert_eq!(more, [1]);
    split
}

/// `b` with its edge at `at` rounded `r`.
fn rounded(b: &Body, at: [f64; 3], r: f64) -> Body {
    let b = b.copy().unwrap();
    let edge = edge_at(&b, at);
    blend(&b, Blend::Round, &[edge], &[r], &[], Corners::Filled).unwrap();
    b
}

/// `b` with its edge at `pick` chamfered `d`: the body, and the volume taken off.
fn chamfered(b: &Body, pick: [f64; 3], d: f64, edge_overflow: EdgeOverflow) -> Result<(Body, f64)> {
    let b = b.copy().unwrap();
    let before = b.volume(1e-12).unwrap();
    let options = BlendOptions {
        edge_overflow,
        ..BlendOptions::default()
    };
    let edge = edge_at(&b, pick);
    let made = blend_with(
        &b,
        Blend::Chamfer,
        &[edge],
        &[d],
        &[],
        Corners::Filled,
        options,
    );
    let taken = before - b.volume(1e-12).unwrap();
    if made.is_err() {
        assert!(taken.abs() < 1e-12 * before, "refused, and {taken} taken");
    }
    made.map(|_| (b, taken))
}

/// Chamfers `b` keeping edges, `taken` of it, in one piece and with no note that the chamfer cuts past;
/// the points `stays` are left in it.
fn holds(what: &str, b: &Body, (pick, d): ([f64; 3], f64), taken: f64, stays: &[[f64; 3]]) {
    let cut_past = chamfers_cut_past();
    let (made, got) = chamfered(b, pick, d, KeepEdges).unwrap_or_else(|e| panic!("{what}: {e:?}"));
    let report = made.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{what}: {report}");
    assert_eq!(made.solid_count().unwrap(), 1, "{what}");
    assert!((got - taken).abs() < 2e-5, "{what}: {got} vs {taken}");
    for &p in stays {
        assert_eq!(made.classify_point(p).unwrap(), Inside, "{what}: {p:?}");
    }
    assert_eq!(chamfers_cut_past(), cut_past, "{what}");
}

/// The top edge of a pad 3 high on a plate 40 x 30 x 10, chamfered 4 (tangency-labs/solidcraft#46121).
/// Asked to keep edges it ends on the pad's foot, which meets the feet of the pad's ends in inside
/// corners: `4 * 3 / 2` of the section over the edge's length `L` goes, and the plate stays as it
/// was. Where the pad's two ends lean out by `t` together for each step in from the edge, the length
/// at `u` in is `L + t u`, which adds `t` times the integral of `(3 - 3 u / 4) u` over 0 to 4, `8 t`.
/// What stands against an end of the pad, or on the plate near it, keeps all its material. Rolled
/// past, the pad's chamfer takes `4 * 4 / 2` of the section, 1 deep into the plate, as before.
/// The last two are 4 high on a plate 50 x 36 x 12 and chamfered 5: `5 * 4 / 2` of the section.
#[test]
fn a_chamfer_wider_than_a_pad_keeps_the_foot_it_stands_on() {
    all_fixes();
    let rect =
        |x: [f64; 2], y: [f64; 2]| vec![(x[0], y[0]), (x[1], y[0]), (x[1], y[1]), (x[0], y[1])];
    let pad = || (rect([10., 30.], [10., 20.]), 13.);
    // its ends lean out by half of what they go in from y = 10
    let leaning = || (vec![(10., 10.), (30., 10.), (35., 20.), (5., 20.)], 13.);
    for (what, steps, pick, taken) in vec![
        ("a pad", vec![pad()], [20., 10.], 120.),
        ("its short side", vec![pad()], [10., 15.], 60.),
        (
            "a step that ends partway",
            vec![(rect([0., 25.], [10., 20.]), 13.)],
            [12.5, 10.],
            150.,
        ),
        (
            "ends that lean out",
            vec![leaning()],
            [20., 10.],
            6. * 20. + 8.,
        ),
        (
            "ends that lean one way",
            vec![leaning()],
            [7.5, 15.],
            6. * det::sqrt(125.),
        ),
        (
            "a lower step at its end",
            vec![pad(), (rect([30., 36.], [10., 20.]), 11.)],
            [20., 10.],
            120.,
        ),
        (
            "a taller block at its end",
            vec![pad(), (rect([30., 35.], [12., 20.]), 18.)],
            [20., 10.],
            120.,
        ),
        (
            "another pad 0.5 from its foot",
            vec![pad(), (rect([10., 30.], [4., 9.5]), 13.)],
            [20., 10.],
            120.,
        ),
        (
            "another pad 1 past its end",
            vec![
                (rect([2., 19.], [10., 20.]), 13.),
                (rect([20., 38.], [10., 20.]), 13.),
            ],
            [10.5, 10.],
            6. * 17.,
        ),
        (
            "a pad on a larger plate",
            vec![(rect([13., 37.], [12., 24.]), 16.)],
            [25., 12.],
            10. * 24.,
        ),
        (
            "a step that ends partway on a larger plate",
            vec![(rect([0., 31.], [12., 24.]), 16.)],
            [15.5, 12.],
            10. * 31.,
        ),
    ] {
        let (plate, d) = if what.ends_with("larger plate") {
            ([50., 36., 12.], 5.)
        } else {
            (PLATE, 4.)
        };
        // each from inside the plate, so that no step's bottom lies on a face of it
        let b = steps
            .iter()
            .fold(plate_with(plate, &[]), |b, (outline, top)| {
                let step = prism_in([[0.; 3], [1., 0., 0.], [0., 1., 0.]], outline, 5., top - 5.);
                joined(b, step)
            });
        // the first step's top
        holds(what, &b, ([pick[0], pick[1], steps[0].1], d), taken, &[]);
    }
    let pad = plate_with(PLATE, &[PAD]);
    for (overflow, taken, under_the_foot) in [(KeepEdges, 120., Inside), (RollPast, 160., Outside)]
    {
        let (made, got) = chamfered(&pad, [20., 10., 13.], 4., overflow).unwrap();
        assert!((got - taken).abs() < 2e-5, "{overflow:?}: {got}");
        let at = made.classify_point([20., 10.3, 9.6]).unwrap();
        assert_eq!(at, under_the_foot, "{overflow:?}");
    }
}

/// A step across the plate that is 3 high where its top edge is picked and lower past the edge's end: the
/// chamfer of 4 ends with its edge, `4 * 3 / 2` of the section over the edge's length. It went on
/// through the lower part, its foot being the same edge, and left a groove under it (#46121, found in
/// review). Where another edge on the same line stops the chamfer already, it ends square at its own
/// edge's end as before: beside a groove across the step at a slant, 1 deep, whose wall goes back
/// `u / 2` at `u` in from the edge, the groove had taken `u / 2` times what of the chamfer's depth
/// `3 - 3 u / 4` is in the topmost 1, over 0 to 4: 76 / 27. On a round plate an edge ends on the plate's
/// round side, where nothing but the part ends the chamfer.
#[test]
fn a_chamfer_keeping_a_step_s_foot_ends_with_its_edge_beside_a_lower_part() {
    all_fixes();
    let outlined = |outline: &[(f64, f64)]| plate_with_outline(&[], outline);
    let lower = outlined(&[
        (0., 5.),
        (40., 5.),
        (40., 11.5),
        (24., 11.5),
        (24., 13.),
        (0., 13.),
    ]);
    holds(
        "a lower part to the plate's side",
        &lower,
        ([12., 10., 13.], 4.),
        6. * 24.,
        &[[30., 10.5, 10.9], [24.5, 10.5, 10.9]],
    );
    let both = outlined(&[
        (0., 5.),
        (40., 5.),
        (40., 11.5),
        (25., 11.5),
        (25., 13.),
        (10., 13.),
        (10., 11.),
        (0., 11.),
    ]);
    holds(
        "lower parts at both ends",
        &both,
        ([17., 10., 13.], 4.),
        6. * 15.,
        &[[5., 10.5, 10.9], [30., 10.5, 10.9]],
    );
    let three = outlined(&[
        (0., 5.),
        (40., 5.),
        (40., 11.),
        (26., 11.),
        (26., 12.),
        (12., 12.),
        (12., 13.),
        (0., 13.),
    ]);
    holds(
        "two lower parts, one after the other",
        &three,
        ([6., 10., 13.], 4.),
        6. * 12.,
        &[[20., 10.5, 10.9], [30., 10.5, 10.9]],
    );
    let again = outlined(&[
        (0., 5.),
        (40., 5.),
        (40., 13.),
        (28., 13.),
        (28., 11.5),
        (12., 11.5),
        (12., 13.),
        (0., 13.),
    ]);
    holds(
        "a lower part, and the step as high again past it",
        &again,
        ([6., 10., 13.], 4.),
        6. * 12.,
        &[[20., 10.5, 10.9], [35., 10.5, 12.9]],
    );
    // the one end is stopped by the edge past the lower part, the other ends at its own face
    let between = outlined(&[
        (0., 5.),
        (40., 5.),
        (40., 11.5),
        (30., 11.5),
        (30., 13.),
        (26., 13.),
        (26., 11.5),
        (16., 11.5),
        (16., 13.),
        (0., 13.),
    ]);
    holds(
        "lower parts at both ends, as high again past one",
        &between,
        ([28., 10., 13.], 4.),
        6. * 4.,
        &[[20., 10.5, 10.9], [35., 10.5, 10.9], [8., 10.5, 12.9]],
    );
    let groove = [(24.5, 9.), (27.5, 9.), (21.5, 21.), (18.5, 21.)];
    let groove = prism_in([[0.; 3], [1., 0., 0.], [0., 1., 0.]], &groove, 12., 3.);
    let slanted = boolean(plate_with(PLATE, &[STEP]), groove, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    holds(
        "a slanted groove across the step",
        &slanted,
        ([5., 10., 13.], 4.),
        6. * 24. - 76. / 27.,
        &[[24.5, 10.5, 10.9]],
    );
    let round = |lower: bool| {
        let b = make_cylinder([0.; 3], 20., 13.).unwrap();
        let b = less(b, ([-30., -30., 10.], [60., 33., 9.]));
        if lower {
            less(b, ([4., -30., 11.5], [30., 60., 9.]))
        } else {
            b
        }
    };
    // at `u` in from the edge, y = 3 + u: from the round side to x = 4, or to the side again
    let n = 200_000;
    let over = |to: Option<f64>| -> f64 {
        let h = 4. / f64::from(n);
        let strip = |i: i32| {
            let u = (f64::from(i) + 0.5) * h;
            let half = det::sqrt(400. - (3. + u) * (3. + u));
            (3. - 0.75 * u) * (half + to.unwrap_or(half))
        };
        (0..n).map(strip).sum::<f64>() * h
    };
    for (what, lower, taken) in [
        ("a round plate", false, over(None)),
        (
            "a round plate, its step lower past x = 4",
            true,
            over(Some(4.)),
        ),
    ] {
        holds(what, &round(lower), ([0., 3., 13.], 4.), taken, &[]);
    }
    // the high part's end leans out by 1 for each 1 down: no such chamfer ends on it with a lower part
    // past it. It cuts past the foot, which is counted: `4 * 4 / 2` of the section over 24, and out
    // to the end, `s` below the edge `s` of it above the lower part and 1.5 from there on, each `4 - s`
    // wide
    let leaning = outlined(&[
        (0., 5.),
        (40., 5.),
        (40., 11.5),
        (25.5, 11.5),
        (24., 13.),
        (0., 13.),
    ]);
    let cut_past = chamfers_cut_past();
    let (_, got) = chamfered(&leaning, [12., 10., 13.], 4., KeepEdges).unwrap();
    let want = 8. * 24. + 3.375 + 4.6875;
    assert!((got - want).abs() < 2e-5, "an end that leans: {got}");
    assert_eq!(chamfers_cut_past(), cut_past + 1, "an end that leans");
}

/// What stands against the step's side keeps its material behind it, straight in from the side (#46291):
/// the side is taken whole along the edge, and it left a gap there and told nobody. Of the whole
/// chamfer, `d h / 2` of the section, an arm `w` wide that touches a side `h` high from `a` to `b`
/// over the foot keeps `w (d / h) (b^2 - a^2) / 2`.
///
/// The arm's own sides run on through the step's. So they do into a side that leans, its foot at (10,
/// 10) and its edge at (11, 13): `z` over the foot the chamfer's face to (15, 13) lies `4 z / 3` in from
/// the side, level, as on the upright one. An arm that comes askew goes on askew, and keeps as much.
///
/// A boss 2 x 2 on the top, 1 to 3 in from the edge, keeps `2 (3 * 2 - (3 / 4) (3^2 - 1^2) / 2)` = 6
/// under it as before; straight over the arm, 25 / 12 of that is the arm's too. An arm beside a
/// groove across the step's top counts as any other, and one past the groove not at all.
#[test]
fn a_chamfer_keeping_a_step_s_foot_stops_at_what_stands_against_its_side() {
    all_fixes();
    let at_step = |boxes: &[Box3]| plate_with(PLATE, &[&[STEP], boxes].concat());
    let grooved = |boxes: &[Box3]| {
        let b = less(at_step(&[]), ([24., 9., 12.], [3., 12., 2.]));
        boxes.iter().fold(b, |b, &(corner, size)| {
            joined(b, make_box(corner, size).unwrap())
        })
    };
    let [leg, arm] = bracket(16., 6.);
    let [leg_1, arm_1] = bracket(6., 4.);
    let [leg_2, arm_2] = bracket(20., 9.);
    let boss = |x: f64| ([x, 11., 12.5], [2., 2., 3.]);
    let leaning = {
        let side = [(10., 5.), (20., 5.), (20., 13.), (11., 13.), (10., 10.)];
        let step = prism_in([[0.; 3], [0., 1., 0.], [0., 0., 1.]], &side, 0., 40.);
        let arm = make_box([16., 3., 10.5], [6., 9., 1.5]).unwrap();
        joined(joined(plate_with(PLATE, &[leg]), step), arm)
    };
    // its sides run 1 along the step for each 2 towards it
    let askew = {
        let arm = [(12., 2.), (18., 2.), (22.5, 11.), (16.5, 11.)];
        let arm = prism_in([[0.; 3], [1., 0., 0.], [0., 1., 0.]], &arm, 10.5, 1.5);
        joined(at_step(&[([12., 1., 5.], [6., 2., 7.])]), arm)
    };
    let larger = [
        ([0., 24., 4.], [56., 14., 9.]),
        ([20., 10., 4.], [9., 3., 7.5]),
        ([20., 12., 9.], [9., 13., 2.5]),
    ];
    let behind = [19., 10.5, 11.];
    for (what, b, pick, d, taken, stays) in vec![
        (
            "a bracket",
            at_step(&[leg, arm]),
            [30., 10., 13.],
            4.,
            240. - 15.,
            vec![behind],
        ),
        (
            "a bracket, the chamfer hardly wider than the side",
            at_step(&[leg, arm]),
            [30., 10., 13.],
            3.01,
            180.6 - 11.2875,
            vec![[19., 10.1, 11.5]],
        ),
        (
            "a wider arm on a larger part",
            plate_with([56., 38., 8.], &larger),
            [45., 24., 13.],
            7.,
            980. - 70.875,
            vec![[24., 24.4, 10.]],
        ),
        (
            "two brackets",
            at_step(&[leg_1, arm_1, leg_2, arm_2]),
            [15., 10., 13.],
            4.,
            240. - 10. - 22.5,
            vec![[8., 10.5, 11.], [25., 10.5, 11.]],
        ),
        (
            "a bracket at the plate's side",
            at_step(&bracket(0., 6.)),
            [30., 10., 13.],
            4.,
            240. - 15.,
            vec![[3., 10.5, 11.]],
        ),
        (
            "an arm askew to the side",
            askew,
            [30., 10., 13.],
            4.,
            240. - 15.,
            vec![behind],
        ),
        (
            "a leaning side",
            leaning,
            [30., 11., 13.],
            4.,
            240. - 15.,
            vec![[19., 11.2, 11.]],
        ),
        (
            "a bracket beside a groove in the top",
            grooved(&bracket(12., 6.)),
            [5., 10., 13.],
            4.,
            6. * 24. - 15.,
            vec![[15., 10.5, 11.]],
        ),
        (
            "a bracket past the groove, and a boss on the top",
            grooved(&[&bracket(30., 6.)[..], &[boss(8.)]].concat()),
            [5., 10., 13.],
            4.,
            6. * 24. - 6.,
            vec![[9., 12., 12.5], [33., 10.5, 11.]],
        ),
        (
            "a bracket, and a boss straight over its arm",
            at_step(&[leg, arm, boss(18.)]),
            [5., 10., 13.],
            4.,
            240. - 15. - 6. + 25. / 12.,
            vec![behind, [19., 12., 12.5]],
        ),
    ] {
        holds(what, &b, (pick, d), taken, &stays);
    }
}

/// A bracket at a pad: the chamfer ends on the pad's foot (#46121) and stops at the arm (#46291).
#[test]
fn a_chamfer_keeping_a_pad_s_foot_stops_at_a_bracket() {
    all_fixes();
    let [leg, arm] = bracket(16., 6.);
    holds(
        "a bracket at a pad",
        &plate_with(PLATE, &[PAD, leg, arm]),
        ([25., 10., 13.], 4.),
        120. - 15.,
        &[[19., 10.5, 11.], [25., 10.3, 9.6]],
    );
}

/// An arm whose joint with the step's side is rounded: what lies straight behind the arm stays, or the
/// chamfer is refused and the body stays as it was. It is never cut away.
#[test]
fn a_chamfer_keeping_a_foot_leaves_no_gap_behind_a_rounded_joint() {
    all_fixes();
    let [leg, arm] = bracket(16., 6.);
    let top = [19., 10., 12.];
    let round = [[19., 10., 10.5], [16., 10., 11.25], [22., 10., 11.25], top];
    for (what, base, joint) in [
        ("a step, all round", STEP, &round[..]),
        ("a pad, all round", PAD, &round[..]),
        ("a step, on top", STEP, &[top][..]),
    ] {
        let b = plate_with(PLATE, &[base, leg, arm]);
        let edges: Vec<usize> = joint.iter().map(|&p| edge_at(&b, p)).collect();
        let radii = vec![0.3; edges.len()];
        blend(&b, Blend::Round, &edges, &radii, &[], Corners::Filled).unwrap();
        if let Ok((made, _)) = chamfered(&b, [28., 10., 13.], 4., KeepEdges) {
            let report = made.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{what}: {report}");
            assert_eq!(made.solid_count().unwrap(), 1, "{what}");
            let behind = made.classify_point([19., 10.5, 11.]).unwrap();
            assert_eq!(behind, Inside, "{what}");
        }
    }
}

/// Still refused, and the body left as it was: with Keep edges where a block stands on the foot itself or
/// the foot runs askew to the edge, and rolled past wherever something stands against the side.
#[test]
fn a_chamfer_that_cannot_keep_a_foot_beside_a_bracket_is_refused() {
    all_fixes();
    let [leg, arm] = bracket(16., 6.);
    let on_the_foot = plate_with(PLATE, &[PAD, ([16., 6., 5.], [6., 5., 7.])]);
    let at_step = plate_with(PLATE, &[STEP, leg, arm]);
    let at_pad = plate_with(PLATE, &[PAD, leg, arm]);
    let sloping = plate_with_outline(&[leg], &[(0., 5.), (40., 5.), (40., 12.5), (0., 13.)]);
    let sloping = joined(sloping, make_box(arm.0, arm.1).unwrap());
    for (what, b, pick, overflow) in [
        (
            "a block on a pad's foot",
            &on_the_foot,
            [25., 10., 13.],
            KeepEdges,
        ),
        (
            "a block on a pad's foot",
            &on_the_foot,
            [25., 10., 13.],
            RollPast,
        ),
        ("a bracket at a step", &at_step, [30., 10., 13.], RollPast),
        ("a bracket at a pad", &at_pad, [25., 10., 13.], RollPast),
        ("a sloping top", &sloping, [30., 10., 12.625], KeepEdges),
        ("a sloping top", &sloping, [30., 10., 12.625], RollPast),
    ] {
        let refused = chamfered(b, pick, 4., overflow).map(|(_, taken)| taken);
        assert!(
            matches!(
                refused,
                Err(Error::TooLarge { .. }
                    | Error::NoRoom
                    | Error::NoRoomBecause { .. }
                    | Error::BlendFailed { .. })
            ),
            "{what}, {overflow:?}: {refused:?}"
        );
    }
}

const X: [f64; 3] = [1., 0., 0.];
const Y: [f64; 3] = [0., 1., 0.];
const Z: [f64; 3] = [0., 0., 1.];

/// A chamfer wider than a flat face that goes on with no corner cuts past nothing, and no note is made.
/// A line that splits the plate's top or its side, straight or askew to the edge (from 1 to
/// 1 + 40 * 25 / 312 in from it), leaves it the `d^2 / 2` it takes without the line. Of a slot past the
/// line it takes as much less as lies within the slot, `10 (4 - 3)^2 / 2`.
///
/// Where the plate's side runs into a round of 7 under 3 of flat, the ball of radius 4 under the top
/// touches the round: its centre is 7 - 4 from the round's axis, 1 over it and so `sqrt(8)` beside it.
/// Where a step's side runs into a cove of 0.5 at its foot, the centre is 4 + 0.5 from the cove's axis,
/// 1.5 under it. Either way the arc from the flat side to the contact turns by `asin(1 / 3)`.
#[test]
fn a_chamfer_past_a_line_or_onto_a_round_cuts_past_nothing() {
    all_fixes();
    let plate = || make_box([0.; 3], PLATE).unwrap();
    let top = [20., 20., 10.];
    let line = |y: f64| [[0., y, 0.], X, Z];
    let level = |z: f64| [[0., 0., z], X, Y];
    let askew = [[0., 1., 0.], [312. / 313., 25. / 313., 0.], Z];
    let slotted = less(plate(), ([15., 3., 8.], [10., 4., 4.]));
    let high = plate_with(PLATE, &[([0., 10., 5.], [40., 10., 11.])]);
    // the area within the corners `pts`, in turn, and that between an arc of `r` and its chord
    let within = |pts: &[(f64, f64)]| {
        let next = pts.iter().cycle().skip(1);
        let sum: f64 = pts
            .iter()
            .zip(next)
            .map(|(p, q)| p.0 * q.1 - q.0 * p.1)
            .sum();
        sum.abs() / 2.
    };
    let beside_arc = |r: f64| r * r / 2. * (det::asin(1. / 3.) - 1. / 3.);
    let (c, g) = (8_f64.sqrt(), 18_f64.sqrt());
    let on_round = [
        (0., 10.),
        (7. - c, 10.),
        (7. - 7. * c / 3., 14. / 3.),
        (0., 7.),
    ];
    let on_cove = [
        (10., 13.),
        (9.5 + g, 13.),
        (9.5 + g / 9., 31. / 3.),
        (10., 10.5),
    ];
    let (edge, step) = ([20., 0., 10.], [20., 10., 13.]);
    for (what, b, pick, d, taken) in vec![
        (
            "a line on the top",
            split_at(&plate(), top, line(2.)),
            edge,
            4.,
            320.,
        ),
        (
            "two lines on the top",
            split_at(&split_at(&plate(), top, line(2.)), [20., 1., 10.], line(1.)),
            edge,
            4.,
            320.,
        ),
        (
            "a line on the side",
            split_at(&plate(), [20., 0., 5.], level(8.)),
            edge,
            4.,
            320.,
        ),
        (
            "a line askew",
            split_at(&plate(), top, askew),
            edge,
            4.5,
            405.,
        ),
        (
            "a slot past the line",
            split_at(&slotted, top, line(2.)),
            edge,
            4.,
            315.,
        ),
        (
            "a line on a step's side",
            split_at(&high, [20., 10., 12.], level(13.)),
            [20., 10., 16.],
            4.,
            320.,
        ),
        (
            "a round under the side",
            rounded(&plate(), [20., 0., 0.], 7.),
            edge,
            4.,
            40. * (within(&on_round) + beside_arc(7.)),
        ),
        (
            "a cove at a step's foot",
            rounded(&plate_with(PLATE, &[STEP]), [20., 10., 10.], 0.5),
            step,
            4.,
            40. * (within(&on_cove) - beside_arc(0.5)),
        ),
    ] {
        holds(what, &b, (pick, d), taken, &[]);
    }
}

/// A corner behind the line or the round is cut past, and the note is still made: the foot of a pad or a
/// step whose side a line splits halfway down, where the chamfer takes `4 * 4 / 2` of the section; the
/// sharp end of a round cut off before the chamfer ends on it; and the foot of a wall on the top, 4.1
/// from the edge, where the ball touches the top `7 - sqrt(8)` = 4.17 in.
#[test]
fn a_chamfer_past_a_line_or_onto_a_round_still_notes_a_corner_behind_it() {
    all_fixes();
    let halfway = |foot: Box3| {
        let half = [[0., 0., 11.5], X, Y];
        split_at(&plate_with(PLATE, &[foot]), [20., 10., 11.], half)
    };
    let round = |b: Body| rounded(&b, [20., 0., 0.], 7.);
    let below = ([-1., -1., -1.], [42., 32., 6.]);
    let cut_off = less(round(make_box([0.; 3], PLATE).unwrap()), below);
    let walled = round(plate_with(PLATE, &[([0., 4.1, 5.], [40., 25.9, 10.])]));
    for (what, b, pick, taken) in vec![
        ("a pad", halfway(PAD), [20., 10., 13.], Some(160.)),
        ("a step", halfway(STEP), [20., 10., 13.], Some(320.)),
        ("a round cut off", cut_off, [20., 0., 10.], None),
        ("a wall on the top", walled, [20., 0., 10.], None),
    ] {
        let cut_past = chamfers_cut_past();
        let (_, got) =
            chamfered(&b, pick, 4., KeepEdges).unwrap_or_else(|e| panic!("{what}: {e:?}"));
        if let Some(taken) = taken {
            assert!((got - taken).abs() < 2e-5, "{what}: {got} vs {taken}");
        }
        assert_eq!(chamfers_cut_past(), cut_past + 1, "{what}");
    }
}
