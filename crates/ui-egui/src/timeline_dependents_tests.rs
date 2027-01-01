//! The Dependents button of INSPECT ▸ HISTORY names the features that use the selected ones. It
//! used to run `timeline.dependents` with no `feature` at all, and the engine answered
//! "`feature` must be an id or name" (#12007). With nothing selected it now says what to pick.

use serde_json::json;

use crate::scenario::Harness;

/// A design with a body and a feature on it, so the timeline has something to ask about.
fn design() -> Harness {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "S1"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.extrude", json!({"distance": 5})).unwrap();
    h.frames(2);
    h
}

/// With nothing selected the button says what to pick, and the engine is never asked.
#[test]
fn the_dependents_button_with_nothing_selected_says_what_to_pick() {
    let mut h = design();
    h.app.run("select.clear", json!({})).unwrap();
    h.frames(2);

    // What the ribbon button does: `app.start(id)` with no parameters.
    h.app.start("timeline.dependents");
    h.frames(2);

    let (text, _, error) = h.app.status.clone().expect("the button says what to pick");
    assert!(!error, "the button must not report a failure: {text}");
    assert_eq!(text, h.app.tr_by_id("ui.dependents_select_first"));
    assert!(!text.contains("must be an id or name"), "{text}");
}

/// With a feature selected the button answers about that feature, without a refusal and without
/// evaluating the design.
#[test]
fn the_dependents_button_with_a_feature_selected_answers_about_it() {
    let mut h = design();
    let id = h.app.session.doc.find_feature("S1").expect("the sketch").id;
    h.app.run("select.set", json!({"items": [{"type": "feature", "id": id}]})).unwrap();
    h.frames(2);

    h.app.start("timeline.dependents");
    h.frames(2);

    let log = h.app.session.log.join("\n");
    assert!(!log.contains("must be an id or name"), "the engine refused the feature: {log}");
    assert!(!log.contains("Feature Dependents"), "the button ran a command that evaluates the design: {log}");
    let (text, _, error) = h.app.status.clone().expect("the button answers");
    assert!(!error && text.starts_with("S1 is used by: "), "{text}");
}

/// Select these features, press the button and read the status line.
fn ask(h: &mut Harness, ids: &[u64]) -> String {
    let items: Vec<_> = ids.iter().map(|id| json!({"type": "feature", "id": id})).collect();
    h.app.run("select.set", json!({ "items": items })).unwrap();
    h.app.start("timeline.dependents");
    h.frames(2);
    let (text, _, error) = h.app.status.clone().expect("the button answers");
    assert!(!error, "{text}");
    text
}

/// The answer is shown (#6549): the features that use the selected one, in timeline order, without
/// the ones selected with it, and a plain sentence when there is none.
#[test]
fn the_dependents_button_names_what_uses_the_selected_features() {
    let mut h = design();
    let sketch = h.app.session.doc.find_feature("S1").expect("the sketch").id;
    let (extrude, name) = h.app.session.doc.features.last().map(|f| (f.id, f.name.clone())).expect("the extrude");
    assert_eq!(ask(&mut h, &[sketch]), format!("S1 is used by: {name}"));
    assert_eq!(ask(&mut h, &[extrude]), format!("No other feature uses {name}"));
    assert_eq!(ask(&mut h, &[sketch, extrude]), format!("No other feature uses S1, {name}"));
    // Ten more on the same sketch: eight names, and how many are left.
    for _ in 0..10 {
        h.app.run("solid.extrude", json!({"sketch": "S1", "distance": 5, "operation": "new"})).unwrap();
    }
    let text = ask(&mut h, &[sketch]);
    assert!(text.starts_with(&format!("S1 is used by: {name}, ")) && text.ends_with("and 3 more"), "{text}");
}

/// A suppressed feature still uses the one it is made on, as the outline in the 2D Timeline
/// shows, although a delete would neither take it along nor break it.
#[test]
fn the_dependents_button_names_a_suppressed_feature() {
    let mut h = Harness::new();
    let plate = h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "name": "Plate"})).unwrap()["feature"].as_u64().unwrap();
    h.app.run("solid.fillet", json!({"edges": [[20, 10, 10]], "radius": 1, "name": "Round"})).unwrap();
    assert_eq!(ask(&mut h, &[plate]), "Plate is used by: Round");
    h.app.run("timeline.suppress", json!({"feature": "Round", "suppressed": true})).unwrap();
    assert_eq!(ask(&mut h, &[plate]), "Plate is used by: Round");
}

/// Two components may each hold a feature called "Lid" (#11258). Only the one that uses the
/// selected feature is named.
#[test]
fn the_dependents_button_tells_features_with_one_name_apart() {
    let mut h = Harness::new();
    let mut component = |name: &str, offset: f64| {
        h.app.run("component.create", json!({"name": name, "parent": 0})).unwrap();
        let plane = format!("{name} plane");
        let id = h.app.run("construct.plane.offset", json!({"base": "XY", "offset": offset, "name": &plane})).unwrap()["feature"].as_u64().unwrap();
        h.app.run("sketch.create", json!({"plane": &plane, "name": "Lid"})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        id
    };
    let (left, right) = (component("Left", 10.0), component("Right", 20.0));
    assert_eq!(h.app.session.doc.features.iter().filter(|f| f.name == "Lid").count(), 2);
    assert_eq!(ask(&mut h, &[left]), "Left plane is used by: Lid");
    assert_eq!(ask(&mut h, &[right]), "Right plane is used by: Lid");
}

/// Default names are written in the interface's language, as the History strip writes them.
#[test]
fn the_dependents_button_writes_names_as_the_history_strip_does() {
    let mut h = Harness::new();
    h.app.preferences.language = "de".into();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.extrude", json!({"distance": 5})).unwrap();
    h.frames(2);
    let sketch = h.app.session.doc.features[0].id;
    let text = ask(&mut h, &[sketch]);
    let _german = solidcraft_ui_text::scope("de");
    let [sketch, extrude] = [0, 1].map(|i| crate::i18n::tr_name(&h.app.session.doc.features[i].name));
    assert_ne!(sketch, h.app.session.doc.features[0].name, "the sketch's default name is translated");
    assert_eq!(text, format!("{sketch} wird verwendet von: {extrude}"));
}
