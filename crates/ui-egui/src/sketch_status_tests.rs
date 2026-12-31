//! What the sketch tools report in the status line, in the interface language (#22114).

use super::*;
use crate::scenario::Harness;

/// A sketch on XY with one line, seen from the top, the app in German.
fn german_sketch() -> (Harness, String) {
    let mut h = Harness::new();
    h.app.preferences.language = "de".into();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    let line = h.app.run("sketch.line", json!({"points": [[0, 0], [30, 0]]})).unwrap()["curves"][0].as_str().unwrap().to_string();
    h.call("ui.view", json!({"view": "top"}));
    h.call("ui.camera", json!({"target": [0, 0, 0], "distance": 150}));
    h.settle();
    (h, line)
}

/// The status line's text, and whether it is an error.
fn status(h: &Harness) -> (String, bool) {
    h.app.status.as_ref().map(|s| (s.0.clone(), s.2)).unwrap_or_default()
}

#[test]
fn the_line_modes_report_in_the_interface_language() {
    let (mut h, _) = german_sketch();
    let normal = h.app.tr_label("Normal");
    for (mode, said) in [
        (1, format!("Konstruktionsmodus: Neue Kurven sind Konstruktionsgeometrie (beenden mit X oder „{normal}“ in der Palette)")),
        (2, "Mittellinienmodus: Neue Linien sind Mittellinien".into()),
        (3, "Modus „Unendlich“: Neue Linien sind unendliche Konstruktionslinien".into()),
        (0, "Normaler Modus".into()),
    ] {
        set_mode(&mut h.app, mode);
        assert_eq!(status(&h), (said, false), "mode {mode}");
    }
}

#[test]
fn construction_and_line_type_say_what_they_need_in_the_interface_language() {
    let (mut h, _) = german_sketch();
    h.app.run("select.clear", json!({})).unwrap();
    set_linetype(&mut h.app, 1);
    assert_eq!(status(&h).0, "Zuerst Skizzenkurven auswählen");
    h.app.run("sketch.finish", json!({})).unwrap();
    toggle_construction(&mut h.app);
    assert_eq!(status(&h).0, "Der Konstruktionsmodus gilt nur beim Zeichnen in einer Skizze. Zuerst eine Skizze zum Bearbeiten öffnen");
}

#[test]
fn a_constraint_on_the_selection_reports_in_the_interface_language() {
    let (mut h, line) = german_sketch();
    h.app.run("sketch.line", json!({"points": [[0, 20], [30, 25]]})).unwrap();
    let other = {
        let state = crate::open_meshing::session_world(&h.app.session);
        let sketch = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        sketch.curves.iter().map(|c| c.id.clone()).find(|id| *id != line).unwrap()
    };
    h.app.run("select.set", json!({"items": [{"type": "sketch_curve", "id": line}, {"type": "sketch_curve", "id": other}]})).unwrap();
    h.step(&json!({"start": "sketch.constraint.parallel"})).unwrap();
    assert_eq!(status(&h), ("Abhängigkeit angewendet".into(), false));
}

#[test]
fn edit_text_on_a_line_reports_in_the_interface_language() {
    let (mut h, line) = german_sketch();
    crate::sketch_text::open(&mut h.app, &line);
    assert_eq!(status(&h), ("Eine Kontur auswählen, die zu einem Skizzentext gehört".into(), true));
}

#[test]
fn a_clicked_3d_point_tells_how_to_move_it_in_the_interface_language() {
    let mut h = Harness::new();
    h.app.preferences.language = "de".into();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.options", json!({"sketch_3d": true})).unwrap();
    h.app.run("sketch.point3d", json!({"point": [10, 5, 20]})).unwrap();
    h.call("ui.view", json!({"view": "home"}));
    h.call("ui.view", json!({"view": "fit"}));
    h.settle();
    let [x, y] = h.at(&json!({"world": [10, 5, 20]})).unwrap();
    let at = egui::pos2(x as f32, y as f32);
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    for (classic, ending) in [
        (false, ": Ziehen verschiebt den Punkt in der Ansichtsebene, Verschieben/Kopieren entlang X, Y oder Z; Entf löscht die Kurve"),
        (true, ": Einen Pfeil (X, Y, Z) oder das Quadrat (in der Skizzenebene) ziehen; Entf löscht die Kurve"),
    ] {
        h.app.preferences.sketch_move_classic = classic;
        crate::sketch3d::pick(&h.app, None);
        assert!(crate::sketch3d::click(&mut h.app, &proj, at));
        let said = status(&h).0;
        assert!(said.contains(" bei ") && said.ends_with(ending), "{said}");
    }
}
