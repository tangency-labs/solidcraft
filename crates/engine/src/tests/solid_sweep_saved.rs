use super::*;
use solidcraft_derive::json;

/// `file` as SolidCraft 0.70.0 saved it, opened now, before the rebuild beside the window.
fn opened(file: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    s
}

/// The volume of the body `name`, if there is one.
fn volume_of(s: &mut Session, name: &str) -> Option<f64> {
    let bodies = run(s, "inspect.measure", json!({}))["bodies"].as_array().unwrap().clone();
    bodies.iter().find(|b| b["name"] == name).map(|b| b["volume_mm3"].as_f64().unwrap())
}

/// #36423: `torus-swept-along-a-line-0.70.0.sc`, saved by SolidCraft 0.70.0 (`solidcraft-cli run
/// --save`), is a torus 3 / 1 (`Ring`) carried along a line of 9 in its own plane by Solid Sweep
/// (`Swept`). 0.70.0 swept only a part of the tube and saved 115.7663 mm³ with no error.
///
/// Longer than the ring is wide, the sweep is `4RrL + πr²L + π(2R²r + πRr² + 4r³/3)`, 226.6206.
/// The design opens as saved, the note says the body came out differently and keeps the saved one,
/// and Undo shows the right one.
#[test]
fn a_torus_0_70_0_swept_short_along_a_line_is_whole_when_opened() {
    let mut s = opened("torus-swept-along-a-line-0.70.0.sc");
    let saved = 115.76629417115228;
    assert!(rel(volume_of(&mut s, "Swept").unwrap(), saved) < 1e-9, "shown as 0.70.0 saved it: {:?}", volume_of(&mut s, "Swept"));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Swept came out differently") && said.contains("Undo shows the rebuilt one"), "{said}");
    assert!(rel(volume_of(&mut s, "Swept").unwrap(), saved) < 1e-9, "kept as saved: {:?}", volume_of(&mut s, "Swept"));
    run(&mut s, "edit.undo", json!({}));
    let pi = std::f64::consts::PI;
    let whole = 108.0 + 9.0 * pi + pi * (18.0 + 3.0 * pi + 4.0 / 3.0);
    assert!(rel(volume_of(&mut s, "Swept").unwrap(), whole) < 1e-6, "the rebuild: {:?}", volume_of(&mut s, "Swept"));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// #36423: `standing-ring-short-slide-0.70.0.sc`, saved by SolidCraft 0.70.0, is a ring 3 / 1
/// revolved about X (`Ring`) and slid 0.3 along Y by Solid Sweep (`Slid`). Its union lost a side
/// of the hole, and 0.70.0 saved 63.7601 mm³ for 66.4156 with no error.
///
/// This build does not join that slide, and says so rather than build it short. The design opens
/// as saved and keeps the saved body, the note says it came out differently, and Undo shows the
/// step with its reason and the ring it was made from.
#[test]
fn a_ring_slide_0_70_0_saved_short_says_why_it_is_not_built_when_opened() {
    let mut s = opened("standing-ring-short-slide-0.70.0.sc");
    let saved = 63.760104202613086;
    assert!(rel(volume_of(&mut s, "Slid").unwrap(), saved) < 1e-9, "shown as 0.70.0 saved it: {:?}", volume_of(&mut s, "Slid"));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Slid came out differently") && said.contains("Undo shows the rebuilt one"), "{said}");
    assert!(rel(volume_of(&mut s, "Slid").unwrap(), saved) < 1e-9, "kept as saved: {:?}", volume_of(&mut s, "Slid"));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(volume_of(&mut s, "Slid"), None);
    let pi = std::f64::consts::PI;
    assert!(rel(volume_of(&mut s, "Ring").unwrap(), 6.0 * pi * pi) < 1e-9, "the ring: {:?}", volume_of(&mut s, "Ring"));
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.len() == 1 && errors[0].contains("try a longer move"), "{errors:?}");
}
