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

/// `flat-lowered-past-a-bevel-0.69.0.sc`, saved by SolidCraft 0.69.0, holds three 20 x 20 x 10
/// blocks, each with its top edge at y = 20 chamfered (parameter Bevel, 1.5) and one more
/// feature, and then its top face moved in, past the chamfer:
/// - Rod, 5 in: a rod of radius 3 along Y at z = 4 stands 8 out of the side under the chamfer. The
///   rod is not behind the top face, so it stays whole: `20 x 20 x 5 + 9 pi 8`.
/// - Cavity, 2 in: a closed hole of radius 1 from z = 3 to 7: `20 x 20 x 8 - 4 pi`.
/// - Arm, 5 in: a 10 x 7 arm from z = 1 to 8 stands 7 out of that side and stays whole:
///   `20 x 20 x 5 + 10 x 7 x 7`.
///
/// None of these volumes depends on the chamfer, which the moves take away. The design opens and
/// recomputes to them with nothing to report, and so it does with another chamfer.
#[test]
fn flats_lowered_past_a_bevel_saved_by_0_69_0_keep_what_is_not_behind_them() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/flat-lowered-past-a-bevel-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let want = [("Rod", 2000.0 + 72.0 * PI, 9), ("Cavity", 3200.0 - 4.0 * PI, 9), ("Arm", 2490.0, 12)];
    holds(&mut s, "shown as saved", &want);
    let said = s.settle_recheck(true);
    assert!(said.is_empty() && !s.is_dirty(), "{said:?}");
    let built = |s: &mut Session, when: &str| {
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{when}: {:?}", s.model.results);
        holds(s, when, &want);
    };
    built(&mut s, "rebuilt");
    run(&mut s, "parameters.change", json!({"name": "Bevel", "expression": "1.6 mm"}));
    built(&mut s, "with a chamfer of 1.6");
}
