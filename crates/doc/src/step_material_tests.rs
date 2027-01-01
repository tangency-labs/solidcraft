#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use super::*;
use crate::end_cap::Direction::Outward;
use crate::end_plate::tests::{add_member, connector, end_at, rect};
use crate::{Model, UserMaterial};
use cad_values::Vec3;
use serde_json::json;
use std::sync::Arc;

const S355: &str = "S355J2";
const S275: &str = "S275JR";

fn named(name: &str) -> Option<FeatureMaterial> {
    Some(FeatureMaterial::Named(name.into()))
}

/// A design with the two steels (7.80 and 7.90 g/cm³, apart so that a mix-up shows).
fn steels() -> Document {
    let mut doc = Document::new("steels");
    for (name, density) in [(S355, 7.8), (S275, 7.9)] {
        doc.user_materials.push(UserMaterial { name: name.into(), density, origin: None, appearance: None, physical_card: None });
    }
    doc
}

/// One SHS 100x100x5 along `line`, of `material`: its Frame Member.
fn tube(doc: &mut Document, name: &str, line: [[f64; 2]; 2], material: Option<FeatureMaterial>) -> u64 {
    let id = add_member(doc, line, json!({"size": "SHS 100x100x5"}), name, json!({}));
    doc.feature_mut(id).unwrap().material = material;
    id
}

fn step(doc: &mut Document, step: serde_json::Value) -> u64 {
    doc.add_feature(serde_json::from_value(step).unwrap(), None).unwrap()
}

/// Evaluates `doc` and notes where its bodies come from and their names, as a session does.
fn noted(doc: &mut Document) -> Arc<crate::ModelState> {
    let mut model = Model::new();
    model.evaluate(doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().filter_map(|r| r.error.clone()).collect::<Vec<_>>());
    let st = model.state();
    for f in &mut doc.features {
        if !matches!(f.kind, FeatureKind::FrameMember { .. }) {
            f.body_names = st.bodies.iter().filter(|b| b.feature == f.id).map(|b| b.name.clone()).collect();
        }
    }
    doc.body_origins = Arc::new(st.body_origins(doc));
    st
}

/// A connector of 200 square plates, 10 thick, on `ends` (a tube and the x of its end's face).
fn plates(doc: &mut Document, ends: &[(&str, f64)], material: Option<FeatureMaterial>) -> u64 {
    let st = noted(doc);
    let ends = ends.iter().enumerate().map(|(i, (name, x))| end_at(doc, &st, name, Vec3::X, *x, i as u32 + 1)).collect();
    let kind = connector(doc, &st, ends, rect(-100.0, 100.0, -100.0, 100.0, 10.0), vec![], None, Outward);
    let id = doc.add_feature(kind, None).unwrap();
    doc.feature_mut(id).unwrap().material = material;
    noted(doc);
    id
}

fn mass(doc: &Document, st: &crate::ModelState, body: &str) -> f64 {
    st.body(body).unwrap().volume().unwrap() * doc.density(body) * 1e-6
}

const LINE: [[f64; 2]; 2] = [[0.0, 0.0], [2500.0, 0.0]];

#[test]
fn a_tube_is_weighed_by_its_frames_material() {
    let mut doc = steels();
    let id = tube(&mut doc, "T", LINE, named(S355));
    let st = noted(&mut doc);
    // 1873.2 mm² (100² - 90², less (4 - π)(7.5² - 5²) at the corners) by 2500 mm at 7.80 g/cm³, and at the default 1.29.
    assert!((mass(&doc, &st, "T") - 36.53).abs() < 0.01, "{}", mass(&doc, &st, "T"));
    assert_eq!((doc.body_material("T").as_str(), doc.material_source("T")), (S355, Some(MaterialSource::Step(id))));
    assert!(!doc.material_from_file("T") && doc.materials.is_empty());
    doc.feature_mut(id).unwrap().material = None;
    assert!((mass(&doc, &st, "T") - 6.04).abs() < 0.01, "{}", mass(&doc, &st, "T"));
    assert_eq!(doc.material_source("T"), None);
}

#[test]
fn a_bodys_own_material_wins_and_its_plate_follows_it() {
    let mut doc = steels();
    let frame = tube(&mut doc, "T", LINE, named(S355));
    let ep = plates(&mut doc, &[("T", 0.0)], Some(FeatureMaterial::Member));
    assert_eq!(doc.body_material("EP-1.1"), S355);
    assert_eq!(doc.material_source("EP-1.1"), Some(MaterialSource::Member { step: ep, body: "T" }));
    doc.materials.insert("T".into(), S275.into());
    assert_eq!((doc.body_material("T").as_str(), doc.material_source("T")), (S275, Some(MaterialSource::Own)));
    assert_eq!(doc.body_material("EP-1.1"), S275);
    // A tube that says Default is the default, and so is its plate.
    doc.materials.insert("T".into(), crate::DEFAULT_MATERIAL.into());
    assert_eq!((doc.body_material("T").as_str(), doc.body_material("EP-1.1").as_str()), (crate::DEFAULT_MATERIAL, crate::DEFAULT_MATERIAL));
    // A connector that is not set, as in every design saved before, weighs its plates as before.
    doc.materials.insert("T".into(), S275.into());
    doc.feature_mut(ep).unwrap().material = None;
    assert_eq!(doc.body_material("EP-1.1"), crate::DEFAULT_MATERIAL);
    doc.feature_mut(frame).unwrap().material = None;
    doc.feature_mut(ep).unwrap().material = named(S355);
    assert_eq!(doc.body_material("EP-1.1"), S355);
}

#[test]
fn each_plate_follows_its_own_member() {
    let mut doc = steels();
    tube(&mut doc, "A", LINE, named(S355));
    tube(&mut doc, "B", [[0.0, 1000.0], [2500.0, 1000.0]], named(S275));
    plates(&mut doc, &[("A", 0.0), ("B", 0.0), ("A", 2500.0)], Some(FeatureMaterial::Member));
    let got = ["EP-1.1", "EP-1.2", "EP-1.3"].map(|b| doc.body_material(b));
    assert_eq!(got, [S355, S275, S355]);
}

#[test]
fn a_plate_keeps_its_members_material_after_the_tube_is_joined_into_another_body() {
    let mut doc = steels();
    tube(&mut doc, "T", LINE, named(S355));
    plates(&mut doc, &[("T", 0.0)], Some(FeatureMaterial::Member));
    let block = step(
        &mut doc,
        json!({"type": "box", "corner": [1000, -100, -100], "length": "200", "width": "200", "height": "200", "operation": "new_body"}),
    );
    doc.feature_mut(block).unwrap().body_names = vec!["Block".into()];
    step(&mut doc, json!({"type": "combine", "target": "Block", "tools": ["T"], "operation": "join"}));
    let st = noted(&mut doc);
    assert!(st.body("T").is_none() && st.body("Block").is_some());
    assert_eq!(doc.body_material("EP-1.1"), S355);
    assert_eq!(doc.body_material("Block"), crate::DEFAULT_MATERIAL);
}

#[test]
fn pieces_take_the_steps_material_not_the_other_halfs() {
    let mut doc = steels();
    let frame = tube(&mut doc, "T", LINE, None);
    let yz = json!({"type": "offset", "base": {"type": "origin", "name": "YZ"}, "distance": "1000"});
    step(&mut doc, json!({"type": "split", "body": "T", "plane": yz}));
    let cut = json!({"type": "box", "corner": [1700, -80, -80], "length": "20", "width": "160", "height": "160", "operation": "cut"});
    step(&mut doc, cut);
    let st = noted(&mut doc);
    let pieces: Vec<String> = st.bodies.iter().map(|b| b.name.clone()).filter(|n| n != "T").collect();
    assert_eq!(pieces.len(), 2);
    doc.materials.insert("T".into(), S275.into());
    for piece in &pieces {
        assert_eq!(doc.body_material(piece), crate::DEFAULT_MATERIAL, "{piece}: the other half's own material is not its");
    }
    doc.feature_mut(frame).unwrap().material = named(S355);
    for piece in &pieces {
        assert_eq!(doc.body_material(piece), S355, "{piece}");
    }
    assert_eq!(doc.body_material("T"), S275);
}

/// A copy of a tube has the tube's material, own or from the frame; a copy of the step, the step's alone.
#[test]
fn copies_of_a_tube_follow_it_and_copies_of_its_step_the_step() {
    for of_step in [false, true] {
        let mut doc = steels();
        let frame = tube(&mut doc, "T", LINE, named(S355));
        let (features, bodies) = if of_step { (json!([frame]), json!([])) } else { (json!([]), json!(["T"])) };
        let row = json!({"type": "rectangular", "dir1": [0, 1, 0], "count1": "2", "spacing1": "500"});
        step(&mut doc, json!({"type": "pattern", "features": features, "bodies": bodies, "pattern": row}));
        noted(&mut doc);
        assert_eq!(doc.body_material("T (2)"), S355);
        doc.materials.insert("T".into(), S275.into());
        assert_eq!(doc.body_material("T (2)"), if of_step { S355 } else { S275 });
        assert!(doc.follows_a_material("T (2)") && doc.follows_a_material("T") && !doc.follows_a_material("Body1"));
    }
}

#[test]
fn a_step_material_the_design_lacks_is_weighed_as_default() {
    let mut doc = steels();
    tube(&mut doc, "T", LINE, named("Unobtainium"));
    noted(&mut doc);
    assert_eq!(doc.body_material("T"), crate::DEFAULT_MATERIAL);
    assert_eq!(doc.resolved_body_material("T"), Some("Unobtainium"));
}

/// A damaged design: a plate whose own face its connector's end is on, and a design whose tube is
/// a copy of its plate, are weighed as the default rather than looked up for ever.
#[test]
fn a_step_that_names_itself_through_a_copy_does_not_loop() {
    let mut doc = steels();
    let frame = tube(&mut doc, "T", LINE, None);
    let ep = plates(&mut doc, &[("T", 0.0)], Some(FeatureMaterial::Member));
    let FeatureKind::FrameEndPlate { ends, .. } = &mut doc.feature_mut(ep).unwrap().kind else { panic!() };
    let PlaneRef::Face { anchor: Some(anchor), .. } = &mut ends[0].plane else { panic!() };
    anchor.target.body = "EP-1.1".into();
    assert_eq!(doc.body_material("EP-1.1"), crate::DEFAULT_MATERIAL);

    let FeatureKind::FrameEndPlate { ends, .. } = &mut doc.feature_mut(ep).unwrap().kind else { panic!() };
    let PlaneRef::Face { anchor: Some(anchor), .. } = &mut ends[0].plane else { panic!() };
    anchor.target.body = "Copy".into();
    let copy = step(&mut doc, json!({"type": "move", "bodies": ["EP-1.1"], "translate": ["0", "0", "500"], "copy": true}));
    doc.feature_mut(copy).unwrap().body_names = vec!["Copy".into()];
    for body in ["EP-1.1", "Copy"] {
        assert_eq!(doc.body_material(body), crate::DEFAULT_MATERIAL);
    }
    doc.feature_mut(frame).unwrap().material = named(S355);
    assert_eq!(doc.body_material("EP-1.1"), S355, "its member's frame still says");
}

#[test]
fn renaming_a_body_moves_its_origin() {
    let mut doc = steels();
    tube(&mut doc, "T", LINE, named(S355));
    noted(&mut doc);
    doc.rename_body_keys("T", "Rail");
    assert_eq!(doc.body_material("Rail"), S355);
    assert!(!doc.body_origins.contains_key("T"));
}

/// Saved on the step, and absent where not set, so a design without one is saved as before.
#[test]
fn a_steps_material_is_saved_with_it() {
    let mut doc = steels();
    let frame = tube(&mut doc, "T", LINE, None);
    assert!(!doc.to_json().contains("\"material\""), "not set is not saved");
    for material in [named(S355), Some(FeatureMaterial::Member)] {
        doc.feature_mut(frame).unwrap().material = material.clone();
        let back = Document::from_json(&doc.to_json()).unwrap();
        assert_eq!(back.feature(frame).unwrap().material, material);
        assert!(back.body_origins.is_empty());
    }
}

/// The bodies of `doc` by the y of their middle, with the material of each.
fn by_y(doc: &Document, st: &crate::ModelState) -> Vec<(i64, String)> {
    let middle = |b: &crate::ModelBody| {
        let bounds = b.body.exact_bounds().unwrap();
        ((bounds.min.y + bounds.max.y) / 2.0).round() as i64
    };
    let mut rows: Vec<_> = st.bodies.iter().map(|b| (middle(b), doc.body_material(&b.name))).collect();
    rows.sort();
    rows
}

/// Joined copies that touch nothing stay tubes of their own frames, whichever way they were picked.
#[test]
fn the_separate_pieces_of_a_joined_pattern_have_their_own_frames_material() {
    for of_steps in [true, false] {
        let mut doc = steels();
        let a = tube(&mut doc, "T", LINE, named(S355));
        let b = tube(&mut doc, "B", [[0.0, 1000.0], [2500.0, 1000.0]], named(S275));
        let (features, bodies) = if of_steps { (json!([a, b]), json!([])) } else { (json!([]), json!(["T", "B"])) };
        let row = json!({"type": "rectangular", "dir1": [0, 1, 0], "count1": "2", "spacing1": "3000"});
        step(&mut doc, json!({"type": "pattern", "features": features, "bodies": bodies, "pattern": row, "join": true}));
        let st = noted(&mut doc);
        let want = [(0, S355), (1000, S275), (3000, S355), (4000, S275)].map(|(y, m)| (y, m.to_string()));
        assert_eq!(by_y(&doc, &st), want, "of the steps: {of_steps}");
        // The second tube's own goes with its copies when it is what was copied, and no further.
        doc.materials.insert("B".into(), "Steel".into());
        let second = if of_steps { S275 } else { "Steel" };
        let want = [(0, S355), (1000, second), (3000, S355), (4000, second)].map(|(y, m)| (y, m.to_string()));
        assert_eq!(by_y(&doc, &st), want, "of the steps: {of_steps}, the second of steel");
    }
}

/// Two tubes of one frame that were given different steels: a piece joined from them can't say which
/// it is, so it is not given the frame's.
#[test]
fn a_joined_piece_of_disagreeing_tubes_does_not_fall_back_to_the_frame() {
    for (own, want) in [(S275, crate::DEFAULT_MATERIAL), (S355, S355)] {
        let mut doc = steels();
        tube(&mut doc, "T", LINE, named(S355));
        let copy = step(&mut doc, json!({"type": "move", "bodies": ["T"], "translate": ["0", "1000", "0"], "copy": true}));
        doc.feature_mut(copy).unwrap().body_names = vec!["U".into()];
        let row = json!({"type": "rectangular", "dir1": [0, 1, 0], "count1": "2", "spacing1": "3000"});
        step(&mut doc, json!({"type": "pattern", "features": [], "bodies": ["T", "U"], "pattern": row, "join": true}));
        noted(&mut doc);
        doc.materials.insert("U".into(), own.into());
        let names: Vec<String> = doc.features.last().unwrap().body_names.clone();
        assert!(!names.is_empty());
        for name in names {
            assert_eq!(doc.body_material(&name), want, "{name}, the other tube of {own}");
        }
    }
}
