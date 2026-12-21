use super::*;
use cad_geom::det::DetMath;
use std::f64::consts::PI;

/// The integral of `f` over `[0, b]` (Simpson).
fn integral(b: f64, f: impl Fn(f64) -> f64) -> f64 {
    let n = 2000;
    let step = b / f64::from(n);
    let weight = |i: i32| if i == 0 || i == n { 1.0 } else { f64::from(2 + 2 * (i % 2)) };
    (0..=n).map(|i| weight(i) * f(step * f64::from(i))).sum::<f64>() * step / 3.0
}

/// The area of the disc of radius `rho` on the near side of a line `gap` from its centre.
fn disc_within(rho: f64, gap: f64) -> f64 {
    let past = if rho <= gap { 0.0 } else { rho * rho * (gap / rho).det_acos() - gap * (rho * rho - gap * gap).sqrt() };
    PI * rho * rho - past
}

/// Opens `fixture`, saved by the 0.69.0 release CLI from #32012's design: a 40 x 30 x 10 plate
/// with a ball pocket of radius 5 centred at (0, 9, 10), inserted from its STEP file (which
/// splits the pocket's rim 1 from the plate's side), and `Rim`, a blend of that rim made at 1 and
/// then edited to 2, past the side. 0.69.0 refused it at 2 and saved the plate without it. This
/// build makes it (the blend family's pending result version,
/// `blend-split-rim-past-a-flat-faces-edge.txt`): opened and rebuilt, `Rim` has no error and the
/// plate has lost `taken`.
fn a_refused_rim_blend_builds_on_open(fixture: &str, taken: f64) {
    let plate = 12000.0 - 2.0 / 3.0 * PI * 125.0;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(fixture);
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({ "path": path }));
    let said = opened.settle_recheck(true).join(" ");
    let rim = opened.model.results.iter().find(|r| r.name == "Rim").expect("the blend");
    let (error, warning) = (rim.error.clone(), rim.warning.clone());
    let now = volume(&mut opened);
    assert!(error.is_none() && warning.is_none(), "{fixture}: {error:?} {warning:?}, said {said}");
    assert!((now - (plate - taken)).abs() < 1e-4, "{fixture}: {now} vs {}", plate - taken);
    assert_eq!(opened.model.state().bodies.len(), 1, "{fixture}: one body");
}

/// The chamfer's cone runs from radius 7 on the top face to 2 along the ball, cut off at the
/// plate's side, 6 from the pocket's axis.
#[test]
fn a_chamfer_past_the_side_refused_by_0_69_0_builds_on_open() {
    let (r, size, gap) = (5.0_f64, 2.0_f64, 6.0_f64);
    let turn = 2.0 * (size / (2.0 * r)).det_asin();
    let (deep, foot) = (r * turn.det_sin(), r * turn.det_cos());
    let taken = integral(deep, |z| disc_within(r + size - (r + size - foot) * z / deep, gap) - PI * (r * r - z * z));
    a_refused_rim_blend_builds_on_open("rim-chamfer-past-the-side-refused-0.69.0.sc", taken);
}

/// The round's ring runs from its contact on the top face to where it touches the ball, cut off
/// at the plate's side, 6 from the pocket's axis.
#[test]
fn a_round_past_the_side_refused_by_0_69_0_builds_on_open() {
    let (r, size, gap) = (5.0_f64, 2.0_f64, 6.0_f64);
    let contact = ((r + size) * (r + size) - size * size).sqrt();
    let taken = integral((size / (r + size)).det_acos(), |a| {
        let z = size * (1.0 - a.det_cos());
        (disc_within(contact - size * a.det_sin(), gap) - PI * (r * r - z * z)) * size * a.det_sin()
    });
    a_refused_rim_blend_builds_on_open("rim-round-past-the-side-refused-0.69.0.sc", taken);
}
