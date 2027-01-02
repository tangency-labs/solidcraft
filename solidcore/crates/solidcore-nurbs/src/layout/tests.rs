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

/// Four marked turns on a loop with no corner hold its four split points wherever they lie. Loops
/// of 360 whose four vertices are all marked, by the arcs between them: those the mark nearest the
/// loop's half leaves unfit on one side (136, 90, 90, 44: the half is 180, the second mark 44 off
/// and the third 46; 60, 60, 60, 180: the last mark is on the half; 200, 40, 60, 60: the second
/// is the nearest), and one it does not.
#[test]
fn four_marked_turns_hold_the_o_grids_split_points_wherever_they_lie() {
    for lengths in [
        [136.0, 90.0, 90.0, 44.0],
        [60.0, 60.0, 60.0, 180.0],
        [200.0, 40.0, 60.0, 60.0],
        [130.0, 90.0, 90.0, 50.0],
    ] {
        let rim = lengths.map(|length| LoopVertex {
            class: Class::Turn,
            turn: 180.0,
            length,
        });
        let layout =
            quad_layout(&rim, 8, &mut inside()).unwrap_or_else(|e| panic!("{lengths:?}: {e:?}"));
        let on: Vec<Option<usize>> = layout.splits.iter().map(|s| s.vertex).collect();
        assert_eq!(on, [Some(0), Some(1), Some(2), Some(3)], "{lengths:?}");
    }
}

/// The split points `ids` between the arcs `lo` and `hi`, each in the order made on the one of
/// `marks` nearest its interval's middle and nothing else asked, into `on`; whether every mark got
/// one. The lowest id was made first, the others in its two halves.
fn on_the_nearest(
    ids: &[usize],
    [lo, hi]: [f64; 2],
    marks: &[usize],
    arcs: &[f64],
    on: &mut [Option<usize>],
) -> bool {
    if marks.is_empty() {
        return true;
    }
    let Some(first) = (0..ids.len()).min_by_key(|&i| ids[i]) else {
        return false;
    };
    let off = |k: usize| (arcs[marks[k]] - f64::midpoint(lo, hi)).abs();
    let nearest = (1..marks.len()).fold(0, |b, k| if off(k) < off(b) { k } else { b });
    let at = arcs[marks[nearest]];
    let (left, right) = on.split_at_mut(first);
    right[0] = Some(marks[nearest]);
    on_the_nearest(&ids[..first], [lo, at], &marks[..nearest], arcs, left)
        && on_the_nearest(
            &ids[first + 1..],
            [at, hi],
            &marks[nearest + 1..],
            arcs,
            &mut right[1..],
        )
}

/// A closed run from vertex 0 round to it, cut by one split point in the gap `gaps` names for each,
/// in that order, each at its interval's middle; and the split points' ids along it.
fn halved(gaps: &[usize]) -> (Build, Vec<usize>) {
    let s0 = Point::Split(0);
    let mut b = Build {
        made: vec![Made {
            left: s0,
            right: s0,
            rule: Rule::Middle,
        }],
        anchors: BTreeMap::from([(0, 0)]),
        inner: 0,
        regions: Vec::new(),
        runs: vec![Run {
            points: vec![s0, s0],
            closed: true,
        }],
    };
    for &gap in gaps {
        let (left, right) = (b.runs[0].points[gap], b.runs[0].points[gap + 1]);
        b.split(left, right, Rule::Middle).unwrap();
    }
    let ids = b.runs[0].points[1..=gaps.len()]
        .iter()
        .map(|p| match p {
            Point::Split(id) => *id,
            other => panic!("{other:?} on a run with no corner"),
        })
        .collect();
    (b, ids)
}

/// The vertex each split point of `b`'s run takes on a loop of edges `lengths`, its first vertex and
/// `marks` marked as turns: the marked one it is on, or none.
fn marks_taken(b: &Build, lengths: &[f64; 9], marks: &[usize]) -> Vec<Option<usize>> {
    let vertices: Vec<LoopVertex> = (0..9)
        .map(|v| LoopVertex {
            class: if v == 0 || marks.contains(&v) {
                Class::Turn
            } else {
                Class::Straight
            },
            turn: 180.0,
            length: lengths[v],
        })
        .collect();
    let loops = Loops::new(&vertices, &[[0, 9]]);
    let placed = place_run(&loops, &b.runs[0], 0, &b.made, &b.anchors, &mut inside())
        .unwrap_or_else(|e| panic!("{lengths:?}, marks {marks:?}: {e:?}"));
    assert!(
        placed.windows(2).all(|w| w[0].0 < w[1].0),
        "{lengths:?}, marks {marks:?}: {placed:?}"
    );
    placed[1..placed.len() - 1]
        .iter()
        .map(|p| p.1.filter(|v| marks.contains(v)))
        .collect()
}

/// Of the marked turns that fit, the nearest: edges of 10, turns marked at 10, 20 and 30 of 90, and
/// four split points, the first made with one before it and two after. Its middle is 45. On 30, the
/// nearest, it would leave two marks for the one before it; 10 and 20 fit, and 20 is the nearer.
#[test]
fn a_split_point_takes_the_nearest_marked_turn_that_fits() {
    let (b, ids) = halved(&[0, 1, 1, 0]);
    assert_eq!(ids, [4, 1, 3, 2]);
    assert_eq!(
        marks_taken(&b, &[10.0; 9], &[1, 2, 3]),
        [Some(1), Some(2), None, Some(3)]
    );
}

/// Every small case of marked turns on a closed run (module notes, Marked turns): one to five split
/// points made in every order of halving, every set of marks among the eight vertices past the
/// anchor, the edges equal (ties, exact in these arcs) and unequal. Every mark holds a split point,
/// in order along the run, exactly where the marks are no more than the split points. And where each
/// split point on the mark nearest its interval's middle holds every mark, that is the placement.
#[test]
fn marked_turns_are_placed_wherever_a_placement_exists() {
    let (mut found, mut nearest_too) = (0usize, 0usize);
    for lengths in [[10.0; 9], [3.0, 14.0, 5.0, 9.0, 2.0, 21.0, 8.0, 4.0, 11.0]] {
        let arcs: Vec<f64> = (0..=9).map(|v| lengths[..v].iter().sum()).collect();
        for count in 1..=5usize {
            for order in 0..(1..=count).product::<usize>() {
                // the k-th split point in one of the k gaps before it
                let mut rest = order;
                let gaps: Vec<usize> = (1..=count)
                    .map(|k| {
                        let gap = rest % k;
                        rest /= k;
                        gap
                    })
                    .collect();
                let (b, ids) = halved(&gaps);
                for set in 0..1usize << 8 {
                    let marks: Vec<usize> = (1..9).filter(|v| set >> (v - 1) & 1 == 1).collect();
                    let case = format!("{lengths:?}, split points {ids:?}, marks {marks:?}");
                    let on = marks_taken(&b, &lengths, &marks);
                    let held = on.iter().flatten().eq(&marks);
                    assert_eq!(held, marks.len() <= count, "{case}: {on:?}");
                    found += usize::from(held);
                    let mut nearest = vec![None; count];
                    if on_the_nearest(&ids, [0.0, arcs[9]], &marks, &arcs, &mut nearest) {
                        nearest_too += 1;
                        assert_eq!(on, nearest, "{case}");
                    }
                }
            }
        }
    }
    // the nearest alone leaves many of them out: the two rules are told apart here
    assert!(
        0 < nearest_too && nearest_too < found,
        "{nearest_too} of {found}"
    );
}
