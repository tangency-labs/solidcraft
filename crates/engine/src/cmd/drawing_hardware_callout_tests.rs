use serde_json::json;
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::drawing::note::Note;
use solidcraft_doc::drawing::view::ViewKind;
use solidcraft_doc::ids;
use solidcraft_kernel::api::record::Vec2;

use super::*;
use crate::drawing_hardware_callout::{holes, style};
use crate::drawing_scene::tests::{in_the_model, plate as sheet_plate, with_the_model};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn refused(s: &mut Session, p: Value) -> String {
    s.execute(ADD, &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("accepted: {p}"))
}

fn flush_nut(thread: &str, x: f64) -> Value {
    json!({"kind": "flush_nut", "thread": thread, "position": [x, 30, 2]})
}

/// The flanged plate of the flat pattern view's tests with two M5 flush nuts (a feature each) and a
/// flat pattern view of it, centred at (200, 150): the session, the nuts' features and the view.
fn nuts() -> (Session, [u64; 2], u64) {
    let mut s = sheet_plate();
    let first = in_the_model(&mut s, "sheet.hardware", flush_nut("M5", 20.0))["feature"].as_u64().unwrap();
    let second = in_the_model(&mut s, "sheet.hardware", flush_nut("M5", 80.0))["feature"].as_u64().unwrap();
    let p = json!({"sheet": "Sheet 1", "body": "Plate", "scale": "1:1", "position_mm": [200, 150]});
    let view = ids::decode(run(&mut s, "drawing.view.flat", p)["view"].as_str().unwrap()).unwrap();
    (s, [first, second], view)
}

fn add(s: &mut Session, view: u64, feature: u64) -> Value {
    run(s, ADD, json!({"view": ids::encode(view), "feature": feature, "at": [60, 40]}))
}

fn note_id(reply: &Value) -> u64 {
    ids::decode(reply["note"].as_str().unwrap()).unwrap()
}

fn inspect(s: &mut Session, note: u64) -> Value {
    run(s, "drawing.note.inspect", json!({"note": ids::encode(note)}))
}

fn flat_hardware(s: &mut Session) -> Vec<Value> {
    with_the_model(s, |s| run(s, "sheet.flat_pattern", json!({})))["hardware"].as_array().cloned().unwrap_or_default()
}

/// A callout on a flat pattern view reads "2× FLUSH NUT M5" for two such nuts, is a note that
/// saves the hardware reference, and ends on its hole's centre in the flat, as `sheet.flat_pattern` reports it.
#[test]
fn a_flat_view_callout_reads_the_record_and_ends_on_its_hole() {
    let (mut s, [first, second], view) = nuts();
    let reply = add(&mut s, view, first);
    assert_eq!(reply["text"], "2× FLUSH NUT M5", "{reply}");
    assert_eq!(reply["status"], "ok", "{reply}");
    assert_eq!(reply["record"]["hardware"], json!({"feature": first, "copy": 0}), "{reply}");
    let other = note_id(&add(&mut s, view, second));
    let d = s.drawing("test").unwrap().clone();
    let listed = flat_hardware(&mut s);
    let at = |feature: u64| {
        let found = listed.iter().find(|h| h["feature"].as_u64() == Some(feature)).unwrap();
        Vec2::new(found["position"][0].as_f64().unwrap(), found["position"][1].as_f64().unwrap())
    };
    for (note, feature) in [(note_id(&reply), first), (other, second)] {
        let tip = crate::drawing_hardware_callout::flat_tip(&s, &d, d.notes.by_id(note).unwrap(), "test").unwrap();
        assert!(
            {
                let d = tip - at(feature);
                d.x.abs() < 1e-9 && d.y.abs() < 1e-9
            },
            "{tip:?} {:?}",
            at(feature)
        );
    }
    assert!(
        {
            let d = at(first) - at(second);
            d.x.abs() > 1.0 || d.y.abs() > 1.0
        },
        "two holes"
    );
    let sheet = d.view(view).unwrap().sheet;
    let built = crate::drawing_scene::build(&s, &d, sheet).unwrap();
    assert!(built.notes.iter().all(|n| n.drawn && n.status == solidcraft_doc::drawing::dimension::Status::Ok), "{:?}", built.notes);
    assert_eq!(built.notes.len(), 2);
}

/// The text is the record's now: the nut's thread changed in the model is the callout's text on the
/// next read, and a nut the model no longer has makes the callout lost, keeping its last text, with no leader.
#[test]
fn a_callout_follows_the_record_and_a_deleted_hardware_makes_it_lost() {
    let (mut s, [first, _], view) = nuts();
    let note = note_id(&add(&mut s, view, first));
    in_the_model(
        &mut s,
        "timeline.redefine",
        json!({"feature": first, "command": "sheet.hardware", "params": {"kind": "flush_nut", "thread": "M4", "position": [20, 30, 2]}}),
    );
    // The M4 nut is alone of its kind now.
    assert_eq!(inspect(&mut s, note)["text"], "FLUSH NUT M4");
    in_the_model(&mut s, "timeline.delete", json!({"feature": first}));
    let lost = inspect(&mut s, note);
    assert_eq!(lost["status"], "lost", "{lost}");
    assert_eq!(lost["text"], "2× FLUSH NUT M5", "it keeps the text it had: {lost}");
    let d = s.drawing("test").unwrap().clone();
    let built = crate::drawing_scene::build(&s, &d, d.view(view).unwrap().sheet).unwrap();
    assert!(built.notes.iter().all(|n| matches!(n.status, solidcraft_doc::drawing::dimension::Status::Lost(..))), "{:?}", built.notes);
    assert!(crate::drawing_hardware_callout::flat_tip(&s, &d, d.notes.by_id(note).unwrap(), "test").is_none(), "no hole, no leader");
}

/// A cut that removes one of a pattern's holes loses only that hole's callout: the next copy's callout
/// keeps its own hole rather than moving onto the removed one's number.
#[test]
fn a_cut_away_copy_loses_only_its_own_callout() {
    let mut s = sheet_plate();
    in_the_model(&mut s, "sheet.hardware", json!({"kind": "flush_nut", "thread": "M5", "position": [20, 30, 2], "name": "Nut"}));
    let p = json!({"features": ["Nut"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 25});
    let pattern = in_the_model(&mut s, "solid.pattern.rectangular", p)["feature"].as_u64().unwrap();
    let p = json!({"sheet": "Sheet 1", "body": "Plate", "scale": "1:1", "position_mm": [200, 150]});
    let view = ids::encode(ids::decode(run(&mut s, "drawing.view.flat", p)["view"].as_str().unwrap()).unwrap());
    let first = note_id(&run(&mut s, ADD, json!({"view": view, "feature": pattern, "copy": 0, "at": [60, 40]})));
    let second = note_id(&run(&mut s, ADD, json!({"view": view, "feature": pattern, "copy": 1, "at": [60, 40]})));
    let d = s.drawing("test").unwrap().clone();
    let before = crate::drawing_hardware_callout::flat_tip(&s, &d, d.notes.by_id(second).unwrap(), "test").unwrap();
    // The pattern's first copy is the nut at x 45: a box round it cuts its hole away.
    in_the_model(&mut s, "solid.box", json!({"corner": [40, 25, -5], "length": 10, "width": 10, "height": 20, "operation": "cut"}));
    assert_eq!(inspect(&mut s, first)["status"], "lost", "the cut took its hole");
    assert_eq!(inspect(&mut s, second)["status"], "ok", "its hole is still there");
    let listed = flat_hardware(&mut s);
    assert!(listed.iter().any(|h| h["feature"].as_u64() == Some(pattern) && h["copy"] == 1), "{listed:?}");
    assert!(!listed.iter().any(|h| h["feature"].as_u64() == Some(pattern) && h["copy"] == 0), "{listed:?}");
    let d = s.drawing("test").unwrap().clone();
    let after = crate::drawing_hardware_callout::flat_tip(&s, &d, d.notes.by_id(second).unwrap(), "test").unwrap();
    assert!((after.x - before.x).abs() < 1e-6 && (after.y - before.y).abs() < 1e-6, "the leader stays on its hole: {before:?} then {after:?}");
}

/// On a view of the model the text reads the record the same way (the leader is the note's anchor).
#[test]
fn a_callout_on_a_view_of_the_model_reads_the_record() {
    let (mut s, [first, _], _) = nuts();
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let p = json!({"sheet": sheet, "view": "front", "scale": "1:1", "position_mm": [100, 100]});
    let front = ids::decode(run(&mut s, "drawing.view.base", p)["view"].as_str().unwrap()).unwrap();
    let mut d = (**s.drawing("test").unwrap()).clone();
    let id = d.allocate_id(&mut s.ids).unwrap();
    let note = Note {
        id,
        anchor: solidcraft_doc::drawing::note::Anchor::View(front),
        at: [10.0, 10.0],
        content: solidcraft_geom::cell::Content(vec![solidcraft_geom::cell::Part::Text("old".into())]),
        cap_mm: None,
        wrap_mm: None,
        align: None,
        rotation: 0.0,
        branches: Vec::new(),
        hardware: Some(solidcraft_doc::drawing::hardware_callout::HardwareRef { feature: first, copy: 0 }),
        format: false,
    };
    d.notes.add([Arc::new(note)]);
    d.validate().unwrap();
    s.doc_mut().put_drawing(Arc::new(d));
    assert_eq!(inspect(&mut s, id)["text"], "2× FLUSH NUT M5");
}

/// On a folded front view the callout finds its hole's circular edge itself: no `corner`, it reads
/// "2× FLUSH NUT M5", and its leader ends on the hole's centre (the nut's place on the plate), for each nut.
#[test]
fn a_folded_view_callout_finds_the_holes_edge_and_ends_on_its_centre() {
    let (mut s, [first, second], _) = nuts();
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let p = json!({"sheet": sheet, "view": "front", "scale": "1:1", "position_mm": [100, 100]});
    let front = ids::decode(run(&mut s, "drawing.view.base", p)["view"].as_str().unwrap()).unwrap();
    for (feature, x) in [(first, 20.0), (second, 80.0)] {
        let reply = run(&mut s, ADD, json!({"view": ids::encode(front), "feature": feature, "at": [10, 10]}));
        assert_eq!(reply["text"], "2× FLUSH NUT M5", "{reply}");
        assert_eq!(reply["status"], "ok", "{reply}");
        let at: Vec<f64> = reply["point"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
        assert!((at[0] - x).abs() < 1e-6 && (at[1] - 30.0).abs() < 1e-6, "the hole's centre: {reply}");
        assert!(at[2] < 1e-6 || (at[2] - 2.0).abs() < 1e-6, "on a face of the 2 mm sheet: {reply}");
    }
    let listed = crate::drawing_hardware_callout::holes(&s, s.drawing("test").unwrap(), front);
    assert_eq!(
        listed.iter().map(|(f, c, t)| (*f, *c, t.as_str())).collect::<Vec<_>>(),
        [(first, 0, "2× FLUSH NUT M5"), (second, 0, "2× FLUSH NUT M5")]
    );
}

/// Refused: a feature with no hardware, one that isn't there, a flat view of another body, a
/// `corner` on a flat view, a copy no feature has, and a place off the paper; nothing is added.
#[test]
fn a_hardware_callout_refuses_what_it_cannot_read() {
    let (mut s, [first, _], view) = nuts();
    let plain = in_the_model(&mut s, "solid.hole", json!({"position": [50, 10, 2], "diameter": 3}))["feature"].as_u64().unwrap();
    let v = ids::encode(view);
    assert!(refused(&mut s, json!({"view": v, "feature": plain, "at": [0, 0]})).contains("no press-in hardware"));
    assert!(refused(&mut s, json!({"view": v, "feature": 99999, "at": [0, 0]})).contains("no press-in hardware"));
    assert!(refused(&mut s, json!({"view": v, "feature": first, "copy": 1, "at": [0, 0]})).contains("no hardware hole 1"));
    assert!(refused(&mut s, json!({"view": v, "feature": first, "copy": 10000, "at": [0, 0]})).contains("copy"));
    assert!(refused(&mut s, json!({"view": v, "feature": first, "at": [0, 0], "corner": {"point": [0, 0, 0]}})).contains("no `corner`"));
    assert!(refused(&mut s, json!({"view": v, "feature": first, "at": [1e300, 0]})).contains("on paper"));
    assert!(refused(&mut s, json!({"view": ids::encode(1), "feature": first, "at": [0, 0]})).contains("no view"));
    assert!(refused(&mut s, json!({"view": v, "feature": 0, "at": [0, 0]})).contains("feature"));
    assert!(refused(&mut s, json!({"view": v, "feature": first, "at": [0, 0], "extra": 1})).contains("extra"));
    assert!(s.drawing("test").unwrap().notes.is_empty(), "nothing was added");
}

/// Adding is one undo step, and the note is a note: edited and deleted as one.
#[test]
fn adding_a_hardware_callout_is_one_undo_step() {
    let (mut s, [first, _], view) = nuts();
    let note = note_id(&add(&mut s, view, first));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.drawing("test").unwrap().notes.by_id(note).is_none());
}

// #28129: a drawing view's edit panel lists the press-in hardware holes of its view on every frame. On a flat
// pattern view, `holes` read them from the whole flat pattern's reply, worked out again each time (its
// outlines, cut-outs, bends, pockets, perforations and beads); it now reads the same list from the sheet
// (`crate::cmd::flat_hardware`). The old `holes` is kept here, as it was, to check the new one against.
//
// Why the lists are the same: `flat_reply` refuses exactly when the sheet can't be read (no such sheet metal
// body, or a flat that doesn't match it), as `flat_hardware` does, since the reply itself never fails without
// the summary's outline fits. Its `hardware` is the shown sheet's `hardware_copies`, at the design's rigor,
// serialised from plain fields (which can't fail), and only when there is one: each feature a `u64` and each
// copy a `u32`, written as JSON integers that `as_u64` reads back as they were, so the old reader skipped none
// and `u32::try_from` never fell back. That is the list `flat_hardware` takes from the same shown sheet, at
// the same rigor, in the same order.

/// [`holes`] as it was before #28129, kept as the reference: a flat pattern view's holes read from the whole
/// flat pattern's reply.
fn holes_before(s: &Session, d: &Drawing, view: u64) -> Vec<(u64, u32, String)> {
    let Ok(resolved) = d.resolve_view(view) else { return Vec::new() };
    let state = s.model.state();
    let style = style(s, d);
    let mut seen: Vec<(u64, u32)> = Vec::new();
    match resolved.flat {
        Some(of) => {
            let Ok(reply) = crate::cmd::flat_reply(s, Some(&of.body), "drawing.hardware_callout.add") else { return Vec::new() };
            let all = reply.get("hardware").and_then(|h| h.as_array()).into_iter().flatten();
            for h in all {
                let (Some(feature), Some(copy)) =
                    (h.get("feature").and_then(serde_json::Value::as_u64), h.get("copy").and_then(serde_json::Value::as_u64))
                else {
                    continue;
                };
                seen.push((feature, u32::try_from(copy).unwrap_or(u32::MAX)));
            }
        }
        None => {
            // A feature's holes are numbered in the sheet that has them first, as `hardware_callout::read` does.
            let mut done: Vec<u64> = Vec::new();
            for sheet in &state.surface_sheets {
                let own: Vec<(u64, u32)> = sheet.hardware_copies().into_iter().map(|(h, copy)| (h.feature, copy)).collect();
                let edges = sheet.hardware_edge_points();
                let fresh: Vec<u64> = own.iter().map(|(f, _)| *f).filter(|f| !done.contains(f)).collect();
                seen.extend(own.iter().zip(&edges).filter(|((f, _), e)| e.is_some() && fresh.contains(f)).map(|(h, _)| *h));
                done.extend(fresh);
            }
        }
    }
    seen.into_iter()
        .filter_map(|(feature, copy)| {
            let read = hardware_callout::read(&state.surface_sheets, &HardwareRef { feature, copy }).ok()?;
            Some((feature, copy, hardware_callout::text(&read, hardware_callout::saved_name(read.kind, "en"), &style).ok()?.join(" ")))
        })
        .collect()
}

/// A flush nut with `thread` at `(x, y)` on the top of the plate (2 mm thick), a feature of its own: its id.
fn nut(s: &mut Session, thread: &str, x: f64, y: f64) -> u64 {
    let p = json!({"kind": "flush_nut", "thread": thread, "position": [x, y, 2]});
    in_the_model(s, "sheet.hardware", p)["feature"].as_u64().unwrap()
}

/// A flat pattern view of `s`'s plate and a front view of it folded, on the drawing's first sheet: their ids.
fn views(s: &mut Session) -> (u64, u64) {
    let p = json!({"sheet": "Sheet 1", "body": "Plate", "scale": "1:1", "position_mm": [200, 150]});
    let flat = ids::decode(run(s, "drawing.view.flat", p)["view"].as_str().unwrap()).unwrap();
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let p = json!({"sheet": sheet, "view": "front", "scale": "1:1", "position_mm": [100, 100]});
    let front = ids::decode(run(s, "drawing.view.base", p)["view"].as_str().unwrap()).unwrap();
    (flat, front)
}

/// What each of `views` lists, the same now as before #28129, checked: the lists.
fn same(s: &Session, views: &[u64], case: &str) -> Vec<Vec<(u64, u32, String)>> {
    let d = s.drawing("test").unwrap();
    views
        .iter()
        .map(|&view| {
            let (before, after) = (holes_before(s, d, view), holes(s, d, view));
            assert_eq!(after, before, "{case}: view {view}");
            after
        })
        .collect()
}

/// A fixed-seed xorshift, so a failing case is the same on every run.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

/// Where a nut can go on the plate: five across and two up, each far enough from the plate's edges, its
/// bend and the other places' holes for the largest nut here (M5 needs 8.8 mm from a hole's centre).
fn place(slot: u64) -> (f64, f64) {
    let x = 15.0 + 15.0 * (slot % 5) as f64;
    let y = if slot < 5 { 25.0 } else { 42.0 };
    (x, y)
}

/// Plates with one to four flush nuts of random threads at random places: the flat pattern view and the
/// folded front view list the same holes, in the same order, with the same text, before and after, in the
/// design's fast rigor and in its certified one.
#[test]
fn random_plates_list_the_same_holes() {
    let mut rng = Rng(0x2812_9000_5EED_0001);
    for case in 0..6 {
        let mut s = sheet_plate();
        let count = 1 + rng.below(4);
        let mut used: Vec<u64> = Vec::new();
        while (used.len() as u64) < count {
            let slot = rng.below(10);
            if !used.contains(&slot) {
                used.push(slot);
            }
        }
        let mut features = Vec::new();
        for slot in &used {
            let thread = ["M3", "M4", "M5"][rng.below(3) as usize];
            let (x, y) = place(*slot);
            features.push(nut(&mut s, thread, x, y));
        }
        let (flat, front) = views(&mut s);
        let lists = same(&s, &[flat, front], &format!("case {case}"));
        let mut listed: Vec<u64> = lists[0].iter().map(|(f, _, _)| *f).collect();
        listed.sort_unstable();
        features.sort_unstable();
        assert_eq!(listed, features, "case {case}: every nut is listed once on the flat view: {lists:?}");
        s.doc_mut().certify_geometry = true;
        same(&s, &[flat, front], &format!("case {case}, certified"));
    }
}

/// A plate with no hardware, a view the drawing doesn't have, a flat view whose body is no sheet metal body,
/// a sheet whose flat a later change no longer matches (a block joined onto it), and a sheet a mirror
/// doubled (both halves' nuts in the flat and the folded view alike): each view lists what it has.
#[test]
fn edge_cases_list_the_same_holes() {
    let mut s = sheet_plate();
    let (flat, front) = views(&mut s);
    let lists = same(&s, &[flat, front, 1], "no hardware");
    assert!(lists.iter().all(Vec::is_empty), "{lists:?}");

    let mut s = sheet_plate();
    nut(&mut s, "M5", 20.0, 30.0);
    let (flat, front) = views(&mut s);
    let mut d = (**s.drawing("test").unwrap()).clone();
    let record = d.views.iter_mut().find(|v| v.id == flat).unwrap();
    if let ViewKind::Flat { body, .. } = &mut Arc::make_mut(record).kind {
        *body = "Nope".into();
    }
    s.doc_mut().put_drawing(Arc::new(d));
    assert!(crate::cmd::flat_reply(&s, Some("Nope"), "test").is_err());
    let lists = same(&s, &[flat, front], "no such body");
    assert!(lists[0].is_empty(), "{lists:?}");
    assert_eq!(lists[1].len(), 1, "{lists:?}");

    // A block joined onto the sheet is a change its flat can't hold: the flat is refused, so the
    // flat view lists nothing.
    let mut s = sheet_plate();
    nut(&mut s, "M5", 20.0, 30.0);
    let (flat, front) = views(&mut s);
    with_the_model(&mut s, |s| {
        run(s, "sketch.create", json!({"plane": "XY", "offset": 2, "name": "Block"}));
        run(s, "sketch.rectangle.two_point", json!({"p0": [40, 20], "p1": [60, 35]}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch": "Block", "distance": 10, "operation": "join"}));
    });
    assert!(crate::cmd::flat_reply(&s, Some("Plate"), "test").is_err(), "the joined block isn't in the flat");
    assert!(same(&s, &[flat, front], "joined")[0].is_empty());

    // A mirror combined into the sheet across its own plane doubles it: the copy's nut is in the
    // flat beside the sheet's own, and the folded view lists the same two.
    let mut s = sheet_plate();
    nut(&mut s, "M5", 20.0, 30.0);
    let (flat, front) = views(&mut s);
    in_the_model(&mut s, "solid.mirror", json!({"bodies": ["Plate"], "plane": "YZ", "combine": true}));
    let lists = same(&s, &[flat, front], "mirrored");
    assert_eq!(lists[0].len(), 2, "the nut and its mirrored copy, in the flat: {lists:?}");
    assert_eq!(lists[1].len(), 2, "the same two, in the folded view: {lists:?}");
}

/// Two nuts of one thread, then a nut and a pattern of three of it (the nut and its copies 0 and 1, at x 45
/// and 70) whose copy 0 a cut takes away: copy 1 keeps its number, in the flat pattern's order, before and after.
#[test]
fn a_cut_away_copy_lists_the_same_holes() {
    let mut s = sheet_plate();
    nut(&mut s, "M4", 15.0, 45.0);
    nut(&mut s, "M4", 85.0, 45.0);
    in_the_model(&mut s, "sheet.hardware", json!({"kind": "flush_nut", "thread": "M5", "position": [20, 25, 2], "name": "Nut"}));
    let p = json!({"features": ["Nut"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 25});
    let pattern = in_the_model(&mut s, "solid.pattern.rectangular", p)["feature"].as_u64().unwrap();
    let (flat, front) = views(&mut s);
    let whole = same(&s, &[flat, front], "whole pattern");
    let copies = |list: &[(u64, u32, String)]| list.iter().filter(|(f, _, _)| *f == pattern).map(|(_, c, _)| *c).collect::<Vec<_>>();
    // The pattern's count includes the nut it repeats, which stays its own feature's hole.
    assert_eq!(copies(&whole[0]), [0, 1], "{whole:?}");
    // The pattern's first copy is the nut at x 45: a box round it cuts its hole away.
    in_the_model(&mut s, "solid.box", json!({"corner": [40, 20, -5], "length": 10, "width": 10, "height": 20, "operation": "cut"}));
    let cut = same(&s, &[flat, front], "a copy cut away");
    assert_eq!(copies(&cut[0]), [1], "{cut:?}");
}

/// The count that fails without #28129: a flat pattern view's list works out no flat now, where it worked out
/// the whole flat on every call (every frame the panel is open), and lists the same holes.
#[test]
fn listing_a_flat_views_holes_works_out_no_flat() {
    let mut s = sheet_plate();
    nut(&mut s, "M5", 20.0, 30.0);
    nut(&mut s, "M5", 80.0, 30.0);
    let (flat, _) = views(&mut s);
    let d = s.drawing("test").unwrap();
    let frames = 10;
    let start = crate::cmd::flats_worked_out();
    let after: Vec<_> = (0..frames).map(|_| holes(&s, d, flat)).collect();
    let worked_after = crate::cmd::flats_worked_out() - start;
    let start = crate::cmd::flats_worked_out();
    let before: Vec<_> = (0..frames).map(|_| holes_before(&s, d, flat)).collect();
    let worked_before = crate::cmd::flats_worked_out() - start;
    assert_eq!(after, before);
    assert_eq!(after[0].len(), 2, "{after:?}");
    assert_eq!(worked_before, frames, "the old list worked out the flat once a frame");
    assert_eq!(worked_after, 0, "the new list works out no flat");
}

/// The panel open on a flat pattern view for two seconds at 60 frames a second, on a plate with seven
/// hardware holes (four nuts and a pattern of three): how many flats are worked out, before and after.
#[test]
#[ignore = "bench: cargo test -p solidcraft-engine --lib cmd::drawing_hardware_callout::tests::bench -- --ignored --nocapture"]
fn bench_holes_per_frame() {
    let mut s = sheet_plate();
    for (thread, x, y) in [("M3", 15.0, 45.0), ("M4", 40.0, 45.0), ("M5", 65.0, 45.0), ("M4", 85.0, 45.0)] {
        nut(&mut s, thread, x, y);
    }
    in_the_model(&mut s, "sheet.hardware", json!({"kind": "flush_nut", "thread": "M5", "position": [20, 25, 2], "name": "Nut"}));
    in_the_model(&mut s, "solid.pattern.rectangular", json!({"features": ["Nut"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 25}));
    let (flat, front) = views(&mut s);
    let d = s.drawing("test").unwrap();
    let frames = 120;
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    for (name, view) in [("flat pattern view", flat), ("folded front view", front)] {
        let start = crate::cmd::flats_worked_out();
        let clock = std::time::Instant::now();
        let before: Vec<_> = (0..frames).map(|_| holes_before(&s, d, view)).collect();
        let (worked_before, time_before) = (crate::cmd::flats_worked_out() - start, clock.elapsed());
        let start = crate::cmd::flats_worked_out();
        let clock = std::time::Instant::now();
        let after: Vec<_> = (0..frames).map(|_| holes(&s, d, view)).collect();
        let (worked_after, time_after) = (crate::cmd::flats_worked_out() - start, clock.elapsed());
        assert_eq!(after, before, "{name}");
        let speedup = match worked_before.checked_div(worked_after) {
            Some(x) => format!("{x}x"),
            None if worked_before == 0 => "none either way".to_string(),
            None => "none left".to_string(),
        };
        println!("| {name}, {frames} frames, {} holes: flats worked out | {worked_before} | {worked_after} | {speedup} |", after[0].len());
        println!("| {name}, {frames} frames: time (indicative) | {time_before:?} | {time_after:?} | |");
    }
}

/// `count` flanged plates side by side, each its own sheet metal body (100 x 60 mm, 2 mm thick, a 20 mm
/// flange on each long edge), the first `nuts` of them with an M5 flush nut in the middle, and a drawing
/// with a front view of them all, open: the session and the view.
fn plates(count: u32, nuts: u32) -> (Session, u64) {
    let mut s = Session::default();
    let rule = json!({"name": "T2", "thickness": "2 mm", "k_factor": 0.5, "bend_radius": "1 mm", "gap": "0.5 mm", "active": true});
    run(&mut s, "sheet.manage_rules", rule);
    for i in 0..count {
        let x = 150.0 * f64::from(i);
        let sketch = format!("Base {i}");
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": sketch}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [x, 0], "p1": [x + 100.0, 60]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": sketch, "body_name": format!("Plate {i}")}));
        run(&mut s, "sheet.flange", json!({"edges": [[x + 50.0, 0, 2]], "height": 20}));
        run(&mut s, "sheet.flange", json!({"edges": [[x + 50.0, 60, 2]], "height": 20}));
        if i < nuts {
            run(&mut s, "sheet.hardware", json!({"kind": "flush_nut", "thread": "M5", "position": [x + 50.0, 30, 2]}));
        }
    }
    run(&mut s, "drawing.create", json!({}));
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let p = json!({"sheet": sheet, "view": "front", "scale": "1:50", "position_mm": [150, 150]});
    let front = ids::decode(run(&mut s, "drawing.view.base", p)["view"].as_str().unwrap()).unwrap();
    (s, front)
}

/// What a view's edit panel works out on every frame for its hardware callout buttons (`holes`), on a front
/// view of 30 flanged plates, three with a flush nut: the first call, then the time per call over the next
/// ones, and a digest of the list (the same before and after).
#[test]
#[ignore = "measure: cargo test -p solidcraft-engine --lib -- cmd::drawing_hardware_callout::tests::measure_drawunfold --ignored --nocapture"]
fn measure_drawunfold_holes_per_frame() {
    let (s, front) = plates(30, 3);
    assert_eq!(s.model.state().surface_sheets.len(), 30);
    let d = s.drawing("test").unwrap();
    let clock = std::time::Instant::now();
    let first = holes(&s, d, front);
    let first_us = clock.elapsed().as_micros();
    let calls: u32 = 60;
    let clock = std::time::Instant::now();
    for _ in 0..calls {
        assert_eq!(holes(&s, d, front), first);
    }
    let per_call_us = clock.elapsed().as_micros() / u128::from(calls);
    assert_eq!(first, holes_before(&s, d, front));
    let digest = first.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, (f, c, t)| {
        format!("{f}/{c}/{t};").bytes().fold(h, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
    });
    println!("DRAWUNFOLD sheets=30 holes={} calls={calls} first_us={first_us} per_call_us={per_call_us} digest={digest:016x}", first.len());
}

/// A view's edit panel asks for its view's holes on every frame: the list is worked out once for a design and
/// its model, then reused, and worked out again, the same as the old way, after a change to the model, to the
/// drawing or to the design's rigor, and for another view. A drawing the design doesn't hold is never reused.
#[test]
fn the_holes_list_is_kept_until_the_design_changes() {
    let (mut s, [first, second], flat) = nuts();
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let p = json!({"sheet": sheet, "view": "front", "scale": "1:1", "position_mm": [100, 100]});
    let front = ids::decode(run(&mut s, "drawing.view.base", p)["view"].as_str().unwrap()).unwrap();
    let read = crate::tests::hardware_holes_read::take;
    let listed = |s: &Session, view: u64| {
        let d = s.drawing("test").unwrap();
        let now = holes(s, d, view);
        assert_eq!(now, holes_before(s, d, view), "view {view}");
        now
    };
    read();
    let frames: Vec<_> = (0..10).map(|_| listed(&s, front)).collect();
    assert_eq!(read(), 1, "worked out on the first frame only");
    assert!(frames.iter().all(|f| *f == frames[0]));
    assert_eq!(frames[0], [(first, 0, "2× FLUSH NUT M5".to_string()), (second, 0, "2× FLUSH NUT M5".to_string())]);

    assert_eq!(listed(&s, flat).len(), 2);
    assert_eq!(read(), 1, "another view is worked out");
    listed(&s, flat);
    assert_eq!(read(), 0, "and kept");

    // The model changes: the first nut is an M4 now.
    let p = json!({"feature": first, "command": "sheet.hardware", "params": {"kind": "flush_nut", "thread": "M4", "position": [20, 30, 2]}});
    in_the_model(&mut s, "timeline.redefine", p);
    for _ in 0..3 {
        assert_eq!(listed(&s, front), [(first, 0, "FLUSH NUT M4".to_string()), (second, 0, "FLUSH NUT M5".to_string())]);
    }
    assert_eq!(read(), 1, "the model changed");

    // The drawing changes (a note is added), then the design's rigor.
    run(&mut s, "drawing.note.add", json!({"anchor": {"sheet": "Sheet 1"}, "at": [10, 10], "content": "Note"}));
    listed(&s, front);
    listed(&s, front);
    assert_eq!(read(), 1, "the drawing changed");
    s.doc_mut().certify_geometry = true;
    listed(&s, front);
    listed(&s, front);
    assert_eq!(read(), 1, "the rigor changed");

    // The second nut is deleted.
    in_the_model(&mut s, "timeline.delete", json!({"feature": second}));
    assert_eq!(listed(&s, front), [(first, 0, "FLUSH NUT M4".to_string())]);
    assert_eq!(read(), 1, "the model changed");

    // A copy of the drawing, not the one the design holds, is worked out on each call.
    let copy = (**s.drawing("test").unwrap()).clone();
    assert_eq!(holes(&s, &copy, front), listed(&s, front));
    assert_eq!(holes(&s, &copy, front), listed(&s, front));
    assert_eq!(read(), 2, "the copy twice, the design's drawing kept");
}

/// A callout's count has the sign of the drawing's profile, `2X` in ASME (#40776). A drawing saved
/// before that keeps `2×` under ASME until its standard or its profile is set again, one step to undo.
#[test]
fn a_callouts_count_has_the_sign_of_the_drawings_profile() {
    let (mut s, [first, _], view) = nuts();
    let note = note_id(&add(&mut s, view, first));
    let text = |s: &mut Session| inspect(s, note)["text"].as_str().unwrap().to_string();
    assert_eq!(text(&mut s), "2× FLUSH NUT M5");
    run(&mut s, "drawing.gdt.standard", json!({"standard": "asme"}));
    assert_eq!(text(&mut s), "2X FLUSH NUT M5");
    s.edit_drawing("test", |d| {
        d.repeats_as_saved = true;
        Ok(())
    })
    .unwrap();
    for (id, p) in [("drawing.gdt.standard", json!({"standard": "asme"})), ("drawing.set", json!({"profile": "asme_y14_5"}))] {
        assert_eq!(text(&mut s), "2× FLUSH NUT M5", "saved before");
        run(&mut s, id, p);
        assert_eq!(text(&mut s), "2X FLUSH NUT M5", "{id}");
        run(&mut s, "edit.undo", json!({}));
    }
}

/// A callout names its hardware in the drawing's language (#22084), and again when that changes: the
/// catalog's word, German's own where its catalog lacks it, else the English. In a drawing saved before
/// the name was a drawing message it stays as it was, English under any language but German.
#[test]
fn a_callout_names_its_hardware_in_the_drawings_language() {
    use crate::paper_words::PSEUDO;
    crate::paper_words::install_test_catalogs();
    let (mut s, [first, _], view) = nuts();
    let note = note_id(&add(&mut s, view, first));
    for (language, text) in [(PSEUDO, "2× ‹FLUSH NUT› M5"), ("de", "2× BÜNDIGE EINPRESSMUTTER M5"), ("sw", "2× FLUSH NUT M5")] {
        run(&mut s, "drawing.set", json!({"language": language}));
        assert_eq!(inspect(&mut s, note)["text"], text, "{language}");
        assert_eq!(holes(&s, s.drawing("test").unwrap(), view)[0].2, text, "{language}: as the view's panel offers it");
    }
    for (language, text) in [(PSEUDO, "2× FLUSH NUT M5"), ("de", "2× BÜNDIGE EINPRESSMUTTER M5")] {
        s.edit_drawing("test", |d| {
            (d.language, d.prints_as_saved) = (language.into(), true);
            Ok(())
        })
        .unwrap();
        assert_eq!(inspect(&mut s, note)["text"], text, "{language}, saved before");
    }
}

/// A view of the configuration that has both nuts, while the design is in one that leaves one out:
/// a callout is read on what the view shows, when added, when inspected and on the sheet, both for
/// the nut left out and for the one that stays, which the design counts alone.
#[test]
fn a_callout_on_a_view_of_another_configuration_reads_that_configurations_hardware() {
    for left_out in [0, 1] {
        callout_on_the_other_configuration(left_out);
    }
}

fn callout_on_the_other_configuration(left_out: usize) {
    let (mut s, features, _) = nuts();
    let first = features[0];
    let name = s.doc.feature(features[left_out]).unwrap().name.clone();
    with_the_model(&mut s, |s| {
        run(s, "config.configure", json!({"features": [name]}));
        run(s, "config.row", json!({"name": "Bare", "values": {format!("suppress:{name}"): true}}));
        run(s, "config.activate", json!({"row": "Bare"}));
    });
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let p = json!({"sheet": sheet, "view": "front", "scale": "1:1", "position_mm": [100, 100], "configuration": "Default"});
    let front = run(&mut s, "drawing.view.base", p)["view"].clone();
    let reply = run(&mut s, ADD, json!({"view": front, "feature": first, "at": [10, 10]}));
    assert_eq!(reply["text"], "2× FLUSH NUT M5", "{reply}");
    assert_eq!(reply["status"], "ok", "{reply}");
    let at: Vec<f64> = reply["point"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
    assert!((at[0] - 20.0).abs() < 1e-6 && (at[1] - 30.0).abs() < 1e-6, "the hole's centre: {reply}");
    let read = inspect(&mut s, note_id(&reply));
    assert_eq!((&read["text"], &read["status"]), (&reply["text"], &reply["status"]), "{read}");
    let d = s.drawing("test").unwrap().clone();
    let sheet = crate::drawing_scene::build(&s, &d, d.sheets[0].id).unwrap();
    let group = sheet.scene.groups.iter().find(|group| group.object == note_id(&reply)).unwrap();
    let printed: Vec<&str> = group
        .items
        .iter()
        .filter_map(|item| if let solidcraft_geom::paper::Item::Text(run) = item { Some(run.text.as_str()) } else { None })
        .collect();
    assert!(printed.concat().contains("2×"), "{printed:?}");
    // The view also draws the part exploded: the hole's edge is still found, by a point, without `corner`.
    let part = with_the_model(&mut s, |s| {
        let made = run(s, "component.from_bodies", json!({"bodies": ["Plate"]}))["components"][0]["component"].as_u64().unwrap();
        let part = s.doc.occurrence_of(made).unwrap().id;
        run(s, "occurrence.copy", json!({"occurrence": part, "translate": [300, 0, 0]}));
        part
    });
    let apart = run(&mut s, "explode.create", json!({"name": "Apart", "moves": [{"occurrence": part, "translate": [0, 0, 50]}]}));
    run(&mut s, "explode.show", json!({"view": null}));
    run(&mut s, "drawing.view.edit", json!({"view": front, "set": {"exploded": apart["view"]}}));
    let exploded = run(&mut s, ADD, json!({"view": front, "feature": first, "at": [10, -10]}));
    assert_eq!(exploded["status"], "ok", "{exploded}");
}
