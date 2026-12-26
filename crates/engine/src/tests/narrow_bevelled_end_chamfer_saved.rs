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

/// #33634: `narrow-bevelled-end-chamfer-0.69.0.sc`, saved by SolidCraft 0.69.0, holds a 20 thick
/// tab: 60 x 20, then two 45 degree bevels 3 long down to a 10 x 14 end, 27820 mm³. Its two long
/// bottom edges have an 8 mm chamfer. Each takes 32 * 60 = 1920 along the edge and, at a depth t
/// into the bevel, a triangle of side 8 - t.
/// 0.69.0 let the bevel's plane run on past the bevel, so t went from 0 to 8, 8³ / 6 on each side:
/// 23809.3333, cutting into the narrow end. The chamfer stops where the bevel does, t from 0 to 3,
/// (8³ - 5³) / 6 = 64.5 on each side: 23851. It opens as saved and says so; Undo takes the right one.
#[test]
fn a_chamfer_past_a_narrow_bevelled_end_saved_by_0_69_0_opens_as_saved() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/narrow-bevelled-end-chamfer-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("P", 23980.0 - 512.0 / 3.0, 14)];
    holds(&mut s, "shown as saved", &saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", &[("P", 23851.0, 14)]);
}
