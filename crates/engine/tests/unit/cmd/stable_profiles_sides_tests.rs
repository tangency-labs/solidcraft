#![allow(clippy::unwrap_used, clippy::panic)]
//! #27962: a pick by curves whose profile's outline is named by other curves than the pick's (a
//! drawn side lying on the face's projected outline is named after the projected curve) saves no
//! sides for that loop, so the design opens again; a design an older build saved with such sides
//! opens again too (#28092).
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::{FeatureKind, ProfileSel};

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn temp_design(tag: &str) -> (std::path::PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("solidcraft-stable-sides-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("design.solidcraft").to_string_lossy().to_string();
    (dir, path)
}

/// The volume of every body the extrusion "Boss" makes (one per separate profile).
fn boss_volume(s: &Session) -> f64 {
    let feature = s.doc.features.iter().find(|f| f.name == "Boss").unwrap().id;
    let state = s.model.state();
    let bodies: Vec<_> = state.bodies.iter().filter(|body| body.feature == feature).collect();
    assert!(!bodies.is_empty(), "the extrusion makes no body");
    bodies.iter().map(|body| solidcraft_kernel::measure(&body.body).unwrap().volume).sum()
}

fn saved_pick(s: &Session) -> ProfileSel {
    match s.doc.features.iter().find(|f| f.name == "Boss").map(|f| &f.kind) {
        Some(FeatureKind::Extrude { profiles, .. }) => profiles.clone(),
        other => panic!("saved as {other:?}"),
    }
}

fn sides(pick: &ProfileSel) -> Vec<Vec<String>> {
    let ProfileSel::Curves { sides, .. } = pick else { panic!("saved as {pick:?}") };
    sides.iter().map(|sided| sided.iter().map(|side| side.curve.clone()).collect()).collect()
}

/// A 40 × 20 × 10 plate, a sketch on its top face (its outline projected) with a rectangle from
/// `corner` to `far` and, when `ring` is set, a circle of radius 4 around (25, 10). The rectangle,
/// then the circle, are extruded 5 by their own curves by the extrusion "Boss" (a new body each).
fn boss(corner: [f64; 2], far: [f64; 2], ring: bool) -> Session {
    let mut s = crate::session();
    run(
        &mut s,
        "solid.box",
        json!({"length": 40, "width": 20, "height": 10, "corner": [0, 0, 0], "name": "Box1", "operation": "new", "body_name": "Plate"}),
    );
    run(&mut s, "sketch.create", json!({"plane": {"face": [20, 10, 10]}, "name": "Top"}));
    let curves = run(&mut s, "sketch.rectangle.two_point", json!({"p0": corner, "p1": far}))["curves"].clone();
    let mut profiles = vec![json!({"curves": curves})];
    if ring {
        run(&mut s, "sketch.circle.center", json!({"center": [25, 10], "radius": 4, "id": "ring"}));
        profiles.push(json!({"curves": ["ring"]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Top", "profiles": profiles, "distance": 5, "operation": "new", "name": "Boss", "body_name": "Boss"}),
    );
    s
}

/// Saves the design, opens it again in a new document and checks the pick and the boss's volume
/// came back unchanged.
fn reopens(mut s: Session, tag: &str) {
    let pick = saved_pick(&s);
    let volume = boss_volume(&s);
    let (dir, path) = temp_design(tag);
    s.execute("file.save", &json!({"path": path})).unwrap_or_else(|e| panic!("{tag}: the save fails: {e}"));
    run(&mut s, "file.new", json!({}));
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(s.model.results.iter().all(|result| result.error.is_none()), "{tag}: {:?}", s.model.results);
    assert_eq!(saved_pick(&s), pick, "{tag}");
    let reopened = boss_volume(&s);
    assert!((reopened - volume).abs() <= 1e-9 * volume, "{tag}: {reopened} vs {volume}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_rectangle_with_sides_on_the_projected_face_outline_saves_and_opens_again() {
    for (corner, far, on_outline) in [([2.0, 2.0], [10.0, 18.0], 0), ([0.0, 2.0], [10.0, 18.0], 1), ([0.0, 0.0], [10.0, 20.0], 3)] {
        let s = boss(corner, far, false);
        let want = (far[0] - corner[0]) * (far[1] - corner[1]) * 5.0;
        let volume = boss_volume(&s);
        assert!((volume - want).abs() < 1e-6 * want, "{on_outline} sides on the outline: {volume} vs {want}");
        let sides = sides(&saved_pick(&s));
        if on_outline == 0 {
            // Inside the face, the rectangle's own four curves bound its profile: its sides are kept.
            assert_eq!(sides.len(), 1, "{sides:?}");
            assert_eq!(sides[0].len(), 4, "{sides:?}");
        } else {
            // A side on the outline is named after the projected curve: no sides are saved.
            assert!(sides.is_empty(), "{on_outline} sides on the outline: {sides:?}");
        }
        reopens(s, &format!("outline-{on_outline}"));
    }
}

#[test]
fn a_loop_inside_the_face_keeps_its_sides_beside_one_on_the_outline() {
    let s = boss([0.0, 2.0], [10.0, 18.0], true);
    let want = (10.0 * 16.0 + std::f64::consts::PI * 16.0) * 5.0;
    let volume = boss_volume(&s);
    assert!((volume - want).abs() < 1e-3 * want, "{volume} vs {want}");
    let sides = sides(&saved_pick(&s));
    assert_eq!(sides, vec![Vec::new(), vec!["ring".to_string()]], "the rectangle's loop is saved by its curves alone");
    reopens(s, "mixed");
}

/// #28092: a design a build before #27999 saved with the sides #27962 describes opens again: one
/// entry naming the projected outline's curve in place of the rectangle's own side, and, as the
/// reported design has, more entries than loops. The pick is read by its curves alone, as that
/// build read it, and the boss is built as it was.
#[test]
fn a_design_saved_with_sides_naming_the_projected_outline_opens_again() {
    let s = boss([0.0, 2.0], [10.0, 18.0], false);
    let volume = boss_volume(&s);
    let ProfileSel::Curves { loops, .. } = saved_pick(&s) else { panic!("saved as {:?}", saved_pick(&s)) };
    let [rectangle] = loops.as_slice() else { panic!("{loops:?}") };
    let side = |curve: &str| json!({"curve": curve, "side": "left"});
    // the old build named the outline piece after the projected curve
    let mut named_projected: Vec<Value> = rectangle.iter().skip(1).map(|c| side(c)).collect();
    named_projected.push(side("projected-outline"));
    for (tag, old_sides) in
        [("projected curve", json!([named_projected.clone()])), ("more entries than loops", json!([named_projected, [side("projected-outline")]]))]
    {
        let mut file: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        let boss = file["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Boss").unwrap();
        boss["profiles"]["sides"] = old_sides;
        // as this build's validator reads them, those sides are damage...
        assert!(solidcraft_doc::Document::from_json(&file.to_string()).is_err(), "{tag}: the check of a current design");
        // ...but a design a release before the mend saved has them mended as it opens. The mend
        // came in format 84 (`format/v84/curve-pick-sides-match-loops.rs`), so the file says 83:
        // `FORMAT - 1` is 84 itself once a later change is pending, and 84 is not mended.
        file["format"] = json!(solidcraft_doc::format::format_string(83));
        file.as_object_mut().unwrap().remove("format_pending");
        let doc = solidcraft_doc::Document::from_json(&file.to_string()).unwrap_or_else(|e| panic!("{tag}: {e}"));
        let mut t = crate::session_new(doc);
        t.refresh();
        assert!(t.model.results.iter().all(|result| result.error.is_none()), "{tag}: {:?}", t.model.results);
        assert!(sides(&saved_pick(&t)).is_empty(), "{tag}: {:?}", saved_pick(&t));
        let reopened = boss_volume(&t);
        assert!((reopened - volume).abs() <= 1e-9 * volume, "{tag}: {reopened} vs {volume}");
    }
}
