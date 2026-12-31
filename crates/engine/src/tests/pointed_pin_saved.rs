use super::*;
use solidcraft_derive::json;

/// The feature `name`'s error, if it failed.
fn error_of(s: &Session, name: &str) -> Option<String> {
    let id = s.doc.find_feature(name)?.id;
    s.model.results.iter().find(|r| r.id == id).and_then(|r| r.error.clone())
}

/// `delete-face-pin-top-under-overhang-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli
/// run --save`): the bracket of `a_chamfered_pins_top_under_an_overhang_keeps_the_plain_refusal`
/// made from sketches. A 40 x 30 x 5 plate, a pin of radius 5 from z = 5 to 15 at (20, 15), its top
/// edge chamfered 1, a 5 x 30 wall at x 0..5 from z = 5 to 20 and a 2 thick roof over the whole
/// plate from z = 18 to 20, then a Delete Face on the pin's top. Before it the bracket is the
/// plate, the pin less its chamfer's ring (250π less the cylinder of radius 5 over 1 minus the
/// frustum from 5 to 4 over 1, (25 - 61/3)π), the wall and the roof less their 5 x 30 x 2 overlap:
/// 10350 + 736π/3. 0.69.0 ran the chamfer's 45° cone on to its apex 4 over the pin's top, into the
/// roof at z = 18, and saved that body with the tip's whole cone π · 4² · 4 / 3 added:
/// 10350 + 800π/3. Opened, that is shown at once. The rebuild beside the window refuses the tip
/// that runs into the roof, says the bracket came out differently and keeps the saved one
/// (`Bracket Saved Model`) with the refusal on `Delete`; Undo shows the rebuild, the bracket
/// with its chamfered pin.
#[test]
fn a_pointed_pin_under_an_overhang_saved_by_0_69_0_is_kept_and_its_refusal_said_when_opened() {
    use std::f64::consts::PI;
    let saved = 10350.0 + 800.0 * PI / 3.0;
    let rebuilt = 10350.0 + 736.0 * PI / 3.0;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/delete-face-pin-top-under-overhang-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(s.model.recomputed, 0, "shown as saved at once");
    assert!(s.rechecking());
    assert_eq!(error_of(&s, "Delete"), None, "0.69.0 built it");
    assert!(rel(volume(&mut s), saved) < 1e-6, "shown as 0.69.0 saved it: {}", volume(&mut s));
    let overlap = |s: &Session| error_of(s, "Delete").is_some_and(|e| e.contains("the chamfer's cone would run on into other material of the part"));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Bracket came out differently"), "{said}");
    assert!(s.doc.find_feature("Bracket Saved Model").is_some(), "{said}");
    assert!(overlap(&s), "the rebuild's refusal is reported: {:?}", error_of(&s, "Delete"));
    assert!(rel(volume(&mut s), saved) < 1e-6, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(overlap(&s), "{:?}", error_of(&s, "Delete"));
    assert!(rel(volume(&mut s), rebuilt) < 1e-6, "the rebuild keeps the chamfered pin: {} vs {rebuilt}", volume(&mut s));
}

/// `delete-face-pointed-pin-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run --save`):
/// the same plate and chamfered pin with nothing over it, then a Delete Face on the pin's top. The
/// tip meets nothing, so the rebuild gives what 0.69.0 saved, its 16 edges and 11 vertices too:
/// the design opens with no message, and its body still follows the timeline.
#[test]
fn a_pointed_pin_saved_by_0_69_0_opens_with_no_message() {
    use std::f64::consts::PI;
    let pin = 6000.0 + 225.0 * PI + 125.0 * PI / 3.0;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/delete-face-pointed-pin-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let counts = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        let k = &m["bodies"][0]["kernel"];
        (k["faces"].as_u64().unwrap(), k["edges"].as_u64().unwrap(), k["vertices"].as_u64().unwrap())
    };
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(s.model.recomputed, 0, "shown as saved at once");
    assert!(s.rechecking());
    assert_eq!(counts(&mut s), (8, 16, 11), "as 0.69.0 saved it");
    let said = s.settle_recheck(true);
    assert!(said.is_empty(), "{said:?}");
    assert!(s.doc.find_feature("Bracket Saved Model").is_none(), "no fixed copy is kept");
    assert_eq!(error_of(&s, "Delete"), None);
    assert_eq!(counts(&mut s), (8, 16, 11), "as rebuilt");
    assert!(rel(volume(&mut s), pin) < 1e-6, "{} vs {pin}", volume(&mut s));
}

/// `delete-face-pointed-pin-filleted-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run
/// --save`): the same pointed pin, its chamfer sized by the parameter `w` (1 mm), with a 0.5 mm
/// fillet (`Round`) on the edge between the pin's wall and its cone. The fillet names that edge by
/// the two faces, so the pin must keep it in one piece: the design opens with no message, and at
/// `w` = 1.6 mm the fillet follows. The pin is then 8.4 high under a cone 5 high, 6000 + 210π +
/// 125π/3, less the 0.168 the round takes off: 6790.466 in 9 faces, as 0.69.0 itself gives.
#[test]
fn a_fillet_on_a_pointed_pin_saved_by_0_69_0_follows_the_chamfer_size() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/delete-face-pointed-pin-filleted-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let faces = |s: &mut Session| run(s, "inspect.measure", json!({}))["bodies"][0]["kernel"]["faces"].as_u64().unwrap();
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(faces(&mut s), 9, "as 0.69.0 saved it");
    let said = s.settle_recheck(true);
    assert!(said.is_empty(), "{said:?}");
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "1.6 mm"}));
    assert_eq!(error_of(&s, "Delete"), None);
    assert_eq!(error_of(&s, "Round"), None);
    assert_eq!(faces(&mut s), 9);
    assert!(rel(volume(&mut s), 6790.466193) < 1e-6, "{}", volume(&mut s));
}

/// `leaning-cone-apex-at-origin-0.73.0.sc`, saved by SolidCraft 0.73.0 (`solidcraft-cli run
/// --save`): `solid.cone` of radius 3250 and height 7800, leant so that its axis is (0, -0.6, 0.8)
/// and its apex lies at the origin, and a box from z = -1300 up (#41119). The cone it saved has its
/// apex as nine points a few 1e-12 apart, and 0.73.0 refused to intersect the two ("Face Loop has
/// zero area"). The kernel's result version makes the open rebuild the cone, which comes out as
/// saved, so nothing is said; the tip then cuts off: the volume
/// `pi d^3 (100 / 2197) / K^(3/2)`, `d = 1300`, `K = 0.64 - 25/169`, on the cone and the flat.
#[test]
fn a_leaning_cone_saved_by_0_73_0_is_cut_below_its_apex() {
    use std::f64::consts::PI;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/leaning-cone-apex-at-origin-0.73.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true);
    assert!(said.is_empty(), "{said:?}");
    run(&mut s, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": "intersect"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let k = 0.64_f64 - 25.0 / 169.0;
    let tip = PI * (1300.0 * 1300.0 * 1300.0) * (100.0 / 2197.0) / (k * k.sqrt());
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["bodies"].as_array().unwrap().len(), 1, "{m}");
    let kernel = |what: &str| m["bodies"][0]["kernel"][what].as_u64();
    assert_eq!(["faces", "edges", "vertices", "shells"].map(kernel), [Some(2), Some(3), Some(3), Some(1)], "{m}");
    assert_eq!(m["bodies"][0]["face_types"], json!({"cone": 1, "plane": 1}), "{m}");
    assert!(rel(volume(&mut s), tip) < 1e-9, "{} vs {tip}", volume(&mut s));
}
