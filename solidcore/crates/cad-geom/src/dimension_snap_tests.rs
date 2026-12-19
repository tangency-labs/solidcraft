//! The snaps of a dragged dimension: the part offset, the spacings beside a parallel dimension, the
//! fractions between two, the middle along, and hostile numbers that snap nothing.

use super::*;
use cad_values::Seg2;

const DISTANCES: Distances = Distances {
    part_offset: 10.0,
    spacing: 7.0,
    gap: 1.0,
};

/// A horizontal dimension of the edge from (0, 20) to (40, 20), its line at y = 30 and its text's
/// centre 1.5 above it, in the middle.
const EXTENSIONS: [[Vec2; 2]; 2] = [
    [Vec2::new(0.0, 21.0), Vec2::new(0.0, 32.0)],
    [Vec2::new(40.0, 21.0), Vec2::new(40.0, 32.0)],
];
const DRAGGED: Drawn<'static> = Drawn {
    line: [Vec2::new(0.0, 30.0), Vec2::new(40.0, 30.0)],
    extensions: &EXTENSIONS,
    outline: &[],
    text: Vec2::new(20.0, 31.5),
};

/// A line beside the dragged one, across the same span, at `y`.
fn beside(y: f64) -> [Vec2; 2] {
    [Vec2::new(-5.0, y), Vec2::new(45.0, y)]
}

/// The text's across places, in order, as `(at, kind)`.
fn places(snaps: &Snaps) -> Vec<(f64, SnapKind)> {
    snaps.across.iter().map(|s| (s.at, s.kind)).collect()
}

#[test]
fn alone_a_dimension_snaps_to_the_part_offset_and_its_middle() {
    let snaps = snaps(DRAGGED, &[], DISTANCES).unwrap();
    assert_eq!(snaps.unit, Vec2::new(1.0, 0.0));
    // The edge at 20, plus 10, plus the text's lift of 1.5.
    assert_eq!(places(&snaps), [(31.5, SnapKind::PartOffset)]);
    assert_eq!(
        snaps.along,
        [Snap {
            at: 20.0,
            kind: SnapKind::Centre
        }]
    );
}

#[test]
fn a_parallel_dimension_beside_it_gives_whole_spacings_both_ways() {
    let snaps = snaps(DRAGGED, &[beside(37.0)], DISTANCES).unwrap();
    let lift = 1.5;
    let want: Vec<(f64, SnapKind)> = [
        (16.0, SnapKind::Spacing { steps: 3 }),
        (23.0, SnapKind::Spacing { steps: 2 }),
        // 37 - 7 = 30 is also the part offset, which is kept.
        (30.0, SnapKind::PartOffset),
        (44.0, SnapKind::Spacing { steps: 1 }),
        (51.0, SnapKind::Spacing { steps: 2 }),
        (58.0, SnapKind::Spacing { steps: 3 }),
    ]
    .into_iter()
    .map(|(at, kind)| (at + lift, kind))
    .collect();
    assert_eq!(places(&snaps), want);
}

#[test]
fn between_two_parallel_dimensions_it_snaps_to_halves_thirds_and_quarters() {
    // 21 apart, so no spacing falls on a fraction.
    let snaps = snaps(
        DRAGGED,
        &[beside(30.0), beside(51.0)],
        Distances {
            part_offset: 0.0,
            spacing: 0.0,
            gap: 1.0,
        },
    )
    .unwrap();
    let fractions: Vec<(f64, SnapKind)> = places(&snaps);
    let lift = 1.5;
    let want = [
        (35.25, SnapKind::Fraction { num: 1, den: 4 }),
        (37.0, SnapKind::Fraction { num: 1, den: 3 }),
        (40.5, SnapKind::Fraction { num: 1, den: 2 }),
        (44.0, SnapKind::Fraction { num: 2, den: 3 }),
        (45.75, SnapKind::Fraction { num: 3, den: 4 }),
    ]
    .map(|(at, kind)| (at + lift, kind));
    assert_eq!(fractions, want);
}

#[test]
fn two_dimensions_on_one_line_leave_no_gap_to_divide() {
    let snaps = snaps(DRAGGED, &[beside(37.0), beside(37.0)], DISTANCES).unwrap();
    assert!(
        snaps
            .across
            .iter()
            .all(|s| !matches!(s.kind, SnapKind::Fraction { .. })),
        "{snaps:?}"
    );
}

#[test]
fn a_slanted_or_distant_dimension_gives_no_snaps() {
    let slanted = [Vec2::new(0.0, 40.0), Vec2::new(40.0, 41.0)];
    let off_to_the_side = [Vec2::new(60.0, 40.0), Vec2::new(90.0, 40.0)];
    let vertical = [Vec2::new(20.0, 40.0), Vec2::new(20.0, 80.0)];
    let snaps = snaps(DRAGGED, &[slanted, off_to_the_side, vertical], DISTANCES).unwrap();
    assert_eq!(places(&snaps), [(31.5, SnapKind::PartOffset)]);
}

#[test]
fn a_line_running_the_other_way_or_below_snaps_the_same() {
    // The same dimension below its edge, its line drawn right to left: the part offset is below.
    let extensions = [
        [Vec2::new(0.0, 19.0), Vec2::new(0.0, 8.0)],
        [Vec2::new(40.0, 19.0), Vec2::new(40.0, 8.0)],
    ];
    let below = Drawn {
        line: [Vec2::new(40.0, 10.0), Vec2::new(0.0, 10.0)],
        extensions: &extensions,
        outline: &[],
        text: Vec2::new(20.0, 8.5),
    };
    let snaps = snaps(below, &[beside(3.0)], DISTANCES).unwrap();
    let p = Vec2::new(20.0, 3.0 + 7.0 - 1.5 + 0.3);
    let moved = snapped(p, snaps.unit, &snaps.across, &snaps.along, 1.0);
    // The text's centre sits 1.5 below the line when the line runs right to left: the line at 10.
    assert_eq!(moved.across.map(|s| s.kind), Some(SnapKind::PartOffset));
    assert!((moved.at.y - 8.5).abs() < 1e-12, "{moved:?}");
}

#[test]
fn a_point_in_a_snaps_zone_lands_on_it_and_one_outside_stays() {
    let snaps = snaps(DRAGGED, &[beside(37.0)], DISTANCES).unwrap();
    let near = snapped(
        Vec2::new(20.6, 45.0),
        snaps.unit,
        &snaps.across,
        &snaps.along,
        1.0,
    );
    assert!(near.at.dist(Vec2::new(20.0, 45.5)) < 1e-12, "{near:?}");
    assert_eq!(
        (near.across.map(|s| s.kind), near.along.map(|s| s.kind)),
        (Some(SnapKind::Spacing { steps: 1 }), Some(SnapKind::Centre))
    );
    let far = snapped(
        Vec2::new(25.0, 48.0),
        snaps.unit,
        &snaps.across,
        &snaps.along,
        1.0,
    );
    assert_eq!(
        (far.at, far.across, far.along),
        (Vec2::new(25.0, 48.0), None, None)
    );
}

#[test]
fn hostile_numbers_snap_nothing_and_never_panic() {
    let nan = f64::NAN;
    for line in [
        [Vec2::new(0.0, 30.0), Vec2::new(0.0, 30.0)],
        [Vec2::new(nan, 30.0), Vec2::new(40.0, 30.0)],
    ] {
        assert_eq!(
            snaps(Drawn { line, ..DRAGGED }, &[], DISTANCES),
            None,
            "{line:?}"
        );
    }
    assert_eq!(
        snaps(
            Drawn {
                text: Vec2::new(20.0, f64::INFINITY),
                ..DRAGGED
            },
            &[],
            DISTANCES
        ),
        None
    );
    for bad in [0.0, -7.0, nan, f64::INFINITY] {
        let snaps = snaps(
            DRAGGED,
            &[beside(37.0)],
            Distances {
                part_offset: bad,
                spacing: bad,
                gap: 1.0,
            },
        )
        .unwrap();
        assert!(snaps.across.is_empty(), "{bad}: {snaps:?}");
    }
    let wild = [
        beside(nan),
        beside(1e300),
        beside(-1e300),
        [Vec2::new(nan, nan), Vec2::new(1.0, 1.0)],
    ];
    let snaps = snaps(DRAGGED, &wild, DISTANCES).unwrap();
    assert!(snaps.across.iter().all(|s| s.at.is_finite()), "{snaps:?}");
    for zone in [0.0, -1.0, nan, f64::INFINITY] {
        let moved = snapped(
            Vec2::new(20.0, 31.5),
            Vec2::new(1.0, 0.0),
            &[Snap {
                at: 31.5,
                kind: SnapKind::PartOffset,
            }],
            &[],
            zone,
        );
        assert_eq!(moved.across, None, "{zone}");
    }
}

/// A line past the nearest the snaps come from still keeps a snap off itself: with its line at 30 and
/// lines at every whole number from 40 to 72, the line at 65 gives 72 (65 + 7), where a line stands.
#[test]
fn no_snap_lands_on_any_line_beside_it_however_far() {
    let beside: Vec<f64> = (40..=72).map(f64::from).collect();
    assert!(beside.len() > MAX_NEIGHBOURS);
    let snaps = across_snaps(None, 1.0, 30.0, &beside, DISTANCES);
    let on_a_line: Vec<&Snap> = snaps
        .iter()
        .filter(|s| beside.iter().any(|line| (s.at - line).abs() <= 1e-9))
        .collect();
    assert!(on_a_line.is_empty(), "{on_a_line:?}");
}

#[test]
fn a_crowded_sheet_gives_at_most_its_nearest_neighbours_snaps() {
    let crowd: Vec<[Vec2; 2]> = (0..500).map(|i| beside(40.0 + f64::from(i))).collect();
    let snaps = snaps(DRAGGED, &crowd, DISTANCES).unwrap();
    let most = 1 + MAX_NEIGHBOURS * 2 * usize::from(STEPS) + (MAX_NEIGHBOURS - 1) * FRACTIONS.len();
    assert!(snaps.across.len() <= most, "{}", snaps.across.len());
    // The nearest are kept: the line at 40 gives 33 (40 - 7, plus the lift), where no line stands.
    assert!(
        snaps.across.iter().any(|s| (s.at - 34.5).abs() < 1e-9),
        "{snaps:?}"
    );
}

/// An extension line's end at the dimension line follows it; its end by the part, its first, stays.
/// Also a short one, measured at y = 0 with its line at y = 2: it runs from y = 1 to y = 4, so its
/// end by the part is the nearer to the line.
#[test]
fn an_extension_line_stretches_with_its_dimension_line() {
    let (near, far) = (Vec2::new(30.0, 2.0), Vec2::new(30.0, 12.0));
    assert_eq!(
        extension_moved([near, far], Vec2::new(0.0, 5.0)),
        [near, Vec2::new(30.0, 17.0)]
    );
    let (by_part, past_line) = (Vec2::new(30.0, 1.0), Vec2::new(30.0, 4.0));
    assert_eq!(
        extension_moved([by_part, past_line], Vec2::new(0.0, 1.0)),
        [by_part, Vec2::new(30.0, 5.0)]
    );
}

#[test]
fn only_a_move_across_moves_the_line() {
    let flat = Vec2::new(1.0, 0.0);
    assert_eq!(
        line_moved_by(flat, Vec2::new(5.0, -2.0)),
        Vec2::new(0.0, -2.0)
    );
    assert_eq!(
        line_moved_by(flat, Vec2::new(5.0, 0.0)),
        Vec2::new(0.0, 0.0)
    );
    let up = Vec2::new(0.0, 1.0);
    assert_eq!(line_moved_by(up, Vec2::new(3.0, 9.0)), Vec2::new(3.0, 0.0));
}

/// The dragged dimension's line is above its edge at y = 20: a point below the edge is on the
/// other side, where the line has other snaps; on the edge counts as the line's side.
#[test]
fn a_point_past_what_is_measured_is_on_its_other_side() {
    let flat = Vec2::new(1.0, 0.0);
    let reach = snaps(DRAGGED, &[], DISTANCES).unwrap().reach;
    assert_eq!(reach, Some(20.0));
    let own = side(flat, reach, DRAGGED.line[0]);
    assert_eq!(side(flat, reach, Vec2::new(5.0, 40.0)), own);
    assert_eq!(side(flat, reach, Vec2::new(5.0, 20.0)), own);
    assert_eq!(side(flat, reach, Vec2::new(5.0, 19.0)), -own);
    assert_eq!(side(flat, None, Vec2::new(5.0, 19.0)), 1.0);
}

/// A block under the measured edge at y = 20, from x = 0 to 40, down to `bottom`: its outline on paper.
fn block(bottom: f64) -> Vec<Seg2> {
    let corners = [
        (0.0, 20.0),
        (40.0, 20.0),
        (40.0, bottom),
        (0.0, bottom),
        (0.0, 20.0),
    ];
    corners
        .windows(2)
        .map(|w| Seg2::Line {
            a: Vec2::new(w[0].0, w[0].1),
            b: Vec2::new(w[1].0, w[1].1),
        })
        .collect()
}

/// The snaps of the edge at y = 20 dimensioned below the block, its line at y = -25 and its text 1.5
/// above the line, with the block's `outline`.
fn below(outline: &[Seg2]) -> Snaps {
    let extensions = [
        [Vec2::new(0.0, 19.0), Vec2::new(0.0, -27.0)],
        [Vec2::new(40.0, 19.0), Vec2::new(40.0, -27.0)],
    ];
    let dragged = Drawn {
        line: [Vec2::new(0.0, -25.0), Vec2::new(40.0, -25.0)],
        extensions: &extensions,
        outline,
        text: Vec2::new(20.0, -23.5),
    };
    snaps(dragged, &[], DISTANCES).unwrap()
}

#[test]
fn past_a_thick_part_the_part_offset_is_clear_of_its_far_outline() {
    // The block reaches down to y = -10: 10 below that, plus the lift. Measured from the edge alone it
    // would be at 10, inside the block.
    assert_eq!(
        places(&below(&block(-10.0))),
        [(-18.5, SnapKind::PartOffset)]
    );
}

#[test]
fn on_its_own_side_the_part_offset_is_clear_of_an_outline_past_what_is_measured() {
    // Two hole centres at y = 10, under the block's top at 20: the line clears the top, not the centres.
    let extensions = [
        [Vec2::new(0.0, 11.0), Vec2::new(0.0, 32.0)],
        [Vec2::new(40.0, 11.0), Vec2::new(40.0, 32.0)],
    ];
    let outline = block(-10.0);
    let dragged = Drawn {
        line: [Vec2::new(0.0, 30.0), Vec2::new(40.0, 30.0)],
        extensions: &extensions,
        outline: &outline,
        text: Vec2::new(20.0, 31.5),
    };
    assert_eq!(
        places(&snaps(dragged, &[], DISTANCES).unwrap()),
        [(31.5, SnapKind::PartOffset)]
    );
}

#[test]
fn only_the_outline_within_its_span_moves_the_part_offset() {
    let mut outline = block(-10.0);
    // A tab off to the side, past the span: no effect.
    outline.push(Seg2::Line {
        a: Vec2::new(60.0, -40.0),
        b: Vec2::new(80.0, -40.0),
    });
    // A slope leaving the span at x = 40, where it has come down to y = -20.
    outline.push(Seg2::Line {
        a: Vec2::new(30.0, -10.0),
        b: Vec2::new(50.0, -30.0),
    });
    let at = places(&below(&outline));
    assert_eq!(at.len(), 1, "{at:?}");
    assert!(
        (at[0].0 + 28.5).abs() < 1e-9 && at[0].1 == SnapKind::PartOffset,
        "{at:?}"
    );
}

#[test]
fn a_curved_outline_is_followed_round() {
    // A half circle of radius 5 hanging under y = -10 at x = 20: its lowest point at y = -15.
    let mut outline = block(-10.0);
    outline.push(Seg2::Arc {
        center: Vec2::new(20.0, -10.0),
        radius: 5.0,
        start: std::f64::consts::PI,
        sweep: std::f64::consts::PI,
    });
    let at = places(&below(&outline));
    assert!(
        (at[0].0 + 23.5).abs() < 0.02 && at[0].1 == SnapKind::PartOffset,
        "{at:?}"
    );
}

#[test]
fn an_outline_with_no_numbers_leaves_the_part_offset_on_what_is_measured() {
    let outline = [Seg2::Line {
        a: Vec2::new(f64::NAN, -50.0),
        b: Vec2::new(20.0, f64::INFINITY),
    }];
    // Measured from the edge alone: 20 - 10, plus the lift.
    assert_eq!(places(&below(&outline)), [(11.5, SnapKind::PartOffset)]);
}

/// The work of one ask is the outline's pieces once each and the lines beside it once each, so a
/// part with ten times the outline, or a sheet with ten times the dimensions, costs ten times the
/// work, not more (no wall time is asserted).
#[test]
fn one_ask_reads_each_outline_piece_and_each_line_beside_it_once() {
    let extensions = [
        [Vec2::new(0.0, 19.0), Vec2::new(0.0, -27.0)],
        [Vec2::new(40.0, 19.0), Vec2::new(40.0, -27.0)],
    ];
    for copies in [1usize, 10, 100] {
        let outline: Vec<Seg2> = (0..copies).flat_map(|_| block(-10.0)).collect();
        let others: Vec<[Vec2; 2]> = (0..copies * 3)
            .map(|i| {
                [
                    Vec2::new(0.0, -40.0 - i as f64),
                    Vec2::new(40.0, -40.0 - i as f64),
                ]
            })
            .collect();
        let dragged = Drawn {
            line: [Vec2::new(0.0, -25.0), Vec2::new(40.0, -25.0)],
            extensions: &extensions,
            outline: &outline,
            text: Vec2::new(20.0, -23.5),
        };
        let (snaps, work) = snaps_counted(dragged, &others, DISTANCES);
        assert!(snaps.is_some());
        assert_eq!(
            work,
            Work {
                pieces: 4 * copies,
                beside: 3 * copies
            },
            "{copies}"
        );
    }
}
