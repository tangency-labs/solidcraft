//! What comes off the plate of 40 × 24 × 10 mm (`shell_tests.rs`), and off turned parts.

use super::*;
use crate::shell::tests::{
    Made, PLATE, TOL, arc, back, block, bored, corners, hollow, p, pocketed, ring,
};
use crate::turned::Shape;

const Z: Vec3 = Vec3 {
    x: 0.0,
    y: 0.0,
    z: 1.0,
};

/// The plate with the edge at (40, 24) rounded by `r`, or beveled by it.
fn cornered(r: f64, round: bool) -> Shell {
    let (x, y) = (p(1.0, 0.0, 0.0), p(0.0, 1.0, 0.0));
    let blend = |z: f64| {
        let (from, to) = (p(40.0, 24.0 - r, z), p(40.0 - r, 24.0, z));
        if round {
            arc(p(40.0 - r, 24.0 - r, z), x, y, r, [0.0, 90.0])
        } else {
            vec![from, from.lerp(to, 0.5), to]
        }
    };
    let line = |a: Vec3, b: Vec3| vec![a, a.lerp(b, 0.5), b];
    let end = |z: f64| {
        let e = blend(z);
        let (from, to) = (e[0], e[e.len() - 1]);
        let (a, b, d) = (p(0.0, 0.0, z), p(40.0, 0.0, z), p(0.0, 24.0, z));
        vec![line(a, b), line(b, from), e, line(to, d), line(d, a)]
    };
    let mut made = Made::default();
    made.flat(Z * -1.0, vec![back(end(0.0))]);
    made.flat(Z, vec![end(10.0)]);
    for (low, high) in end(0.0).into_iter().zip(end(10.0)) {
        let (a, b) = (low[0], low[low.len() - 1]);
        let up = |k: usize| line(low[k], high[k]);
        let mut down = up(0);
        down.reverse();
        let mut over = high.clone();
        over.reverse();
        let edges = vec![vec![low.clone(), up(low.len() - 1), over, down]];
        if low.len() > 3 {
            let shape = Shape::Cylinder {
                origin: p(40.0 - r, 24.0 - r, 4.0),
                axis: Z,
                radius: r,
                outward: true,
            };
            made.round(shape, PI / 2.0 * r * 10.0, edges);
        } else {
            made.flat((b - a).normalized().unwrap().cross(Z), edges);
        }
    }
    made.shell()
}

#[test]
fn a_rounded_edge_is_found_where_it_was_sharp() {
    let shell = cornered(3.0, true);
    let found = blends(&shell, &TOL);
    let [b] = found.as_slice() else {
        panic!("{found:?}")
    };
    assert_eq!(b.size, BlendSize::Radius(3.0));
    assert!(b.convex);
    assert!(b.edges[0].dist(p(40.0, 24.0, 5.0)) < 1e-9, "{:?}", b.edges);
    assert_eq!(b.faces, [4]);
}

#[test]
fn a_beveled_edge_is_found_with_both_setbacks() {
    let shell = cornered(2.0, false);
    let found = blends(&shell, &TOL);
    let [b] = found.as_slice() else {
        panic!("{found:?}")
    };
    let BlendSize::Setbacks([first, second]) = b.size else {
        panic!("{b:?}")
    };
    assert!((first - 2.0).abs() < 1e-9 && (second - 2.0).abs() < 1e-9);
    assert!(b.edges[0].dist(p(40.0, 24.0, 5.0)) < 1e-9);
    assert_eq!(b.faces, [4]);
}

#[test]
fn a_box_has_no_bevel() {
    // Its walls lie between two square to each other as well, but at no slant.
    let shell = block(&PLATE, [0.0, 10.0], vec![], vec![]).shell();
    assert!(blends(&shell, &TOL).is_empty());
    assert!(holes(&shell, &TOL).is_empty());
    assert!(cuts(&shell, &TOL).is_empty());
}

#[test]
fn a_bore_in_two_halves_is_one_hole_through() {
    let found = holes(&bored(12.0, 12.0, 6.0), &TOL);
    let [h] = found.as_slice() else {
        panic!("{found:?}")
    };
    assert!(h.through && !h.beyond);
    assert_eq!((h.diameter, h.depth), (6.0, 10.0));
    // From the face that looks up, down.
    assert!(h.axis.origin.dist(p(12.0, 12.0, 10.0)) < 1e-9);
    assert!(h.axis.direction.dist(Z * -1.0) < 1e-12);
    assert_eq!((h.mouth, h.faces.as_slice()), (Some(1), &[6, 7][..]));
}

/// The plate with a hole at (12, 12) of stretches from the top down: each its radius at its upper
/// and lower end and how deep it goes; what is between two of them is flat.
fn drilled(stretches: &[[f64; 3]]) -> Shell {
    drilled_from(0.0, stretches).shell()
}

/// The same with the plate's lower end at `low`.
fn drilled_from(low: f64, stretches: &[[f64; 3]]) -> Made {
    let at = |z: f64| p(12.0, 12.0, low + z);
    let through = stretches.last().unwrap()[2] >= 10.0;
    let last = stretches.last().unwrap()[1];
    let under = if through {
        vec![vec![ring(at(0.0), last, 1.0)]]
    } else {
        vec![]
    };
    let over = vec![vec![ring(at(10.0), stretches[0][0], -1.0)]];
    let mut made = block(&PLATE, [low, low + 10.0], under, over);
    let mut top = 0.0;
    for (k, &[a, b, deep]) in stretches.iter().enumerate() {
        let shape = if a == b {
            Shape::Cylinder {
                origin: at(4.0),
                axis: Z,
                radius: a,
                outward: false,
            }
        } else {
            let slope: f64 = (a - b) / (deep - top);
            Shape::Cone {
                apex: at(10.0 - top - a / slope),
                axis: Z,
                half_angle: slope.det_atan(),
                outward: false,
            }
        };
        let mut loops = vec![vec![ring(at(10.0 - top), a, 1.0)]];
        if b > 0.0 {
            loops.push(vec![ring(at(10.0 - deep), b, -1.0)]);
        }
        made.round(shape, PI * (a + b) * (deep - top), loops);
        let next = stretches.get(k + 1).map(|s| s[0]);
        let own = |r: f64, turn: f64| vec![ring(at(10.0 - deep), r, turn)];
        match next {
            Some(r) if r < b => {
                made.flat(Z, vec![own(b, 1.0), own(r, -1.0)]);
            }
            Some(r) if r > b => {
                made.flat(Z * -1.0, vec![own(r, -1.0), own(b, 1.0)]);
            }
            None if !through && b > 0.0 => {
                made.flat(Z, vec![own(b, 1.0)]);
            }
            _ => {}
        }
        top = deep;
    }
    made
}

fn one(shell: &Shell) -> Hole {
    let found = holes(shell, &TOL);
    assert_eq!(found.len(), 1, "{found:?}");
    found.into_iter().next().unwrap()
}

/// Two walls 20 apart on one axis: one hole from the mouth that both are ahead of. With the
/// counterbore in between there is none, and each is a hole of its own. In either order.
#[test]
fn bores_over_a_gap_are_one_hole_only_from_a_mouth_before_both() {
    let plain = [[3.0, 3.0, 10.0]];
    let above = [[5.0, 5.0, 4.0], [3.0, 3.0, 10.0]];
    let below = [[3.0, 3.0, 6.0], [5.0, 5.0, 10.0]];
    let both = |lower: &[[f64; 3]], upper: &[[f64; 3]]| {
        let plates = || (drilled_from(0.0, lower), drilled_from(30.0, upper));
        let ((a, b), (c, d)) = (plates(), plates());
        [a.with(b).shell(), d.with(c).shell()].map(|s| holes(&s, &TOL))
    };
    for (lower, upper, start, way) in [
        (&plain[..], &plain[..], 40.0, -1.0),
        (&plain, &above, 40.0, -1.0),
        (&below, &plain, 0.0, 1.0),
    ] {
        for found in both(lower, upper) {
            let [h] = found.as_slice() else {
                panic!("{found:?}")
            };
            assert!((h.depth - 40.0).abs() < 1e-9, "{h:?}");
            assert!(h.axis.origin.dist(p(12.0, 12.0, start)) < 1e-9, "{h:?}");
            assert!(h.axis.direction.dist(Z * way) < 1e-9 && h.through);
            assert_eq!(h.faces.len(), if h.seat.is_some() { 4 } else { 2 });
        }
    }
    for (lower, upper) in [(&above[..], &plain[..]), (&plain, &below)] {
        for found in both(lower, upper) {
            assert_eq!(found.len(), 2, "{found:?}");
            let near = |h: &Hole| (h.depth - 10.0).abs() < 1e-9;
            assert!(found.iter().all(near), "{found:?}");
        }
    }
}

#[test]
fn a_counterbore_and_a_countersink_belong_to_their_hole() {
    let h = one(&drilled(&[[5.0, 5.0, 4.0], [3.0, 3.0, 10.0]]));
    let Some(Seat::Bore {
        diameter, depth, ..
    }) = h.seat
    else {
        panic!("{h:?}")
    };
    assert_eq!((h.diameter, diameter), (6.0, 10.0));
    assert!((depth - 4.0).abs() < 1e-9 && h.through);
    let h = one(&drilled(&[[5.0, 3.0, 2.0], [3.0, 3.0, 10.0]]));
    let Some(Seat::Sink {
        diameter, angle, ..
    }) = h.seat
    else {
        panic!("{h:?}")
    };
    assert!((diameter - 10.0).abs() < 1e-9);
    assert!((angle.to_degrees() - 90.0).abs() < 1e-9, "{angle}");
}

#[test]
fn a_blind_hole_ends_flat_or_in_a_point() {
    let h = one(&drilled(&[[3.0, 3.0, 7.0]]));
    assert!(!h.through && h.tip.is_none() && h.floor.is_some());
    assert!((h.depth - 7.0).abs() < 1e-9);
    // A drill's 118 degrees.
    let point = 3.0 / 59.0_f64.to_radians().det_tan();
    let h = one(&drilled(&[[3.0, 3.0, 6.0], [3.0, 0.0, 6.0 + point]]));
    assert!((h.depth - 6.0).abs() < 1e-9 && h.floor.is_none());
    assert!((h.tip.unwrap().to_degrees() - 118.0).abs() < 1e-6);
}

#[test]
fn a_shallow_round_hollow_is_no_hole() {
    assert!(holes(&drilled(&[[5.0, 5.0, 2.0]]), &TOL).is_empty());
    // It is a pocket.
    let found = cuts(&drilled(&[[5.0, 5.0, 2.0]]), &TOL);
    assert_eq!(found.len(), 1, "{found:?}");
}

#[test]
fn a_pocket_is_read_with_its_floor_and_mouth() {
    let shell = pocketed([6.0, 8.0, 14.0, 8.0], 3.0);
    let found = cuts(&shell, &TOL);
    let [c] = found.as_slice() else {
        panic!("{found:?}")
    };
    assert_eq!((c.floor, c.mouth), (Some(10), Some(1)));
    assert_eq!(c.at, [7.0, 10.0]);
    assert!(c.open.is_empty() && !c.nested);
    assert_eq!(c.faces, [6, 7, 8, 9, 10]);
    let frame = Plane {
        origin: p(0.0, 0.0, 10.0),
        x: p(1.0, 0.0, 0.0),
        y: p(0.0, 1.0, 0.0),
    };
    let outline = c.profile(&shell, &frame, &TOL).unwrap();
    assert_eq!(outline.corner(), Vec2::new(6.0, 8.0));
    assert_eq!(outline.size(), [14.0, 8.0]);
    let moved = outline.clone().shifted(outline.corner() * -1.0);
    assert_eq!(moved.corner(), Vec2::new(0.0, 0.0));
}

/// The plate with an opening of 4 × 9 mm at (28, 8), and with a lid under it where `lid`.
fn opened(lid: bool) -> Shell {
    let at = |z: f64| {
        [
            p(28.0, 8.0, z),
            p(32.0, 8.0, z),
            p(32.0, 17.0, z),
            p(28.0, 17.0, z),
        ]
    };
    let mut made = block(
        &PLATE,
        [0.0, 10.0],
        vec![corners(&at(0.0))],
        vec![back(corners(&at(10.0)))],
    );
    hollow(&mut made, &at(0.0), &at(10.0));
    if lid {
        let under = [
            p(0.0, 0.0, -9.0),
            p(0.0, 24.0, -9.0),
            p(40.0, 24.0, -9.0),
            p(40.0, 0.0, -9.0),
        ];
        let over: Vec<Vec3> = under.iter().rev().map(|q| p(q.x, q.y, -5.0)).collect();
        made.flat(Z * -1.0, vec![corners(&under)]);
        made.flat(Z, vec![corners(&over)]);
    }
    made.shell()
}

#[test]
fn an_opening_comes_out_at_the_other_side() {
    let found = cuts(&opened(false), &TOL);
    // Seen from both sides, one opening: from above.
    let [c] = found.as_slice() else {
        panic!("{found:?}")
    };
    assert_eq!((c.floor, c.mouth, c.far), (None, Some(1), Some(0)));
    assert!(c.normal.dist(Z) < 1e-12 && !c.beyond);
    // With more of the part behind it the cut may not go through everything.
    let found = cuts(&opened(true), &TOL);
    assert!(found[0].beyond);
}

#[test]
fn a_step_can_be_cut_from_two_sides() {
    // A block with its upper right taken out: the outline seen from the front.
    let shell = {
        let front = [
            [0.0, 0.0],
            [40.0, 0.0],
            [40.0, 4.0],
            [25.0, 4.0],
            [25.0, 10.0],
            [0.0, 10.0],
        ];
        block(&front, [0.0, 24.0], vec![], vec![]).shell()
    };
    let found = cuts(&shell, &TOL);
    let [c] = found.as_slice() else {
        panic!("{found:?}")
    };
    // 15 mm of floor against 6 mm: from above first.
    assert!(c.normal.dist(p(0.0, 1.0, 0.0)) < 1e-12, "{:?}", c.normal);
    assert_eq!(c.or.len(), 1);
    assert!(c.or[0].normal.dist(p(1.0, 0.0, 0.0)) < 1e-12);
    assert_eq!(c.open.len(), 3);
    assert_eq!(c.faces.len(), 2);
}

/// The plate with a block of 14 × 8 mm standing 4 mm high on it at (6, 8), a pocket in its top
/// where `cut`.
fn bossed(cut: bool) -> Shell {
    let at = |z: f64, by: f64| {
        [
            p(6.0 + by, 8.0 + by, z),
            p(20.0 - by, 8.0 + by, z),
            p(20.0 - by, 16.0 - by, z),
            p(6.0 + by, 16.0 - by, z),
        ]
    };
    let foot = vec![back(corners(&at(10.0, 0.0)))];
    let mut made = block(&PLATE, [0.0, 10.0], vec![], foot);
    let (low, high) = (at(10.0, 0.0), at(14.0, 0.0));
    for k in 0..4 {
        let n = (k + 1) % 4;
        let way = (low[n] - low[k]).normalized().unwrap();
        made.flat(
            way.cross(Z),
            vec![corners(&[low[k], low[n], high[n], high[k]])],
        );
    }
    if cut {
        made.flat(Z, vec![corners(&high), back(corners(&at(14.0, 1.0)))]);
        hollow(&mut made, &at(12.0, 1.0), &at(14.0, 1.0));
        made.flat(Z, vec![corners(&at(12.0, 1.0))]);
    } else {
        made.flat(Z, vec![corners(&high)]);
    }
    made.shell()
}

#[test]
fn what_stands_on_a_face_is_a_boss_once_its_top_is_plain() {
    let shell = bossed(false);
    let found = bosses(&shell, &TOL);
    let [b] = found.as_slice() else {
        panic!("{found:?}")
    };
    assert_eq!((b.foot, b.top), (1, 10));
    assert_eq!(b.at, [10.0, 14.0]);
    assert_eq!(b.faces, [6, 7, 8, 9, 10]);
    let frame = Plane {
        origin: p(0.0, 0.0, 10.0),
        x: p(1.0, 0.0, 0.0),
        y: p(0.0, 1.0, 0.0),
    };
    let outline = b.profile(&shell, &frame, &TOL).unwrap();
    assert_eq!(outline.corner(), Vec2::new(6.0, 8.0));
    assert_eq!(outline.size(), [14.0, 8.0]);
    let moved = b.clone().renumbered(&|f| Some(f + 1)).unwrap();
    assert_eq!((moved.foot, moved.top), (2, 11));
    assert!(b.clone().renumbered(&|f| (f != 1).then_some(f)).is_none());
    // The room round it is a cut too, but one with no wall of its own.
    let round = cuts(&shell, &TOL);
    let [c] = round.as_slice() else {
        panic!("{round:?}")
    };
    assert!(!c.walled());
    assert!(cuts(&pocketed([6.0, 8.0, 14.0, 8.0], 3.0), &TOL)[0].walled());
    // With a pocket in its top, that comes first.
    let shell = bossed(true);
    assert!(bosses(&shell, &TOL).is_empty());
    assert_eq!(cuts(&shell, &TOL)[0].faces, [11, 12, 13, 14, 15]);
    // A plate has none, a pocket's floor neither.
    assert!(bosses(&pocketed([6.0, 8.0, 14.0, 8.0], 3.0), &TOL).is_empty());
}

#[test]
fn pieces_keep_their_faces_through_new_numbers() {
    let h = one(&bored(12.0, 12.0, 6.0));
    let on = |f: usize| Some(f + 10);
    let moved = h.clone().renumbered(&on).unwrap();
    assert_eq!((moved.bore, moved.faces.as_slice()), (16, &[16, 17][..]));
    assert!(h.renumbered(&|f| (f != 7).then_some(f)).is_none());
}
