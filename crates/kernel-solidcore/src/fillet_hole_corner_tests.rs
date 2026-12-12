//! Rounds picked together with a window corner whose floor has a hole coming up under the round.

use solidcore_record::Vec3;

use crate::{
    Body, BoolOp, FilletTurn,
    build::{box_solid, cylinder},
    fillet, fillet_removing, measure,
    ops::boolean,
};

/// A plate 200 x 20 x 120 with a window through its 20 (x 40 to 170, z 25 to 100), and a 6.8 mm
/// hole coming up from below through the window's floor, its axis 5.54 from the floor's left
/// corner, where a round of 16 lies over it.
fn plate_with_hole_by_a_corner() -> Body {
    let plate = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(200.0, 20.0, 120.0)).unwrap();
    let window = box_solid(Vec3::new(40.0, -1.0, 25.0), Vec3::new(170.0, 21.0, 100.0)).unwrap();
    let framed = boolean(&plate, &window, BoolOp::Cut).unwrap().unwrap();
    let bore = cylinder(Vec3::new(45.54, 10.0, -1.0), Vec3::Z, 3.4, 27.0).unwrap();
    boolean(&framed, &bore, BoolOp::Cut).unwrap().unwrap()
}

/// SMLib refuses every round picked with that corner ("trim_leaks": the floor under the round has
/// an opening), though the corner alone builds (carried on past its floor) and so does each other
/// corner alone. Picked together, the window's floor corners, and its four corners, build as each
/// does alone: the corner by the hole adds what it adds alone, and each other corner a whole
/// round, 16^2 (1 - pi/4) over the plate's 20.
#[test]
fn rounds_picked_with_a_corner_over_a_hole_build_as_each_alone() {
    let body = plate_with_hole_by_a_corner();
    let r = 16.0;
    let by_hole = Vec3::new(40.0, 5.0, 25.0);
    let before = measure(&body).unwrap().volume;
    let (alone, gone) = fillet_removing(&body, &[by_hole], r, FilletTurn::Mitre).unwrap();
    assert!(gone.is_empty());
    let hole_corner = measure(&alone).unwrap().volume - before;
    let whole = (1.0 - std::f64::consts::FRAC_PI_4) * r * r * 20.0;
    // the hole carries on up through the round: less than a whole round
    assert!(hole_corner > 0.5 * whole && hole_corner < whole - 1.0, "{hole_corner} of {whole}");
    let others = [Vec3::new(170.0, 5.0, 25.0), Vec3::new(40.0, 5.0, 100.0), Vec3::new(170.0, 5.0, 100.0)];
    for (n, rounds) in [(1, 1.0), (3, 3.0)] {
        let mut picks = vec![by_hole];
        picks.extend(others.iter().take(n));
        assert!(fillet(&body, &picks, r).is_err(), "{n}: SMLib refuses them together");
        let (out, gone) = fillet_removing(&body, &picks, r, FilletTurn::Mitre).unwrap_or_else(|e| panic!("{n}: {e}"));
        assert!(gone.is_empty(), "{n}: {gone:?}");
        assert!(out.validity().is_empty(), "{n}: {:?}", out.validity());
        let m = measure(&out).unwrap();
        let added = m.volume - before;
        let expected = hole_corner + whole * rounds;
        assert!(m.shells == 1 && (expected - added).abs() < 1e-6 * m.volume, "{n}: added {added}, expected {expected}");
    }
}
