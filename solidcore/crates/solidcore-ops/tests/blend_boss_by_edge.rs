//! Blends of several edges of a plate in one call, a boss standing within one edge's band: what
//! stands at one edge counts only for that edge (SolidCraft's two-edge chamfer).
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)] // test helpers

mod common;

use common::*;
use solidcore::math::det;
use solidcore_ops::boolean::boolean;
use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
use solidcore_ops::*;

/// The plate 20 x 20 x 10 with a boss of radius `r`, 10 high, on its top at (`x`, 10).
fn plate_with_boss(x: f64, r: f64) -> Body {
    let plate = make_box([0.0; 3], [20.0, 20.0, 10.0]).unwrap();
    let boss = make_cylinder([x, 10.0, 10.0], r, 10.0).unwrap();
    boolean(plate, boss, BooleanOp::Union).unwrap().unwrap()
}

/// What stays under the boss within the band of the top edge at x = 0: the band's depth at each x
/// times the boss's chord there, from the boss's foot to the band's end (the chord as x = a + r
/// (1 - cos t), which takes its root out at the foot).
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn kept_under(kind: Blend, size: f64, x: f64, r: f64) -> f64 {
    let depth = |at: f64| match kind {
        Blend::Chamfer => size - at,
        _ => size - (size * size - (size - at) * (size - at)).max(0.0).sqrt(),
    };
    let foot = x - r;
    if foot >= size {
        return 0.0;
    }
    let end = det::acos((1.0 - (size - foot) / r).max(-1.0));
    let n = 20_000;
    let h = end / f64::from(n);
    (0..n)
        .map(|i| {
            let t = (f64::from(i) + 0.5) * h;
            let s = det::sin(t);
            depth(foot + r * (1.0 - det::cos(t))) * 2.0 * r * s * r * s
        })
        .sum::<f64>()
        * h
}

#[test]
fn a_boss_at_the_top_edge_leaves_nothing_at_the_bottom_edge() {
    all_fixes();
    let mut wrong = Vec::new();
    for kind in [Blend::Chamfer, Blend::Round] {
        for size in [5.0, 6.0, 7.0] {
            for (x, r) in [(10.0, 6.0), (10.98, 5.0), (12.0, 7.5)] {
                let part = plate_with_boss(x, r);
                let before = volume(&part);
                let picks = [
                    edge_at(&part, [0.0, 3.0, 10.0]),
                    edge_at(&part, [20.0, 10.0, 0.0]),
                ];
                let made = blend(&part, kind, &picks, &[size], &[], Corners::Filled);
                let section = match kind {
                    Blend::Chamfer => size * size / 2.0,
                    _ => (1.0 - std::f64::consts::FRAC_PI_4) * size * size,
                };
                let want = 40.0 * section - kept_under(kind, size, x, r);
                let what = format!("{kind:?} {size}, boss {r} at {x}");
                match made {
                    Ok(_) => {
                        let off = before - volume(&part);
                        if (off - want).abs() > 1e-4 {
                            wrong.push(format!("{what}: {off}, not {want}"));
                        }
                    }
                    Err(e) => wrong.push(format!("{what}: {e:?}")),
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A boss at each of the two edges, the lower one mirrored: each keeps what is under it at its own
/// edge, and nothing at the other.
#[test]
fn a_boss_at_each_edge_keeps_its_own_part_only() {
    all_fixes();
    for kind in [Blend::Chamfer, Blend::Round] {
        let under = make_cylinder([10.0, 10.0, -10.0], 6.0, 10.0).unwrap();
        let part = boolean(plate_with_boss(10.0, 6.0), under, BooleanOp::Union)
            .unwrap()
            .unwrap();
        let before = volume(&part);
        let picks = [
            edge_at(&part, [0.0, 3.0, 10.0]),
            edge_at(&part, [20.0, 3.0, 0.0]),
        ];
        blend(&part, kind, &picks, &[6.0], &[], Corners::Filled).unwrap();
        let section = match kind {
            Blend::Chamfer => 18.0,
            _ => (1.0 - std::f64::consts::FRAC_PI_4) * 36.0,
        };
        let want = 2.0 * (20.0 * section - kept_under(kind, 6.0, 10.0, 6.0));
        let off = before - volume(&part);
        assert!((off - want).abs() < 1e-4, "{kind:?}: {off}, not {want}");
    }
}

/// A plate a hundred times as long as it is wide, the boss anywhere along it: also between two of
/// the places at which the lower edge is looked at, 62.5 apart. Each edge takes `2000 x 18`, and
/// what stands under the boss stays at the upper one.
#[test]
fn a_small_boss_on_a_long_plate_leaves_nothing_at_the_bottom_edge() {
    all_fixes();
    for y in [31.25, 62.5, 1000.0, 1031.25] {
        let plate = make_box([0.0; 3], [20.0, 2000.0, 10.0]).unwrap();
        let boss = make_cylinder([10.0, y, 10.0], 6.0, 10.0).unwrap();
        let part = boolean(plate, boss, BooleanOp::Union).unwrap().unwrap();
        let before = volume(&part);
        let picks = [
            edge_at(&part, [0.0, 500.0, 10.0]),
            edge_at(&part, [20.0, 500.0, 0.0]),
        ];
        blend(&part, Blend::Chamfer, &picks, &[6.0], &[], Corners::Filled).unwrap();
        let want = 72_000.0 - kept_under(Blend::Chamfer, 6.0, 10.0, 6.0);
        let off = before - volume(&part);
        assert!((off - want).abs() < 1e-3, "boss at {y}: {off}, not {want}");
    }
}

/// All four edges round the side a boss stands at: they meet in mitres, and the lower one loses its
/// whole band as it does without the boss.
#[test]
fn a_boss_at_the_top_edge_of_a_side_blended_all_round() {
    all_fixes();
    for (kind, size) in [
        (Blend::Chamfer, 3.0),
        (Blend::Chamfer, 4.5),
        (Blend::Round, 4.5),
    ] {
        let picks = |part: &Body| {
            [
                [0.0, 3.0, 10.0],
                [0.0, 3.0, 0.0],
                [0.0, 0.0, 5.0],
                [0.0, 20.0, 5.0],
            ]
            .map(|at| edge_at(part, at))
        };
        let off = |part: Body| {
            let before = volume(&part);
            blend(&part, kind, &picks(&part), &[size], &[], Corners::Filled).unwrap();
            before - volume(&part)
        };
        let plain = off(make_box([0.0; 3], [20.0, 20.0, 10.0]).unwrap());
        let with_boss = off(plate_with_boss(7.0, 5.0));
        let want = plain - kept_under(kind, size, 7.0, 5.0);
        assert!(
            (with_boss - want).abs() < 1e-4,
            "{kind:?} {size}: {with_boss}, not {want}"
        );
    }
}

/// Two rounds of 6.1 on a plate 10 thick, one above the other: they overlap, and a boss stands in
/// the upper one's band. Refused before, for a wall 75 away from the edge.
///
/// At the depth `u` in front of a round's centre line the two are `6.1 - sqrt(6.1^2 - u^2)` deep
/// each, together more than the plate's 10 where that root is under 1.1. There they take the 10 once:
/// twice the area between 1.1 and the root, from `u = sqrt(6.1^2 - 1.1^2) = 6` to 6.1, comes off the
/// sum of the two. The boss starts at x = 4.06, beside the overlap.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn rounds_that_overlap_beside_a_boss() {
    all_fixes();
    let part = plate_with_boss(10.13, 6.07);
    let before = volume(&part);
    let picks = [
        edge_at(&part, [0.0, 3.0, 10.0]),
        edge_at(&part, [0.0, 3.0, 0.0]),
    ];
    blend(&part, Blend::Round, &picks, &[6.1], &[], Corners::Filled).unwrap();
    let r = 6.1_f64;
    let section = (1.0 - std::f64::consts::FRAC_PI_4) * r * r;
    let under_root = 0.5 * (r * r * det::asin(1.1 / r) - 6.0 * 1.1);
    let both = 2.0 * (1.1 * (r - 6.0) - under_root);
    let want = 20.0 * (2.0 * section - both) - kept_under(Blend::Round, r, 10.13, 6.07);
    // 316.9118
    let off = before - volume(&part);
    assert!((off - want).abs() < 1e-4, "{off}, not {want}");
}

/// As [`a_boss_at_the_top_edge_of_a_side_blended_all_round`], the boss near the plate's corner and
/// clear of the upright edge's band: too little came off, by 1.35 for the round.
#[test]
fn a_boss_in_the_corner_of_a_side_blended_all_round() {
    all_fixes();
    for kind in [Blend::Chamfer, Blend::Round] {
        let off = |part: Body| {
            let before = volume(&part);
            let picks = [
                [0.0, 10.0, 10.0],
                [0.0, 10.0, 0.0],
                [0.0, 0.0, 5.0],
                [0.0, 20.0, 5.0],
            ]
            .map(|at| edge_at(&part, at));
            blend(&part, kind, &picks, &[4.3], &[], Corners::Filled).unwrap();
            before - volume(&part)
        };
        let plate = || make_box([0.0; 3], [20.0, 20.0, 10.0]).unwrap();
        let boss = make_cylinder([5.2, 5.3, 10.0], 3.1, 10.0).unwrap();
        let plain = off(plate());
        let with_boss = off(boolean(plate(), boss, BooleanOp::Union).unwrap().unwrap());
        let want = plain - kept_under(kind, 4.3, 5.2, 3.1);
        assert!(
            (with_boss - want).abs() < 1e-4,
            "{kind:?}: {with_boss}, not {want}"
        );
    }
}

/// The tangent of 10 degrees, by which the block's end leans.
const LEAN: f64 = 0.176_326_980_708_464_98;

/// The plate `length` x 20 x `height` from x = -60, its top at z = 0, with a block over its right
/// half that stands out 30 in front of it, `wall` above the plate's bottom, the block's end leaning
/// by 10 degrees in height and in plan, through the plate's upper edge at x = 0.
fn plate_with_leaning_block(length: f64, height: f64, wall: f64) -> Body {
    let (right, below) = (length - 60.0, wall - height);
    let plate = make_box([-60.0, 0.0, -height], [length, 20.0, height]).unwrap();
    let block = make_box([-50.0, -30.0, below], [right + 50.0, 45.0, 10.0 - below]).unwrap();
    // in front of the end's two planes, x = z / 5.67 and x = -y / 5.67 (tan 10 degrees), nothing of
    // the block stays
    let far = 400.0;
    let mut part = block;
    for outline in [
        [
            [LEAN * far, 0.0, far],
            [-LEAN * far, 0.0, -far],
            [-far, 0.0, -far],
            [-far, 0.0, far],
        ],
        [
            [LEAN * far, -far, 0.0],
            [-LEAN * far, far, 0.0],
            [-far, far, 0.0],
            [-far, -far, 0.0],
        ],
    ] {
        let (start, along) = if outline[0][1] == 0.0 {
            ([0.0, -far, 0.0], [0.0, 1.0, 0.0])
        } else {
            ([0.0, 0.0, -far], [0.0, 0.0, 1.0])
        };
        let at = |i: usize| -> [f64; 3] { std::array::from_fn(|c| outline[i % 4][c] + start[c]) };
        let sides: Vec<Curve> = (0..4)
            .map(|i| Curve::Line {
                start: at(i),
                end: at(i + 1),
            })
            .collect();
        let away = extrude(&sides, along, 2.0 * far, 0.0, DraftCorner::default(), true).unwrap();
        part = boolean(part, away, BooleanOp::Subtract).unwrap().unwrap();
    }
    boolean(plate, part, BooleanOp::Union).unwrap().unwrap()
}

/// What a blend of 6 takes off the plate's lower edge, `length` long: its section, less what of it
/// lies over the `wall` where the block stands out. That starts on the block's end, at x = -LEAN y at
/// the depth y behind the plate's front: from x = 0 on the strip itself, before it LEAN times the
/// strip's moment about the front.
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn lower_band(kind: Blend, length: f64, wall: f64) -> f64 {
    let r = 6.0_f64;
    // over the wall the blend stands h up: the strip between the face and the blend there
    let h = (r - wall).max(0.0);
    let (section, strip, moment) = match kind {
        Blend::Chamfer => (r * r / 2.0, h * h / 2.0, h * h * h / 6.0),
        _ => {
            // the strip is r - sqrt(r^2 - u^2) deep, u from 0 to h
            let root = h * (r * r - h * h).sqrt() + r * r * det::asin(h / r);
            (
                r * r * (1.0 - std::f64::consts::FRAC_PI_4),
                r * h - 0.5 * root,
                0.5 * (2.0 * r * r * h - h * h * h / 3.0 - r * root),
            )
        }
    };
    length * section - (length - 60.0) * strip - LEAN * moment
}

/// One round or chamfer on a plate's upper edge, which ends at a block with a leaning end, and on its
/// lower edge, which runs on under the block (#46312): the block's material stays out of the lower
/// one. It is carried on three sizes deep, so a plate of 20 had it there. In one of 30 or 40 it was
/// the upper one that took too little, by 2.178 at its end for a round. So too with the plate's
/// upright edge that joins the two: its section times the height, less what it shares with each in
/// the corner, `(5/3 - pi/2) r^3` for a round and `r^3 / 3` for a chamfer. And with the plate's whole
/// end, where three of the edges meet in each corner: together they take
/// `(2 - 7 pi / 12) r^3` less there than alone (the round's corner is a ball), `3/4 r^3` for a chamfer.
#[test]
fn a_leaning_block_at_the_top_edge_leaves_nothing_at_the_bottom_edge() {
    all_fixes();
    let mut wrong = Vec::new();
    for kind in [Blend::Round, Blend::Chamfer] {
        for (length, height, wall) in [
            (120.0, 20.0, 5.0),
            (120.0, 20.0, 3.0),
            (200.0, 20.0, 5.0),
            (120.0, 30.0, 5.0),
            (120.0, 40.0, 5.0),
        ] {
            let what = format!("{kind:?}, length {length}, height {height}, wall {wall}");
            let off = |at: &[[f64; 3]]| {
                let part = plate_with_leaning_block(length, height, wall);
                let before = volume(&part);
                let picks: Vec<usize> = at.iter().map(|&p| edge_at(&part, p)).collect();
                blend(&part, kind, &picks, &[6.0], &[], Corners::Filled)
                    .map(|_| before - volume(&part))
            };
            let (upper, lower) = ([-55.0, 0.0, 0.0], [-55.0, 0.0, -height]);
            // the upper one as it is blended alone, where no wall is carried on
            let want = off(&[upper]).unwrap() + lower_band(kind, length, wall);
            let pi = std::f64::consts::PI;
            let (section, of_two, of_three) = match kind {
                Blend::Chamfer => (18.0, 72.0, 162.0),
                _ => (
                    36.0 * (1.0 - pi / 4.0),
                    216.0 * (5.0 / 3.0 - pi / 2.0),
                    216.0 * (2.0 - 7.0 * pi / 12.0),
                ),
            };
            let joins = [-60.0, 0.0, -height / 2.0];
            let ends = [[-60.0, 10.0, 0.0], [-60.0, 10.0, -height]];
            for (picks, want) in [
                (vec![upper, lower], want),
                (vec![lower, upper], want),
                (
                    vec![upper, lower, joins],
                    want + section * height - 2.0 * of_two,
                ),
                (
                    vec![upper, lower, joins, ends[0], ends[1]],
                    want + section * (height + 40.0) - 2.0 * of_three,
                ),
            ] {
                match off(&picks) {
                    Ok(off) if (off - want).abs() < 1e-4 => {}
                    other => wrong.push(format!(
                        "{what}, {} edges: {other:?}, not {want}",
                        picks.len()
                    )),
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
