use super::*;

const GAP: f64 = 3.0;

fn rect(x: f64, y: f64, w: f64, h: f64) -> Aabb2 {
    Aabb2 {
        min: Vec2::new(x, y),
        max: Vec2::new(x + w, y + h),
    }
}

/// A part 90 by 50.
fn field() -> Field {
    Field {
        outline: rect(0.0, 0.0, 90.0, 50.0),
        within: None,
        gap: GAP,
    }
}

/// Labels of boxes 30 by 7, each about one of `points`, with the places [`around`] gives.
fn labels(points: &[Vec2], field: &Field) -> Vec<Label> {
    let size = rect(0.0, 0.0, 30.0, 7.0);
    let (column, row) = (30.0 + GAP, 7.0 + GAP);
    let grid = Grid {
        column,
        row,
        rings: rings_for(points.len(), &field.outline, column, row),
    };
    let spots = around(field, &size, &grid, None);
    let spot = |at: &Vec2| Spot {
        at: *at,
        boxes: vec![rect(at.x, at.y, 30.0, 7.0)],
        ..Spot::default()
    };
    points
        .iter()
        .map(|to| Label {
            spots: spots.iter().map(spot).collect(),
            leaders: vec![Leader { from: 0, to: *to }],
        })
        .collect()
}

fn stand(labels: &[Label], fixed: &[Placed], field: &Field) -> Vec<Placed> {
    let chosen = arrange(labels, fixed, field);
    let found = labels.iter().zip(&chosen).map(|(label, spot)| {
        let spot = &label.spots[spot.expect("a place")];
        placed(&spot.boxes, &spot.lines, &label.leaders)
    });
    found.collect()
}

/// How many pairs have one covering the other, and how many have leaders that cross.
fn faults(all: &[Placed]) -> (usize, usize) {
    let pairs = || {
        all.iter()
            .enumerate()
            .flat_map(|(i, a)| all.iter().skip(i + 1).map(move |b| (a, b)))
    };
    let covering =
        pairs().filter(|(a, b)| covers(a, b, 0.0).is_some() || covers(b, a, 0.0).is_some());
    (
        covering.count(),
        pairs().filter(|(a, b)| leaders_cross(a, b)).count(),
    )
}

/// `count` points on the part, spread by a fixed rule that repeats nowhere near.
fn spread(count: usize) -> Vec<Vec2> {
    let part = |n: usize, by: f64| (n as f64 * by).fract();
    (1..=count)
        .map(|n| Vec2::new(90.0 * part(n, 0.618_034), 50.0 * part(n, 0.754_878)))
        .collect()
}

/// Twelve labels, and any other number up to forty: none over another or over the part, no two
/// leaders crossing, all of them short of the size the ring they need has.
#[test]
fn labels_stand_apart_off_the_part_with_no_crossing_leaders() {
    let field = field();
    for count in [1, 2, 5, 12, 25, 40] {
        let labels = labels(&spread(count), &field);
        let all = stand(&labels, &[], &field);
        assert_eq!(faults(&all), (0, 0), "{count} labels");
        let on_part = |p: &&Placed| p.boxes.iter().any(|b| meet(b, &field.outline));
        assert_eq!(all.iter().filter(on_part).count(), 0, "{count} labels");
        // Gaps of 3 between them: grown by nearly half of that, none touches another.
        let near = |a: &Placed, b: &Placed| covers(a, b, 1.49) == Some(Covered::Box);
        for (i, a) in all.iter().enumerate() {
            assert!(!all.iter().skip(i + 1).any(|b| near(a, b)), "{count}: {i}");
        }
        assert_eq!(
            arrange(&labels, &[], &field),
            arrange(&labels, &[], &field),
            "the same places every time"
        );
    }
}

/// All of them about one point: they still stand apart, and leaders that end together don't cross.
#[test]
fn labels_about_one_point_stand_apart() {
    let field = field();
    let labels = labels(&[Vec2::new(20.0, 30.0); 12], &field);
    assert_eq!(faults(&stand(&labels, &[], &field)), (0, 0));
}

/// Two boxes in one stack, each with a leader to its own point on one round edge: the stack goes
/// where the two don't cross each other either.
#[test]
fn leaders_of_one_stack_do_not_cross_each_other() {
    let field = field();
    let (column, row) = (33.0, 10.0);
    let grid = Grid {
        column,
        row,
        rings: 4,
    };
    let spots: Vec<Spot> = around(&field, &rect(0.0, 0.0, 30.0, 15.0), &grid, None)
        .iter()
        .map(|at| Spot {
            at: *at,
            boxes: vec![
                rect(at.x, at.y + 8.0, 30.0, 7.0),
                rect(at.x, at.y, 30.0, 7.0),
            ],
            ..Spot::default()
        })
        .collect();
    let sides = [
        Vec2::new(6.0, 0.0),
        Vec2::new(0.0, 6.0),
        Vec2::new(-6.0, 0.0),
        Vec2::new(0.0, -6.0),
    ];
    for (upper, lower) in sides
        .iter()
        .flat_map(|a| sides.iter().map(move |b| (*a, *b)))
    {
        let labels: Vec<Label> = [(15.0, 12.0), (75.0, 12.0), (15.0, 38.0), (75.0, 38.0)]
            .map(|(x, y)| Vec2::new(x, y))
            .into_iter()
            .map(|middle| Label {
                spots: spots.clone(),
                leaders: vec![
                    Leader {
                        from: 0,
                        to: middle + upper,
                    },
                    Leader {
                        from: 1,
                        to: middle + lower,
                    },
                ],
            })
            .collect();
        let all = stand(&labels, &[], &field);
        assert_eq!(faults(&all), (0, 0), "{upper:?} {lower:?}");
        for stack in &all {
            let [a, b] = stack.leaders.as_slice() else {
                panic!("two leaders")
            };
            assert!(!cross(a, b, 1e-9), "{upper:?} {lower:?}: {a:?} {b:?}");
        }
    }
}

/// Stacks of three at the four holes of a plate: beside each hole there is just room for its stack when the two on
/// one side share it, so none goes above or below the plate because its neighbour stands in the middle.
#[test]
fn stacks_on_one_side_make_room_for_each_other() {
    let field = Field {
        outline: rect(0.0, 0.0, 73.0, 48.6),
        within: None,
        gap: GAP,
    };
    let (column, row) = (24.4, 10.9);
    let grid = Grid {
        column,
        row,
        rings: 4,
    };
    // The value, the frame and the datum, down from it or up, with their left or right edges in line.
    let stack = |up: bool, right: bool| {
        [(13.6, 3.8, 17.8), (21.4, 7.9, 8.9), (7.9, 7.9, 0.0)].map(|(w, h, y)| {
            let x = if right { 21.4 - w } else { 0.0 };
            rect(x, if up { 21.6 - y - h } else { y }, w, h)
        })
    };
    let labels: Vec<Label> = [(12.2, 12.2), (60.8, 12.2), (12.2, 36.5), (60.8, 36.5)]
        .into_iter()
        .map(|(x, y)| {
            let middle = Vec2::new(x, y);
            let mut spots = Vec::new();
            for boxes in [
                stack(false, false),
                stack(false, true),
                stack(true, false),
                stack(true, true),
            ] {
                let places = around(&field, &rect(0.0, 0.0, 21.4, 21.6), &grid, Some(middle));
                spots.extend(places.iter().map(|at| {
                    let boxes: Vec<Aabb2> = boxes
                        .iter()
                        .map(|b| Aabb2 {
                            min: b.min + *at,
                            max: b.max + *at,
                        })
                        .collect();
                    // The value's line runs through the hole to its other side.
                    let value = (boxes[0].min + boxes[0].max) * 0.5;
                    let along = (middle - value) * (1.0 / (middle - value).length());
                    let side = if along.x > 0.0 { 6.8 } else { -6.8 };
                    Spot {
                        at: *at,
                        reach: (middle - value).length() - 3.6,
                        lines: vec![[value + Vec2::new(side, 0.0), middle + along * 3.6]],
                        boxes,
                    }
                }));
            }
            Label {
                spots,
                leaders: vec![
                    Leader {
                        from: 1,
                        to: middle,
                    },
                    Leader {
                        from: 2,
                        to: middle + Vec2::new(3.6, 0.0),
                    },
                ],
            }
        })
        .collect();
    let all = stand(&labels, &[], &field);
    assert_eq!(faults(&all), (0, 0));
    for (i, stack) in all.iter().enumerate() {
        let whole = hull(&Placed {
            boxes: stack.boxes.clone(),
            ..Placed::default()
        });
        assert!(
            whole.max.x < 0.0 || whole.min.x > 73.0,
            "stack {i} is beside the plate: {whole:?}"
        );
    }
}

/// The nearest place beside the part is taken: it would now be the fixed label's, so the label goes
/// to the next one, and the fixed one is not asked to move.
#[test]
fn a_label_goes_around_a_fixed_one() {
    let field = field();
    let labels = labels(&[Vec2::new(88.0, 47.0)], &field);
    let free = stand(&labels, &[], &field);
    let beside = rect(96.0, 43.0, 30.0, 7.0);
    assert_eq!(free[0].boxes, vec![beside], "two gaps from the part");
    let taken = placed(&[beside], &[], &[]);
    let moved = stand(&labels, std::slice::from_ref(&taken), &field);
    assert_ne!(moved[0].boxes, vec![beside]);
    assert_eq!(faults(&[moved[0].clone(), taken]), (0, 0));
}

/// A line of a fixed dimension beside the part, and the end of a leader: no box covers either.
#[test]
fn a_label_keeps_off_lines_and_leader_ends() {
    let field = field();
    let labels = labels(&[Vec2::new(85.0, 46.0)], &field);
    let line = [Vec2::new(100.0, 0.0), Vec2::new(100.0, 50.0)];
    let dimension = Placed {
        lines: vec![line],
        ..Placed::default()
    };
    let label = &stand(&labels, std::slice::from_ref(&dimension), &field)[0];
    assert_eq!(covers(label, &dimension, 0.0), None);
    let on_line = placed(&[rect(96.0, 43.0, 30.0, 7.0)], &[], &[]);
    assert_eq!(covers(&on_line, &dimension, 0.0), Some(Covered::Line));
    let end = placed(
        &[rect(200.0, 0.0, 5.0, 5.0)],
        &[],
        &[Leader {
            from: 0,
            to: Vec2::new(110.0, 45.0),
        }],
    );
    assert_eq!(covers(&on_line, &end, 0.0), Some(Covered::LeaderEnd));
    let label = &stand(&labels, std::slice::from_ref(&end), &field)[0];
    assert_eq!(covers(label, &end, 0.0), None);
}

/// What is seen is 200 by 110 around the part: twenty labels all stand in it. With no room for one
/// beside the part, it stands over the part, inside what is seen.
#[test]
fn labels_stay_in_what_is_seen_and_over_the_part_when_there_is_no_room_beside_it() {
    let seen = Field {
        within: Some(rect(-55.0, -30.0, 200.0, 110.0)),
        ..field()
    };
    let inside = |p: &Placed, seen: &Field| {
        let seen = seen.within.unwrap();
        p.boxes
            .iter()
            .all(|b| seen.contains(b.min) && seen.contains(b.max))
    };
    let all = stand(&labels(&spread(20), &seen), &[], &seen);
    assert_eq!(faults(&all).0, 0);
    assert!(all.iter().all(|p| inside(p, &seen)));
    let tight = Field {
        within: Some(rect(-5.0, -5.0, 100.0, 60.0)),
        ..field()
    };
    let all = stand(&labels(&spread(3), &tight), &[], &tight);
    assert_eq!(faults(&all).0, 0);
    assert!(all.iter().all(|p| inside(p, &tight)));
    // More than there is room for: they cover one another and are all seen.
    let all = stand(&labels(&spread(40), &tight), &[], &tight);
    assert!(faults(&all).0 > 0);
    assert!(all.iter().all(|p| inside(p, &tight)));
}

/// So many labels that the last crossings aren't looked for among three of them stand apart too.
#[test]
fn eighty_labels_stand_apart() {
    let field = field();
    let l = labels(&spread(80), &field);
    assert_eq!(faults(&stand(&l, &[], &field)).0, 0);
}

/// A leader starts square above or below the box over its width, at a corner past it, and at the
/// middle of the side facing an end beside the box.
#[test]
fn a_leader_starts_at_the_side_that_faces_its_end() {
    let b = rect(10.0, 10.0, 20.0, 6.0);
    let rows = [
        ((15.0, 0.0), (15.0, 10.0)),
        ((0.0, 0.0), (10.0, 10.0)),
        ((40.0, 30.0), (30.0, 16.0)),
        ((40.0, 11.0), (30.0, 13.0)),
        ((0.0, 15.0), (10.0, 13.0)),
    ];
    for ((x, y), (at_x, at_y)) in rows {
        assert_eq!(leader_start(&b, Vec2::new(x, y)), Vec2::new(at_x, at_y));
    }
}

/// Nothing to place, no places to choose from, and sizes that aren't numbers give no answer
/// instead of a failure.
#[test]
fn nothing_fails_without_places() {
    let field = field();
    assert_eq!(arrange(&[], &[], &field), Vec::<Option<usize>>::new());
    assert_eq!(arrange(&[Label::default()], &[], &field), vec![None]);
    let grid = Grid {
        column: f64::NAN,
        row: 0.0,
        rings: 3,
    };
    assert!(around(&field, &rect(0.0, 0.0, 1.0, 1.0), &grid, None).is_empty());
}
