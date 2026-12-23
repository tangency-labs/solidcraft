use super::*;

/// The one body's name, volume, area and number of the kernel's faces.
#[track_caller]
fn holds(s: &mut Session, when: &str, volume: f64, area: f64) {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1, "{when}: {m}");
    let b = &bodies[0];
    assert_eq!((b["name"].as_str(), b["kernel"]["faces"].as_u64()), (Some("S"), Some(9)), "{when}: {b}");
    let (v, a) = (b["volume_mm3"].as_f64().unwrap(), b["area_mm2"].as_f64().unwrap());
    assert!(rel(v, volume) < 1e-9 && rel(a, area) < 1e-9, "{when}: volume {v}, area {a} against {volume}, {area}");
}

/// `variable-round-d-plate-0.69.0.sc`, saved by SolidCraft 0.69.0, is a plate 20 thick shaped like a D: a half
/// disc of radius 15 on a 30 by 20 rectangle. One variable round, picked on the arc of its top edge, grows from
/// 1 to 2 along the tangent chain of a side of 20, the arc and the other side of 20. All three edges are round.
///
/// Splitting the radius along the chain by arc length leaves this body open, so the split by curve parameter
/// is tried next. Without that second try only the arc is round, and the volume is 19045.555. The design opens
/// with all three rounds, as it was saved, and nothing is said.
///
/// By hand: the plate has `20 (30 * 20 + pi 15^2 / 2)`. A round of radius `r` takes `k r^2` off each millimetre of
/// a straight edge, `k = 1 - pi / 4`. The piece's centroid lies `c r` inside the edge, `c = (10 - 3 pi) / (12 - 3 pi)`,
/// so on the arc it takes `k r^2 (1 - c r / 15)`. With `r` growing evenly over the chain's length that sums up to
/// 19025.482. It leaves out that the ball's sections lean as the radius grows, hence the 0.1 below.
#[test]
fn a_variable_round_along_a_d_shaped_plate_saved_by_0_69_0_opens_the_same() {
    use std::f64::consts::PI;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/variable-round-d-plate-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let (volume, area) = (19025.544231046206, 4191.670041098048);
    let (length, k, c) = (40.0 + 15.0 * PI, 1.0 - PI / 4.0, (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI));
    let (r1, r2) = (1.0 + 20.0 / length, 2.0 - 20.0 / length);
    let rounded_off = k * length * (7.0 / 3.0 - c / 15.0 * (r2 * r2 * r2 * r2 - r1 * r1 * r1 * r1) / 4.0);
    let by_hand = 20.0 * (600.0 + PI * 225.0 / 2.0) - rounded_off;
    assert!((volume - by_hand).abs() < 0.1, "{volume} against {by_hand}");
    holds(&mut s, "shown as saved", volume, area);
    let said = s.settle_recheck(true);
    assert!(said.is_empty(), "{said:?}");
    assert!(!s.is_dirty());
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", volume, area);
}
