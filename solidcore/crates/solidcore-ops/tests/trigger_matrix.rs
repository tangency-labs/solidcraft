//! The trigger matrix: each recurring edge-case trigger, built from primitives, run through every
//! operation, with what each one does pinned.
//!
//! Most of the kernel's edge-case fixes answer one of a few questions (where the seam goes, whether
//! a point is a pole, whether two things are one given their tolerances, which way tangent faces
//! turn, what happens past the end, whether a decision is proved or sampled), and the same trigger
//! was usually found and fixed one operation at a time: a notch at a seam reached fillet, chamfer,
//! cut, shell and Offset Face as separate issues. This file runs every trigger through every
//! operation at once, so a fix in one operation shows what it does to the others, and a shared fix
//! (a seam moved at one place) proves it changes no cell for the worse
//! (`docs/edge-case-questions.md`).
//!
//! Each cell is one of:
//! - `pass`: the operation built a body the full check passes, with the solid count and a volume
//!   that moved the way the operation moves it (a cut removes at most its tool, a join adds at most
//!   its tool, a round or chamfer changes less than a tenth, an outward Offset Face adds, a shell
//!   removes); a body far from the origin also matches the same operation at the origin;
//! - `refused:<Error variant>`: a typed refusal;
//! - `status`: a bare kernel status ([`Error::Status`]), no reason;
//! - `wrong`: built, but the check, the solid count or the volume says the body is not the
//!   operation's;
//! - `crash`: a panic;
//! - `hang`: no answer within [`CELL_LIMIT`];
//! - `n/a`: the operation has no meaning for the trigger (Extend takes sheets; a trigger with no
//!   sheet form has no Extend cell).
//!
//! [`EXPECTED`] pins every cell. A cell that moves either way fails the test with the whole table,
//! so a better cell is pinned with the change that made it and a worse one is seen before it
//! lands. A cell that is not `pass` (and not an expected refusal) has a solidcore issue, named
//! beside it.
//!
//! `TRIGGER_MATRIX_PRINT=1` prints the table even when it matches.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::float_arithmetic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_methods
)]

use std::fmt::Write as _;
use std::sync::mpsc;
use std::time::Duration;

use solidcore::kernel::UpstreamFixes;
use solidcore_ops::boolean::boolean;
use solidcore_ops::extend::{extend_sheet, Continuation};
use solidcore_ops::sweep::{loft, Curve};
use solidcore_ops::{
    blend, draft, make_box, make_cylinder, make_sphere, offset_faces, pick, session, shell, Blend,
    Body, BooleanOp, CheckLevel, Corners, Error,
};

/// How long one cell may run before it is a hang.
const CELL_LIMIT: Duration = Duration::from_secs(120);

/// How far a body is moved for the far-from-origin trigger: 2 m, past the boolean's
/// shift-to-origin threshold.
const FAR: f64 = 2000.0;

/// The operations, in the table's column order.
const OPS: [&str; 8] = [
    "fillet", "chamfer", "cut", "join", "shell", "offset", "draft", "extend",
];

/// The triggers, in the table's row order.
const TRIGGERS: [&str; 7] = [
    "notch_at_seam",
    "hole_hair_off_seam",
    "pole_on_rim",
    "tangent_chain_to_pole",
    "far_from_origin",
    "coincident_flush",
    "short_edge_sliver",
];

/// Every cell's outcome, row by row (trigger), in [`OPS`] order.
///
/// The cells that are not a pass, and why:
/// - `notch_at_seam` x extend: `TooFar` is right: the 350 degree band extended 3 would run over its
///   own start, 10 degrees (about 1.745) past its end.
/// - `hole_hair_off_seam`: fillet and chamfer `NoRoom` (solidcore#3474), shell invalid
///   (solidcore#3475), Offset Face and draft `SeamOpened` (solidcore#3476, #3477); the same hole a
///   quarter turn from the seam passes every one.
/// - `pole_on_rim`: Offset Face `EdgeVanishes` (solidcore#3478), draft `NotManifoldSolid`
///   (solidcore#3479); with the poles off the rim both pass.
/// - `tangent_chain_to_pole`: Offset Face and draft `ReachUncertified` (solidcore#3480), poles or
///   not.
/// - `short_edge_sliver` x draft: `EdgeVanishes` is right: the drafted face leans 0.52 in at its
///   top, past the 0.02 ledge, which vanishes.
const EXPECTED: [(&str, [&str; 8]); 7] = [
    (
        "notch_at_seam",
        [
            "pass",
            "pass",
            "pass",
            "pass",
            "pass",
            "pass",
            "pass",
            "refused:TooFar",
        ],
    ),
    (
        "hole_hair_off_seam",
        [
            "refused:NoRoom",
            "refused:NoRoom",
            "pass",
            "pass",
            "refused:NotSolidBecause",
            "refused:OffsetRefused",
            "refused:OffsetRefused",
            "n/a",
        ],
    ),
    (
        "pole_on_rim",
        [
            "pass",
            "pass",
            "pass",
            "pass",
            "pass",
            "refused:OffsetRefused",
            "refused:OffsetRefused",
            "n/a",
        ],
    ),
    (
        "tangent_chain_to_pole",
        [
            "pass",
            "pass",
            "pass",
            "pass",
            "pass",
            "refused:OffsetRefused",
            "refused:OffsetRefused",
            "n/a",
        ],
    ),
    (
        "far_from_origin",
        [
            "pass", "pass", "pass", "pass", "pass", "pass", "pass", "pass",
        ],
    ),
    (
        "coincident_flush",
        [
            "pass", "pass", "pass", "pass", "pass", "pass", "pass", "n/a",
        ],
    ),
    (
        "short_edge_sliver",
        [
            "pass",
            "pass",
            "pass",
            "pass",
            "pass",
            "pass",
            "refused:OffsetRefused",
            "pass",
        ],
    ),
];

/// One trigger's body and what each operation is asked to do on it.
struct Trigger {
    body: Body,
    /// Points on the edges the fillet and chamfer take.
    edges: Vec<[f64; 3]>,
    /// The fillet's radius, and the chamfer's distance.
    size: f64,
    /// The tool the cut takes away.
    cut: Body,
    /// The tool the join adds.
    join: Body,
    /// A point on the face the shell opens.
    open: [f64; 3],
    /// A point on the face Offset Face moves out.
    offset: [f64; 3],
    /// A point on the face the draft leans, its neutral plane's origin and normal (the pull).
    draft: ([f64; 3], [f64; 3], [f64; 3]),
    /// The sheet Extend takes, a point on the edge it extends and how far; `None`: no sheet form.
    sheet: Option<(Body, [f64; 3], f64)>,
}

/// The cylinder of `radius` and `length` about +x from `start`.
fn x_cylinder(start: [f64; 3], radius: f64, length: f64) -> Body {
    let c = make_cylinder([0.0; 3], radius, length).unwrap();
    // z goes to +x, x to -z (a rotation: determinant +1), then moved to `start`
    c.transform(&[
        [0.0, 0.0, -1.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [1.0, 0.0, 0.0, 0.0],
        [start[0], start[1], start[2], 1.0],
    ])
    .unwrap();
    c
}

fn cut(a: Body, b: Body) -> Body {
    boolean(a, b, BooleanOp::Subtract).unwrap().unwrap()
}

fn join(a: Body, b: Body) -> Body {
    boolean(a, b, BooleanOp::Union).unwrap().unwrap()
}

fn line(start: [f64; 3], end: [f64; 3]) -> Curve {
    Curve::Line { start, end }
}

/// The arc of `radius` about +z through `c`, from angle `start` to `end` (radians).
fn arc(c: [f64; 3], radius: f64, start: f64, end: f64) -> Curve {
    Curve::Arc {
        center: c,
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius,
        start,
        end,
    }
}

/// The ruled sheet between two sections.
fn sheet(a: Curve, b: Curve) -> Body {
    loft(&[vec![a], vec![b]], 1, false).unwrap()
}

/// A cylinder of radius 10 and height 20 at the origin; its seam is the line at +x (y = 0).
fn seam_cylinder() -> Body {
    make_cylinder([0.0; 3], 10.0, 20.0).unwrap()
}

/// The x of the cylinder of radius 10 at `y`.
fn on_cylinder(y: f64) -> f64 {
    (100.0 - y * y).sqrt()
}

fn trigger(name: &str) -> Trigger {
    match name {
        // A 4 x 4 notch cut into the cylinder's top rim across its seam: the notch's floor meets
        // the cylinder in an arc the seam crosses. Fillet and chamfer take the arc and the two
        // walls' edges on the cylinder; the cut is a slot across the seam below, the join a boss
        // across it; the shell opens the top, Offset Face and the draft move the cylinder face.
        "notch_at_seam" => {
            let x = on_cylinder(2.0);
            Trigger {
                body: cut(
                    seam_cylinder(),
                    make_box([8.0, -2.0, 15.0], [4.0, 4.0, 6.0]).unwrap(),
                ),
                // the floor arc off the seam line itself, which crosses it at y = 0
                edges: vec![
                    [on_cylinder(1.0), 1.0, 15.0],
                    [x, 2.0, 17.5],
                    [x, -2.0, 17.5],
                ],
                size: 0.5,
                cut: make_box([7.0, -1.0, 5.0], [5.0, 2.0, 4.0]).unwrap(),
                join: make_box([9.0, -1.0, 2.0], [3.0, 2.0, 6.0]).unwrap(),
                open: [0.0, 0.0, 20.0],
                offset: [-10.0, 0.0, 10.0],
                draft: ([-10.0, 0.0, 10.0], [0.0; 3], [0.0, 0.0, 1.0]),
                // a 350 degree band extended 3 along its end: past the full turn, where it meets
                // its own start
                sheet: Some((
                    sheet(
                        arc([0.0; 3], 10.0, 0.0, 350.0_f64.to_radians()),
                        arc([0.0, 0.0, 10.0], 10.0, 0.0, 350.0_f64.to_radians()),
                    ),
                    [
                        10.0 * 350.0_f64.to_radians().cos(),
                        10.0 * 350.0_f64.to_radians().sin(),
                        5.0,
                    ],
                    3.0,
                )),
            }
        }
        // A blind radial hole of radius 2 whose wall passes 1e-5 from the cylinder's seam line.
        "hole_hair_off_seam" => {
            let off = 2.0 + 1e-5;
            Trigger {
                body: cut(seam_cylinder(), x_cylinder([6.0, off, 10.0], 2.0, 8.0)),
                // the hole's mouth, at its top
                edges: vec![[on_cylinder(off), off, 12.0]],
                size: 0.3,
                cut: make_box([8.0, -1.0, 14.0], [3.0, 2.0, 2.0]).unwrap(),
                join: make_box([9.5, -0.5, 2.0], [2.0, 1.0, 3.0]).unwrap(),
                open: [0.0, 0.0, 20.0],
                offset: [-10.0, 0.0, 10.0],
                draft: ([-10.0, 0.0, 10.0], [0.0; 3], [0.0, 0.0, 1.0]),
                sheet: None,
            }
        }
        // A half ball (x >= 0): the rim where the flat face meets the sphere is a great circle
        // through both poles.
        "pole_on_rim" => Trigger {
            body: cut(
                make_sphere([0.0; 3], 10.0).unwrap(),
                make_box([-11.0, -11.0, -11.0], [11.0, 22.0, 22.0]).unwrap(),
            ),
            // the rim, on both sides of the poles (one edge or two)
            edges: vec![[0.0, -6.0, 8.0], [0.0, 6.0, -8.0]],
            size: 1.0,
            cut: make_cylinder([1.0, 0.0, 5.0], 1.5, 10.0).unwrap(),
            join: make_cylinder([3.0, 0.0, 7.0], 2.0, 6.0).unwrap(),
            open: [0.0, 1.0, 1.0],
            offset: [0.0, 1.0, 1.0],
            draft: ([0.0, 1.0, 1.0], [0.0; 3], [0.0, 0.0, 1.0]),
            sheet: None,
        },
        // A pin of radius 5 with a ball end, halved along y = 0: the flat face's outline runs up
        // a line, tangent into the ball's arc over its pole and down the other line.
        "tangent_chain_to_pole" => {
            let s = 5.0 * std::f64::consts::FRAC_1_SQRT_2;
            Trigger {
                body: cut(
                    join(
                        make_cylinder([0.0; 3], 5.0, 10.0).unwrap(),
                        make_sphere([0.0, 0.0, 10.0], 5.0).unwrap(),
                    ),
                    make_box([-6.0, -6.0, -1.0], [12.0, 6.0, 17.0]).unwrap(),
                ),
                edges: vec![[5.0, 0.0, 5.0], [s, 0.0, 10.0 + s], [-5.0, 0.0, 5.0]],
                size: 1.0,
                cut: make_box([-1.0, -1.0, 13.0], [2.0, 7.0, 3.0]).unwrap(),
                join: make_cylinder([0.0, 2.0, 12.0], 1.0, 5.0).unwrap(),
                open: [0.0, 0.0, 5.0],
                offset: [0.0, s, 10.0 + s],
                draft: ([0.0, 0.0, 5.0], [0.0; 3], [0.0, 0.0, 1.0]),
                sheet: None,
            }
        }
        // A 30 x 20 x 10 block with a through hole of radius 3, 2 m from the origin.
        "far_from_origin" => far_from_origin(FAR),
        // A 30 x 20 x 10 block with a 10 x 20 x 5 block on top, flush with its front and back:
        // the two front faces and the two back faces are one plane.
        "coincident_flush" => Trigger {
            body: join(
                make_box([0.0; 3], [30.0, 20.0, 10.0]).unwrap(),
                make_box([10.0, 0.0, 10.0], [10.0, 20.0, 5.0]).unwrap(),
            ),
            // the two concave edges at the raised block's foot, which end on the merged faces
            edges: vec![[10.0, 10.0, 10.0], [20.0, 10.0, 10.0]],
            size: 1.0,
            // flush with the left, front, back and top faces
            cut: make_box([0.0, 0.0, 5.0], [5.0, 20.0, 5.0]).unwrap(),
            // flush with the raised block's right face, the front, back and its top
            join: make_box([20.0, 0.0, 10.0], [5.0, 20.0, 5.0]).unwrap(),
            open: [15.0, 10.0, 0.0],
            offset: [15.0, 10.0, 15.0],
            draft: ([25.0, 0.0, 5.0], [0.0; 3], [0.0, 0.0, 1.0]),
            sheet: None,
        },
        // A 30 x 20 x 10 block with a 0.02 x 0.02 strip taken off its top right edge: two faces
        // 0.02 wide and four edges 0.02 long.
        "short_edge_sliver" => Trigger {
            body: cut(
                make_box([0.0; 3], [30.0, 20.0, 10.0]).unwrap(),
                make_box([29.98, -1.0, 9.98], [1.0, 22.0, 1.0]).unwrap(),
            ),
            edges: vec![[30.0, 0.0, 5.0], [30.0, 20.0, 5.0]],
            size: 1.0,
            cut: make_cylinder([27.0, 10.0, -1.0], 2.5, 12.0).unwrap(),
            join: make_box([29.99, 5.0, 9.0], [3.0, 5.0, 2.0]).unwrap(),
            open: [15.0, 10.0, 0.0],
            offset: [15.0, 10.0, 10.0],
            draft: ([30.0, 10.0, 5.0], [0.0; 3], [0.0, 0.0, 1.0]),
            // a 9 x 0.02 strip of a sheet, extended 5 across its long edge
            sheet: Some((
                sheet(
                    line([0.0; 3], [9.0, 0.0, 0.0]),
                    line([0.0, 0.02, 0.0], [9.0, 0.02, 0.0]),
                ),
                [4.5, 0.02, 0.0],
                5.0,
            )),
        },
        _ => panic!("no trigger {name}"),
    }
}

/// The far-from-origin trigger at `x0` (0: the same body at the origin, its reference).
fn far_from_origin(x0: f64) -> Trigger {
    let p = |x: f64, y: f64, z: f64| [x0 + x, y, z];
    Trigger {
        body: cut(
            make_box(p(0.0, 0.0, 0.0), [30.0, 20.0, 10.0]).unwrap(),
            make_cylinder(p(15.0, 10.0, -1.0), 3.0, 12.0).unwrap(),
        ),
        edges: vec![
            p(15.0, 0.0, 10.0),
            p(15.0, 20.0, 10.0),
            p(0.0, 10.0, 10.0),
            p(30.0, 10.0, 10.0),
            p(15.0, 13.0, 10.0),
        ],
        size: 1.0,
        cut: make_cylinder(p(5.0, 5.0, -1.0), 2.0, 12.0).unwrap(),
        join: make_box(p(25.0, 5.0, 5.0), [10.0, 10.0, 10.0]).unwrap(),
        open: p(5.0, 5.0, 10.0),
        offset: p(5.0, 5.0, 10.0),
        draft: (p(0.0, 10.0, 5.0), p(0.0, 0.0, 0.0), [0.0, 0.0, 1.0]),
        sheet: Some((
            sheet(
                line(p(0.0, 0.0, 0.0), p(9.0, 0.0, 0.0)),
                line(p(0.0, 8.0, 0.0), p(9.0, 8.0, 0.0)),
            ),
            p(9.0, 4.0, 0.0),
            5.0,
        )),
    }
}

/// What one cell did.
#[derive(Clone, Debug, PartialEq)]
enum Outcome {
    /// The cell's text in the table, and for `wrong`, why.
    Cell(String, String),
}

fn outcome(cell: &str) -> Outcome {
    Outcome::Cell(cell.to_owned(), String::new())
}

fn wrong(why: String) -> Outcome {
    Outcome::Cell("wrong".to_owned(), why)
}

/// `refused:<variant>` for a typed error, `status` for a bare kernel status.
fn refused(e: &Error) -> Outcome {
    if let Error::Status(code) = e {
        return Outcome::Cell("status".to_owned(), format!("status {code}"));
    }
    let text = format!("{e:?}");
    let variant: String = text
        .chars()
        .take_while(char::is_ascii_alphanumeric)
        .collect();
    Outcome::Cell(format!("refused:{variant}"), text)
}

fn volume(b: &Body) -> f64 {
    b.volume(1e-8).unwrap()
}

/// How the operation should move the volume.
#[derive(Clone, Copy)]
enum Moves {
    /// By less than a tenth, either way.
    Little,
    /// Down, by at most this much.
    DownAtMost(f64),
    /// Up, by at most this much.
    UpAtMost(f64),
    /// Up.
    Up,
    /// Down.
    Down,
    /// Any way, by less than half (a draft about a plane through the middle can keep it).
    Any,
}

/// Grades a body an operation built from one of volume `before`.
fn graded(after: &Body, before: f64, moves: Moves) -> (Outcome, Option<f64>) {
    let report = match after.check(CheckLevel::All) {
        Ok(r) => r,
        Err(e) => return (wrong(format!("check errs: {e:?}")), None),
    };
    if !report.is_valid() {
        return (
            wrong(format!(
                "check fails tests {:?}: {}",
                report.failed_tests(),
                report.text.lines().next().unwrap_or("")
            )),
            None,
        );
    }
    match after.solid_count() {
        Ok(1) => {}
        other => return (wrong(format!("solid count {other:?}")), None),
    }
    let v = volume(after);
    let d = v - before;
    let slack = 1e-6 * before.abs().max(1.0);
    let ok = match moves {
        Moves::Little => d.abs() > slack && d.abs() < 0.1 * before,
        Moves::DownAtMost(m) => d < -slack && -d <= m + slack,
        Moves::UpAtMost(m) => d > slack && d <= m + slack,
        Moves::Up => d > slack,
        Moves::Down => d < -slack,
        Moves::Any => d.abs() < 0.5 * before,
    };
    if ok {
        (outcome("pass"), Some(v))
    } else {
        (wrong(format!("volume {before} -> {v}")), Some(v))
    }
}

/// Whether a vertex `extended` made (one not at a vertex of `sheet`) lies on `sheet`: the
/// extension ran back over the sheet it extends.
fn overlaps(sheet: &Body, extended: &Body) -> bool {
    let corners = |b: &Body| -> Vec<[f64; 3]> {
        let (r, _) = b.to_record().unwrap();
        r.vertices.iter().map(|v| v.point).collect()
    };
    let old = corners(sheet);
    corners(extended).into_iter().any(|p| {
        let new = !old
            .iter()
            .any(|q| (0..3).all(|i| (p[i] - q[i]).abs() < 1e-9));
        new && matches!(pick::faces(sheet, &[p], 1e-6), Ok(Ok(_)))
    })
}

/// Runs operation `op` on `t`: its outcome, and the body's volume after where it built one.
fn run(t: Trigger, op: &str) -> (Outcome, Option<f64>) {
    let before = volume(&t.body);
    let order = t.body.own_order();
    let face = |p: [f64; 3]| -> usize {
        pick::faces(&t.body, &[p], 1e-3)
            .unwrap()
            .unwrap_or_else(|m| panic!("no face at {p:?}: {m:?}"))[0]
    };
    let edges = || -> Vec<usize> {
        let mut picked: Vec<usize> = pick::edges(&t.body, &t.edges, 1e-3)
            .unwrap()
            .unwrap_or_else(|m| panic!("no edge at {m:?}"));
        picked.sort_unstable();
        picked.dedup();
        picked
    };
    match op {
        "fillet" | "chamfer" => {
            let kind = if op == "fillet" {
                Blend::Round
            } else {
                Blend::Chamfer
            };
            match blend(&t.body, kind, &edges(), &[t.size], &[], Corners::Filled) {
                Ok(_) => graded(&t.body, before, Moves::Little),
                Err(e) => (refused(&e), None),
            }
        }
        "cut" => {
            let tool = volume(&t.cut);
            match boolean(t.body, t.cut, BooleanOp::Subtract) {
                Ok(Some(b)) => graded(&b, before, Moves::DownAtMost(tool)),
                Ok(None) => (wrong("cut left nothing".to_owned()), None),
                Err(e) => (refused(&e), None),
            }
        }
        "join" => {
            let tool = volume(&t.join);
            match boolean(t.body, t.join, BooleanOp::Union) {
                Ok(Some(b)) => graded(&b, before, Moves::UpAtMost(tool)),
                Ok(None) => (wrong("join left nothing".to_owned()), None),
                Err(e) => (refused(&e), None),
            }
        }
        "shell" => match shell(&t.body, &order, &[face(t.open)], -1.0) {
            Ok(()) => graded(&t.body, before, Moves::Down),
            Err(e) => (refused(&e), None),
        },
        "offset" => match offset_faces(&t.body, &order, &[face(t.offset)], 0.5) {
            Ok(()) => graded(&t.body, before, Moves::Up),
            Err(e) => (refused(&e), None),
        },
        "draft" => {
            let (p, origin, normal) = t.draft;
            match draft(
                &t.body,
                &order,
                &[face(p)],
                origin,
                normal,
                normal,
                3.0_f64.to_radians(),
            ) {
                Ok(()) => graded(&t.body, before, Moves::Any),
                Err(e) => (refused(&e), None),
            }
        }
        "extend" => {
            let Some((s, p, distance)) = t.sheet else {
                return (outcome("n/a"), None);
            };
            let (_, order) = s.to_record().unwrap();
            let Some(edge) = (0..order.edges.len()).find(|&i| {
                s.edge_closest_point(&order, i, p)
                    .unwrap()
                    .is_some_and(|at| at.distance < 1e-6)
            }) else {
                panic!("no sheet edge through {p:?}");
            };
            match extend_sheet(&s, &order, edge, distance, Continuation::Natural) {
                Ok(b) => match b.check(CheckLevel::All) {
                    Ok(_) if overlaps(&s, &b) => (
                        wrong("the extended sheet runs back over itself".to_owned()),
                        None,
                    ),
                    Ok(r) if r.is_valid() => (outcome("pass"), None),
                    Ok(r) => (
                        wrong(format!("extended sheet fails {:?}", r.failed_tests())),
                        None,
                    ),
                    Err(e) => (wrong(format!("check errs: {e:?}")), None),
                },
                Err(e) => (refused(&e), None),
            }
        }
        _ => panic!("no operation {op}"),
    }
}

/// One cell, on a thread of its own with every fix on (the fix set is the thread's), within
/// [`CELL_LIMIT`]. The far trigger's passing cells are run at the origin too and must agree.
fn cell(name: &'static str, op: &'static str) -> Outcome {
    let (tx, rx) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            session::set_thread_fixes(UpstreamFixes::NAMES.iter().copied()).unwrap();
            let result = std::panic::catch_unwind(|| {
                let (mut got, v) = run(trigger(name), op);
                if name == "far_from_origin" && got == outcome("pass") {
                    let (here, v0) = run(far_from_origin(0.0), op);
                    match (here, v, v0) {
                        (h, Some(v), Some(v0)) if h == outcome("pass") => {
                            if (v - v0).abs() > 1e-7 * v0 {
                                got = wrong(format!("volume {v} far, {v0} at the origin"));
                            }
                        }
                        // a sheet: no volume to compare
                        (h, None, None) if h == outcome("pass") => {}
                        (h, ..) => got = wrong(format!("at the origin: {h:?}")),
                    }
                }
                got
            });
            let _ = tx.send(result.unwrap_or_else(|p| {
                let why = p
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| p.downcast_ref::<&str>().map(|s| (*s).to_owned()))
                    .unwrap_or_default();
                Outcome::Cell("crash".to_owned(), why)
            }));
        });
    spawned.unwrap();
    rx.recv_timeout(CELL_LIMIT)
        .unwrap_or_else(|_| outcome("hang"))
}

#[test]
fn every_trigger_through_every_operation() {
    let mut table = String::new();
    let mut moved = Vec::new();
    for (row, &name) in TRIGGERS.iter().enumerate() {
        let (expected_name, expected) = EXPECTED[row];
        assert_eq!(expected_name, name);
        let _ = write!(table, "{name:<22}");
        for (col, &op) in OPS.iter().enumerate() {
            let Outcome::Cell(got, why) = cell(name, op);
            let _ = write!(table, " {op}={got}");
            if got != expected[col] {
                moved.push(format!(
                    "{name} x {op}: pinned {}, now {got} {why}",
                    expected[col]
                ));
            } else if !why.is_empty() && got != "pass" && !got.starts_with("refused") {
                eprintln!("{name} x {op}: {got} {why}");
            }
        }
        table.push('\n');
    }
    if !moved.is_empty() || std::env::var_os("TRIGGER_MATRIX_PRINT").is_some() {
        println!("{table}");
    }
    assert!(
        moved.is_empty(),
        "cells moved:\n{}\n\n{table}",
        moved.join("\n")
    );
}
