use super::*;

/// The volume of B, the only body, and its numbers of faces and edges in the kernel.
#[track_caller]
fn part(s: &mut Session) -> (f64, u64, u64) {
    let m = run(s, "inspect.measure", json!({}));
    let b = &m["bodies"][0];
    assert!(m["body_count"] == 1 && b["name"] == "B" && b["closed"] == true, "{m}");
    let count = |of: &str| b["kernel"][of].as_u64().unwrap();
    (b["volume_mm3"].as_f64().unwrap(), count("faces"), count("edges"))
}

/// #29693: `notched-cone-raised-0.70.0.sc`, saved by SolidCraft 0.70.0, is a cone of radius 25 to 10 and height
/// 50 with a notch of radius `a` = 1.2 down through its rim, at `c` = 10 from the axis and with its floor at 40.
/// Offset Face raises the top by the parameter `d`, and a hole of diameter 2 and depth 3 (`3 pi`) goes into the
/// raised top. It was made with `d` = 2 and then set to 8, which 0.70.0 refused, so it saved the cone as it was
/// at 50, with the hole in it: the notch takes 41.26452155 there (the height under the lower of cone and top,
/// integrated over the notch's circle).
///
/// The design opens like that, then rebuilt, the note naming the step that builds now: the top is at
/// 58, with a radius of 7.6, clear of the notch, which stays as a hole in the side. Undo shows it as
/// saved. The cone is `(25 - r) / 0.3` high at radius `r` and the mean of `r` over the notch's circle
/// is `c + a^2 / (8 c) + a^4 / (192 c^3) + ...`, so the notch takes `pi a^2 ((25 - mean) / 0.3 - 40)`.
/// The later hole is in the raised top.
#[test]
fn a_cone_top_0_70_0_would_not_raise_past_a_notch_is_shown_as_saved_and_raised_with_undo() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/notched-cone-raised-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let cone = |top: f64, height: f64| PI * height / 3.0 * (25.0 * 25.0 + 25.0 * top + top * top);
    let want = cone(10.0, 50.0) - 41.26452155 - 3.0 * PI;
    let saved = part(&mut s);
    assert!(rel(saved.0, want) < 1e-9 && saved.1 == 7, "shown as saved: {saved:?} against {want}");
    let said = s.settle_recheck(true).join(" ");
    crate::tests::rebuilt_then_undone(&mut s, &said, "B");
    let kept = part(&mut s);
    assert!(rel(kept.0, saved.0) < 1e-12 && (kept.1, kept.2) == (saved.1, saved.2), "kept as saved: {kept:?} against {saved:?}");
    run(&mut s, "edit.redo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let (a, c) = (1.2_f64, 10.0_f64);
    let mean = c + a * a / (8.0 * c) + a * a * a * a / (192.0 * c * c * c);
    let want = cone(7.6, 58.0) - PI * a * a * ((25.0 - mean) / 0.3 - 40.0) - 3.0 * PI;
    let raised = part(&mut s);
    // the rim is whole again, so the notch has one closed edge where it had several
    assert!(rel(raised.0, want) < 1e-8 && raised.1 == 7 && raised.2 < saved.2, "rebuilt: {raised:?} against {want}");
    let top = run(&mut s, "inspect.measure", json!({}))["bodies"][0]["bbox"]["max"][2].as_f64();
    assert!(top.is_some_and(|z| (z - 58.0).abs() < 1e-6), "the top is at {top:?}");
}
