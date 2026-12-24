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

/// #32233: `large-round-into-hole-refused-0.69.0.sc`, saved by SolidCraft 0.69.0: a block
/// 60000 x 25000 x 40000 with a hole of radius 5000 through its height, and an edge along y rounded
/// 8000, whose round reaches 0.01 past the hole's rim. 0.69.0 refused the round and saved the block
/// with the hole alone. The round takes `(1 - pi/4) 8000² 25000`. Where it overlaps the hole it is
/// at most `0.01² / 16000` deep, so what both would take is under 1e-8 mm³.
///
/// The design opens as saved, the note says Block came out differently, and Undo shows the round.
#[test]
fn a_large_round_just_into_a_hole_refused_by_0_69_0_builds_when_opened() {
    let saved = 6e13 - PI * 5000.0 * 5000.0 * 40000.0;
    let rebuilt = saved - (1.0 - PI / 4.0) * 8000.0 * 8000.0 * 25000.0;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/large-round-into-hole-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), saved) < 1e-9, "shown as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Block came out differently"), "{said}");
    assert!(rel(volume(&mut s), saved) < 1e-9, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!(rel(volume(&mut s), rebuilt) < 1e-9, "rebuilt: {} against {rebuilt}", volume(&mut s));
}

/// #32233: `offset-round-just-into-hole-refused-0.70.0.sc`, saved by SolidCraft 0.70.0: a block
/// 600 x 250 x 400 with a hole of radius 80 through its height, 31 short of the side `x = 600`, and
/// that side's top edge rounded 30. Offset Face then moves the side in by `In`, made at 0.5 and
/// edited to 1.0001, so the round put back on it reaches 0.0001 past the hole's rim. 0.70.0 refused
/// that and saved the block as it is before the Offset Face.
///
/// The round takes `(1 - pi/4) 30² 250` before and after the move, and the move takes
/// `1.0001 x 250 x 400`. Where the round overlaps the hole it is at most `0.0001² / 60` deep, so what
/// both would take is under 1e-10 mm³.
#[test]
fn an_offset_face_whose_round_just_reaches_a_hole_refused_by_0_70_0_builds_when_opened() {
    let saved = 6e7 - PI * 80.0 * 80.0 * 400.0 - (1.0 - PI / 4.0) * 30.0 * 30.0 * 250.0;
    let rebuilt = saved - 1.0001 * 250.0 * 400.0;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-round-just-into-hole-refused-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), saved) < 1e-9, "shown as saved: {}", volume(&mut s));
    assert_eq!(s.model.results.iter().filter(|r| r.error.is_some()).count(), 1, "0.70.0 refused the Offset Face: {:?}", s.model.results);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Block came out differently"), "{said}");
    assert!(rel(volume(&mut s), saved) < 1e-9, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!(rel(volume(&mut s), rebuilt) < 1e-9, "rebuilt: {} against {rebuilt}", volume(&mut s));
}

/// solidcraft#37583: `wave-rim-round-refused-0.71.0.sc`, saved by SolidCraft 0.71.0: a plate 10
/// thick over `0 <= x <= 60`, one side straight at `y = -24`, the other a spline through the
/// points `(x, 8 sin(2 pi x / 30))` every 2.5, its top edge rounded by the parameter `R`, made at
/// 2 and edited to 8.5. The spline's crests bend tighter than that, so 0.71.0 refused it and saved
/// the plate without the round.
///
/// The spline is as much above `y = 0` as below: the plate is `60 x 24 x 10`. What the round takes is
/// integrated apart from the kernel: at the depth `8.5 (1 - cos a)` the side stands in from the
/// profile P by `1 - sin a` of the way to the ball's contact on the top, which over a crest is the
/// one point of the ball that touches both its sides.
#[test]
fn a_round_past_a_wave_s_crests_refused_by_0_71_0_builds_when_opened() {
    let (saved, taken) = (14400.0, 1436.866);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/wave-rim-round-refused-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), saved) < 1e-9, "shown as saved: {}", volume(&mut s));
    assert_eq!(s.model.results.iter().filter(|r| r.error.is_some()).count(), 1, "0.71.0 refused the round: {:?}", s.model.results);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo"), "{said}");
    assert!(rel(volume(&mut s), saved) < 1e-9, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let got = saved - volume(&mut s);
    assert!((got - taken).abs() < 0.01, "the round takes {got}, not {taken}");
}
