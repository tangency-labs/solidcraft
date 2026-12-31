//! A sheet trimmed by a ball as wide as itself, in a design saved with the corners left on.

use super::*;

/// The area of the design's body `Sheet`.
fn sheet(s: &mut Session) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    let sheet = bodies.iter().find(|b| b["name"] == "Sheet").unwrap();
    sheet["area_mm2"].as_f64().unwrap()
}

/// `ball-trim-keeps-corners-0.71.0.sc`, saved by SolidCraft 0.71.0 (`solidcraft-cli run --save`): a flat
/// sheet 4.942 mm wide (`Sheet`), trimmed by a ball of radius 2.471 mm that crosses one of its long
/// edges by 4.4e-7 mm and stops that much short of the other, keeping the middle. What is kept is the
/// ball's circle less the segments past the sheet's edges: the one past the crossed edge, and the one
/// past the near end, 2.4203 mm from the middle. 0.71.0 left the sheet's corners past the crossed edge
/// on, 33.734863 mm², and said nothing (#39190).
///
/// It opens as saved. The rebuild gives another sheet, so the saved one is kept and the message says
/// so; undoing that takes the rebuilt one.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form
fn a_ball_trim_0_71_0_saved_with_its_corners_opens_as_saved_and_rebuilds_as_the_disc() {
    let r = 1.235_534_606_978_542_4_f64.hypot(2.140_008_713_796_479_6);
    let segment = |d: f64| if d < r { r * r * (d / r).acos() - d * (r * r - d * d).sqrt() } else { 0.0 };
    let disc = PI * r * r
        - [2.471_069_657_562_558, 2.471_068_770_351_611_7, 2.420_309_278_820_184_3, 4.892_029_576_566_720_6].map(segment).iter().sum::<f64>();
    // the sheet's tolerance, along the circle
    let slack = 2e-5 * 2.0 * PI * r;
    let saved = 33.734_863_086;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/ball-trim-keeps-corners-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let shown = sheet(&mut s);
    assert!((shown - saved).abs() < 1e-6, "shown as saved: {shown}, {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    let kept = sheet(&mut s);
    assert!((kept - saved).abs() < 1e-6, "kept as saved: {kept}, {saved}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let rebuilt = sheet(&mut s);
    assert!((rebuilt - disc).abs() < slack, "rebuilt: {rebuilt}, {disc}");
}
