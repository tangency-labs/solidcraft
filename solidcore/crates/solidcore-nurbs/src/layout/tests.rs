//! The holes' layouts on numbers alone: a ring's slots, the pieces round square islands (a hole's
//! corners, where the opening turns 270°, taken as straight points), and a ring whose corners
//! come too close for the spans the atlas takes (refused naming the point).

use super::*;
use crate::tspline::atlas_layout::fill_plan;
use cad_values::Vec3;

/// Every place lands inside the opening (the layout's test takes a fallible closure).
fn inside() -> impl FnMut(LoopPos) -> SplineResult<Lands> {
    |_| Ok(Lands::Inside)
}

fn square(class: Class, turn: f64, side: f64) -> Vec<LoopVertex> {
    vec![
        LoopVertex {
            class,
            turn,
            length: side,
        };
        4
    ]
}

/// The ring's slots: fixed ends at fractions 0, 0.2, 0.5 and 0.8 into six slots at sixths take
/// slots 0, 1, 3 and 5 (each the nearest in order), leaving 2 and 4 to extra ends.
#[test]
fn a_rings_fixed_ends_take_the_nearest_slots_in_order() {
    let fixed = [(0.0, 10), (0.2, 11), (0.5, 12), (0.8, 13)];
    let slots: Vec<f64> = (0..6).map(|j| f64::from(j) / 6.0).collect();
    assert_eq!(
        ring_slots(&fixed, &slots).unwrap(),
        [Some(10), Some(11), None, Some(12), None, Some(13)]
    );
}

/// Two pieces round two square islands in a square rim (sides 20 and 2): the islands' corners,
/// classed corners by the caller but reflex about the opening (270°), are straight points in the
/// pieces, so every island vertex is a split point (its seam ends and its arcs' middles, each
/// arc's reflex vertex) and the layout's corners are the rim's two that are no seam's end.
#[test]
fn square_islands_lay_out_as_two_pieces_with_their_corners_straight() {
    let loops = vec![
        square(Class::Corner, 90.0, 20.0),
        square(Class::Corner, 270.0, 2.0),
        square(Class::Corner, 270.0, 2.0),
    ];
    let seams = [
        Seam {
            loops: [0, 1],
            ends: [Some(0), Some(0)],
        },
        Seam {
            loops: [1, 2],
            ends: [Some(2), Some(0)],
        },
        Seam {
            loops: [2, 0],
            ends: [Some(2), Some(2)],
        },
    ];
    let layout = opening_layout(&loops, &seams, 8, &mut inside()).unwrap();
    assert!(
        matches!(layout.family, Family::Pieces(_)),
        "{:?}",
        layout.family
    );
    assert_eq!(layout.corners, [1, 3]);
    let on: BTreeSet<usize> = layout.splits.iter().filter_map(|s| s.vertex).collect();
    for v in 4..12 {
        assert!(on.contains(&v), "island vertex {v} is a split point");
    }
    assert!(layout.passed.is_empty());
}

/// A pocket of side 100 with an island of side 10 whose corner lies 5 off the pocket's corner
/// along its diagonal: both loops all corners, so the ring's four seams join corner to corner,
/// the first √50 ≈ 7.07 long. A pocket corner asks `U` = 100 (its along speed times `n`), the
/// island's 10: the room asks `n ≥ (100 + 10 + 7.07) / 7.07 ≈ 16.6`, more than the 16 spans the
/// atlas takes: refused naming the pocket's corner, with the way out.
#[test]
fn a_ring_whose_corners_come_too_close_is_refused_by_name() {
    let loops = vec![
        square(Class::Corner, 90.0, 100.0),
        square(Class::Corner, 270.0, 10.0),
    ];
    let seams = [Seam {
        loops: [0, 1],
        ends: [Some(0), Some(0)],
    }];
    let layout = opening_layout(&loops, &seams, 8, &mut inside()).unwrap();
    assert_eq!(layout.family, Family::Ring);
    let points = [
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(100.0, 0.0, 0.0),
        Vec3::new(100.0, 100.0, 0.0),
        Vec3::new(0.0, 100.0, 0.0),
        Vec3::new(5.0, 5.0, 0.0),
        Vec3::new(5.0, 15.0, 0.0),
        Vec3::new(15.0, 15.0, 0.0),
        Vec3::new(15.0, 5.0, 0.0),
    ];
    let mut place = |pos: LoopPos| -> SplineResult<Vec3> {
        let next = if pos.edge % 4 == 3 {
            pos.edge - 3
        } else {
            pos.edge + 1
        };
        Ok(points[pos.edge] + (points[next] - points[pos.edge]) * pos.at)
    };
    let plan = fill_plan(layout, 2, 3).unwrap();
    let refused = plan.seated(&mut place).unwrap_err();
    assert!(
        matches!(&refused, SplineError::Unsupported(m)
            if m.contains("too close at") && m.contains("17 spans") && m.contains("make that corner straight")),
        "{refused:?}"
    );
}

/// Marked turns on a loop with no corner (module notes, Marked turns): twelve straight vertices of
/// 180° round a loop of length 120 (each edge 10, vertex `k` at arc `10k`). Turns marked at
/// vertices 1, 4, 7 and 10, a quarter of the loop apart, hold the O-grid's four split points, the
/// first marked its anchor. With turns at 1 and 4 only: 1 is the anchor, 4 the only turn in the
/// rest of the loop (the split point at its half), and the other two fall at the middles of the
/// stretches left, by arc length: (10, 40) at 25 and (40, 130) at 85, off any vertex. With turns
/// at 1, 3, 4, 7 and 10: from 1, the half goes to 7 (at the loop's half), the quarters to 4 and 10
/// (each its stretch's middle), and 3 holds none: refused, naming it.
#[test]
fn marked_turns_hold_the_o_grids_split_points() {
    let ring = |turns: &[usize]| -> Vec<LoopVertex> {
        (0..12)
            .map(|k| LoopVertex {
                class: if turns.contains(&k) {
                    Class::Turn
                } else {
                    Class::Straight
                },
                turn: 180.0,
                length: 10.0,
            })
            .collect()
    };
    let four = quad_layout(&ring(&[1, 4, 7, 10]), 8, &mut inside()).unwrap();
    assert_eq!(four.family, Family::OGrid);
    let on: Vec<Option<usize>> = four.splits.iter().map(|s| s.vertex).collect();
    assert_eq!(on, [Some(1), Some(4), Some(7), Some(10)]);
    assert!(four.runs.iter().all(|r| r.closed));
    let two = quad_layout(&ring(&[1, 4]), 8, &mut inside()).unwrap();
    let on: Vec<(Option<usize>, f64)> = two.splits.iter().map(|s| (s.vertex, s.arc)).collect();
    assert_eq!(
        on,
        [(Some(1), 10.0), (None, 25.0), (Some(4), 40.0), (None, 85.0)]
    );
    let five = quad_layout(&ring(&[1, 3, 4, 7, 10]), 8, &mut inside()).unwrap_err();
    assert!(
        matches!(&five, SplineError::Unsupported(m) if m.contains("vertex 3 is marked as a turn")),
        "{five:?}"
    );
}
