//! A round that overflows a face it rolls on (a hole's rim beside the edge, or the apex of a
//! chamfered corner) and ends on more than one face, where two chamfers meet in a mitre
//! (tangency-labs/solidcore#3497). Each builds on its own; together they were refused as
//! larger than the faces allow, naming the radius at which the overflow begins.
//!
//! The part is a 60 x 10 x 22 block, its edge y = 10, z = 0 chamfered by 1 with others, and the
//! round is on the chamfer's foot y = 9, z = 0, between the chamfer and the wall z = 0. Every
//! expected volume is the integral of the round's section over the part's geometry.
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)] // test helpers

mod common;
#[path = "../../solidcore/tests/support/solidcraft_fixes.rs"]
mod solidcraft_fixes;

use super::blend_chamfer_corner::sloped_edges_with_narrow_ends;
use common::*;
use solidcore::math::det;
use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
use solidcore_ops::*;

const LENGTH: f64 = 60.0;
/// The chamfer's foot: the round's edge is y = `FOOT`, z = 0.
const FOOT: f64 = 9.0;
/// The round's edge at a point of it clear of every hole and corner here.
const PICK: [f64; 3] = [12.0, FOOT, 0.0];

/// A hole square to the wall z = 0: its centre's x, its radius, and how far its rim stays from
/// the round's edge.
#[derive(Clone, Copy, Debug)]
struct Hole {
    x: f64,
    radius: f64,
    gap: f64,
}

impl Hole {
    fn y(self) -> f64 {
        FOOT - self.gap - self.radius
    }
}

fn cut(b: Body, tool: Body) -> Body {
    boolean::boolean(b, tool, BooleanOp::Subtract)
        .unwrap()
        .unwrap()
}

fn drilled(b: Body, holes: &[Hole]) -> Body {
    holes.iter().fold(b, |b, h| {
        cut(
            b,
            make_cylinder([h.x, h.y(), -5.0], h.radius, 32.0).unwrap(),
        )
    })
}

fn chamfer(b: &Body, at: &[[f64; 3]]) {
    let edges: Vec<usize> = at.iter().map(|&p| edge_at(b, p)).collect();
    let sizes = vec![1.0; edges.len()];
    blend(b, Blend::Chamfer, &edges, &sizes, &[], Corners::Filled).unwrap();
}

fn round(b: &Body, r: f64) -> Result<Blended> {
    let e = edge_at(b, PICK);
    blend(b, Blend::Round, &[e], &[r], &[], Corners::Filled)
}

/// How the round's edge ends at x = 0.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Left {
    /// On the wall x = 0 alone.
    Square,
    /// Where the chamfer of the edge x = 0, y = 10 mitres with the round's.
    Mitre,
    /// Where that chamfer and the one of the edge x = 0, z = 0 meet the round's in a point.
    Apex,
}

/// The block, its end at x = 60 mitred.
fn part(left: Left, holes: &[Hole]) -> Body {
    let b = drilled(make_box([0.0; 3], [LENGTH, 10.0, 22.0]).unwrap(), holes);
    let mut at = vec![[12.0, 10.0, 0.0], [LENGTH, 10.0, 11.0]];
    if left != Left::Square {
        at.push([0.0, 10.0, 11.0]);
    }
    if left == Left::Apex {
        at.push([0.0, 5.0, 0.0]);
    }
    chamfer(&b, &at);
    b
}

/// The material the round of radius `r` takes off [`part`]: at each y, the depths z between the
/// wall or the chamfer (`from`) and the round (`to`), along x from the left end to the right one,
/// less the holes' chords. The round touches the wall at y = 9 - s and the chamfer s along it
/// from the foot, s = r tan(22.5 deg).
fn taken(r: f64, left: Left, holes: &[Hole]) -> f64 {
    let s = r * (det::sqrt(2.0) - 1.0);
    let (lo, hi) = (FOOT - s, FOOT + s / det::sqrt(2.0));
    let n = 400_000;
    let step = (hi - lo) / f64::from(n);
    (0..n)
        .map(|i| {
            let y = lo + (f64::from(i) + 0.5) * step;
            let above = (y - FOOT).max(0.0);
            let t = y - lo;
            let (from, to) = (above, r - det::sqrt(r * r - t * t));
            let depth = to - from;
            let mut length = LENGTH - above;
            if left != Left::Square {
                length -= above;
            }
            for h in holes {
                let c = h.radius * h.radius - (y - h.y()) * (y - h.y());
                length -= 2.0 * det::sqrt(c.max(0.0));
            }
            // past the apex' chamfer x + z = 1, where it lies beyond the end's own x = above
            let end = (1.0 - above).min(to);
            let apex = if left == Left::Apex && end > from {
                (1.0 - above) * (end - from) - (end * end - from * from) / 2.0
            } else {
                0.0
            };
            (depth * length - apex) * step
        })
        .sum()
}

fn assert_builds(name: &str, left: Left, holes: &[Hole], radii: &[f64]) {
    for &r in radii {
        let b = part(left, holes);
        let before = b.volume(1e-12).unwrap();
        let at = format!("{name}, r {r}");
        if let Err(e) = round(&b, r) {
            panic!("{at}: {e:?}");
        }
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{at}");
        assert_eq!(b.solid_count().unwrap(), 1, "{at}");
        let took = before - b.volume(1e-12).unwrap();
        let want = taken(r, left, holes);
        assert!((took - want).abs() < 1e-6, "{at}: {took} for {want}");
    }
}

/// The rim 0.25 from the edge is reached at r = 0.25 / tan(22.5 deg) = 0.6036. Radii on both
/// sides of it, the hole along the edge, at either end, and one at each end; with the round's
/// other end square and mitred too.
#[test]
fn a_round_over_a_holes_rim_ends_in_a_chamfers_mitre() {
    all_fixes();
    let hole = |x| Hole {
        x,
        radius: 3.0,
        gap: 0.25,
    };
    for left in [Left::Square, Left::Mitre] {
        for holes in [
            vec![hole(30.0)],
            vec![hole(4.0)],
            vec![hole(56.0)],
            vec![hole(4.0), hole(56.0)],
        ] {
            assert_builds(
                &format!("{left:?} {holes:?}"),
                left,
                &holes,
                &[0.6, 0.61, 1.0, 2.0, 2.4],
            );
        }
    }
}

/// #3497 as reported: past r = 1.7071 the contact line on the chamfer passes the apex of the
/// three chamfers at one end, while the other end is a mitre of two.
#[test]
fn a_round_past_a_corners_apex_ends_in_a_chamfers_mitre() {
    all_fixes();
    assert_builds("apex", Left::Apex, &[], &[1.0, 1.7, 1.75, 2.0, 2.4]);
    let hole = Hole {
        x: 30.0,
        radius: 3.0,
        gap: 0.25,
    };
    assert_builds("apex and hole", Left::Apex, &[hole], &[0.61, 1.75, 2.0]);
}

/// The round runs on past its mitred end for the trim to cut it there: a wall standing just past
/// that end, across a slot, is not touched.
#[test]
fn a_round_over_a_holes_rim_leaves_the_wall_past_its_mitred_end() {
    all_fixes();
    let hole = Hole {
        x: 30.0,
        radius: 3.0,
        gap: 0.25,
    };
    for slot in [0.05, 0.5, 3.0] {
        for r in [1.0, 2.0] {
            let b = make_box([0.0; 3], [80.0, 10.0, 22.0]).unwrap();
            let b = cut(b, make_box([LENGTH, 4.0, -1.0], [slot, 7.0, 24.0]).unwrap());
            let b = drilled(b, &[hole]);
            chamfer(&b, &[[12.0, 10.0, 0.0], [LENGTH, 10.0, 11.0]]);
            let before = b.volume(1e-12).unwrap();
            round(&b, r).unwrap();
            assert!(b.check(CheckLevel::All).unwrap().is_valid());
            let took = before - b.volume(1e-12).unwrap();
            let want = taken(r, Left::Square, &[hole]);
            assert!(
                (took - want).abs() < 1e-6,
                "slot {slot}, r {r}: {took} for {want}"
            );
        }
    }
}

/// An overflow beside a mitred end that does not build for another reason is still refused by
/// size, naming the radius that stays on the faces, not left as a failed step: here the round's
/// other end is at a bend of the wall with a hole across it.
#[test]
fn an_overflow_beside_a_mitred_end_that_does_not_build_names_the_size_that_does() {
    all_fixes();
    let make = || {
        // the wall turns out by 9 in 40 from x = 30 on
        let (s, c) = (9.0 / 41.0, 40.0 / 41.0);
        let turned = make_box([0.0; 3], [LENGTH, 10.0, 30.0]).unwrap();
        turned
            .transform(&[
                [c, 0.0, -s, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [s, 0.0, c, 0.0],
                [30.0, 0.0, 0.0, 1.0],
            ])
            .unwrap();
        let slab = make_box([30.0, 0.0, -30.0], [30.0, 10.0, 40.0]).unwrap();
        let piece = boolean::boolean(slab, turned, BooleanOp::Intersect)
            .unwrap()
            .unwrap();
        let b = make_box([0.0; 3], [LENGTH, 10.0, 22.0]).unwrap();
        let b = boolean::boolean(b, piece, BooleanOp::Union)
            .unwrap()
            .unwrap();
        let b = cut(b, make_cylinder([30.4, 5.75, -15.0], 3.0, 60.0).unwrap());
        let far = -20.0 * s / c;
        chamfer(
            &b,
            &[[12.0, 10.0, 0.0], [50.0, 10.0, far], [0.0, 10.0, 11.0]],
        );
        b
    };
    let b = make();
    let refused = round(&b, 2.0);
    let Err(Error::TooLarge { size, .. }) = refused else {
        panic!("{refused:?}");
    };
    assert!((0.6..0.7).contains(&size), "{size}");
    round(&make(), size).unwrap();
}

/// The round's other end is where its edge runs on, tangentially, into an arc that is not picked:
/// it is cut square there, and the overflow and the mitred end build beside it as beside any
/// other. Only a bend there is left to the refusal
/// ([`chamfers_that_end_at_a_bend_and_past_narrow_faces_take_the_bend_s_sliver_too`]).
#[test]
fn a_round_over_a_holes_rim_ends_in_a_mitre_and_where_its_edge_runs_on_smoothly() {
    all_fixes();
    let start = 20.0;
    let hole = Hole {
        x: 40.0,
        radius: 3.0,
        gap: 0.25,
    };
    for r in [0.6, 0.61, 1.0, 2.0, 2.4] {
        // the wall y = 10 turns out along an arc of 10 from x = 20 down
        let b = make_box([0.0; 3], [LENGTH, 10.0, 22.0]).unwrap();
        let arm = make_box([0.0; 3], [10.0, 40.0, 22.0]).unwrap();
        let b = boolean::boolean(b, arm, BooleanOp::Union).unwrap().unwrap();
        let e = edge_at(&b, [10.0, 10.0, 11.0]);
        blend(&b, Blend::Round, &[e], &[10.0], &[], Corners::Filled).unwrap();
        let b = drilled(b, &[hole]);
        let on_arc = 20.0 - 10.0 * det::sqrt(0.5);
        chamfer(
            &b,
            &[
                [30.0, 10.0, 0.0],
                [on_arc, on_arc, 0.0],
                [10.0, 30.0, 0.0],
                [LENGTH, 10.0, 11.0],
            ],
        );
        let before = b.volume(1e-12).unwrap();
        let e = edge_at(&b, [30.0, FOOT, 0.0]);
        if let Err(e) = blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled) {
            panic!("r {r}: {e:?}");
        }
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "r {r}");
        let took = before - b.volume(1e-12).unwrap();
        // the same part from x = 20 on: as long a round less, its section the same all along
        let want = taken(r, Left::Square, &[hole]) - start * section(r);
        assert!((took - want).abs() < 1e-6, "r {r}: {took} for {want}");
    }
}

/// The area of the section of the round of radius `r` between the wall and the chamfer: the two
/// tangents' kite less the ball's sector.
fn section(r: f64) -> f64 {
    let half = std::f64::consts::FRAC_PI_8;
    r * r * (det::sqrt(2.0) - 1.0 - half)
}

/// The front and rear blends of one side, of their own sizes and rounds too, run on past the narrow
/// face between them (tangency-labs/solidcore#3497). While they stay apart, each takes what it
/// takes alone. Once two chamfers reach each other they are refused: built, what both take would be
/// taken off twice, in a body the full check passes. Two rounds that reach each other are built one
/// after the other, and what both take is taken off once. The left and right blends never meet.
///
/// Each volume of a pair of chamfers is integrated as in `blend_chamfer_corner.rs`
/// `separate_chamfers_run_past_narrow_end_faces_together`. A round takes, at each (x, y), what lies
/// above its cylinder: with d1 and d2 the depths below the side and the top, whose normals are at
/// cosine c, and p = r - d1, q = r - d2, the cylinder is p^2 + q^2 - 2 c p q = (1 - c^2) r^2, so
/// q = c p + sqrt((1 - c^2) (r^2 - p^2)). The rear round is the front one mirrored in y = 5. Both
/// take the smaller of the two heights. Gauss's rule over x and y, between the profile's breaks:
/// the overlap is 0.0000486 at 1.2, 0.0051490 at 1.5 and 0.0298597 at 1.8.
#[test]
fn blends_that_reach_each_other_past_narrow_end_faces_take_what_both_take_once() {
    all_fixes();
    let blended = |kind: Blend, picked: &[usize], sizes: &[f64]| {
        let (body, picks) = sloped_edges_with_narrow_ends();
        let (before, _) = body.to_record().unwrap();
        let edges: Vec<usize> = picked.iter().map(|&i| edge_at(&body, picks[i])).collect();
        if blend(&body, kind, &edges, sizes, &[], Corners::Filled).is_err() {
            assert_eq!(body.to_record().unwrap().0, before, "{picked:?} {sizes:?}");
            return None;
        }
        let report = body.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{kind:?} {picked:?} {sizes:?}: {report}");
        Some(body.volume(1e-12).unwrap())
    };
    for (picked, sizes, want) in [
        ([0, 1], &[0.5957][..], 101.147_288_378),
        ([0, 1], &[0.3, 0.8], 101.062_153_664),
        ([0, 1], &[0.55, 0.62], 101.198_382_857),
        ([0, 2], &[0.6], 101.123_834_967),
        ([0, 2], &[1.0], 98.037_859_166),
    ] {
        let got = blended(Blend::Chamfer, &picked, sizes);
        assert!(
            got.is_some_and(|v| (v - want).abs() < 1e-8),
            "{picked:?} {sizes:?}: {got:?} vs {want}"
        );
    }
    for sizes in [
        &[0.596][..],
        &[0.6],
        &[0.7],
        &[0.8],
        &[1.0],
        &[0.3, 1.0],
        &[1.5, 0.05],
    ] {
        let got = blended(Blend::Chamfer, &[0, 1], sizes);
        assert!(got.is_none(), "{sizes:?}: {got:?}");
    }
    let whole = sloped_edges_with_narrow_ends().0.volume(1e-12).unwrap();
    let one = blended(Blend::Round, &[0], &[1.0]).unwrap();
    let two = blended(Blend::Round, &[0, 1], &[1.0]).unwrap();
    assert!(
        (whole - two - 2.0 * (whole - one)).abs() < 1e-8,
        "{whole} {one} {two}"
    );
    for (r, one, both) in [
        (1.2, 101.587_291_3, 100.493_387_2),
        (1.5, 100.925_902_9, 99.175_710_8),
        (1.8, 100.087_264_5, 97.523_144_7),
    ] {
        for (picked, want) in [(&[0][..], one), (&[0, 1], both), (&[1, 0], both)] {
            let got = blended(Blend::Round, picked, &[r]);
            assert!(
                got.is_some_and(|v| (v - want).abs() < 5e-7),
                "{picked:?} {r}: {got:?} vs {want}"
            );
        }
    }
}

/// Two sloped ridges whose upper ends bend into the top's edge, by 24.8 degrees and by 8.8, and
/// whose lower ends lie on more than one narrow face. Within 10 degrees an edge runs on as one,
/// and a blend that ends there is cut square, which leaves the sliver the chamfer would still take
/// past the bend. Both ridges chamfered at once are cut as half-spaces instead: running on past
/// the lower ends must not take that turn from them (tangency-labs/solidcore#3497).
///
/// Each volume is that of the part's planes and the two chamfers', the part being convex.
#[test]
fn chamfers_that_end_at_a_bend_and_past_narrow_faces_take_the_bend_s_sliver_too() {
    all_fixes();
    let make = || {
        let swept = |points: &[[f64; 3]], direction, length| {
            let lines: Vec<_> = points
                .iter()
                .zip(points.iter().cycle().skip(1))
                .map(|(&start, &end)| Curve::Line { start, end })
                .collect();
            extrude(&lines, direction, length, 0.0, DraftCorner::default(), true).unwrap()
        };
        let half = [
            [14.95, 0.0],
            [8.75, 5.479370070736391],
            [0.0, 36.918209183137904],
            [0.0, 70.08241964264434],
            [2.978183136616046, 97.55849433497674],
            [9.178183136616047, 100.0],
        ];
        let left = half.iter().rev().map(|&[x, y]| [x, y, -10.0]);
        let right = half.iter().map(|&[x, y]| [50.0 - x, y, -10.0]);
        let outline: Vec<_> = left.chain(right).collect();
        let side = [
            [-10.0, 0.0, 0.0],
            [-10.0, 100.0, 0.0],
            [-10.0, 100.0, 23.169697313005095],
            [-10.0, 97.33950619959982, 27.00080838558135],
            [-10.0, 70.08241964264434, 30.0],
            [-10.0, 36.918209183137904, 30.0],
            [-10.0, 2.804715522231313, 17.44259620151293],
            [-10.0, 0.0, 13.40380584949984],
        ];
        boolean::boolean(
            swept(&outline, [0.0, 0.0, 1.0], 60.0),
            swept(&side, [1.0, 0.0, 0.0], 70.0),
            BooleanOp::Intersect,
        )
        .unwrap()
        .unwrap()
    };
    let picks = [
        [4.375, 21.19878962693715, 24.213577160780275],
        [1.4772233014758474, 83.71096292112207, 28.500404192790675],
    ];
    for (d, want) in [
        (0.3, 123_261.560_543_814),
        (1.0, 123_231.971_560_331),
        (1.36, 123_203.527_191_626),
        (2.0, 123_129.317_923_925),
    ] {
        let b = make();
        let faces = b.counts().unwrap()[0];
        let edges = picks.map(|p| edge_at(&b, p));
        blend(&b, Blend::Chamfer, &edges, &[d], &[], Corners::Filled).unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{d}");
        let got = b.volume(1e-12).unwrap();
        assert!((got - want).abs() < 1e-6, "{d}: {got} vs {want}");
        assert_eq!(b.counts().unwrap()[0], faces + 2, "{d}");
    }
}
