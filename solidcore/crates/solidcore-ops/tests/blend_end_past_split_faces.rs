//! A round or a chamfer on a plate's upright corner edge, wider than the distance to a line that
//! splits the faces beside it (SolidCraft #46261, on an unfolded sheet, whose bend lines are such
//! lines). The line is no edge of the shape: the blend takes off what it takes off the plate
//! without it.
//!
//! Where the line splits the wall and the top together it crosses their common edge in one vertex,
//! and the blend's contact line leaves the wall's near strip and the top's near piece there at once.
//! The blend's end then lies on two faces of the top. It was made on the near one alone, which left
//! the other uncut, and the trim leaked.
//!
//! An end on two faces has no cap of its own: the whole body cuts the round, which goes on past the
//! top as far as it was traced. What stands on the top there is not the round's to take.

#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)] // test helpers

#[path = "../../solidcore/tests/support/solidcraft_fixes.rs"]
mod solidcraft_fixes;

mod common;

use std::f64::consts::{FRAC_1_SQRT_2, PI};

use common::{edge_at, kernel_copy};
use solidcore_ops::boolean::boolean;
use solidcore_ops::split::{split_faces, Tool};
use solidcore_ops::{
    blend, make_box, make_cylinder, session, Blend, Body, BooleanOp, CheckLevel, Corners,
};
use solidcore_record::brep::Surface as RecordSurface;

/// The plate: the corner that is blended at the origin, its walls y = 0 and x = 0.
const PLATE: [f64; 3] = [40.0, 30.0, 5.0];
/// The blend's size, and so how far from the corner its contact lines are.
const SIZE: f64 = 8.0;

const TOP: [f64; 3] = [39.0, 29.0, 5.0];
/// The top's piece beside the wall x = 0, where a line has split the top.
const TOP_BESIDE_X0: [f64; 3] = [0.5, 29.0, 5.0];
const BOTTOM: [f64; 3] = [39.0, 29.0, 0.0];
const WALL_Y0: [f64; 3] = [39.0, 0.0, 2.5];
const WALL_X0: [f64; 3] = [0.0, 29.0, 2.5];

/// An upright plane through `through` along `along`, and a point on each face it splits.
struct Line<'a> {
    through: [f64; 2],
    along: [f64; 2],
    faces: &'a [[f64; 3]],
}

/// The line x = `x` across `faces`.
fn at_x(x: f64, faces: &[[f64; 3]]) -> Line<'_> {
    let (through, along) = ([x, 0.0], [0.0, 1.0]);
    Line {
        through,
        along,
        faces,
    }
}

/// The line y = `y` across `faces`.
fn at_y(y: f64, faces: &[[f64; 3]]) -> Line<'_> {
    let (through, along) = ([0.0, y], [1.0, 0.0]);
    Line {
        through,
        along,
        faces,
    }
}

/// `body` with its faces split along `lines`, one after the other.
fn split(mut body: Body, lines: &[Line<'_>]) -> Body {
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    for line in lines {
        let (_, order) = body.to_record().unwrap();
        let faces: Vec<usize> = line
            .faces
            .iter()
            .map(|&p| body.face_at(&order, p, 1e-6).unwrap().unwrap())
            .collect();
        let tool = Tool {
            surface: RecordSurface::Plane {
                origin: [line.through[0], line.through[1], 0.0],
                u_axis: [line.along[0], line.along[1], 0.0],
                v_axis: [0.0, 0.0, 1.0],
            },
            domain: [[-100.0, 100.0], [-100.0, 100.0]],
        };
        let (parted, made) = split_faces(&body, &order, &faces, &[tool])
            .unwrap()
            .unwrap();
        assert!(made.iter().all(|&n| n == 1), "{made:?}");
        body = parted;
    }
    body
}

fn faces(body: &Body) -> usize {
    kernel_copy(body).1.face_list().len()
}

/// `body` blended in one go along the upright edges at `corners`: valid, and `taken` off it at
/// each. The faces it has then.
fn blended(body: &Body, kind: Blend, corners: &[[f64; 2]], taken: f64, what: &str) -> usize {
    let on_edges: Vec<[f64; 3]> = corners
        .iter()
        .map(|&[x, y]| [x, y, PLATE[2] / 2.0])
        .collect();
    blended_along(body, kind, &on_edges, taken, what)
}

/// The same along the edges through the points `on_edges`.
fn blended_along(body: &Body, kind: Blend, on_edges: &[[f64; 3]], taken: f64, what: &str) -> usize {
    let before = body.volume(1e-9).unwrap();
    let edges: Vec<usize> = on_edges.iter().map(|&p| edge_at(body, p)).collect();
    blend(body, kind, &edges, &[SIZE], &[], Corners::Filled)
        .unwrap_or_else(|e| panic!("{what}: {e:?}"));
    let report = body.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{what}: {report}");
    let (got, want) = (
        before - body.volume(1e-9).unwrap(),
        taken * on_edges.len() as f64,
    );
    assert!((got - want).abs() < 1e-5, "{what}: takes {got}, not {want}");
    faces(body)
}

/// What a round and a chamfer of [`SIZE`] take off a right-angled upright edge.
fn round_and_chamfer() -> [(Blend, f64); 2] {
    let square = SIZE * SIZE * PLATE[2];
    [
        (Blend::Round, square * (1.0 - PI / 4.0)),
        (Blend::Chamfer, square / 2.0),
    ]
}

/// Lines that split a wall together with the top, the bottom or both, nearer the corner than the
/// blend reaches: one, two, one on each wall, and one across the corner's tip, which splits both
/// walls. The blend adds its one face and takes off each strip of a wall and each piece of the
/// top or bottom that lies wholly under it.
#[test]
fn a_corner_is_blended_past_a_line_that_splits_a_wall_and_the_top_together() {
    let tip = |faces| Line {
        through: [4.0, 0.0],
        along: [-FRAC_1_SQRT_2, FRAC_1_SQRT_2],
        faces,
    };
    let cases: [(&str, Vec<Line<'_>>, [usize; 2]); 8] = [
        ("one, top", vec![at_x(3.0, &[TOP, WALL_Y0])], [8, 8]),
        ("one, bottom", vec![at_x(3.0, &[BOTTOM, WALL_Y0])], [8, 8]),
        (
            "one, both",
            vec![at_x(3.0, &[TOP, BOTTOM, WALL_Y0])],
            [9, 9],
        ),
        (
            "one on the other wall",
            vec![at_y(3.0, &[TOP, BOTTOM, WALL_X0])],
            [9, 9],
        ),
        (
            "two",
            vec![
                at_x(2.0, &[TOP, BOTTOM, WALL_Y0]),
                at_x(5.0, &[TOP, BOTTOM, WALL_Y0]),
            ],
            [11, 11],
        ),
        // (the top's piece at the corner, 3 by 3: the chamfer's line x + y = 8 passes outside it)
        (
            "one on each wall",
            vec![
                at_x(3.0, &[TOP, WALL_Y0]),
                at_y(3.0, &[TOP, TOP_BESIDE_X0, WALL_X0]),
            ],
            [10, 9],
        ),
        // (the round's nearest point to the corner has x + y = (2 - √2) 8 = 4.69)
        (
            "across the tip, top",
            vec![tip(&[TOP, WALL_Y0, WALL_X0])],
            [7, 7],
        ),
        (
            "across the tip, both",
            vec![tip(&[TOP, BOTTOM, WALL_Y0, WALL_X0])],
            [7, 7],
        ),
    ];
    for (name, lines, left) in cases {
        for ((kind, taken), left) in round_and_chamfer().into_iter().zip(left) {
            let what = format!("{name}, {kind:?}");
            let body = split(make_box([0.0; 3], PLATE).unwrap(), &lines);
            let got = blended(&body, kind, &[[0.0; 2]], taken, &what);
            assert_eq!(got, left, "{what}");
        }
    }
}

/// The same where the top or the wall runs on from the line into a round instead of flat, as they do
/// at a bend of a folded sheet: a plate 23 long with its far top edge or its far upright edge
/// rounded 20, which leaves 3 flat. With and without the line across the other faces the blend
/// takes off the same. By hand that is the integral over x from 0 to 8 of g(x) h(x) on the round
/// top, where g is 8 - √(64 - (8 - x)²) for the round and 8 - x for the chamfer, and h the plate's
/// height, 25 up to x = 3 and 5 + √(400 - (x - 3)²) past it. On the round wall the ball touches
/// x = 0 and the cylinder, its centre 12 from the cylinder's axis.
#[test]
fn a_corner_is_blended_past_a_line_where_the_top_or_the_wall_runs_on_round() {
    let wall = [[1.0, 0.0, 2.5]];
    let caps = [[1.0, 15.0, 5.0], [1.0, 15.0, 0.0]];
    // height, the edge rounded first, the faces split at x = 3, what the round and the chamfer
    // take off, and the faces left without the line and with it
    let cases = [
        (
            "the top",
            25.0,
            [23.0, 15.0, 25.0],
            &wall[..],
            [343.194_463_5, 798.689_639_0],
            [8, 8],
        ),
        (
            "the wall",
            5.0,
            [23.0, 0.0, 2.5],
            &caps[..],
            [109.694_366_9, 284.336_353_3],
            [7, 9],
        ),
    ];
    for (name, high, round_at, across, taken, left) in cases {
        for (lines, left) in [vec![], vec![at_x(3.0, across)]].iter().zip(left) {
            for ((kind, _), taken) in round_and_chamfer().into_iter().zip(taken) {
                let what = format!("{name}, {} lines, {kind:?}", lines.len());
                let body = split(make_box([0.0; 3], [23.0, 30.0, high]).unwrap(), &[]);
                let far = edge_at(&body, round_at);
                blend(&body, Blend::Round, &[far], &[20.0], &[], Corners::Filled).unwrap();
                let body = split(body, lines);
                let got = blended(&body, kind, &[[0.0; 2]], taken, &what);
                assert_eq!(got, left, "{what}");
            }
        }
    }
}

/// Both corners of a wall in one blend, each past a line of its own.
#[test]
fn two_corners_are_blended_together_past_lines_that_split_their_wall_and_the_top() {
    for (kind, taken) in round_and_chamfer() {
        let what = format!("{kind:?}");
        let all = [TOP, BOTTOM, WALL_Y0];
        let lines = [at_x(3.0, &all), at_x(36.0, &all)];
        let body = split(make_box([0.0; 3], PLATE).unwrap(), &lines);
        let got = blended(&body, kind, &[[0.0; 2], [PLATE[0], 0.0]], taken, &what);
        assert_eq!(got, 12, "{what}");
    }
}

/// The plate laid on its side, its wall y = 0 down, and turned askew: it is blended past a line or
/// two as it is upright.
#[test]
fn a_plate_lying_down_or_askew_is_blended_past_a_line_as_an_upright_one() {
    // the images of x, y and z, and of the origin
    let places = [
        (
            "lying down",
            [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, -1.0, 0.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        ),
        (
            "askew",
            [
                [2.0 / 3.0, -1.0 / 3.0, 2.0 / 3.0, 0.0],
                [2.0 / 3.0, 2.0 / 3.0, -1.0 / 3.0, 0.0],
                [-1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0, 0.0],
                [11.0, -7.0, 5.0, 1.0],
            ],
        ),
    ];
    let all = [TOP, BOTTOM, WALL_Y0];
    let lines = [
        ("one", vec![at_x(3.0, &all)], 9),
        ("two", vec![at_x(2.0, &all), at_x(5.0, &all)], 11),
    ];
    for (place, to) in places {
        // (the corner's edge, half way up)
        let on_edge = [0, 1, 2].map(|i| to[2][i] * PLATE[2] / 2.0 + to[3][i]);
        for (name, lines, left) in &lines {
            for (kind, taken) in round_and_chamfer() {
                let what = format!("{place}, {name}, {kind:?}");
                let body = split(make_box([0.0; 3], PLATE).unwrap(), lines);
                body.transform(&to).unwrap();
                let got = blended_along(&body, kind, &[on_edge], taken, &what);
                assert_eq!(got, *left, "{what}");
            }
        }
    }
}

/// What was built before is as it was: a line that splits one face alone, one the blend ends on
/// exactly or does not reach, and two that cross the edge at two places.
#[test]
fn lines_that_split_one_face_at_a_time_or_lie_past_the_blend_leave_it_as_it_was() {
    let cases: [(&str, Vec<Line<'_>>, usize); 5] = [
        ("top alone", vec![at_x(3.0, &[TOP])], 8),
        ("wall alone", vec![at_x(3.0, &[WALL_Y0])], 7),
        // (the strip up to the line is the blend's own width)
        ("at its end", vec![at_x(SIZE, &[TOP, BOTTOM, WALL_Y0])], 9),
        ("past it", vec![at_x(12.0, &[TOP, BOTTOM, WALL_Y0])], 10),
        (
            "the top nearer",
            vec![at_x(3.0, &[TOP]), at_x(3.5, &[WALL_Y0])],
            8,
        ),
    ];
    for (name, lines, left) in cases {
        for (kind, taken) in round_and_chamfer() {
            let what = format!("{name}, {kind:?}");
            let body = split(make_box([0.0; 3], PLATE).unwrap(), &lines);
            let got = blended(&body, kind, &[[0.0; 2]], taken, &what);
            assert_eq!(got, left, "{what}");
        }
    }
}

/// A pin, a hole or a rib on the top, over the edge of what the round takes off.
enum On {
    /// A pin 1.8 across at (4.5, 1.2), this high.
    Pin(f64),
    /// A hole 1.8 across there, 2 deep.
    Hole,
    /// A rib 1 wide and 1 high from x = 4, flush with the wall y = 0.
    Rib,
}

/// The plate with `on` made on its top, split along `lines`.
fn plate_with(on: &On, lines: &[Line<'_>]) -> Body {
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let (tool, op) = match *on {
        On::Pin(high) => (
            make_cylinder([4.5, 1.2, PLATE[2]], 0.9, high),
            BooleanOp::Union,
        ),
        On::Hole => (
            make_cylinder([4.5, 1.2, PLATE[2] - 2.0], 0.9, 4.0),
            BooleanOp::Subtract,
        ),
        On::Rib => (
            make_box([4.0, 0.0, PLATE[2]], [1.0, 12.0, 1.0]),
            BooleanOp::Union,
        ),
    };
    let plate = make_box([0.0; 3], PLATE).unwrap();
    split(boolean(plate, tool.unwrap(), op).unwrap().unwrap(), lines)
}

/// The places the plate is blended in: the images of x, y and z, and of the origin. Askew no
/// direction of the plate is near an axis, and a traced round goes on farther past its end.
fn upright_and_askew() -> [(&'static str, [[f64; 4]; 4]); 2] {
    let unit = |[x, y, z]: [f64; 3]| {
        let long = (x * x + y * y + z * z).sqrt();
        [x / long, y / long, z / long]
    };
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let x = unit([2.0, 1.0, 0.5]);
    let z = unit(cross(x, [-0.3, 1.0, 0.7]));
    let row = |[x, y, z]: [f64; 3], w| [x, y, z, w];
    [
        (
            "upright",
            [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        ),
        (
            "askew",
            [
                row(x, 0.0),
                row(cross(z, x), 0.0),
                row(z, 0.0),
                row([11.0, -7.0, 5.0], 1.0),
            ],
        ),
    ]
}

/// Where the corner's edge is half way up once the plate is moved by `to`.
fn corner_edge(to: &[[f64; 4]; 4]) -> [f64; 3] {
    [0, 1, 2].map(|i| to[2][i] * PLATE[2] / 2.0 + to[3][i])
}

/// A pin that stands partly on what the round takes off is left whole, standing out over the round,
/// where a line splits the top alone as where none does. The round that ends on both pieces of the
/// top runs on past them, and cut the pin as far up as it went, 0.68 mm³ for each millimetre: one 1
/// high, and one 4 high askew. Without the line the round ends on the one top.
#[test]
fn a_pin_on_a_top_split_by_a_line_is_left_whole() {
    let [(round, taken), _] = round_and_chamfer();
    for (place, to) in upright_and_askew() {
        for high in [1.0, 4.0] {
            for lines in [vec![], vec![at_x(3.0, &[TOP])]] {
                let what = format!("{place}, a pin {high} high, {} lines", lines.len());
                let body = plate_with(&On::Pin(high), &lines);
                body.transform(&to).unwrap();
                blended_along(&body, round, &[corner_edge(&to)], taken, &what);
            }
        }
    }
}

/// Past a line that splits the wall and the top together nothing builds the round beside such a pin
/// yet. It is refused, and the plate left as it was, never built with a part of the pin gone: the
/// line square to the wall, which refused it before too, and one leaning 30 degrees, which cut the
/// pin.
#[test]
fn a_pin_beside_a_line_that_splits_the_wall_and_the_top_is_never_cut() {
    let all = [TOP, BOTTOM, WALL_Y0];
    let lean = || Line {
        through: [3.0, 0.0],
        along: [-0.5, 3.0_f64.sqrt() / 2.0],
        faces: &all,
    };
    for (place, to) in upright_and_askew() {
        for high in [1.0, 4.0] {
            for (name, line) in [("square", at_x(3.0, &all)), ("leaning", lean())] {
                let what = format!("{place}, a pin {high} high, a {name} line");
                let body = plate_with(&On::Pin(high), &[line]);
                body.transform(&to).unwrap();
                let before = body.volume(1e-9).unwrap();
                let edge = edge_at(&body, corner_edge(&to));
                let built = blend(&body, Blend::Round, &[edge], &[SIZE], &[], Corners::Filled);
                let gone = before - body.volume(1e-9).unwrap();
                assert!(built.is_err(), "{what}: builds, and takes {gone}");
                assert!(gone.abs() < 1e-9, "{what}: refused, and takes {gone}");
            }
        }
    }
}

/// What does not stand on the top is taken as it was. A hole is no longer there to take. The wall
/// runs on up the end of a rib that is flush with it, and so does the round, which takes the rib's
/// end over its own footprint.
#[test]
fn a_hole_or_a_rib_flush_with_the_wall_is_rounded_over_as_before() {
    // the area between the walls and the round, over x from `from` to `to` and y from low to high
    let under = |from: f64, to: f64, span: &dyn Fn(f64) -> [f64; 2]| {
        let pieces = 20_000;
        let step = (to - from) / f64::from(pieces);
        (0..pieces)
            .map(|i| {
                let x = from + (f64::from(i) + 0.5) * step;
                let round = SIZE - (SIZE * SIZE - (SIZE - x) * (SIZE - x)).sqrt();
                let [low, high] = span(x);
                (round.min(high) - low).max(0.0) * step
            })
            .sum::<f64>()
    };
    let hole = under(3.6, 5.4, &|x| {
        let half = (0.81 - (x - 4.5) * (x - 4.5)).max(0.0).sqrt();
        [1.2 - half, 1.2 + half]
    });
    let rib = under(4.0, 5.0, &|_| [0.0, 12.0]);
    let [(round, taken), _] = round_and_chamfer();
    for (name, on, taken) in [
        ("a hole", On::Hole, taken - 2.0 * hole),
        ("a rib", On::Rib, taken + rib),
    ] {
        let body = plate_with(&on, &[at_x(3.0, &[TOP])]);
        blended(&body, round, &[[0.0; 2]], taken, name);
    }
}
