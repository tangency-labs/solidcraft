//! The end of a part moved where a variable round runs into it, the round split at a slight
//! corner of its radius law (tangency-labs/solidcraft#39536).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use solidcore_ops::blend::fillet_variable;
use solidcore_ops::boolean::{boolean, BooleanOp};
use solidcore_ops::{make_box, offset_faces, pick, Body, CheckLevel};

mod common;

/// What is left of `body` between `x = from` and `x = to`.
fn between(body: Body, from: f64, to: f64) -> Body {
    let keep = make_box([from, -100.0, -100.0], [to - from, 300.0, 300.0]).unwrap();
    boolean(body, keep, BooleanOp::Intersect).unwrap().unwrap()
}

/// Four boxes with a variable round along one top edge, its middle radius a little over the
/// straight line between its ends' (8 faces: one more, each side of the corner a face) or a
/// little under it (9: the corner's ball between them too). Each end of each part is moved in
/// and out. Moved in, the part is what a cut with a box leaves of it. Moved out, it has the
/// part as it was between its old ends: the round's own faces are not touched.
///
/// Before, every one was refused: the round's pieces carry the ball they roll as their
/// definition, and the reach of the move took no such face, though the move extends its net.
/// The reach there also has to be bounded along the arc where the round ends, which took too many
/// pieces for the thin end of the first box moved in by 2 and of the last moved out by 2.
/// Built smoothly across the corner, as 0.71.0 did, the round is a bare net.
#[test]
fn an_end_beside_a_variable_round_split_at_its_law_s_corner_moves() {
    common::all_fixes();
    let cases = [
        ([55.48, 48.71, 22.73], [6.61, 4.19, 1.74], 8),
        ([38.2, 22.15, 25.14], [5.24, 3.49, 1.66], 8),
        ([61.74, 44.31, 11.06], [1.86, 1.19, 0.56], 9),
        ([39.92, 45.11, 21.9], [3.21, 2.057, 0.8], 8),
    ];
    let mut failures = Vec::new();
    for (size, radii, faces) in cases {
        let [length, width, height] = size;
        let rounded = || {
            let b = make_box([0.0; 3], size).unwrap();
            let e = common::edge_at(&b, [length / 2.0, 0.0, height]);
            let v = common::vertex_at(&b, [0.0, 0.0, height]);
            fillet_variable(&b, e, v, 1, &[0.0, 0.0, 0.5, 1.0, 1.0], &radii).unwrap();
            assert_eq!(b.counts().unwrap()[0], faces);
            b
        };
        let before = common::volume(&rounded());
        for (far, d) in [false, true]
            .into_iter()
            .flat_map(|far| [-2.0, -0.5, 0.5, 2.0].map(|d| (far, d)))
        {
            let case = format!("{size:?}, {radii:?}, far end {far}, by {d}");
            let b = rounded();
            let order = b.own_order();
            let x = if far { length } else { 0.0 };
            let end = pick::faces(&b, &[[x, 0.8 * width, 0.4 * height]], 1e-3)
                .unwrap()
                .unwrap()[0];
            if let Err(e) = offset_faces(&b, &order, &[end], d) {
                failures.push(format!("{case}: {e}"));
                continue;
            }
            let report = b.check(CheckLevel::All).unwrap();
            let (made, count) = (common::volume(&b), b.counts().unwrap()[0]);
            let (got, want) = if d < 0.0 {
                let [from, to] = if far { [0.0, length + d] } else { [-d, length] };
                (made, common::volume(&between(rounded(), from, to)))
            } else {
                (common::volume(&between(b, 0.0, length)), before)
            };
            let sound = report.is_valid() && count == faces;
            if !sound || common::rel(got, want) > 1e-8 {
                failures.push(format!(
                    "{case}: {got}, want {want}, {count} faces\n{}",
                    report.text
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
