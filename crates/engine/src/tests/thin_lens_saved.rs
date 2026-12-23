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

/// #32156: `cylinders-overlap-a-hair-refused-0.69.0.sc`, saved by the 0.69.0 release CLI: two
/// upright cylinders of radius 5000 and height 20000, `Post` at (100000, -200000, 50000) and `Pin`
/// 10000 - 2e-5 along x from it, intersected (Combine1). `Pin`'s radius, `Size`, was then changed
/// from 6000 to 5000, so the two overlap by 2e-5, which 0.69.0 refused, and it saved them apart.
///
/// The lens they share is two circular segments, each `r^2 (t - sin t cos t)` with `t` half its
/// angle and `sin(t / 2) = sqrt(overlap / (4 r))`. `t - sin t cos t = 2 t^3 / 3 - 2 t^5 / 15 + ...`:
/// `t` is 6.3e-5 here, so the first term leaves out under 1e-9 of it, and has none of the
/// cancellation the closed form has. A few units in the last place of the coordinates (each 2.9e-11
/// near 200000) move the overlap by up to 1e-5 of it, and the lens by 3/2 of that: 2e-5 is allowed.
#[test]
fn cylinders_overlapping_a_hair_far_out_refused_by_0_69_0_intersect_on_open() {
    let (r, height) = (5000.0_f64, 20000.0_f64);
    let overlap = 2.0 * r - (109_999.999_98 - 100_000.0);
    let t = 2.0 * (overlap / (4.0 * r)).sqrt().det_asin();
    let lens = 2.0 * r * r * height * (2.0 / 3.0 * t * t * t);
    let whole = PI * r * r * height;
    let volumes = |s: &mut Session| -> Vec<f64> {
        let m = run(s, "inspect.measure", json!({}));
        m["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).collect()
    };
    let apart = |got: &[f64]| got.len() == 2 && got.iter().all(|v| rel(*v, whole) < 1e-9);

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/cylinders-overlap-a-hair-refused-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({ "path": path }));
    let shown = volumes(&mut opened);
    assert!(apart(&shown), "shown as 0.69.0 saved them: {shown:?} against {whole} each");
    let refused = opened.model.results.iter().find(|r| r.name == "Combine1").unwrap();
    assert!(refused.error.is_some(), "0.69.0 refused it");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Post came out differently"), "{said}");
    let kept = volumes(&mut opened);
    assert!(apart(&kept), "kept as saved: {kept:?} against {whole} each");
    run(&mut opened, "edit.undo", json!({}));
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
    let rebuilt = volumes(&mut opened);
    assert!(rebuilt.len() == 1 && rel(rebuilt[0], lens) < 2e-5, "{rebuilt:?} against {lens}");
}
