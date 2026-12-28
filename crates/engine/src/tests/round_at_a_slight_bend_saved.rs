use super::*;

/// Each body's name, volume and number of faces, in any order (a body kept as saved goes last).
#[track_caller]
fn holds(s: &mut Session, when: &str, want: [(&str, f64, u64); 2]) {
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

/// #41815: `round-stops-at-a-bend-0.75.0.sc`, saved by SolidCraft 0.75.0, holds two plates 10 thick,
/// `B3` and `B8`. The front of each runs 30 along x and on from there for 40 at a bend of 3 and of
/// 8 degrees, back into the plate, whose other sides are at `x = -30`, `x = 40 cos bend` and `y = 30`.
/// The front's top edge is rounded 1, up to the bend.
///
/// 0.75.0 ended both rounds at the bend and left a step there: `(1 - pi/4) 30` off each plate. A round
/// at a bend of 2 degrees or more now runs on over the next side to where it leaves the plate, which takes
/// `(5/6 - pi/4) / tan bend` more, and the step's face is gone.
///
/// The design opens as saved and says that both came out differently; Undo shows the rounds that run on.
#[test]
fn rounds_that_stop_at_a_slight_bend_saved_by_0_75_0_open_as_saved() {
    let quarter = PI / 4.0;
    let plate = |bend: f64| {
        let (sin, cos) = bend.to_radians().det_sin_cos();
        10.0 * (900.0 + 40.0 * cos * (30.0 - 20.0 * sin)) - (1.0 - quarter) * 30.0
    };
    let runs_on = |bend: f64| (5.0 / 6.0 - quarter) / bend.to_radians().det_tan();
    let saved = [("B3", plate(3.0), 9), ("B8", plate(8.0), 9)];
    let rebuilt = [("B3", plate(3.0) - runs_on(3.0), 8), ("B8", plate(8.0) - runs_on(8.0), 8)];
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/round-stops-at-a-bend-0.75.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    holds(&mut s, "shown as saved", saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("B3 came out differently") && said.contains("B8 came out differently"), "{said}");
    holds(&mut s, "kept as saved", saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", rebuilt);
}
