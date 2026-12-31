use super::*;

fn deg(d: f64) -> f64 {
    d * PI / 180.0
}

/// #44942's linkage: pivots 60 mm apart, two arms of `arm` upright at 0, a 60 mm coupler and its
/// middle as the marker.
fn parallelogram(arm: f64) -> FourBar {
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

/// Ground 45, crank 20, coupler 50, rocker 40: the crank turns all the way round.
fn crank_rocker() -> FourBar {
    FourBar {
        rocker_pivot: [45.0, 0.0],
        crank: 20.0,
        coupler: 50.0,
        rocker: 40.0,
        marker: [25.0, 10.0],
        marker_height: 0.0,
        crank_at_zero: 0.0,
        ..parallelogram(20.0)
    }
}

fn near(a: [f64; 2], b: [f64; 2]) -> bool {
    distance(a, b) < 1e-9
}

#[test]
fn the_middle_of_the_coupler_follows_the_arms() {
    // The coupler stays level, so its middle is (30 - r sin t, r cos t).
    for (t, at) in [
        (0.0, [30.0, 20.0]),
        (30.0, [20.0, 300f64.sqrt()]),
        (60.0, [30.0 - 300f64.sqrt(), 10.0]),
    ] {
        let p = parallelogram(20.0).pose(deg(t));
        assert!(near(p.marker, at), "{t}: {p:?}");
        // The rocker stands as the crank does, so the angle to the level coupler is 90° - t.
        assert!(
            (p.transmission - deg(90.0 - t)).abs() < 1e-12 && p.open_by == 0.0,
            "{t}: {p:?}"
        );
    }
}

#[test]
fn the_same_turn_the_other_way_round_is_a_mirror_image() {
    let mirrored = FourBar {
        side: Side::Right,
        turn: -1.0,
        crank_at_zero: -FRAC_PI_2,
        ..parallelogram(20.0)
    };
    let mirrored = FourBar {
        marker: [30.0, 0.0],
        marker_height: 0.0,
        ..mirrored
    };
    for t in [0.0, 30.0, 60.0, 80.0] {
        let (a, b) = (
            parallelogram(20.0).pose(deg(t)).marker,
            mirrored.pose(deg(t)).marker,
        );
        assert!(near([a[0], -a[1]], b), "{t}: {a:?} {b:?}");
    }
}

/// Every link keeps its length and the angles follow on from one another through whole turns.
#[test]
fn a_crank_turned_round_twice_never_jumps() {
    let drag = FourBar {
        rocker_pivot: [20.0, 0.0],
        crank: 40.0,
        coupler: 45.0,
        rocker: 50.0,
        ..crank_rocker()
    };
    for bar in [
        crank_rocker(),
        crank_rocker().other_side(),
        drag.clone(),
        drag.other_side(),
    ] {
        let mut last = bar.pose(-TAU);
        for k in -1440..=1440 {
            let p = bar.pose(TAU * f64::from(k) / 1440.0);
            for (d, want) in [
                (distance(bar.crank_pivot, p.crank_pin), bar.crank),
                (distance(p.crank_pin, p.rocker_pin), bar.coupler),
                (distance(p.rocker_pin, bar.rocker_pivot), bar.rocker),
            ] {
                assert!((d - want).abs() < 1e-9, "{k}: {d} {want}");
            }
            assert!(
                near(
                    on(bar.rocker_pivot, unit(p.angles[3]), bar.rocker),
                    p.rocker_pin
                ),
                "{k}: {p:?}"
            );
            assert!(
                p.angles
                    .iter()
                    .zip(last.angles)
                    .all(|(a, b)| (a - b).abs() < 0.05),
                "{k}: {last:?} {p:?}"
            );
            last = p;
        }
        assert!(bar.check(-TAU, TAU, 0.0).unwrap().holds());
    }
}

#[test]
fn the_least_transmission_angle_is_found_between_the_ends() {
    // Crank and ground in line: 25 or 65 across. cos m = (50² + 40² - d²) / (2 · 50 · 40).
    let folded = ((4100.0 - 625.0) / 4000.0f64).det_acos();
    let stretched = PI - ((4100.0 - 4225.0) / 4000.0f64).det_acos();
    assert!(folded < stretched);
    let m = crank_rocker().check(deg(-50.0), deg(170.0), 0.0).unwrap();
    let (least, at) = m.least_transmission.unwrap();
    assert!((least - folded).abs() < 1e-12 && at.abs() < 1e-12, "{m:?}");
    // Asked for 40°: below it while d² < 4100 - 4000 cos 40°, and d² = 2425 - 1800 cos t.
    let half = ((2425.0 - 4100.0 + 4000.0 * deg(40.0).det_cos()) / 1800.0).det_acos();
    let m = crank_rocker()
        .check(deg(170.0), deg(-50.0), deg(40.0))
        .unwrap();
    let [s] = m.stretches[..] else {
        panic!("{m:?}")
    };
    assert_eq!(s.trouble, Trouble::Transmission);
    assert!(
        (s.from - half).abs() < 1e-9 && (s.to + half).abs() < 1e-9,
        "{s:?} {half}"
    );
    assert!(
        (m.follows_to - deg(-50.0)).abs() < 1e-12,
        "it still follows"
    );
}

#[test]
fn a_loop_that_opens_between_two_inputs_it_closes_at_is_found() {
    // 45 and 40 on one side, 84.9 on the other: |d| = 84.9 at the crank 40, ground 45 in line.
    let bar = FourBar {
        crank: 40.0,
        coupler: 64.9,
        rocker: 20.0,
        ..crank_rocker()
    };
    let edge = ((84.9f64 * 84.9 - 3625.0) / 3600.0).det_acos();
    let (a, b) = (PI - edge - 0.2, PI + edge + 0.2);
    assert!(
        bar.pose(a).open_by == 0.0 && bar.pose(b).open_by == 0.0 && edge > 0.01,
        "it closes at both ends"
    );
    for (from, to) in [(a, b), (b, a)] {
        let m = bar.check(from, to, 0.0).unwrap();
        let [s] = m.stretches[..] else {
            panic!("{m:?}")
        };
        assert_eq!(s.trouble, Trouble::Open);
        assert!(
            (s.from.min(s.to) - (PI - edge)).abs() < 1e-6
                && (s.from.max(s.to) - (PI + edge)).abs() < 1e-6,
            "{s:?}"
        );
        assert_eq!(m.follows_to, s.from);
    }
}

#[test]
fn links_in_one_line_are_a_dead_point_although_they_close() {
    // The parallelogram lies flat at 90°: it closes there and at both ends, and could cross over.
    let m = parallelogram(20.0).check(0.0, deg(120.0), 0.0).unwrap();
    let [s] = m.stretches[..] else {
        panic!("{m:?}")
    };
    assert_eq!(s.trouble, Trouble::DeadPoint);
    assert!(
        s.from < deg(90.0) && s.to > deg(90.0) && s.to - s.from < deg(0.5),
        "{s:?}"
    );
    assert_eq!(m.follows_to, s.from);
    assert!(
        parallelogram(20.0)
            .check(0.0, deg(60.0), deg(29.9))
            .unwrap()
            .holds()
    );
    assert!(
        !parallelogram(20.0)
            .check(0.0, deg(60.0), deg(30.1))
            .unwrap()
            .holds()
    );
}

#[test]
fn a_joint_past_its_range_between_the_ends_is_found() {
    // The rocker turns back where crank and coupler are in line, 70 or 30 from the crank's pivot.
    let bar = crank_rocker();
    let rocker = |reach: f64| PI - ((2025.0 + 1600.0 - reach * reach) / 3600.0).det_acos();
    let (far, close) = (rocker(70.0), rocker(30.0));
    let (lo, hi) = (far.min(close), far.max(close));
    let with = |min: f64, max: f64| {
        let mut b = bar.clone();
        b.joints[3] = JointRange {
            min,
            max,
            ..JointRange::default()
        };
        b.check(0.0, TAU, 0.0).unwrap()
    };
    assert!(
        with(lo - 1e-6, hi + 1e-6).holds(),
        "the whole swing is within them"
    );
    for (m, below) in [(with(lo + 0.01, 9.0), true), (with(-9.0, hi - 0.01), false)] {
        assert_eq!(m.stretches.len(), 1, "{m:?}");
        let s = m.stretches[0];
        assert_eq!(s.trouble, Trouble::Limit(Pin::RockerPivot));
        let middle = bar.values(f64::midpoint(s.from, s.to))[3];
        assert!(
            if below {
                middle < lo + 0.01
            } else {
                middle > hi - 0.01
            },
            "{s:?} {middle}"
        );
        assert!(
            [s.from, s.to].iter().all(|q| (bar.values(*q)[3]
                - if below { lo + 0.01 } else { hi - 0.01 })
            .abs()
                < 1e-7),
            "{s:?}"
        );
    }
}

/// The turning points against ten thousand poses: no angle goes past what is found at them.
#[test]
fn no_angle_goes_past_its_value_at_the_turning_points() {
    let drag = FourBar {
        rocker_pivot: [12.0, 16.0],
        crank: 40.0,
        coupler: 45.0,
        rocker: 50.0,
        ..crank_rocker()
    };
    let back = FourBar {
        turn: -1.0,
        crank_at_zero: 0.3,
        ..crank_rocker()
    };
    for bar in [crank_rocker(), drag, back.other_side()] {
        let stops = bar.turning_points(-1.0, 6.0);
        for w in stops.windows(2) {
            let (a, b) = (bar.values(w[0]), bar.values(w[1]));
            for k in 0..=1000 {
                let v = bar.values(w[0] + (w[1] - w[0]) * f64::from(k) / 1000.0);
                for i in 0..4 {
                    assert!(
                        v[i] > a[i].min(b[i]) - 1e-9 && v[i] < a[i].max(b[i]) + 1e-9,
                        "{i} at {k} of {w:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn nonsense_is_refused_not_followed() {
    assert!(crank_rocker().check(0.0, f64::NAN, 0.0).is_none());
    assert!(crank_rocker().check(0.0, 100.0 * TAU, 0.0).is_none());
    for bad in [0.0, -1.0, f64::INFINITY, f64::NAN] {
        assert!(
            FourBar {
                coupler: bad,
                ..crank_rocker()
            }
            .check(0.0, 1.0, 0.0)
            .is_none()
        );
    }
    // Pivots on one point: the distance across never changes.
    let same = FourBar {
        rocker_pivot: [0.0, 0.0],
        crank: 40.0,
        coupler: 30.0,
        rocker: 30.0,
        ..crank_rocker()
    };
    assert!(same.check(0.0, TAU, 0.0).unwrap().holds());
}
