//! What Undo and Redo say once they ran: the name of the step, and the sketch it changed, which
//! may be hidden (#33757).

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::Value;
use solidcraft_engine::doc::{Document, Feature, FeatureKind};

use crate::SolveApp;
use crate::i18n::LocaleNames;

/// The design as it was before Undo or Redo, and which status message was the last one then.
pub(crate) struct Before {
    doc: Arc<Document>,
    status: u64,
}

impl Before {
    /// `None` for any other command.
    pub(crate) fn command(app: &SolveApp, id: &str) -> Option<Self> {
        matches!(id, "edit.undo" | "edit.redo").then(|| Self { doc: app.session.doc.clone(), status: app.notice_frame.status_revision })
    }

    /// Say what the step was, from the command's `reply`. A message that came with the step stays,
    /// and so does a warning the user has to dismiss.
    pub(crate) fn say(self, app: &mut SolveApp, reply: &Value) {
        let sticky = app.status.as_ref().is_some_and(|(_, at, _)| app.status_sticky_at == Some(*at));
        if sticky || app.notice_frame.status_revision != self.status {
            return;
        }
        let step = |key: &str| reply.get(key).and_then(Value::as_str).filter(|label| !label.trim().is_empty());
        let (label, undone) = match (step("undone"), step("redone")) {
            (Some(label), _) => (label, true),
            (None, Some(label)) => (label, false),
            (None, None) => return,
        };
        let locale = solidcraft_ui_text::Locale::for_language(&app.preferences.language);
        // The same name as in the tooltips of the Undo and Redo buttons.
        let action = app.tr_label(label);
        let text = match (undone, changed_sketch(&self.doc, &app.session.doc).map(|name| locale.given_name(name))) {
            (true, None) => tr!(app, "ui.undo_done", action = action),
            (false, None) => tr!(app, "ui.redo_done", action = action),
            (true, Some(sketch)) => tr!(app, "ui.undo_done_sketch", action = action, sketch = &sketch),
            (false, Some(sketch)) => tr!(app, "ui.redo_done_sketch", action = action, sketch = &sketch),
        };
        // Shown as built: it carries a name the user can choose.
        app.set_localized_status(text, false);
    }
}

/// The name of the one sketch that differs between the two designs, came or went. `None` when
/// several did, or when another feature came or went: the step's own name says that.
fn changed_sketch<'a>(before: &'a Document, after: &'a Document) -> Option<&'a str> {
    let by_id = |doc: &'a Document| doc.features.iter().map(|feature| (feature.id, feature)).collect::<BTreeMap<u64, &'a Feature>>();
    let (before, after) = (by_id(before), by_id(after));
    let gone = before.iter().filter(|(id, _)| !after.contains_key(id)).map(|(_, feature)| *feature);
    let new_or_changed = after.iter().filter_map(|(id, feature)| match before.get(id) {
        // Only sketches are compared: an imported mesh can be large.
        Some(was) => (is_sketch(feature) && was != feature).then_some(*feature),
        None => Some(*feature),
    });
    let mut differing = gone.chain(new_or_changed);
    let only = differing.next().filter(|feature| is_sketch(feature))?;
    differing.next().is_none().then_some(only.name.as_str())
}

fn is_sketch(feature: &Feature) -> bool {
    matches!(feature.kind, FeatureKind::Sketch { .. })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::scenario::Harness;

    /// The status line's message, unless it is an error.
    fn said(h: &Harness) -> String {
        let (text, _, error) = h.app.status.clone().expect("a message");
        assert!(!error, "{text}");
        text
    }

    fn press(h: &mut Harness, key: &str) -> String {
        h.step(&json!({"key": key, "cmd": true})).unwrap();
        h.settle();
        said(h)
    }

    /// The steps of #33757: a circle, extruded; three lines added to its sketch; a cut.
    fn design() -> Harness {
        let mut h = Harness::new();
        h.app.home.open = false;
        for (command, params) in [
            ("sketch.create", json!({"plane": "XY"})),
            ("sketch.circle.center", json!({"center": [0, 0], "radius": 12})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"sketch": 1, "distance": 10})),
            ("sketch.edit", json!({"sketch": 1})),
            ("sketch.line", json!({"points": [[-5, -5], [5, -5], [0, 5]], "closed": true})),
            ("sketch.finish", json!({})),
            ("browser.visibility", json!({"items": [1], "visible": false})),
        ] {
            h.app.run(command, params).unwrap_or_else(|e| panic!("{command}: {e}"));
        }
        h.settle();
        h
    }

    /// Each press says which step it took back or did again, and a change to a sketch that is
    /// hidden says which sketch it was.
    #[test]
    fn undo_and_redo_say_which_step_and_which_hidden_sketch() {
        let mut h = design();
        assert_eq!(press(&mut h, "Z"), "Undone: Show/Hide");
        assert_eq!(press(&mut h, "Z"), "Undone: Edit Sketch (Sketch1)");
        assert_eq!(press(&mut h, "Z"), "Undone: Extrude", "the step came with no sketch");
        assert_eq!(press(&mut h, "Y"), "Redone: Extrude");
        assert_eq!(press(&mut h, "Y"), "Redone: Edit Sketch (Sketch1)");
        assert_eq!(press(&mut h, "Y"), "Redone: Show/Hide");
    }

    /// The step's name and the sketch's default name are in the app's language, a name the user
    /// gave stays as typed.
    #[test]
    fn the_message_is_in_the_apps_language() {
        let mut h = design();
        h.call("ui.prefs", json!({"language": "de"}));
        h.app.run("edit.undo", json!({})).unwrap();
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(said(&h), "Rückgängig: Skizze bearbeiten (Skizze 1)");
        h.app.run("edit.redo", json!({})).unwrap();
        assert_eq!(said(&h), "Wiederholt: Skizze bearbeiten (Skizze 1)");
        h.app.run("timeline.rename", json!({"feature": 1, "name": "Undo: Lid"})).unwrap();
        h.app.run("sketch.edit", json!({"sketch": 1})).unwrap();
        h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 3})).unwrap();
        h.app.run("edit.undo", json!({})).unwrap();
        assert!(said(&h).ends_with("(Undo: Lid)"), "{}", said(&h));
    }

    /// With nothing to undo the refusal is said as before, and a warning the user has to dismiss
    /// is not replaced.
    #[test]
    fn a_refusal_and_a_warning_to_dismiss_stay() {
        let mut h = Harness::new();
        h.app.home.open = false;
        assert!(h.app.run("edit.undo", json!({})).is_err());
        let (text, _, error) = h.app.status.clone().expect("the refusal");
        assert!(error && text.contains("nothing to undo"), "{text}");
        h.app.run("solid.box", json!({"length": 2, "width": 3, "height": 4})).unwrap();
        h.app.set_status_sticky("Read this first");
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.status.as_ref().map(|s| s.0.as_str()), Some("Read this first"));
        h.app.status = None;
        h.app.run("edit.redo", json!({})).unwrap();
        assert_eq!(said(&h), "Redone: Box");
    }
}
