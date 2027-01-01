use super::*;
use crate::four_bar::{JointRange, Side};
use std::f64::consts::FRAC_PI_2;

fn deg(d: f64) -> f64 {
    d * PI / 180.0
}

fn arms(arm: f64) -> FourBar {
    FourBar {
        crank_pivot: [0.0, 0.0],
        rocker_pivot: [60.0, 0.0],
        crank: arm,
        coupler: 60.0,
        rocker: arm,
        marker: [30.0, 0.0],
        marker_height: 0.0,
        crank_at_zero: FRAC_PI_2,
        turn: 1.0,
        side: Side::Left,
        joints: [JointRange::default(); 4],
    }
}

/// #44942's points: the middle of the coupler with 20 mm arms, (30 - 20 sin t, 20 cos t).
fn points(given: bool) -> Vec<Target> {
    [
        (0.0, [30.0, 20.0]),
        (30.0, [20.0, 17.320508]),
        (60.0, [12.679492, 10.0]),
    ]
    .map(|(t, point)| Target {
        height: None,
        point,
        input: given.then_some(deg(t)),
    })
    .to_vec()
}

fn task<'a>(targets: &'a [Target], ranges: &'a [[f64; 2]], now: &'a [f64]) -> Task<'a> {
    Task {
        start: 0.0,
        end: deg(80.0),
        targets,
        tolerance: 0.01,
        transmission: 0.0,
        ranges,
        now,
        starts: 16,
        answers: 4,
    }
}

fn found(task: &Task, shape: impl Fn(&[f64]) -> Option<FourBar>) -> Found {
    fit(task, &mut |v| shape(v), &mut |_| true).unwrap()
}

#[test]
fn one_length_for_both_arms_is_found_from_the_points() {
    for given in [true, false] {
        let points = points(given);
        let f = found(&task(&points, &[[15.0, 25.0]], &[16.0]), |v| {
            Some(arms(v[0]))
        });
        let c = &f.candidates[0];
        assert!(
            f.complete && f.starts_done == 16 && c.verdict == Verdict::Fits,
            "{f:?}"
        );
        assert!((c.values[0] - 20.0).abs() < 1e-6 && c.worst < 1e-6, "{c:?}");
        for (h, t) in c.hits.iter().zip([0.0, 30.0, 60.0]) {
            assert!((h.input - deg(t)).abs() < 1e-6, "{given}: {h:?}");
        }
        // At 60° the arms stand 30° from the coupler.
        let least = c
            .legs
            .iter()
            .filter_map(|m| m.least_transmission)
            .map(|(t, _)| t)
            .fold(PI, f64::min);
        assert!((least - deg(30.0)).abs() < 1e-6);
    }
}

#[test]
fn a_range_without_the_length_is_no_fit() {
    // The marker is |20 - r| from each point, so 18 is the best of 15 to 18: 2 mm at every one.
    let points = points(true);
    let f = found(&task(&points, &[[15.0, 18.0]], &[16.0]), |v| {
        Some(arms(v[0]))
    });
    let c = &f.candidates[0];
    assert_eq!(c.verdict, Verdict::Misses);
    assert!(
        (c.values[0] - 18.0).abs() < 1e-9 && c.hits.iter().all(|h| (h.error - 2.0).abs() < 1e-6),
        "{c:?}"
    );
    assert!(f.candidates.iter().all(|c| c.verdict != Verdict::Fits));
}

/// Three lengths and a pivot, from the marker's places on a linkage worked out beforehand.
#[test]
fn several_dimensions_are_found_together() {
    let want = [18.0, 55.0, 42.0, 47.0];
    let shape = |v: &[f64]| {
        Some(FourBar {
            crank: v[0],
            coupler: v[1],
            rocker: v[2],
            rocker_pivot: [v[3], 0.0],
            marker: [30.0, 12.0],
            marker_height: 0.0,
            crank_at_zero: 0.0,
            ..arms(20.0)
        })
    };
    let made = shape(&want).unwrap();
    let points: Vec<Target> = [20.0, 70.0, 120.0, 200.0, 260.0, 330.0]
        .map(|t| Target {
            height: None,
            point: made.pose(deg(t)).marker,
            input: Some(deg(t)),
        })
        .to_vec();
    let f = found(
        &task(
            &points,
            &[[12.0, 25.0], [45.0, 65.0], [35.0, 50.0], [40.0, 55.0]],
            &[20.0, 50.0, 40.0, 45.0],
        ),
        shape,
    );
    let c = &f.candidates[0];
    assert_eq!(c.verdict, Verdict::Fits);
    assert!(
        c.values.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-3),
        "{:?}",
        c.values
    );
}

#[test]
fn free_points_keep_their_order() {
    // Asked for the other way round, the points can't be met in turn.
    let mut points = points(false);
    points.reverse();
    let f = found(&task(&points, &[[15.0, 25.0]], &[20.0]), |v| {
        Some(arms(v[0]))
    });
    let c = &f.candidates[0];
    assert!(c.verdict != Verdict::Fits && c.worst > 1.0, "{c:?}");
    assert!(c.hits.windows(2).all(|w| w[0].input <= w[1].input), "{c:?}");
}

#[test]
fn points_on_both_ways_of_assembling_it_are_no_fit() {
    let bar = arms(20.0);
    let points = [
        Target {
            height: None,
            point: bar.pose(0.0).marker,
            input: Some(0.0),
        },
        Target {
            height: None,
            point: bar.other_side().pose(deg(60.0)).marker,
            input: Some(deg(60.0)),
        },
    ];
    let f = found(&task(&points, &[[19.5, 20.5]], &[20.0]), |v| {
        Some(arms(v[0]))
    });
    assert!(
        f.candidates.iter().all(|c| c.verdict != Verdict::Fits),
        "{f:?}"
    );
    let c = f
        .candidates
        .iter()
        .find(|c| c.verdict == Verdict::Jumps)
        .unwrap();
    assert!(
        c.hits[0].error < 1e-6 && c.hits[1].other_side < 1e-6 && c.hits[1].error > 1.0,
        "{c:?}"
    );
}

#[test]
fn points_met_on_either_side_of_a_gap_are_no_fit() {
    // It closes at 150° and 210°, not at 180°, where 85 is more than 84.9.
    let bar = |v: &[f64]| {
        Some(FourBar {
            rocker_pivot: [45.0, 0.0],
            crank: 40.0,
            coupler: v[0],
            rocker: 20.0,
            crank_at_zero: 0.0,
            ..arms(20.0)
        })
    };
    let made = bar(&[64.9]).unwrap();
    let points = [150.0, 210.0].map(|t| Target {
        height: None,
        point: made.pose(deg(t)).marker,
        input: Some(deg(t)),
    });
    let t = Task {
        start: deg(150.0),
        ..task(&points, &[[64.5, 64.95]], &[64.6])
    };
    let f = found(&t, bar);
    assert!(
        f.candidates.iter().all(|c| c.verdict != Verdict::Fits),
        "{f:?}"
    );
    let c = f
        .candidates
        .iter()
        .find(|c| c.verdict == Verdict::Breaks)
        .unwrap();
    assert!(
        (c.values[0] - 64.9).abs() < 1e-4
            && c.legs[1]
                .stretches
                .iter()
                .any(|s| s.trouble == Trouble::Open),
        "{c:?}"
    );
}

#[test]
fn a_stopped_search_says_so() {
    let points = points(true);
    let t = task(&points, &[[15.0, 25.0]], &[16.0]);
    let f = fit(&t, &mut |v| Some(arms(v[0])), &mut |tried| tried < 4).unwrap();
    assert!(
        !f.complete && f.starts_done == 0 && f.tried <= 4 && f.candidates.len() == 1,
        "{f:?}"
    );
}

#[test]
fn dimensions_without_a_linkage_are_counted() {
    let points = points(true);
    let f = found(&task(&points, &[[15.0, 25.0]], &[16.0]), |_| None);
    assert!(f.candidates.is_empty() && f.no_linkage == f.tried && f.complete);
}

#[test]
fn nonsense_is_refused() {
    let points = points(true);
    let go = |t: &Task| fit(t, &mut |v| Some(arms(v[0])), &mut |_| true);
    assert!(
        go(&task(&points, &[[25.0, 15.0]], &[16.0])).is_none(),
        "a range the wrong way round"
    );
    assert!(go(&task(&[], &[[15.0, 25.0]], &[16.0])).is_none());
    assert!(go(&task(&points, &[], &[])).is_none());
    assert!(go(&task(&points, &[[15.0, f64::NAN]], &[16.0])).is_none());
    assert!(go(&task(&points, &[[15.0, 25.0]], &[16.0, 17.0])).is_none());
}

/// A marker whose height is a dimension of its own, over points 3 high: 3 brings it there, and 2,
/// the most of the second range, leaves it 1 above or below each of them.
#[test]
fn a_height_is_met_or_missed_like_a_place() {
    let points: Vec<Target> = points(true)
        .into_iter()
        .map(|t| Target {
            height: Some(3.0),
            ..t
        })
        .collect();
    let shape = |v: &[f64]| {
        Some(FourBar {
            marker_height: v[0],
            ..arms(20.0)
        })
    };
    let f = found(&task(&points, &[[0.0, 5.0]], &[0.5]), shape);
    let c = &f.candidates[0];
    assert!(
        c.verdict == Verdict::Fits && (c.values[0] - 3.0).abs() < 1e-3,
        "{c:?}"
    );
    let f = found(&task(&points, &[[0.0, 2.0]], &[0.5]), shape);
    let c = &f.candidates[0];
    assert!(
        c.verdict == Verdict::Misses && (c.worst - 1.0).abs() < 1e-6,
        "{c:?}"
    );
}

/// Twenty turns to the first target are more than a motion is checked over: such a task is
/// refused, not answered without the first way.
#[test]
fn inputs_too_far_apart_are_refused() {
    let at = |d: f64| Target {
        point: [30.0, 20.0],
        height: None,
        input: Some(deg(d)),
    };
    let targets = [at(3600.0), at(3240.0)];
    let far = |start: f64| Task {
        start: deg(start),
        ..task(&targets, &[[15.0, 25.0]], &[16.0])
    };
    let answer = |t: &Task| fit(t, &mut |v| Some(arms(v[0])), &mut |_| true);
    assert!(answer(&far(-3600.0)).is_none());
    let near = answer(&far(0.0)).unwrap();
    assert!(
        near.candidates
            .iter()
            .all(|c| c.legs.len() == 2 && c.legs.len() == c.hits.len())
    );
}

/// A piece at a time it finds the same, and each piece is one linkage.
#[test]
fn a_search_in_steps_finds_the_same() {
    let whole = found(&task(&points(true), &[[15.0, 25.0]], &[16.0]), |v| {
        Some(arms(v[0]))
    });
    let mut work = crate::steps::Steps::new(async {
        let points = points(true);
        let task = task(&points, &[[15.0, 25.0]], &[16.0]);
        fit_in_steps(&task, &mut |v| Some(arms(v[0])), &mut |_| true).await
    });
    let mut pieces = 0;
    let f = loop {
        if let Some(f) = work.go_on(&|| false) {
            break f.unwrap();
        }
        pieces += 1;
    };
    assert_eq!((&f, pieces), (&whole, whole.tried));
}
