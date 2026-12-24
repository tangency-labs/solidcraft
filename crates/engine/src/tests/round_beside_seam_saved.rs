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
    let same = got.len() == want.len() && want.iter().all(|w| got.iter().any(|g| g.0 == w.0 && g.2 == w.2 && rel(g.1, w.1) < 1e-7));
    assert!(same, "{when}: {got:?} against {want:?}");
}

/// #36165: `shaft-round-beside-seam-0.69.0.sc`, saved by SolidCraft 0.69.0, is a shaft of radius 10 and
/// height 30 with a flat at y = 6 over its top 12, one upright edge of the flat rounded 1. The
/// cylinder's seam lies just outside that edge, and 0.69.0 lost the shaft below the flat.
///
/// Rebuilt, the whole shaft is there. The volume is worked out by hand, not read from a build. The
/// shaft less the flat is `3000 pi - 12 (100 acos(0.6) - 48) = 8888.023699`. The round's ball has its
/// centre at `(sqrt(56), 5)` and touches the flat at `(sqrt(56), 6)` and the wall 10/9 as far out as
/// the centre. Between those feet it takes 0.0410225 mm2 off the corner, over a height of 12:
/// 8887.531429 is left.
///
/// The design opens as saved, the note says Shaft came out differently, and Undo shows the whole shaft.
#[test]
fn a_round_beside_a_seam_that_0_69_0_lost_the_shaft_with_keeps_it() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shaft-round-beside-seam-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("Shaft", 3232.6646521880944, 5)];
    holds(&mut s, "shown as saved", &saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Shaft came out differently"), "{said}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", &[("Shaft", 8887.531428649721, 6)]);
}
