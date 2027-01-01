//! A piece that a size change splits off a body after the body was moved into a component (#46122).
//!
//! A bar of 60 x 20 x 10 mm has a slot 10 mm wide at x = 30 to 40. Cut 10 mm deep it leaves pieces
//! of 30 x 20 x 10 = 6000 and 20 x 20 x 10 = 4000 mm³; 5 mm deep, one body of 11000 mm³.
use serde_json::json;

use crate::{BodyName, Document, FeatureKind, IDENTITY, Mat, Model, ModelState};

/// No piece left: one that comes later goes along.
const NONE: &[&str] = &[];

/// The note of a transfer saved before `pieces_left` was, which leaves `bodies`.
fn left_note(bodies: &str) -> String {
    format!(
        "pieces of the moved bodies left where they were: {bodies} (saved before a transfer took such pieces along: to take them, set `pieces_left` of this step to [] with timeline.edit)"
    )
}

fn box_kind(corner: [f64; 3], size: [f64; 3], operation: &str) -> FeatureKind {
    let [length, width, height] = size.map(|v| v.to_string());
    let kind = json!({"type": "box", "corner": corner, "length": length, "width": width, "height": height, "operation": operation});
    serde_json::from_value(kind).unwrap()
}

/// A step that cuts `body` only. Where it splits it, the largest piece keeps the name, as with a
/// cut made in the program now.
fn cut(doc: &mut Document, name: &str, kind: FeatureKind, body: &str) -> u64 {
    let id = doc.add_feature(kind, Some(name)).unwrap();
    let f = doc.feature_mut(id).unwrap();
    f.participants = vec![body.into()];
    f.name_kept_by = Some(Vec::new());
    id
}

fn slot(depth: f64) -> FeatureKind {
    box_kind([30.0, -5.0, 10.0 - depth], [10.0, 30.0, depth], "cut")
}

/// The bar and its slot, `depth` deep, with the slot's id.
fn bar(depth: f64) -> (Document, u64) {
    let mut doc = Document::new("a bar cut in two");
    let bar = doc.add_feature(box_kind([0.0; 3], [60.0, 20.0, 10.0], "new_body"), Some("Bar")).unwrap();
    doc.feature_mut(bar).unwrap().body_names = vec!["Bar".into()];
    let id = cut(&mut doc, "Slot", slot(depth), "Bar");
    (doc, id)
}

fn up(z: f64) -> Mat {
    let mut up = IDENTITY;
    up[3][2] = z;
    up
}

/// A transfer of `bodies` between components that puts them `z` higher.
fn transfer(doc: &mut Document, bodies: &[&str], from: u64, to: u64, z: f64, pieces_left: Option<&[&str]>) -> u64 {
    let pieces_left = pieces_left.map(|names| names.iter().map(|n| n.to_string()).collect());
    let bodies = bodies.iter().map(|b| BodyName(b.to_string())).collect();
    let id = doc.add_feature(FeatureKind::BodyTransfer { bodies, from, to, transform: up(z), pieces_left }, None).unwrap();
    doc.feature_mut(id).unwrap().component = to;
    id
}

/// Each body of `state`: where it belongs, how high it lies and its volume.
fn told(doc: &Document, state: &ModelState) -> Vec<String> {
    let mut told: Vec<_> = state
        .bodies
        .iter()
        .map(|b| {
            let owner = match doc.model_body_component(b) {
                0 => "the design",
                id => doc.components.iter().find(|c| c.id == id).unwrap().name.as_str(),
            };
            // (+ 0.0 makes a zero of either sign the same)
            let z = (b.body.exact_bounds().unwrap().min.z * 1e3).round() / 1e3 + 0.0;
            format!("{} in {owner} at z {z}: {}", b.name, b.body.volume_at(0.0).unwrap().round())
        })
        .collect();
    told.sort();
    told
}

/// The bodies `model` has once it is brought up to `doc`, which are those of a model built anew.
fn built(model: &mut Model, doc: &Document) -> Vec<String> {
    model.evaluate(doc);
    for r in &model.results {
        assert!(r.error.is_none(), "{:?}", r.error);
    }
    let now = told(doc, &model.state());
    let mut anew = Model::new();
    anew.evaluate(doc);
    assert_eq!(now, told(doc, &anew.state()), "as built anew");
    now
}

fn warning(model: &Model, id: u64) -> Option<String> {
    model.result(id).unwrap().warning.clone()
}

/// The transfer takes the piece along, and the slot made shallow again gives the one body back.
#[test]
fn a_piece_split_off_later_goes_with_its_body() {
    let (mut doc, id) = bar(5.0);
    let part = doc.add_component(Some("Part"), 0).unwrap();
    let moved = transfer(&mut doc, &["Bar"], 0, part, 100.0, Some(&[]));
    let mut model = Model::new();
    for _ in 0..2 {
        doc.feature_mut(id).unwrap().kind = slot(5.0);
        assert_eq!(built(&mut model, &doc), ["Bar in Part at z 100: 11000"]);
        doc.feature_mut(id).unwrap().kind = slot(10.0);
        assert_eq!(built(&mut model, &doc), ["Bar (1) in Part at z 100: 4000", "Bar in Part at z 100: 6000"]);
        assert_eq!(warning(&model, moved), None);
    }
}

/// A piece that was there and not taken stays where it is, before and after the slot was shallow.
#[test]
fn a_piece_left_out_on_purpose_stays() {
    let (mut doc, id) = bar(10.0);
    let part = doc.add_component(Some("Part"), 0).unwrap();
    let moved = transfer(&mut doc, &["Bar"], 0, part, 100.0, Some(&["Bar (1)"]));
    let mut model = Model::new();
    let apart = ["Bar (1) in the design at z 0: 4000", "Bar in Part at z 100: 6000"];
    assert_eq!(built(&mut model, &doc), apart);
    doc.feature_mut(id).unwrap().kind = slot(5.0);
    assert_eq!(built(&mut model, &doc), ["Bar in Part at z 100: 11000"]);
    doc.feature_mut(id).unwrap().kind = slot(10.0);
    assert_eq!(built(&mut model, &doc), apart);
    assert_eq!(warning(&model, moved), None, "it was meant");
}

/// A second slot cuts the 4000 mm³ piece into 10 x 20 x 10 = 2000 and 8 x 20 x 10 = 1600 mm³, and a
/// notch takes 4 x 20 x 5 = 400 mm³ off the last. That piece goes where the one it was split off
/// goes, also once the notch has changed it.
#[test]
fn a_piece_of_a_piece_goes_where_that_piece_goes() {
    for (left, expected) in [
        (NONE, ["Bar (1) (1) in Part at z 100: 1200", "Bar (1) in Part at z 100: 2000", "Bar in Part at z 100: 6000"]),
        (&["Bar (1)"][..], ["Bar (1) (1) in the design at z 0: 1200", "Bar (1) in the design at z 0: 2000", "Bar in Part at z 100: 6000"]),
        (&["Bar (1) (1)"][..], ["Bar (1) (1) in the design at z 0: 1200", "Bar (1) in Part at z 100: 2000", "Bar in Part at z 100: 6000"]),
    ] {
        let (mut doc, _) = bar(10.0);
        cut(&mut doc, "Second slot", box_kind([50.0, -5.0, 0.0], [2.0, 30.0, 10.0], "cut"), "Bar (1)");
        cut(&mut doc, "Notch", box_kind([54.0, -5.0, 5.0], [4.0, 30.0, 5.0], "cut"), "Bar (1) (1)");
        let part = doc.add_component(Some("Part"), 0).unwrap();
        transfer(&mut doc, &["Bar"], 0, part, 100.0, Some(left));
        assert_eq!(built(&mut Model::new(), &doc), expected, "left: {left:?}");
    }
    let (doc, _) = bar(10.0);
    let mut model = Model::new();
    model.evaluate(&doc);
    assert_eq!(crate::pieces_split_off(&model.state(), "Bar"), ["Bar (1)"]);
    assert!(crate::pieces_split_off(&model.state(), "Bar (1)").is_empty());
}

/// Moved on into another component, the bar takes the later piece along there too. One that the
/// first transfer left is not in the component the second moves the bar from, and stays.
#[test]
fn a_second_transfer_takes_the_later_piece_on() {
    for (first, expected) in [
        (Some(NONE), ["Bar (1) in Other at z 110: 4000", "Bar in Other at z 110: 6000"]),
        (Some(&["Bar (1)"][..]), ["Bar (1) in the design at z 0: 4000", "Bar in Other at z 110: 6000"]),
        (None, ["Bar (1) in the design at z 0: 4000", "Bar in Other at z 110: 6000"]),
    ] {
        let (mut doc, _) = bar(10.0);
        let part = doc.add_component(Some("Part"), 0).unwrap();
        let other = doc.add_component(Some("Other"), 0).unwrap();
        transfer(&mut doc, &["Bar"], 0, part, 100.0, first);
        transfer(&mut doc, &["Bar"], part, other, 10.0, Some(&[]));
        assert_eq!(built(&mut Model::new(), &doc), expected, "first transfer leaves {first:?}");
    }
}

/// A design saved before the list was kept moves no body it did not move, and its transfer names
/// the piece it leaves: as long as it is left, and also in a model read from the file.
#[test]
fn a_transfer_saved_without_the_list_leaves_the_piece_and_says_so() {
    let (mut doc, id) = bar(5.0);
    let part = doc.add_component(Some("Part"), 0).unwrap();
    let moved = transfer(&mut doc, &["Bar"], 0, part, 100.0, None);
    assert!(!doc.to_json().contains("pieces_left"), "nothing is added to such a design");
    let mut doc = Document::from_json(&doc.to_json()).unwrap();
    let mut model = Model::new();
    assert_eq!(built(&mut model, &doc), ["Bar in Part at z 100: 11000"]);
    assert_eq!(warning(&model, moved), None);

    doc.feature_mut(id).unwrap().kind = slot(10.0);
    let apart = ["Bar (1) in the design at z 0: 4000", "Bar in Part at z 100: 6000"];
    assert_eq!(built(&mut model, &doc), apart);
    assert_eq!(warning(&model, moved), Some(left_note("`Bar (1)`")));
    // Evaluated again, and read from the model saved with the design, it is there once.
    model.evaluate(&doc);
    assert_eq!(warning(&model, moved), Some(left_note("`Bar (1)`")));
    let opened = Model::adopt(&doc, &model.saved(&doc).unwrap()).unwrap();
    assert_eq!((told(&doc, &opened.state()), warning(&opened, moved)), (apart.map(String::from).to_vec(), Some(left_note("`Bar (1)`"))));

    // Shallow again, there is no piece to name.
    let mut shallow = doc.clone();
    shallow.feature_mut(id).unwrap().kind = slot(5.0);
    assert_eq!(built(&mut model, &shallow), ["Bar in Part at z 100: 11000"]);
    assert_eq!(warning(&model, moved), None);

    // A later step that moves the piece has dealt with it.
    let mut followed = doc.clone();
    transfer(&mut followed, &["Bar (1)"], 0, part, 100.0, Some(&[]));
    assert_eq!(built(&mut model, &followed), ["Bar (1) in Part at z 100: 4000", "Bar in Part at z 100: 6000"]);
    assert_eq!(warning(&model, moved), None);

    // What the note says to do brings the piece along.
    let FeatureKind::BodyTransfer { pieces_left, .. } = &mut doc.feature_mut(moved).unwrap().kind else { panic!("a transfer") };
    *pieces_left = Some(Vec::new());
    assert_eq!(built(&mut model, &doc), ["Bar (1) in Part at z 100: 4000", "Bar in Part at z 100: 6000"]);
    assert_eq!(warning(&model, moved), None);
}

/// A piece cut off in the component, after the transfer, was not left by it: nothing is said of it.
#[test]
fn a_piece_cut_off_after_an_older_transfer_is_not_named() {
    let (mut doc, _) = bar(5.0);
    let part = doc.add_component(Some("Part"), 0).unwrap();
    let moved = transfer(&mut doc, &["Bar"], 0, part, 100.0, None);
    let id = cut(&mut doc, "Through", box_kind([30.0, -5.0, 100.0], [10.0, 30.0, 10.0], "cut"), "Bar");
    doc.feature_mut(id).unwrap().component = part;
    let mut model = Model::new();
    assert_eq!(built(&mut model, &doc), ["Bar (1) in Part at z 100: 4000", "Bar in Part at z 100: 6000"]);
    assert_eq!(warning(&model, moved), None);
}

/// The list of pieces left is written to the file and read from it, an empty one too.
#[test]
fn the_pieces_left_are_saved() {
    for (left, expected) in [
        (NONE, ["Bar (1) in Part at z 100: 4000", "Bar in Part at z 100: 6000"]),
        (&["Bar (1)"][..], ["Bar (1) in the design at z 0: 4000", "Bar in Part at z 100: 6000"]),
    ] {
        let (mut doc, _) = bar(10.0);
        let part = doc.add_component(Some("Part"), 0).unwrap();
        let moved = transfer(&mut doc, &["Bar"], 0, part, 100.0, Some(left));
        let opened = Document::from_json(&doc.to_json()).unwrap();
        assert_eq!(opened.feature(moved).unwrap().kind, doc.feature(moved).unwrap().kind);
        assert_eq!(opened.to_json(), doc.to_json());
        assert_eq!(built(&mut Model::new(), &opened), expected);
    }
}

/// What asks where a body was carried, or what component it is in, finds the later piece where the
/// transfer put it, and one left on purpose where it was.
#[test]
fn a_later_step_finds_where_the_piece_was_carried() {
    for (left, carried) in [(NONE, true), (&["Bar (1)"][..], false)] {
        let (mut doc, id) = bar(10.0);
        let part = doc.add_component(Some("Part"), 0).unwrap();
        let moved = transfer(&mut doc, &["Bar"], 0, part, 100.0, Some(left));
        let last = doc.add_feature(box_kind([200.0, 0.0, 0.0], [5.0; 3], "new_body"), Some("Last")).unwrap();
        let mut model = Model::new();
        model.evaluate(&doc);
        let state = model.state();
        let at = |name: &str| crate::carried_between(&doc, &state, id, last, &[name.to_string()]);
        assert_eq!(at("Bar"), (up(100.0), Some(part)));
        assert_eq!(at("Bar (1)"), if carried { (up(100.0), Some(part)) } else { (IDENTITY, None) });
        assert_eq!(doc.body_component_in(&state, "Bar", id), part);
        assert_eq!(doc.body_component_in(&state, "Bar (1)", id), if carried { part } else { 0 });
        let step = doc.feature(moved).unwrap();
        assert_eq!(crate::took_along(&doc, &state, step, state.body("Bar (1)").unwrap()), carried);
        assert!(!crate::took_along(&doc, &state, step, state.body("Bar").unwrap()), "the step names it");
    }
}
