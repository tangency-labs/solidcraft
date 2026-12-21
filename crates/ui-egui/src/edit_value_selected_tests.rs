//! Opening a feature to edit gives its value the keyboard with the text selected, so typing
//! replaces it (T-7754).
use crate::scenario::Harness;
use serde_json::json;

fn rounded_box() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length":20,"width":20,"height":20,"corner":[0,0,0],"body_name":"Main"})).unwrap();
    h.app.run("solid.fillet", json!({"edges":[[10,0,20]],"radius":"5 mm","name":"Round"})).unwrap();
    h.frames(4);
    h
}

/// The box with the keyboard and its selection, as (start, end) characters.
fn focus(h: &Harness) -> Option<(egui::Id, usize, usize)> {
    let id = h.ctx.memory(|m| m.focused())?;
    let range = egui::text_edit::TextEditState::load(&h.ctx, id)?.cursor.char_range()?;
    let (a, b) = (range.primary.index, range.secondary.index);
    Some((id, a.min(b).0, a.max(b).0))
}

fn radius(h: &Harness) -> String {
    match &h.app.dialog {
        Some(crate::dialogs::Dialog { kind: crate::dialogs::Kind::Fillet { radius, .. }, .. }) => radius.clone(),
        _ => panic!("the Edit Fillet window is open"),
    }
}

/// A double-click on a fillet's face or on its History row, or Edit Feature, opens Edit Fillet
/// with the radius's box holding the keyboard and all its text selected: typing a number replaces
/// the radius (T-7754).
#[test]
fn edit_fillet_opens_with_its_radius_selected_to_type_over() {
    for (how, open) in [
        // On the round itself, as the owner did: the click being handled took the keyboard back.
        ("a double-click on the round", json!({"click":{"world":[10.0, 1.4645, 18.5355]},"double":true})),
        ("a double-click in the History", json!({"click":{"handle":"timeline:Round"},"double":true})),
        ("Edit Feature", json!({"call":"ui.editFeature","params":{"feature":"Round"}})),
    ] {
        let mut h = rounded_box();
        h.call("ui.view", json!({"view":"iso"}));
        h.frames(4);
        h.step(&open).unwrap();
        crate::test_support::play(&mut h);
        h.frames(8);
        let shown = radius(&h);
        let (_, start, end) = focus(&h).unwrap_or_else(|| panic!("{how}: a value box has the keyboard"));
        assert_eq!((start, end), (0, shown.chars().count()), "{how}: all of {shown:?} is selected");
        h.step(&json!({"text":"3"})).unwrap();
        h.frames(2);
        assert_eq!(radius(&h).trim(), "3", "{how}: typing replaced the radius");
    }
}
