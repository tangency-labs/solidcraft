use super::*;

/// `thin-lens-union-0.69.0.sc`, saved by the 0.69.0 release CLI: a ball of radius 5 at the
/// origin (`Sphere1`) and a second one (`Second`) joined to it at (9.99999, 0, 0), so the two
/// overlap by 1e-5, less than the Boolean's tolerance. 0.69.0 refused the union ("SMLib's result
/// is not a closed solid") and saved the design with `Second` failing and `Ball` the first ball
/// alone. This build pairs the two caps of the lens (`boolean-thin-lens-caps-paired.txt`): opened,
/// the saved ball is shown, the rebuild says it came out differently and keeps it, and after Undo
/// `Second` builds and `Ball` is the two balls joined at the rim, one solid of 2 (4/3) pi r^3 less
/// the lens pi (4r + d) h^2 / 12 (d = 2r - h).
#[test]
fn a_thin_lens_union_refused_by_0_69_0_builds_on_open() {
    let (r, h) = (5.0_f64, 1e-5_f64);
    let ball = 4.0 / 3.0 * std::f64::consts::PI * r * r * r;
    let lens = std::f64::consts::PI * (4.0 * r + (2.0 * r - h)) * h * h / 12.0;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/thin-lens-union-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({ "path": path }));
    let second = opened.doc.features.iter().find(|f| f.name == "Second").unwrap().id;
    let error = |s: &Session| s.model.result(second).and_then(|r| r.error.clone());
    assert!((volume(&mut opened) - ball).abs() < 1e-9 * ball, "shown as 0.69.0 saved it: {}", volume(&mut opened));
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Ball came out differently"), "{said}");
    assert!((volume(&mut opened) - ball).abs() < 1e-9 * ball, "kept as saved: {}", volume(&mut opened));
    run(&mut opened, "edit.undo", json!({}));
    assert_eq!(error(&opened), None, "Second builds: {said}");
    assert_eq!(opened.model.state().bodies.len(), 1, "one body");
    let now = volume(&mut opened);
    assert!((now - (2.0 * ball - lens)).abs() < 1e-9 * ball, "{now} vs {}", 2.0 * ball - lens);
    let state = opened.model.state();
    let b = state.body("Ball").unwrap();
    assert!(b.body.is_manifold_solid().unwrap_or(false), "one closed solid");
}
