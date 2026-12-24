use super::*;

/// Each body's name and volume, in any order (a body kept as saved goes last).
#[track_caller]
fn holds(s: &mut Session, when: &str, want: &[(&str, f64)]) {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    let got: Vec<(&str, f64)> = bodies.iter().map(|b| (b["name"].as_str().unwrap(), b["volume_mm3"].as_f64().unwrap())).collect();
    let same = got.len() == want.len() && want.iter().all(|w| got.iter().any(|g| g.0 == w.0 && rel(g.1, w.1) < 1e-8));
    assert!(same, "{when}: {got:?} against {want:?}");
}

/// The error a step was left with, if any was.
fn refusal(s: &Session) -> Option<String> {
    s.model.results.iter().find_map(|r| r.error.clone())
}

/// #37636: `spline-touch-then-cross-cut-refused-0.70.0.sc`, saved by SolidCraft 0.70.0, is a plate
/// 2 high whose lower side is a spline, and a box whose flat top it touches and crosses 0.04
/// further on, cut from it. The box's depth was then changed from 5.5 to 5, which lowers its top
/// from y = 0.5 to y = 0, and there 0.70.0 refused the cut and saved the two apart.
///
/// The spline is a cubic Bezier of heights `Y` over `L = 4.976731381640748`, so the plate holds
/// `2 L (3 - (Y0 + Y1 + Y2 + Y3) / 4)`, the box `4 * 5 (L + 2)`, and the cut plate
/// `2 L (3 - integral of max(y, 0))`: 29.830212470, `y` changing sign once, at 0.439039411 of `L`.
/// The design opens as saved, the note says it came out differently, and Undo shows it cut.
#[test]
fn a_cut_where_a_spline_touches_then_crosses_refused_by_0_70_0_builds_when_its_design_is_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/spline-touch-then-cross-cut-refused-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("Plate", 29.91830106347404), ("Box", 139.53462763281496)];
    holds(&mut s, "shown as saved", &saved);
    assert!(refusal(&s).is_some(), "0.70.0 refused it");
    let said = s.settle_recheck(true).join(" ");
    assert_eq!(refusal(&s), None, "it builds now");
    assert!(said.contains("came out differently"), "{said}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(refusal(&s), None);
    holds(&mut s, "rebuilt", &[("Plate", 29.830212470)]);
}

/// #37636: `spline-touch-then-cross-sliver-0.70.0.sc`, saved by SolidCraft 0.70.0, holds the common
/// part of a plate 0.5 high and a box whose flat top the plate's spline side touches and then crosses:
/// the part under the crossing and a sliver beside the touch. With "Certify geometry" off, as here and
/// in the app, 0.70.0 refused its first way to build it and took the certified one, which gives the
/// sliver a fourth face; the first way stands now, with three. The kernel's result version makes the
/// open rebuild the design; it says what changed and keeps the saved bodies, and Undo shows the rebuilt.
///
/// The side is the cubic Bezier of heights `Y` over `L = 29.14922832757453`, so what lies below
/// y = 0 is `0.5 L` times the integral of `max(-y, 0)`: 0.258897408 in both.
#[test]
fn a_sliver_beside_a_touch_built_by_0_70_0_is_kept_as_saved() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/spline-touch-then-cross-sliver-0.70.0.sc");
    solidcraft_kernel::rigor::following_designs(|| {
        let mut s = Session::default();
        let reply = run(&mut s, "doc.open", json!({"path": path})).to_string();
        assert_eq!(refusal(&s), None);
        assert!(reply.contains("P came out differently") && reply.contains("4 faces saved, 3 rebuilt"), "{reply}");
        for (when, sliver) in [("kept as saved", 4), ("after Undo", 3)] {
            let m = run(&mut s, "inspect.measure", json!({}));
            let volume = m["total"]["volume_mm3"].as_f64().unwrap();
            assert!((volume - 0.258897408).abs() < 1e-8, "{when}: {m}");
            let faces: Vec<_> = m["bodies"].as_array().unwrap().iter().map(|b| (b["name"].as_str().unwrap(), b["faces"].as_u64().unwrap())).collect();
            assert!(faces.len() == 2 && faces.contains(&("P", sliver)) && faces.contains(&("P (1)", 5)), "{when}: {faces:?}");
            if sliver == 4 {
                run(&mut s, "edit.undo", json!({}));
            }
        }
    });
}
