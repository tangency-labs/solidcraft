use super::*;

/// Each body's name, volume and number of faces, in any order (a body kept as saved goes last).
#[track_caller]
fn holds(s: &mut Session, when: &str, want: &[(&str, f64, u64)]) {
    let m = run(s, "inspect.measure", json!({}));
    let got: Vec<(&str, f64, u64)> = m["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["name"].as_str().unwrap(), b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap()))
        .collect();
    let same = got.len() == want.len() && want.iter().all(|w| got.iter().any(|g| g.0 == w.0 && g.2 == w.2 && rel(g.1, w.1) < 1e-9));
    assert!(same, "{when}: {got:?} against {want:?}");
}

/// `rounds-in-turns-left-sharp-0.69.0.sc`, saved by SolidCraft 0.69.0: the 80 x 60 x 10 plate with a
/// fin, a ledge and a block of solidcore-ops' `rounds_in_turns_that_overflow_round_every_asked_edge`,
/// and one fillet of 5 on the plate's edges, the block's four uprights and the fin's upright.
/// 0.69.0 left one of the block's uprights sharp (16 (1 - pi/4) 25 too much) and said nothing.
/// Opened, the design is shown and kept as it was saved, and says that it came out differently;
/// Undo takes the rebuild, with every edge round.
///
/// The volume is that test's: the plate 35000 + 9500 pi / 3, the fin, ledge and block 1600 + 300 +
/// 4096, less the block's uprights, 4 x 16 (1 - pi/4) 25, and the fin's edge, 15 long, which takes
/// 20 less the integral of sqrt(25 - t^2) from 1 to 5, a unit of length.
///
/// Test change (r45): 27 faces. Rounds of 5 above and below take the plate's whole height of 10, so each of its
/// sides is one half cylinder and each corner one piece of a ball: 8. The plate's top and bottom, 5 flats
/// of the fin, 2 of the ledge and 5 of the block make 14, the fin's round and the block's uprights 5.
#[test]
fn rounds_in_turns_left_sharp_saved_by_0_69_0() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/rounds-in-turns-left-sharp-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("Plate", 50606.881887428724, 30)];
    holds(&mut s, "shown as saved", &saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let under = |t: f64| t / 2.0 * (25.0 - t * t).sqrt() + 12.5 * solidcraft_math::det::asin(t / 5.0);
    let square = (1.0 - std::f64::consts::FRAC_PI_4) * 25.0;
    let sharp = 35_000.0 + 9500.0 * std::f64::consts::PI / 3.0 + 1600.0 + 300.0 + 4096.0 - 4.0 * 16.0 * square;
    let round = sharp - 15.0 * (20.0 - (under(5.0) - under(1.0)));
    holds(&mut s, "rebuilt", &[("Plate", round, 27)]);
}
