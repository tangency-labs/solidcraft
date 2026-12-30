use serde_json::{Value, json};
use solidcraft_doc::ids;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::Vec2;

use crate::Session;

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

fn id(v: &Value, key: &str) -> u64 {
    ids::decode(v[key].as_str().unwrap_or_else(|| panic!("no {key}: {v}"))).unwrap()
}

/// A 100 x 80 x 20 plate on an A3 sheet: its front view at (140, 180), 1:2, a right view beside
/// it, and a dimension of the front view's top edge. The session, the two views and the dimension.
fn plate() -> (Session, u64, u64, u64) {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 100, "width": 80, "height": 20, "body_name": "Plate"}));
    run(&mut s, "drawing.create", json!({}));
    let front = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "scale": "1:2", "position_mm": [140, 180]}));
    let right = run(&mut s, "drawing.view.projected", json!({"parent": front["view"], "side": "right"}));
    let dimension = run(&mut s, "drawing.dimension.add", json!({"view": front["view"], "kind": {"length": {"edge": [50, 0, 20]}}}));
    (s, id(&front, "view"), id(&right, "view"), id(&dimension, "dimension"))
}

/// The centre of dimension `id`'s text on the sheet, as inspect lays it out.
fn text(s: &mut Session, id: u64) -> Vec2 {
    let read = run(s, "drawing.dimension.inspect", json!({"dimension": ids::encode(id)}));
    let corners: Vec<[f64; 2]> = serde_json::from_value(read["layout"]["text_boxes"][0].clone()).unwrap();
    corners.iter().fold(Vec2::ZERO, |sum, p| sum + Vec2::new(p[0], p[1])) * 0.25
}

fn close(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9
}

/// Each kind placed on a sheet moves its own place by the same way, all in one undo step, and the
/// undo puts every one back: a note, a feature control frame, a datum feature, an anchored table (its
/// anchor kept), a revision tag and a dimension's text.
#[test]
fn every_kind_on_a_sheet_moves_by_the_same_way_in_one_undo_step() {
    let (mut s, front, right, _) = plate();
    let view = json!(ids::encode(front));
    let note = id(&run(&mut s, "drawing.note.add", json!({"anchor": {"sheet": "Sheet 1"}, "at": [300, 230], "content": "DEBURR"})), "note");
    let datum = id(&run(&mut s, "drawing.gdt.datum.add", json!({"view": view, "controls": {"edge": [50, 0, 20]}, "at": [0, 30]})), "datum");
    let frame = run(
        &mut s,
        "drawing.gdt.frame.add",
        json!({"view": view, "controls": {"edge": [50, 0, 20]}, "at": [10, 40], "characteristic": "flatness", "tolerance_mm": 0.05}),
    );
    let frame = id(&frame, "frame");
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let table = id(&run(&mut s, "drawing.table.add", json!({"sheet": sheet, "kind": "revision"})), "table");
    let row = run(&mut s, "drawing.revision.add", json!({"set": {}}))["row"].clone();
    let tag = id(&run(&mut s, "drawing.revision.tag.add", json!({"row": row, "sheet": sheet, "at": [100.0, 50.0]})), "tag");
    let side = run(&mut s, "drawing.dimension.add", json!({"view": ids::encode(right), "kind": {"length": {"edge": [100, 40, 20]}}}));
    let side = id(&side, "dimension");

    let before = s.drawing("test").unwrap().clone();
    let table_place = before.tables.by_id(table).unwrap().place.clone();
    let side_text = text(&mut s, side);
    let undo = s.undo.len();
    let all = [note, datum, frame, table, tag, side].map(ids::encode);
    let reply = run(&mut s, "drawing.object.move", json!({"objects": all, "by_mm": [5, -3]}));
    assert_eq!(reply["moved"].as_array().map(Vec::len), Some(6), "{reply}");
    assert!(reply.get("not_moved").is_none(), "{reply}");
    assert_eq!(s.undo.len(), undo + 1, "one undo step for them all");

    let after = s.drawing("test").unwrap().clone();
    let by = |at: [f64; 2]| [at[0] + 5.0, at[1] - 3.0];
    assert!(close(after.notes.by_id(note).unwrap().at, by(before.notes.by_id(note).unwrap().at)));
    assert!(close(after.datum_feature(datum).unwrap().at, by(before.datum_feature(datum).unwrap().at)));
    assert!(close(after.feature_frame(frame).unwrap().at, by(before.feature_frame(frame).unwrap().at)));
    let tag_at = |d: &solidcraft_doc::drawing::Drawing| d.revisions.tags().iter().find(|t| t.id == tag).unwrap().at;
    assert!(close(tag_at(&after), by(tag_at(&before))));
    use solidcraft_doc::drawing::table::Place;
    match (table_place, after.tables.by_id(table).unwrap().place.clone()) {
        (Place::Anchor { corner: was, offset_mm: from }, Place::Anchor { corner, offset_mm }) => {
            assert_eq!(corner, was, "the table keeps its anchor");
            assert!(close(offset_mm, by(from)));
        }
        (Place::At(from), Place::At(at)) => assert!(close(at, by(from))),
        (was, now) => panic!("{was:?} -> {now:?}"),
    }
    let moved_text = text(&mut s, side);
    assert!((moved_text - (side_text + Vec2::new(5.0, -3.0))).len() < 1e-6, "{side_text:?} -> {moved_text:?}");

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before.to_json().unwrap(), "one undo puts them all back");
}

/// A view takes what sits on it along, once: its dimension listed beside it moves with it, not twice.
/// An id the drawing hasn't, or a way that isn't finite, is refused with no step.
#[test]
fn a_view_takes_what_sits_on_it_once() {
    let (mut s, front, _, dimension) = plate();
    let centre = |s: &Session| s.drawing("test").unwrap().view_centre(front).unwrap();
    let (from, text_from) = (centre(&s), text(&mut s, dimension));
    let reply = run(&mut s, "drawing.object.move", json!({"objects": [ids::encode(front), ids::encode(dimension)], "by_mm": [10, 0]}));
    assert!(reply["moved"].as_array().unwrap().contains(&json!(ids::encode(dimension))), "{reply}");
    assert!((centre(&s) - (from + Vec2::new(10.0, 0.0))).len() < 1e-9);
    assert!((text(&mut s, dimension) - (text_from + Vec2::new(10.0, 0.0))).len() < 1e-6, "moved with its view, once");

    let undo = s.undo.len();
    assert!(s.execute("drawing.object.move", &json!({"objects": ["0000000000000"], "by_mm": [1, 1]})).is_err());
    assert!(s.execute("drawing.object.move", &json!({"objects": [], "by_mm": [f64::MAX, 1]})).is_err());
    assert_eq!(s.undo.len(), undo, "a refused move makes no step");
}
