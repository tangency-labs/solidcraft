use super::*;
use solidcraft_derive::json;

/// The feature `name`'s error, if it failed.
fn error_of(s: &Session, name: &str) -> Option<String> {
    let id = s.doc.find_feature(name)?.id;
    s.model.results.iter().find(|r| r.id == id).and_then(|r| r.error.clone())
}

/// `delete-face-chamfered-hole-wall-refused-0.69.0.sc`, saved by SolidCraft 0.69.0
/// (`solidcraft-cli run --save`): a 40 x 30 x 20 plate (`Pad`), a hole of radius 10 through it at
/// (20, 15) (`Hole`), its top rim chamfered 1 (`Bevel`) and a Delete Face on the hole's wall
/// (`Delete`), which 0.69.0 refused ("to remove a tangent chain of rounds..."). Its model was
/// saved up to the chamfer: the plate less the hole and the chamfer's ring, the frustum from
/// radius 10 to 11 over 1 less the cylinder of radius 10 over 1, 24000 - 2000π - (331/3 - 100)π.
/// Opened, that is shown at once with the refusal on `Delete`. The rebuild beside the window runs
/// the chamfer's cone on to its apex now: the 45° cone from radius 11 at the top reaches its apex
/// 11 down, so the plate keeps a conical pit, 24000 - π · 11² · 11 / 3. It says the plate came out
/// differently and keeps the saved one (`Plate Saved Model`); Undo shows the rebuild, and the
/// chamfered plate before the Delete Face is the one 0.69.0 saved.
#[test]
fn a_chamfered_holes_wall_delete_0_69_0_refused_runs_the_cone_to_its_apex_when_opened() {
    use std::f64::consts::PI;
    let chamfered = 24000.0 - 2000.0 * PI - (331.0 / 3.0 - 100.0) * PI;
    let pit = 24000.0 - PI * 121.0 * 11.0 / 3.0;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/delete-face-chamfered-hole-wall-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(s.model.recomputed, 0, "shown as saved at once");
    assert!(s.rechecking());
    assert!(error_of(&s, "Delete").is_some_and(|e| e.contains("tangent chain")), "0.69.0 refused it: {:?}", error_of(&s, "Delete"));
    assert!(rel(volume(&mut s), chamfered) < 1e-6, "shown as 0.69.0 saved it: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Plate came out differently"), "{said}");
    assert!(s.doc.find_feature("Plate Saved Model").is_some(), "{said}");
    assert_eq!(error_of(&s, "Delete"), None, "the Delete Face builds now");
    assert!(rel(volume(&mut s), chamfered) < 1e-6, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(error_of(&s, "Delete"), None);
    assert!(rel(volume(&mut s), pit) < 1e-6, "the rebuild's pit: {} vs {pit}", volume(&mut s));
    run(&mut s, "timeline.roll_to", json!({"feature": "Bevel"}));
    assert!(rel(volume(&mut s), chamfered) < 1e-6, "the chamfered plate is as saved: {}", volume(&mut s));
}
