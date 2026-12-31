use super::*;
use std::f64::consts::{FRAC_PI_2, PI};

const NONE: [f64; 2] = [f64::NEG_INFINITY, f64::INFINITY];

/// #44942's linkage standing at `turn`, in the plane of `x` and `y` through `at`, its values
/// counted from where the arms are upright, and the middle of the coupler.
fn hinges(arm: f64, turn: f64, at: Vec3, x: Vec3, y: Vec3) -> ([Hinge; 4], Vec3) {
    let z = x.cross(y);
    let p = |a: f64, b: f64, h: f64| at + x * a + y * b + z * h;
    let turned = x * turn.det_cos() + y * turn.det_sin();
    let (dx, dy) = (-arm * turn.det_sin(), arm * turn.det_cos());
    // The crank's joint is on another height than the others, and the coupler's axes point down.
    let hinge = |a: Vec3, base: Vec3, moving: Vec3, axis: Vec3, forward: bool| Hinge {
        base: Seat { origin: a, x: base },
        moving: Seat {
            origin: a,
            x: moving,
        },
        axis,
        forward,
        range: NONE,
    };
    let down = z * -1.0;
    let hinges = [
        hinge(p(0.0, 0.0, 0.0), x, turned, z, true),
        hinge(p(dx, dy, 5.0), turned, x, down, true),
        hinge(p(60.0 + dx, dy, 5.0), x, turned, down, false),
        hinge(p(60.0, 0.0, 5.0), x, turned, z, true),
    ];
    (hinges, p(30.0 + dx, dy, 7.0))
}

/// In space: the plane tilted and set off, seen along its own directions.
fn axes() -> Axes {
    let (x, y) = (Vec3::new(0.6, 0.8, 0.0), Vec3::new(-0.48, 0.36, 0.8));
    Axes {
        origin: Vec3::new(3.0, -4.0, 12.0),
        x,
        y,
        z: x.cross(y),
    }
}

fn standing(arm: f64, turn: f64) -> ([Hinge; 4], Vec3, Seen) {
    let a = axes();
    let (h, marker) = hinges(arm, turn, a.origin, a.x, a.y);
    // The coupler does not turn: each arm's joints turn by the same angle.
    let seen = read(&h, marker, &a, [turn, turn, turn, turn], None).unwrap();
    (h, marker, seen)
}

#[test]
fn a_linkage_is_read_the_same_wherever_it_stands() {
    for turn in [0.0, 0.4, 1.2, -0.7] {
        let (_, marker, seen) = standing(20.0, turn);
        let l = &seen.linkage;
        for (got, want) in [
            (l.crank, 20.0),
            (l.coupler, 60.0),
            (l.rocker, 20.0),
            (l.ground(), 60.0),
            (l.crank_at_zero, FRAC_PI_2),
        ] {
            assert!((got - want).abs() < 1e-9, "{turn}: {l:?}");
        }
        assert!(
            (l.marker[0] - 30.0).abs() < 1e-9 && l.marker[1].abs() < 1e-9 && l.side == Side::Left,
            "{l:?}"
        );
        // The joints' values where it stands, by the linkage alone.
        assert!(
            l.values(turn).iter().all(|v| (v - turn).abs() < 1e-9),
            "{turn}: {:?}",
            l.values(turn)
        );
        // And at 30°: the middle at (20, 10 √3), 7 above the crank's joint.
        let a = axes();
        let want = a.origin + a.x * 20.0 + a.y * 300f64.sqrt() + a.z * 7.0;
        assert!((seen.drawn(l, PI / 6.0).1 - want).len() < 1e-9);
        assert!((seen.drawn(l, turn).1 - marker).len() < 1e-9);
        let (p, off) = seen.in_plane(want + a.z * 2.0);
        assert!((p[0] - 20.0).abs() < 1e-9 && (off - 2.0).abs() < 1e-9);
    }
}

#[test]
fn whole_turns_in_a_stored_value_are_kept() {
    let a = axes();
    let (h, marker) = hinges(20.0, 0.4, a.origin, a.x, a.y);
    let stored = [0.4 + 2.0 * TAU, 0.4, 0.4 - TAU, 0.4];
    let seen = read(&h, marker, &a, stored, None).unwrap();
    assert!(
        seen.linkage
            .values(stored[0])
            .iter()
            .zip(stored)
            .all(|(a, b)| (a - b).abs() < 1e-9),
        "{:?}",
        seen.linkage.values(stored[0])
    );
}

#[test]
fn an_axis_out_of_line_and_a_link_without_length_are_refused() {
    let a = axes();
    let (h, marker) = hinges(20.0, 0.4, a.origin, a.x, a.y);
    let mut tilted = h;
    tilted[2].axis = a.z + a.x * 1e-3;
    assert_eq!(
        read(&tilted, marker, &a, [0.4; 4], None),
        Err(NoFourBar::NotParallel(Pin::RockerPin))
    );
    let (flat, marker) = hinges(0.0, 0.4, a.origin, a.x, a.y);
    assert_eq!(
        read(&flat, marker, &a, [0.4; 4], None),
        Err(NoFourBar::NoLength)
    );
    let mut none = h;
    none[1].axis = Vec3::ZERO;
    assert_eq!(
        read(&none, marker, &a, [0.4; 4], None),
        Err(NoFourBar::NotNumbers)
    );
}

#[test]
fn a_dimension_set_moves_one_side_of_one_joint() {
    let (h, marker, seen) = standing(20.0, 0.0);
    let a = axes();
    let pivot = Dimension::RockerPivot(a.x);
    for (dimension, now, value, at) in [
        (Dimension::Crank, 20.0, 18.0, a.y * 18.0 + a.z * 5.0),
        (
            Dimension::Rocker,
            20.0,
            18.0,
            a.x * 60.0 + a.y * 18.0 + a.z * 5.0,
        ),
        (
            Dimension::Coupler,
            60.0,
            59.0,
            a.x * 59.0 + a.y * 20.0 + a.z * 5.0,
        ),
        (Dimension::Ground, 60.0, 61.0, a.x * 61.0 + a.z * 5.0),
        (pivot, 60.0, 58.0, a.x * 58.0 + a.z * 5.0),
        (Dimension::CrankPivot(a.y), 0.0, 2.0, a.y * 2.0),
    ] {
        assert!(
            (seen.measure(dimension) - now).abs() < 1e-9,
            "{dimension:?}"
        );
        let to = placed_at(&h, dimension, now, value).unwrap();
        assert!((to - (a.origin + at)).len() < 1e-9, "{dimension:?}: {to:?}");
        // Read back with that side moved: the dimension is what was asked, the others are as they were.
        let mut moved = h;
        let (pin, second) = placed_by(dimension);
        let joint = moved
            .iter_mut()
            .zip(PINS)
            .find(|(_, p)| *p == pin)
            .unwrap()
            .0;
        if second {
            joint.moving.origin = to;
        } else {
            joint.base.origin = to;
        }
        let again = read(&moved, marker, &a, [0.0; 4], Some(Side::Left)).unwrap();
        assert!(
            (again.measure(dimension) - value).abs() < 1e-9,
            "{dimension:?}"
        );
        let told = seen.with(&seen.linkage, dimension, value);
        assert!(
            numbers(&told)
                .iter()
                .zip(numbers(&again.linkage))
                .all(|(a, b)| *a == b || (a - b).abs() < 1e-9),
            "{dimension:?}: {told:?} {again:?}"
        );
    }
}

#[test]
fn only_straight_dimensions_are_told_from_a_few() {
    let bar = |arm: f64, coupler: f64| FourBar {
        coupler,
        ..standing(arm, 0.0).2.linkage
    };
    let ranges = [[15.0, 25.0], [50.0, 70.0]];
    let mut built = 0;
    let s = Straight::new(&ranges, &mut |v| {
        built += 1;
        Some(bar(v[0], v[1] * 2.0 - v[0]))
    })
    .unwrap();
    let l = s.at(&[17.0, 61.0]).unwrap();
    assert!(
        built == 7
            && (l.crank - 17.0).abs() < 1e-9
            && (l.coupler - 105.0).abs() < 1e-9
            && (l.rocker - 17.0).abs() < 1e-9,
        "{l:?}"
    );
    assert!(
        Straight::new(&ranges, &mut |v| Some(bar(v[0], v[1] * v[0]))).is_none(),
        "a product is not"
    );
    assert!(
        Straight::new(&ranges, &mut |v| (v[0] < 20.0).then(|| bar(v[0], v[1]))).is_none(),
        "one can't be built"
    );
}

/// Ground 45, crank 20 upright, coupler 50, rocker 40, every joint at 0 there. A crank of 46 is
/// longer than the ground. The angles by the law of cosines: the coupler then stands at -0.12584
/// in place of 0.41133 and the rocker at 1.45538 in place of 1.55007, not a turn further.
#[test]
fn a_dimension_set_adds_no_whole_turn_to_a_joint() {
    let a = axes();
    let p = |x: f64, y: f64| a.origin + a.x * x + a.y * y;
    let rocker = 1.550_07f64;
    // By the same law the rocker's pin, to 1e-4, then on the circle about the crank's.
    let (q, pin) = (
        Vec2::new(
            45.0 + 40.0 * rocker.det_cos(),
            40.0 * rocker.det_sin() - 20.0,
        ),
        20.0,
    );
    let long = 50.0 / (q.x * q.x + q.y * q.y).sqrt();
    let joint = |at: Vec3| Hinge {
        base: Seat { origin: at, x: a.x },
        moving: Seat { origin: at, x: a.x },
        axis: a.z,
        forward: true,
        range: NONE,
    };
    let h = [
        joint(p(0.0, 0.0)),
        joint(p(0.0, pin)),
        joint(p(q.x * long, pin + q.y * long)),
        joint(p(45.0, 0.0)),
    ];
    let seen = read(&h, p(10.0, pin), &a, [0.0; 4], None).unwrap();
    let longer = seen.with(&seen.linkage, Dimension::Crank, 46.0);
    let [crank, crank_pin, _, rocker_pivot] = longer.values(seen.input);
    assert!(crank.abs() < 1e-9);
    assert!((crank_pin + 0.537_17).abs() < 1e-3, "{crank_pin}");
    assert!((rocker_pivot + 0.094_69).abs() < 1e-3, "{rocker_pivot}");
}
