use super::*;
use solidcraft_derive::json;

/// The feature `name`'s error, if it failed.
fn error_of(s: &Session, name: &str) -> Option<String> {
    let id = s.doc.find_feature(name)?.id;
    s.model.results.iter().find(|r| r.id == id).and_then(|r| r.error.clone())
}

/// Each body's volume and face count, by name.
fn bodies(s: &mut Session) -> Vec<(String, f64, u64)> {
    let m = run(s, "inspect.measure", json!({}));
    m["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["name"].as_str().unwrap().to_string(), b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap()))
        .collect()
}

/// The volume and face count of `name`.
fn body(s: &mut Session, name: &str) -> (f64, u64) {
    let all = bodies(s);
    all.iter().find(|(n, ..)| n == name).map(|(_, v, f)| (*v, *f)).unwrap_or_else(|| panic!("no {name} in {all:?}"))
}

/// `delete-face-dome-on-pin-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run --save
/// --allow-errors`): twice, a 40 x 30 x 5 plate with a pin of radius 5 and 10 high on it and a
/// dome on the pin (a ball of radius 5 at the pin's top), and a Delete Face on the dome.
/// - `Grown` (`Delete`, grow on, the default): the dome alone did not heal in 0.69.0, so the pick
///   grew to the whole lump and 0.69.0 saved the bare plate, 6000 and 6 faces.
/// - `Kept` (`Delete 2`, grow off): 0.69.0 refused it ("to remove a tangent chain of rounds...")
///   and saved the domed pin, 6000 + 250π + (2/3)π5³, 8 faces.
///
/// Opened, that is shown at once with the refusal on `Delete 2`. The rebuild beside the window caps
/// the dome's rim flat now (the offset family's `offset-delete-face-flat-cap.txt`), as the plain
/// pick heals before any growth: both bodies become the flat-topped pin, 6000 + π5²·10, with the
/// plate's six faces, the wall and the cap. `Grown` came out differently for another reason and is
/// kept as saved (`Grown Saved Model`); `Kept` lacked `Delete 2`, which builds now, so it is shown
/// as rebuilt. Undo shows both as saved (`Kept Saved Model` too), Undo again the flat pins, and
/// before the Delete Faces each body is the domed pin 0.69.0 built.
#[test]
fn a_dome_delete_0_69_0_grew_or_refused_caps_the_pin_flat_when_opened() {
    use std::f64::consts::PI;
    let domed = 6000.0 + 250.0 * PI + 2.0 / 3.0 * PI * 125.0;
    let flat = 6000.0 + 250.0 * PI;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/delete-face-dome-on-pin-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(s.model.recomputed, 0, "shown as saved at once");
    assert!(s.rechecking());
    assert_eq!(error_of(&s, "Delete"), None);
    assert!(error_of(&s, "Delete 2").is_some_and(|e| e.contains("tangent chain")), "0.69.0 refused it: {:?}", error_of(&s, "Delete 2"));
    let as_saved = |s: &mut Session, what: &str| {
        let (grown, kept) = (body(s, "Grown"), body(s, "Kept"));
        assert!(rel(grown.0, 6000.0) < 1e-9 && grown.1 == 6, "{what}: Grown {grown:?}, the bare plate 0.69.0 grew to");
        assert!(rel(kept.0, domed) < 1e-9 && kept.1 == 8, "{what}: Kept {kept:?}, the domed pin 0.69.0 kept");
    };
    as_saved(&mut s, "shown as 0.69.0 saved it");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Grown came out differently") && s.doc.find_feature("Grown Saved Model").is_some(), "{said}");
    assert!(said.contains("Delete 2 failed when this design was saved") && said.contains("Kept is shown as rebuilt"), "{said}");
    assert_eq!((error_of(&s, "Delete"), error_of(&s, "Delete 2")), (None, None), "both build now");
    let (grown, kept) = (body(&mut s, "Grown"), body(&mut s, "Kept"));
    assert!(rel(grown.0, 6000.0) < 1e-9 && grown.1 == 6, "Grown kept as saved: {grown:?}");
    assert!(rel(kept.0, flat) < 1e-6 && kept.1 == 8, "Kept shown as rebuilt: {kept:?} against {flat}");
    run(&mut s, "edit.undo", json!({}));
    as_saved(&mut s, "Undo: both as saved");
    assert!(s.doc.find_feature("Kept Saved Model").is_some(), "{said}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!((error_of(&s, "Delete"), error_of(&s, "Delete 2")), (None, None));
    for name in ["Grown", "Kept"] {
        let (v, faces) = body(&mut s, name);
        assert!(rel(v, flat) < 1e-6 && faces == 8, "{name}: the rebuild's flat pin: {v} {faces} against {flat}, 8 faces");
    }
    run(&mut s, "timeline.roll_to", json!({"feature": "Dome 2"}));
    for name in ["Grown", "Kept"] {
        let (v, faces) = body(&mut s, name);
        let want = if name == "Grown" { flat } else { domed };
        assert!(rel(v, want) < 1e-6, "{name} before Delete 2: {v} {faces} against {want}");
    }
}
