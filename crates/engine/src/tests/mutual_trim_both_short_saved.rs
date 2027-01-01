use super::*;

/// The feature `name`'s error, if it failed.
fn error_of(s: &Session, name: &str) -> Option<String> {
    let id = s.doc.find_feature(name)?.id;
    s.model.results.iter().find(|r| r.id == id).and_then(|r| r.error.clone())
}

/// The area of all the design's bodies.
fn whole_area(s: &mut Session) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    m["total"]["area_mm2"].as_f64().unwrap()
}

/// `mutual-trim-both-short-refused-0.70.0.sc`, saved by SolidCraft 0.70.0 (`solidcraft-cli run
/// --allow-errors --save`): two curved sheets 10 high, `A` on y = f(x) = x/10 − x²/200 and `B` its
/// mirror x = f(y), trimmed by each other with extend and stitch (`Meet`). Both were then
/// edited to their short curves, over 5…15, which stop short of each other, and 0.70.0 refused the
/// trim ("the target never meets the extension"), leaving the two as they were.
///
/// The slope u of f falls by 1/100 for each unit of x, so a sheet over x = p…q has the area
/// 1000 (G(1/10 − p/100) − G(1/10 − q/100)), G(u) = (u√(1 + u²) + asinh u)/2: each 5…15 as saved.
/// This build (the split family's pending result version, `split-mutual-trim-both-short.txt`)
/// continues both until they meet on the z axis, where f(0) = 0, so each runs 0…15 (#36989).
/// Opened, the design is first shown as saved, with the refusal; the rebuild then shows the trim
/// built and says so, and Undo shows the two as they were saved.
#[test]
fn a_mutual_trim_of_two_short_sheets_0_70_0_refused_builds_when_opened() {
    let g = |u: f64| 0.5 * (u * (1.0 + u * u).sqrt() + u.det_asinh());
    let two = |p: f64, q: f64| 2000.0 * (g(0.1 - p / 100.0) - g(0.1 - q / 100.0));
    let (saved, built) = (two(5.0, 15.0), two(0.0, 15.0));
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/mutual-trim-both-short-refused-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(error_of(&s, "Meet").is_some_and(|e| e.contains("never meets the extension")), "0.70.0 refused it: {:?}", error_of(&s, "Meet"));
    assert!(rel(whole_area(&mut s), saved) < 1e-6, "shown as saved: {} against {saved}", whole_area(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert_eq!(error_of(&s, "Meet"), None, "the trim builds now");
    assert!(rel(whole_area(&mut s), built) < 1e-6, "the rebuild: {} against {built}", whole_area(&mut s));
    crate::tests::rebuilt_then_undone(&mut s, &said, "A");
    assert!(rel(whole_area(&mut s), saved) < 1e-6, "Undo shows it as saved: {} against {saved}", whole_area(&mut s));
    run(&mut s, "edit.redo", json!({}));
    assert!(rel(whole_area(&mut s), built) < 1e-6, "Redo: {} against {built}", whole_area(&mut s));
}
