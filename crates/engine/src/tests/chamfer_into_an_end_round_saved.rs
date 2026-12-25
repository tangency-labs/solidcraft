use super::*;
use solidcraft_derive::json;

/// The volume of the design's one body.
#[track_caller]
fn volume(s: &mut Session) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1, "{bodies:?}");
    bodies[0]["volume_mm3"].as_f64().unwrap()
}

/// The fixture `name` opened and settled: shown and kept with the volume `saved`, and what is said.
#[track_caller]
fn opened_as_saved(name: &str, saved: f64) -> (Session, String) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(name);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({ "path": path }));
    assert!(rel(volume(&mut s), saved) < 1e-9, "shown as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(rel(volume(&mut s), saved) < 1e-9, "kept as saved: {}", volume(&mut s));
    (s, said)
}

/// #40078: `chamfer-wider-than-its-end-round-0.72.0.sc`, saved by the 0.72.0 release CLI, is a bar
/// with square walls and an end that leans 30 degrees, its top edge rounded by 1, and a chamfer of 0.8
/// at 60 degrees along the side, wider than that round. 0.72.0 made the chamfer a fifth of its size
/// along the whole side. It cannot be built round the arc at its size, so it is refused now: the
/// design opens as saved, and the note says that the step cannot be rebuilt and the body is kept.
#[test]
fn a_chamfer_0_72_0_made_too_small_beside_a_narrow_round_opens_as_saved() {
    let (_, said) = opened_as_saved("chamfer-wider-than-its-end-round-0.72.0.sc", 17754.737_534_098_59);
    assert!(said.contains("can't be rebuilt in this version") && said.contains("The body as it was saved is kept"), "{said}");
}

/// #40078: `chamfer-into-a-round-on-an-arched-bar-0.72.0.sc`, saved by the 0.72.0 release CLI: a bar
/// 16 wide with sides 8 high and a top that is an arc through 9.831936 over its middle, an end that
/// leans 13.4 degrees with a round of 3, and a chamfer of 0.4 along the top and 0.2 down the side,
/// which 0.72.0 made another size. The design opens as saved, and Undo shows it at its size.
///
/// Over 10 of the bar, away from its ends, the section is `16 * 8` and the piece under the arc,
/// `r^2 (2 f - sin 2 f) / 2` with `r = (64 + s^2) / 2 s`, `s = 1.831936` and `sin f = 8 / r`. The
/// chamfer takes the triangle of its two setbacks, which meet at `90 + f - d` degrees with
/// `sin d = 0.4 / 2 r`, and the piece between the chord 0.4 and the arc, `r^2 (2 d - sin 2 d) / 2`:
/// 0.036491 mm2. It is held to that within a fiftieth, as the wedge is read at the chamfer's feet.
#[test]
fn a_chamfer_0_72_0_made_another_size_on_an_arched_bar_gets_its_size() {
    let (mut s, said) = opened_as_saved("chamfer-into-a-round-on-an-arched-bar-0.72.0.sc", 20647.751_632_011_586);
    assert!(said.contains("came out differently"), "{said}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let slab = json!({"corner": [-105, -20, -20], "length": 10, "width": 40, "height": 60, "operation": "intersect", "targets": ["B"]});
    run(&mut s, "solid.box", slab);
    let rise = 9.831_936_207_386_782_f64 - 8.0;
    let r = (64.0 + rise * rise) / (2.0 * rise);
    let (f, d) = ((8.0 / r).asin(), (0.2 / r).asin());
    let under = |a: f64| r * r / 2.0 * (2.0 * a - (2.0 * a).sin());
    let taken = 16.0 * 8.0 + under(f) - volume(&mut s) / 10.0;
    let want = 0.4 * 0.2 / 2.0 * (f - d).cos() + under(d);
    assert!(taken < want * 1.0001 && taken > want * 0.98, "{taken} against {want}");
}
