use super::*;
use crate::prism::tests::{TOL, arc, circle, line, part, plate_profile, read};
use cad_values::Plane;

fn of(rules: &Rules, what: Measure) -> Vec<(f64, bool)> {
    let of = rules.dimensions.iter().filter(|d| d.size.what == what);
    of.map(|d| (d.measured, d.drives)).collect()
}

fn near(got: &[(f64, bool)], want: &[(f64, bool)]) -> bool {
    got.len() == want.len()
        && got
            .iter()
            .zip(want)
            .all(|(a, b)| (a.0 - b.0).abs() < 1e-9 && a.1 == b.1)
}

#[test]
fn the_whole_size_drives_and_the_straight_stretch_follows() {
    let rules = plate_profile(3.0, 6.0).rules(&[], &TOL).unwrap();
    assert!(near(&of(&rules, Measure::Width), &[(40.0, true)]));
    assert!(near(&of(&rules, Measure::Height), &[(24.0, true)]));
    assert!(near(&of(&rules, Measure::Radius), &[(3.0, true)]));
    assert!(near(&of(&rules, Measure::Diameter), &[(6.0, true)]));
    assert!(near(&of(&rules, Measure::X), &[(12.0, true)]));
    assert!(near(&of(&rules, Measure::Y), &[(12.0, true)]));
    // 40 - 3 along the lower side and 24 - 3 up the right one.
    assert!(near(
        &of(&rules, Measure::Straight),
        &[(37.0, false), (21.0, false)]
    ));
}

#[test]
fn the_straight_stretch_drives_when_asked_and_the_height_follows() {
    let p = plate_profile(3.0, 6.0);
    let first = p.rules(&[], &TOL).unwrap();
    let right = first
        .dimensions
        .iter()
        .find(|d| (d.measured - 21.0).abs() < 1e-9)
        .unwrap();
    let height = Size {
        what: Measure::Height,
        on: (0, 3),
    };
    assert_eq!(right.instead, Some(height));
    let rules = p.rules(&[right.size], &TOL).unwrap();
    let whole = rules.dimensions.iter().find(|d| d.size == height).unwrap();
    assert_eq!(whole.instead, Some(right.size));
    assert!(near(&of(&rules, Measure::Width), &[(40.0, true)]));
    assert!(near(&of(&rules, Measure::Height), &[(24.0, false)]));
    assert!(near(&of(&rules, Measure::Radius), &[(3.0, true)]));
    assert!(of(&rules, Measure::Straight).contains(&(rules.dimensions[0].measured, true)));
    assert_eq!(
        rules.dimensions.iter().filter(|d| d.drives).count(),
        first.dimensions.iter().filter(|d| d.drives).count(),
        "one takes the other's place"
    );
}

/// A step of half a thousandth in a wall 1000 away is there: the whole width is the outer wall's,
/// and the other one's place is its own.
#[test]
fn the_whole_size_is_that_of_the_outermost_side() {
    let (near, far) = (999.9995, 1000.0);
    let loops = vec![vec![
        line([0.0, 0.0], [near, 0.0]),
        line([near, 0.0], [near, 10.0]),
        line([near, 10.0], [far, 10.0]),
        line([far, 10.0], [far, 20.0]),
        line([far, 20.0], [0.0, 20.0]),
        line([0.0, 20.0], [0.0, 0.0]),
    ]];
    let p = read(&part(&loops, &[5.0], &Plane::XY), &Plane::XY).unwrap();
    let rules = p.rules(&[], &TOL).unwrap();
    let whole = rules
        .dimensions
        .iter()
        .find(|d| d.size.what == Measure::Width)
        .unwrap();
    assert!((whole.measured - far).abs() < 1e-9);
    assert!(
        (p.side(whole.size.on).unwrap().a.x - far).abs() < 1e-9,
        "{whole:?}"
    );
    let own = of(&rules, Measure::X);
    assert!(own.iter().any(|(x, _)| (x - near).abs() < 1e-9), "{own:?}");
    assert!(!own.iter().any(|(x, _)| (x - far).abs() < 1e-9), "{own:?}");
}

/// Every outline is held, and by no more than it has to be: as many dimensions as it has left.
#[test]
fn other_outlines_are_held_too() {
    let l = vec![vec![
        line([0.0, 0.0], [30.0, 0.0]),
        line([30.0, 0.0], [30.0, 10.0]),
        line([30.0, 10.0], [10.0, 10.0]),
        line([10.0, 10.0], [10.0, 20.0]),
        line([10.0, 20.0], [0.0, 20.0]),
        line([0.0, 20.0], [0.0, 0.0]),
    ]];
    // Width, height, and the two walls inside the box.
    let slot = vec![vec![
        line([5.0, 0.0], [25.0, 0.0]),
        arc([25.0, 0.0], [25.0, 10.0], [25.0, 5.0], 1.0),
        line([25.0, 10.0], [5.0, 10.0]),
        arc([5.0, 10.0], [5.0, 0.0], [5.0, 5.0], 1.0),
    ]];
    // Width and height.
    let triangle = vec![vec![
        line([0.0, 0.0], [30.0, 0.0]),
        line([30.0, 0.0], [12.0, 20.0]),
        line([12.0, 20.0], [0.0, 0.0]),
    ]];
    // Width, height, and how far along the top corner is.
    let disc = vec![vec![circle([7.0, 7.0], 7.0)], vec![circle([7.0, 7.0], 2.0)]];
    // The outer diameter; the inner one and its centre.
    // Two walls on one line beside a notch are held by one dimension.
    let notch = vec![vec![
        line([0.0, 0.0], [30.0, 0.0]),
        line([30.0, 0.0], [30.0, 12.0]),
        line([30.0, 12.0], [20.0, 12.0]),
        line([20.0, 12.0], [20.0, 8.0]),
        line([20.0, 8.0], [10.0, 8.0]),
        line([10.0, 8.0], [10.0, 12.0]),
        line([10.0, 12.0], [0.0, 12.0]),
        line([0.0, 12.0], [0.0, 0.0]),
    ]];
    for (name, loops, drives) in [
        ("L", l, 4),
        ("slot", slot, 2),
        ("triangle", triangle, 3),
        ("disc", disc, 4),
        ("notch", notch, 5),
    ] {
        let heights = vec![5.0; loops.len()];
        let p = read(&part(&loops, &heights, &Plane::XY), &Plane::XY).unwrap();
        assert_eq!(p.unresolved, [], "{name}");
        let rules = p.rules(&[], &TOL).unwrap_or_else(|| panic!("{name}"));
        let n = rules.dimensions.iter().filter(|d| d.drives).count();
        assert_eq!(n, drives, "{name}: {rules:?}");
    }
}

#[test]
fn a_dimension_is_measured_again_on_another_profile() {
    let (before, after) = (plate_profile(3.0, 6.0), plate_profile(5.0, 6.0));
    let rules = before.rules(&[], &TOL).unwrap();
    let measured: Vec<f64> = rules
        .dimensions
        .iter()
        .map(|d| after.measure(d.size).unwrap())
        .collect();
    let want: Vec<f64> = rules
        .dimensions
        .iter()
        .map(|d| match d.size.what {
            Measure::Radius => 5.0,
            Measure::Straight => d.measured - 2.0,
            _ => d.measured,
        })
        .collect();
    for (a, b) in measured.iter().zip(&want) {
        assert!((a - b).abs() < 1e-9, "{measured:?}, not {want:?}");
    }
}
