use super::*;
use solidcraft_derive::json;

/// `file` as an older SolidCraft saved it, opened now, before the rebuild beside the window.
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
/// of the hole, and 0.70.0 saved 63.7601 mm³ with no error.
///
/// Swept in halves the slide builds. At each height the ring covers the stadium of its outer disc
/// less the lens its hole keeps, which over the height is 66.4156 (the integral is worked out in
/// solidcore-ops' `standing_rings_moved`). The design opens as saved, the note
/// says the body came out differently and keeps the saved one, and Undo shows the right one.
#[test]
fn a_ring_0_70_0_slid_a_little_and_saved_short_is_whole_when_opened() {
    let mut s = opened("standing-ring-short-slide-0.70.0.sc");
    let saved = 63.760104202613086;
    assert!(rel(volume_of(&mut s, "Slid").unwrap(), saved) < 1e-9, "shown as 0.70.0 saved it: {:?}", volume_of(&mut s, "Slid"));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Slid came out differently") && said.contains("Undo shows the rebuilt one"), "{said}");
    assert!(rel(volume_of(&mut s, "Slid").unwrap(), saved) < 1e-9, "kept as saved: {:?}", volume_of(&mut s, "Slid"));
    run(&mut s, "edit.undo", json!({}));
    assert!(rel(volume_of(&mut s, "Slid").unwrap(), 66.415574118) < 1e-6, "the rebuild: {:?}", volume_of(&mut s, "Slid"));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// Issue 40583: `turned-prism-0.72.0.sc`, saved by SolidCraft 0.72.0, is a six-sided prism 8.5551
/// high (`T`), turned by 30 degrees about an axis leaning 1.5 degrees by Solid Sweep (`S`). A strip
/// of its top, 0.08 wide, rises 4e-6 before it is past, and for a while that refused the sweep.
///
/// Prism and sweep hold 1297.249854 together; a count of the swept space ring by ring about the
/// axis gives 1297.246. The design opens and rebuilds with nothing to say, and the sweep follows
/// the prism's height.
#[test]
fn a_prism_0_72_0_turned_about_a_leaning_axis_still_builds() {
    let mut s = opened("turned-prism-0.72.0.sc");
    let said = s.settle_recheck(true).join(" ");
    assert_eq!(said, "");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!(rel(volume(&mut s), 1297.249854) < 1e-6, "{}", volume(&mut s));
    run(&mut s, "timeline.edit", json!({"feature": "Extrude1", "set": {"extent.distance": "7"}}));
    assert!(rel(volume(&mut s), 1061.199341) < 1e-6, "{}", volume(&mut s));
}

/// #40044: `crooked-path-wide-profile-0.76.0.sc`, saved by SolidCraft 0.76.0, is a profile far
/// wider than the bends of its path (`S`). 0.76.0 built it with material missing and no message;
/// the sweep is refused now. The design still opens with the body as it was saved, and says why
/// the sweep no longer builds.
#[test]
fn a_crooked_sweep_0_76_0_saved_short_stays_as_saved_when_opened() {
    let mut s = opened("crooked-path-wide-profile-0.76.0.sc");
    let saved = 1009.7795655398246;
    assert!(rel(volume_of(&mut s, "S").unwrap(), saved) < 1e-9, "shown as 0.76.0 saved it: {:?}", volume_of(&mut s, "S"));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("S came out differently") && said.contains("too wide for the path at its corner"), "{said}");
    assert!(rel(volume_of(&mut s, "S").unwrap(), saved) < 1e-9, "kept as saved: {:?}", volume_of(&mut s, "S"));
}
