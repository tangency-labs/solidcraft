use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::Document;
use solidcraft_doc::file_kind::{FileKind, KindTags, NameTag, TagPosition};

use super::{ADD_COMPONENTS, ADD_OWN_COMPONENTS, ASSEMBLY_REFUSES, DRAWING_REFUSES, MAKE_BODIES, PART_REFUSES, READ_ONLY};
use crate::Session;
use crate::cmd::find_command;

fn run(s: &mut Session, cmd: &str, params: Value) -> Value {
    s.execute(cmd, &params).unwrap()
}

fn new_design(kind: &str) -> Session {
    let mut s = Session::new(Document::new("Untitled"));
    run(&mut s, "file.new", json!({"name": "bracket", "kind": kind}));
    s
}

fn refusal(s: &Session, id: &str) -> Option<String> {
    find_command(id).unwrap().disabled_refusal(s)
}

#[test]
fn every_listed_command_is_registered() {
    for id in ADD_COMPONENTS.iter().chain(ADD_OWN_COMPONENTS).chain(READ_ONLY) {
        assert!(find_command(id).is_some(), "{id} is not a command");
    }
    for entry in MAKE_BODIES {
        if !entry.ends_with('.') {
            assert!(find_command(entry).is_some(), "{entry} is not a command");
        }
    }
}

#[test]
fn file_new_makes_a_design_of_the_kind() {
    let mut s = Session::new(Document::new("Untitled"));
    let reply = run(&mut s, "file.new", json!({"name": "bracket", "kind": "part"}));
    assert_eq!(reply["kind"], json!("part"));
    assert_eq!(s.doc.kind, Some(FileKind::Part));
    let reply = run(&mut s, "file.new", json!({"name": "lift"}));
    assert!(reply.get("kind").is_none());
    assert_eq!(s.doc.kind, None);
}

#[test]
fn a_bad_kind_leaves_the_open_design_as_it_is() {
    let mut s = new_design("assembly");
    let err = s.execute("file.new", &json!({"name": "other", "kind": "sheet"})).unwrap_err().to_string();
    assert!(err.contains("part, assembly, drawing or hybrid"), "{err}");
    assert_eq!(s.doc.name, "bracket");
    assert_eq!(s.doc.kind, Some(FileKind::Assembly));
}

#[test]
fn a_part_greys_out_what_adds_components_with_the_reason() {
    let s = new_design("part");
    for id in ["component.create", "component.insert_design", "joint.create", "file.insert_step", "parts.insert"] {
        let why = refusal(&s, id).unwrap_or_else(|| panic!("{id} is not greyed out"));
        assert!(why.contains(PART_REFUSES), "{id}: {why}");
    }
    assert!(refusal(&s, "solid.box").is_none());
    assert!(refusal(&s, "sketch.create").is_none());
}

#[test]
fn an_assembly_greys_out_what_makes_bodies_with_the_reason() {
    let s = new_design("assembly");
    for id in ["solid.box", "solid.extrude", "solid.fillet", "surface.patch", "sheet.flange", "frame.member"] {
        let why = refusal(&s, id).unwrap_or_else(|| panic!("{id} is not greyed out"));
        assert!(why.contains(ASSEMBLY_REFUSES), "{id}: {why}");
    }
    for id in ["component.create", "component.insert_design", "joint.create", "sketch.create", "surface.midsurface_analyze"] {
        assert!(refusal(&s, id).is_none(), "{id} is greyed out");
    }
}

#[test]
fn a_hybrid_design_greys_out_nothing_for_its_kind() {
    let s = new_design("hybrid");
    for id in ADD_COMPONENTS.iter().chain(["solid.box", "surface.patch"].iter()) {
        if let Some(why) = refusal(&s, id) {
            assert!(!why.contains(PART_REFUSES) && !why.contains(ASSEMBLY_REFUSES), "{id}: {why}");
        }
    }
}

#[test]
fn a_part_refuses_a_component_and_keeps_the_design() {
    let mut s = new_design("part");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    let features = s.doc.features.len();
    let err = s.execute("component.create", &json!({"name": "Bolt"})).unwrap_err().to_string();
    assert!(err.contains(PART_REFUSES), "{err}");
    assert!(s.doc.components.is_empty());
    assert_eq!(s.doc.features.len(), features);
}

#[test]
fn an_assembly_refuses_a_body_of_its_own_and_keeps_the_design() {
    let mut s = new_design("assembly");
    let err = s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap_err().to_string();
    assert!(err.contains(ASSEMBLY_REFUSES), "{err}");
    assert!(s.doc.features.is_empty());
    // Layout sketches and components are what an assembly holds.
    run(&mut s, "component.create", json!({"name": "Base"}));
    assert_eq!(s.doc.components.len(), 1);
}

#[test]
fn a_design_that_holds_what_a_kind_may_not_cant_take_that_kind() {
    // A hybrid design with a body can be made a part. A component added while it is hybrid again
    // keeps it from being a part, and the body keeps it from being an assembly.
    let mut s = new_design("hybrid");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut s, "document.kind", json!({"kind": "part"}));
    assert_eq!(s.doc.kind, Some(FileKind::Part));
    run(&mut s, "document.kind", json!({"kind": "hybrid"}));
    run(&mut s, "component.create", json!({"name": "Bolt"}));
    let err = s.execute("document.kind", &json!({"kind": "part"})).unwrap_err().to_string();
    assert!(err.contains("can't be a part") && err.contains("Bolt"), "{err}");
    let err = s.execute("document.kind", &json!({"kind": "assembly"})).unwrap_err().to_string();
    assert!(err.contains("can't be an assembly"), "{err}");
    assert!(!err.contains("invalid parameters"), "the design refuses, not the call: {err}");
    assert_eq!(s.doc.kind, None);
}

#[test]
fn setting_the_kind_is_one_undo_step() {
    let mut s = new_design("hybrid");
    run(&mut s, "document.kind", json!({"kind": "assembly"}));
    assert_eq!(s.doc.kind, Some(FileKind::Assembly));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.kind, None);
}

#[test]
fn save_as_offers_the_name_with_the_kind_tag() {
    let s = new_design("part");
    assert_eq!(s.save_as_name(), "bracket_prt");
    let s = new_design("assembly");
    assert_eq!(s.save_as_name(), "bracket_asm");
    let s = new_design("hybrid");
    assert_eq!(s.save_as_name(), "bracket");
}

#[test]
fn document_kind_replies_the_file_stem() {
    let mut s = new_design("hybrid");
    let reply = run(&mut s, "document.kind", json!({"kind": "part"}));
    assert_eq!(reply["kind"], json!("part"));
    assert_eq!(reply["file_stem"], json!("bracket_prt"));
    assert!(s.execute("document.kind", &json!({"kind": "sheet"})).is_err());
    assert!(s.execute("document.kind", &json!({})).is_err());
}

#[test]
fn tags_that_clash_or_cant_be_in_a_file_name_are_refused() {
    let tag = |text: &str, position| NameTag { text: text.to_string(), position };
    let same = KindTags { part: tag("_x", TagPosition::Suffix), assembly: tag("_X", TagPosition::Suffix), ..KindTags::default() };
    assert!(super::set_kind_tags(same).is_err());
    let bad = KindTags { part: tag("a/b", TagPosition::Suffix), assembly: tag("_asm", TagPosition::Suffix), ..KindTags::default() };
    assert!(super::set_kind_tags(bad).is_err());
    let drawing_as_part = KindTags { drawing: tag("_PRT", TagPosition::Suffix), ..KindTags::default() };
    let why = super::kind_tags_problem(&drawing_as_part).unwrap_or_default();
    assert!(why.contains("part and drawing"), "{why}");
    assert_eq!(super::kind_tags(), KindTags::default());
}

/// #22732: a drawing holds linked designs only. Making a body or a component of its own is greyed
/// out with the reason; Insert Design, placements and joints are not. A design that holds a body
/// can't become a drawing, naming it.
#[test]
fn a_drawing_greys_out_what_is_not_a_linked_design() {
    let s = new_design("drawing");
    assert_eq!(s.doc.kind, Some(FileKind::Drawing));
    for id in ["solid.box", "solid.extrude", "component.create", "file.insert_step", "parts.insert"] {
        let why = refusal(&s, id).unwrap_or_else(|| panic!("{id} is not greyed out"));
        assert!(why.contains(DRAWING_REFUSES), "{id}: {why}");
    }
    for id in ["component.insert_design", "joint.create", "sketch.create", "drawing.create"] {
        assert_eq!(refusal(&s, id), None, "{id} is what a drawing does");
    }
    let mut s = new_design("hybrid");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    let err = s.execute("document.kind", &json!({"kind": "drawing"})).unwrap_err().to_string();
    assert!(err.contains("can't be a drawing") && err.contains("makes a body"), "{err}");
    assert_eq!(s.doc.kind, None);
    let mut s = new_design("drawing");
    let reply = run(&mut s, "document.kind", json!({"kind": "drawing"}));
    assert_eq!(reply["file_stem"], json!("bracket_drw"));
}
