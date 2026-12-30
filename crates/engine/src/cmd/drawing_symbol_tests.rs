use std::f64::consts::TAU;

use solidcraft_derive::json;
use solidcraft_doc::drawing::symbol::Piece;
use solidcraft_geom::Seg2Geom;
use solidcraft_geom::paper::MAX_SIDE_MM;

use super::*;
use crate::schema::tests::conforms;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    let reply = s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    let schema = output_schema_for::<SymbolResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply) || id != DEFINE, "{id}: {reply}");
    reply
}

fn refused(s: &mut Session, cmd: &str, p: Value) -> String {
    s.execute(cmd, &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("accepted: {p}"))
}

fn saved(s: &Session) -> String {
    s.drawing("test").unwrap().to_json().unwrap()
}

/// A drawing of a box, open.
fn drawing() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30}));
    run(&mut s, "drawing.create", json!({}));
    s
}

fn line(a: [f64; 2], b: [f64; 2]) -> Value {
    json!({"type": "line", "a": a, "b": b})
}

/// A company mark: a square round a circle, a solid triangle, and the revision each placement gives.
fn mark() -> Value {
    let square = [[-5.0, -5.0], [5.0, -5.0], [5.0, 5.0], [-5.0, 5.0], [-5.0, -5.0]];
    json!([
        {"stroke": {"path": square.windows(2).map(|w| line(w[0], w[1])).collect::<Vec<_>>(), "closed": true, "line": "visible"}},
        {"stroke": {"path": [{"type": "arc", "center": [0, 0], "radius": 3, "start": 0, "sweep": TAU}], "closed": true, "line": "thin"}},
        {"fill": {"path": [line([-1.0, -1.0], [1.0, -1.0]), line([1.0, -1.0], [0.0, 1.0]), line([0.0, 1.0], [-1.0, -1.0])]}},
        {"text": {"at": [-4, -8], "content": [{"text": "Rev "}, {"field": {"source": "prompt", "key": "rev"}}], "cap_mm": 2.5, "align": "centre"}}
    ])
}

/// Defining, editing and deleting are one undo step each, an edit that changes nothing is none, and
/// the drawing lists its symbols with what each prompts for.
#[test]
fn a_symbol_is_defined_edited_and_deleted_in_one_step_each() {
    let mut s = drawing();
    let reply = run(&mut s, DEFINE, json!({"name": "Mark", "pieces": mark()}));
    let id = reply["symbol"].clone();
    assert_eq!((&reply["prompts"], &reply["record"]["name"]), (&json!(["rev"]), &json!("Mark")));
    assert_eq!(reply["record"]["pieces"][2]["fill"]["path"][0], line([-1.0, -1.0], [1.0, -1.0]));
    let listed = run(&mut s, "drawing.inspect", json!({}));
    assert_eq!(listed["symbols"], json!([{"id": id, "name": "Mark", "prompts": ["rev"]}]));

    let one_line = json!([{"stroke": {"path": [line([0.0, 0.0], [10.0, 0.0])], "line": "centre"}}]);
    let reply = run(&mut s, EDIT, json!({"symbol": id, "set": {"name": "Centre", "pieces": one_line}}));
    assert_eq!(reply["changed"], json!(["name", "pieces"]));
    let after = saved(&s);
    assert_eq!(run(&mut s, EDIT, json!({"symbol": id, "set": {"name": "Centre"}}))["changed"], json!([]));
    assert_eq!(saved(&s), after, "an edit that changes nothing changes nothing");
    assert_eq!(run(&mut s, "drawing.inspect", json!({}))["symbols"][0]["prompts"], json!([]));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.drawing("test").unwrap().symbols[0].name, "Mark", "one undo step");

    assert_eq!(run(&mut s, DELETE, json!({"symbol": id}))["symbol"], id);
    assert!(s.drawing("test").unwrap().symbols.is_empty());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.drawing("test").unwrap().symbols.len(), 1);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.drawing("test").unwrap().symbols.is_empty(), "the define is its own step");
}

#[test]
fn hostile_symbols_are_refused() {
    let mut s = drawing();
    let id = run(&mut s, DEFINE, json!({"name": "Mark", "pieces": mark()}))["symbol"].clone();
    run(&mut s, DEFINE, json!({"name": "Other", "pieces": mark()}));
    let before = saved(&s);
    let text = |content: Value| json!([{"text": {"at": [0, 0], "content": content}}]);
    let many = |n: usize, piece: &Value| Value::Array(vec![piece[0].clone(); n]);
    let cases = [
        (json!({"name": "Mark", "pieces": mark()}), "two symbols have one name"),
        (json!({"name": " ", "pieces": mark()}), "name is 1 to 256 bytes"),
        (json!({"name": "New", "pieces": []}), "1 to 1000 pieces"),
        (json!({"name": "New", "pieces": many(1001, &mark())}), "1 to 1000 pieces"),
        (json!({"name": "New", "pieces": many(65, &text(json!([{"text": "x"}])))}), "at most 64 of its pieces are texts"),
        (json!({"name": "New", "pieces": [{"fill": {"path": [line([0.0, 0.0], [1.0, 0.0])]}}]}), "ends where it starts"),
        (
            json!({"name": "New", "pieces": [{"stroke": {"path": [line([0.0, 0.0], [1.0, 0.0]), line([2.0, 0.0], [3.0, 0.0])], "line": "thin"}}]}),
            "meet",
        ),
        (json!({"name": "New", "pieces": [{"stroke": {"path": [line([0.0, 0.0], [5000.1, 0.0])], "line": "thin"}}]}), "5000 mm"),
        (json!({"name": "New", "pieces": [{"stroke": {"path": [line([0.0, 0.0], [1e300, 0.0])], "line": "thin"}}]}), "coordinate"),
        (json!({"name": "New", "pieces": [{"stroke": {"path": [], "line": "thin"}}]}), "at least one piece"),
        (json!({"name": "New", "pieces": [{"stroke": {"path": [line([0.0, 0.0], [1.0, 0.0])], "line": "wide"}}]}), "wide"),
        (json!({"name": "New", "pieces": text(json!([]))}), "some text"),
        (json!({"name": "New", "pieces": text(json!([{"field": {"source": "row", "key": "qty"}}]))}), "fields read"),
        (json!({"name": "New", "pieces": text(json!([{"text": "x".repeat(4097)}]))}), "4096"),
        (json!({"name": "New", "pieces": [{"text": {"at": [0, 0], "content": [{"text": "x"}], "cap_mm": 0.1}}]}), "height"),
        (json!({"name": "New", "pieces": [{"text": {"at": [6000, 0], "content": [{"text": "x"}]}}]}), "5000 mm"),
        (json!({"name": "New", "pieces": mark(), "origin": [0, 0]}), "origin"),
        (json!({"name": "New", "pieces": "x"}), "pieces"),
    ];
    for (p, says) in cases {
        let e = refused(&mut s, DEFINE, p.clone());
        assert!(e.contains(says), "{p}: {e}");
        assert_eq!(saved(&s), before, "{p}");
    }
    let nothing = ids::encode(99);
    for (cmd, p) in [(EDIT, json!({"symbol": nothing, "set": {}})), (DELETE, json!({"symbol": nothing}))] {
        let e = refused(&mut s, cmd, p);
        assert!(e.contains("no symbol"), "{cmd}: {e}");
    }
    let e = refused(&mut s, EDIT, json!({"symbol": id, "set": {"name": "Other"}}));
    assert!(e.contains("two symbols have one name"), "{e}");
    let e = refused(&mut s, EDIT, json!({"symbol": id, "set": {"pieces": []}}));
    assert!(e.contains("1 to 1000 pieces"), "{e}");
    let e = refused(&mut s, EDIT, json!({"symbol": id, "set": {"name": null}}));
    assert!(e.contains("name"), "{e}");
    assert_eq!(saved(&s), before);
}

/// The next of a seeded sequence (splitmix64).
fn splitmix(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// A coordinate on either side of the 5000 mm bound, or far past it.
fn coordinate(pick: &mut impl FnMut(usize) -> usize) -> f64 {
    const SIZES: [f64; 8] = [0.0, 1.0, -1.0, 4999.0, 5000.0, 5000.5, -6000.0, 1e6];
    SIZES[pick(SIZES.len())] * (pick(1001) as f64 / 1000.0)
}

/// Seeded random pieces, ends that meet or don't, arcs of every size and sweep, and texts anywhere:
/// never a panic, a refusal leaves the drawing as it was, and every point of a symbol kept is at
/// most 5000 mm from its origin.
#[test]
fn random_symbols_are_kept_on_paper_or_refused() {
    let mut s = drawing();
    let mut state = 13063u64;
    let mut pick = |n: usize| (splitmix(&mut state) % n as u64) as usize;
    let mut kept = 0;
    for round in 0..300 {
        let pieces: Vec<Value> = (0..round % 5)
            .map(|k| {
                let start = [coordinate(&mut pick), coordinate(&mut pick)];
                let end = if k % 2 == 0 { start } else { [coordinate(&mut pick), coordinate(&mut pick)] };
                let corner = [start[0] + 1.0, start[1]];
                match k % 3 {
                    0 => json!({"stroke": {"path": [line(start, corner), line(corner, end)], "closed": k % 2 == 0, "line": "visible"}}),
                    1 => {
                        let sweep = [0.0, 1.0, -TAU, TAU + 1.0, 1e-13][pick(5)];
                        let arc =
                            json!({"type": "arc", "center": start, "radius": coordinate(&mut pick), "start": coordinate(&mut pick), "sweep": sweep});
                        json!({"stroke": {"path": [arc], "line": "hidden"}})
                    }
                    _ => {
                        let cap = [0.5, 0.0, 100.0, 1e9][pick(4)];
                        json!({"text": {"at": start, "content": [{"text": "A"}], "cap_mm": cap}})
                    }
                }
            })
            .collect();
        let before = saved(&s);
        match s.execute(DEFINE, &json!({"name": format!("S{round}"), "pieces": pieces})) {
            Ok(_) => kept += 1,
            Err(e) => {
                assert!(!matches!(e, EngineError::Internal(..)), "round {round}: {e}");
                assert_eq!(saved(&s), before, "round {round}");
            }
        }
    }
    let d = s.drawing("test").unwrap();
    d.validate().unwrap();
    assert_eq!(d.symbols.len(), kept);
    assert!(kept > 0, "some random symbols are kept");
    for symbol in &d.symbols {
        for piece in &symbol.pieces {
            if let Piece::Stroke { path, .. } | Piece::Fill { path } = piece {
                let on_paper = |b: solidcraft_geom::Aabb2| [b.min.x, b.min.y, b.max.x, b.max.y].into_iter().all(|v| v.abs() <= MAX_SIDE_MM);
                assert!(path.iter().all(|seg| on_paper(seg.bounds())), "{}", symbol.name);
            }
        }
    }
}

// Placements (Y2a): where a symbol sits, anchored as a note is.

fn place_one(s: &mut Session, p: Value) -> Value {
    let reply = s.execute(PLACE, &p).unwrap_or_else(|e| panic!("{PLACE}: {e}"));
    let schema = output_schema_for::<PlacedResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    reply
}

/// A box 80 x 40 x 30 mm as the part Bracket, and a drawing of it, open, with a front view at 1:1 at
/// (200, 150), and the mark of [`mark`] defined. The session, the view, the occurrence and the mark.
fn viewed() -> (Session, u64, u64, Value) {
    use solidcraft_doc::drawing::view::{View, ViewKind, ViewPlace};
    use solidcraft_doc::drawing_view::{ViewDirection, ViewOverrides};
    use solidcraft_geom::drawing_view::NamedView;
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Bracket"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "drawing.create", json!({}));
    let mut d = (**s.drawing("test").unwrap()).clone();
    let id = d.allocate_id(&mut ids::IdSource::seeded(13063)).unwrap();
    let (sheet, source) = (d.sheets[0].id, d.sources[0].id);
    let kind = ViewKind::Base { source, view: ViewDirection::Named(NamedView::Front) };
    let settings = ViewOverrides { scale: Some("1:1".parse().unwrap()), ..ViewOverrides::default() };
    d.add_views([Arc::new(View {
        id,
        sheet,
        kind,
        place: ViewPlace::At([200.0, 150.0]),
        settings,
        reference_shown_percent: 0.0,
        centre_marks: None,
        breaks: None,
        label: None,
        rotation: 0.0,
        name: String::new(),
    })]);
    d.validate().unwrap();
    s.doc_mut().put_drawing(Arc::new(d));
    let mark = run(&mut s, DEFINE, json!({"name": "Mark", "pieces": mark()}))["symbol"].clone();
    (s, id, part, mark)
}

/// Placing, editing and deleting a placement are one undo step each, an edit that changes nothing
/// is none, and the drawing lists its placements as saved, the angle in radians.
#[test]
fn a_symbol_is_placed_edited_and_deleted_in_one_step_each() {
    let (mut s, _, _, mark) = viewed();
    let first = json!({"symbol": mark, "anchor": {"sheet": "Sheet 1"}, "at": [40, 25], "scale": 2, "angle": 90, "answers": {"rev": "C"}});
    let reply = place_one(&mut s, first);
    let id = reply["placement"].clone();
    let record = &reply["record"];
    assert_eq!((&record["symbol"], &record["at"], &record["scale"]), (&mark, &json!([40.0, 25.0]), &json!(2.0)));
    assert_eq!((&record["angle"], &record["answers"]), (&json!(90f64.to_radians()), &json!({"rev": "C"})));
    let listed = run(&mut s, "drawing.inspect", json!({}));
    assert_eq!(listed["placed_symbols"], json!([record]));
    let plain = place_one(&mut s, json!({"symbol": mark, "anchor": {"sheet": "Sheet 1"}, "at": [0, 0]}));
    assert_eq!((&plain["record"]["scale"], &plain["record"]["angle"]), (&json!(1.0), &json!(0.0)), "a size of 1 and no turn unless given");
    assert!(plain["record"].get("answers").is_none(), "an unanswered prompt saves nothing: {plain}");

    let set = json!({"placement": id, "set": {"at": [50, 30], "scale": 0.5, "angle": -45, "answers": {}}});
    assert_eq!(run(&mut s, PLACED_EDIT, set)["changed"], json!(["at", "scale", "angle", "answers"]));
    let after = saved(&s);
    let same = json!({"placement": id, "set": {"at": [50, 30], "scale": 0.5, "angle": -45}});
    assert_eq!(run(&mut s, PLACED_EDIT, same)["changed"], json!([]));
    assert_eq!(saved(&s), after, "an edit that changes nothing changes nothing");
    run(&mut s, "edit.undo", json!({}));
    let placed = |s: &Session, id: &Value| {
        let id = ids::decode(id.as_str().unwrap()).unwrap();
        s.drawing("test").unwrap().placed_symbols.by_id(id).cloned()
    };
    assert_eq!(placed(&s, &id).unwrap().scale, 2.0, "one undo step");

    assert_eq!(run(&mut s, PLACED_DELETE, json!({"placement": id}))["placement"], id);
    assert!(placed(&s, &id).is_none());
    assert_eq!(s.drawing("test").unwrap().symbols.len(), 1, "its symbol stays");
    run(&mut s, "edit.undo", json!({}));
    assert!(placed(&s, &id).is_some(), "one undo step");
}

/// A placement sits on a view, or on an edge of the view's model; it goes with its view, is copied
/// with it, and is deleted as the drawing's other objects are.
#[test]
fn a_placement_goes_with_its_view_as_a_note_does() {
    let (mut s, view, part, mark) = viewed();
    let v = ids::encode(view);
    let on_view = place_one(&mut s, json!({"symbol": mark, "anchor": {"view": v}, "at": [-30, 20]}))["placement"].clone();
    let edge = json!({"edge": {"view": v, "edge": {"point": [40, 0, 0], "path": [part]}}});
    let on_edge = place_one(&mut s, json!({"symbol": mark, "anchor": edge, "at": [60, 40], "answers": {"rev": "B"}}))["placement"].clone();
    let saved_edge = &run(&mut s, "drawing.inspect", json!({}))["placed_symbols"];
    let edge_record = saved_edge.as_array().unwrap().iter().find(|p| p["id"] == on_edge).unwrap();
    assert_eq!(edge_record["anchor"]["edge"]["view"], json!(v));
    assert!(edge_record["anchor"]["edge"]["edge"]["name"].is_string(), "saved by name: {edge_record}");
    // Copied with its view, on the copy.
    let copy = run(&mut s, "drawing.view.copy_to_sheet", json!({"view": v, "sheet": "Sheet 1", "position_mm": [100, 100], "with_linked": false}));
    let copied = ids::decode(copy["view"].as_str().unwrap()).unwrap();
    let d = s.drawing("test").unwrap().clone();
    assert_eq!(d.placed_symbols.len(), 4);
    assert_eq!(d.placed_symbols.iter().filter(|p| p.anchor.view() == Some(copied)).count(), 2);
    run(&mut s, "edit.undo", json!({}));
    // Deleted by selection, and with its view.
    let item = |object: &Value| json!({"type": "drawing", "drawing": ids::encode(d.id), "object": object});
    let gone = run(&mut s, "selection.delete", json!({"items": [item(&on_view)]}));
    assert_eq!(gone["placed_symbols"], json!([on_view]));
    let gone = run(&mut s, "selection.delete", json!({"items": [item(&json!(v))]}));
    assert_eq!(gone["placed_symbols"], json!([on_edge]), "the view takes its placements");
    assert!(s.drawing("test").unwrap().placed_symbols.is_empty());
}

/// A placement on a view turns with it, as a note on the view does: its place is a paper offset from
/// the view's centre, so a turn of 90 degrees takes one at (-30, 20) to (-20, -30), and one on an edge
/// at (60, 40) to (-40, 60), and turning back takes them home. Left unturned, the one on the edge
/// stood where it was on the sheet while the edge it points at turned away. Its own angle stays.
#[test]
fn a_placement_turns_with_its_view_as_a_note_does() {
    let (mut s, view, part, mark) = viewed();
    let v = ids::encode(view);
    let on_view = place_one(&mut s, json!({"symbol": mark, "anchor": {"view": v}, "at": [-30, 20], "angle": 15}))["placement"].clone();
    let edge = json!({"edge": {"view": v, "edge": {"point": [40, 0, 0], "path": [part]}}});
    let on_edge = place_one(&mut s, json!({"symbol": mark, "anchor": edge, "at": [60, 40]}))["placement"].clone();
    let on_sheet = place_one(&mut s, json!({"symbol": mark, "anchor": {"sheet": "Sheet 1"}, "at": [40, 25]}))["placement"].clone();
    let places = |s: &Session| {
        let d = s.drawing("test").unwrap();
        let placed = |id: &Value| d.placed_symbols.by_id(ids::decode(id.as_str().unwrap()).unwrap()).map(|p| (p.at, p.angle)).unwrap();
        [placed(&on_view), placed(&on_edge), placed(&on_sheet)]
    };
    let angle = 15f64.to_radians();
    for (rotation, want) in [
        (90, [([-20.0, -30.0], angle), ([-40.0, 60.0], 0.0), ([40.0, 25.0], 0.0)]),
        (0, [([-30.0, 20.0], angle), ([60.0, 40.0], 0.0), ([40.0, 25.0], 0.0)]),
    ] {
        run(&mut s, "drawing.view.edit", json!({"view": v, "set": {"rotation": rotation}}));
        assert_eq!(places(&s), want, "{rotation}");
    }
}

fn inspect_placed(s: &mut Session, placement: &Value) -> Value {
    let reply = s.execute(PLACED_INSPECT, &json!({"placement": placement})).unwrap_or_else(|e| panic!("{PLACED_INSPECT}: {e}"));
    let schema = output_schema_for::<PlacedInspectResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    reply
}

/// Inspect gives where a placement's anchor stands with the model and what each of its texts says:
/// its prompts answered by the placement, unanswered ones empty, and a leader's end on the edge's
/// middle. It changes nothing.
#[test]
fn inspect_says_where_a_placement_stands_and_what_it_says() {
    let (mut s, view, part, mark) = viewed();
    let on_sheet = place_one(&mut s, json!({"symbol": mark, "anchor": {"sheet": "Sheet 1"}, "at": [40, 25], "answers": {"rev": "C"}}));
    let before = saved(&s);
    let reply = inspect_placed(&mut s, &on_sheet["placement"]);
    assert_eq!((&reply["status"], &reply["exact"], reply.get("point")), (&json!("ok"), &json!(true), None), "{reply}");
    assert_eq!(reply["record"], on_sheet["record"]);
    assert_eq!(reply["texts"], json!(["Rev C"]));
    assert_eq!(reply["fields"], json!([{"source": "prompt", "key": "rev", "state": "shown", "value": "C"}]));
    assert_eq!(saved(&s), before, "inspect changes nothing");

    let edge = json!({"edge": {"view": ids::encode(view), "edge": {"point": [40, 0, 0], "path": [part]}}});
    let on_edge = place_one(&mut s, json!({"symbol": mark, "anchor": edge, "at": [60, 40]}));
    let reply = inspect_placed(&mut s, &on_edge["placement"]);
    assert_eq!(reply["status"], json!("ok"), "{reply}");
    let point: Vec<f64> = reply["point"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
    assert!(point.iter().zip([40.0, 0.0, 0.0]).all(|(a, b)| (a - b).abs() < 1e-6), "the edge's middle: {point:?}");
    assert_eq!(reply["texts"], json!(["Rev "]), "an unanswered prompt shows nothing");
    assert_eq!(reply["fields"][0]["state"], json!("empty"), "{reply}");

    let unknown = refused(&mut s, PLACED_INSPECT, json!({"placement": ids::encode(9_999_999)}));
    assert!(unknown.contains("the drawing has no placed symbol"), "{unknown}");
}

/// A placement on a view of another configuration row is inspected on that row's model, as Check
/// Drawing reads it: the block's top front edge has its middle at Long's 60 mm, not the active
/// row's 50 mm.
#[test]
fn inspect_reads_a_placement_on_its_views_configuration_row() {
    let (mut s, _, [front, _], _) = crate::drawing_scene::tests::configured_front_and_top();
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"configuration": "Long"}}));
    let mark = run(&mut s, DEFINE, json!({"name": "Mark", "pieces": mark()}))["symbol"].clone();
    let edge = json!({"edge": {"view": ids::encode(front), "edge": {"point": [50, 0, 20], "path": []}}});
    let placed = place_one(&mut s, json!({"symbol": mark, "anchor": edge, "at": [60, 40]}));
    let reply = inspect_placed(&mut s, &placed["placement"]);
    assert_eq!(reply["status"], json!("ok"), "{reply}");
    let point: Vec<f64> = reply["point"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
    assert!(point.iter().zip([60.0, 0.0, 20.0]).all(|(a, b)| (a - b).abs() < 1e-6), "Long's edge middle: {point:?}");
}

/// A placed symbol's delete is refused, naming its placements, unless they go too: then both go in
/// one undo step.
#[test]
fn a_placed_symbol_is_deleted_only_with_its_placements() {
    let (mut s, _, _, mark) = viewed();
    let mut placements: Vec<Value> =
        (0..2).map(|i| place_one(&mut s, json!({"symbol": mark, "anchor": {"sheet": "Sheet 1"}, "at": [10 * i, 0]}))["placement"].clone()).collect();
    placements.sort_by_key(|p| ids::decode(p.as_str().unwrap()));
    let before = saved(&s);
    let why = refused(&mut s, DELETE, json!({"symbol": mark}));
    let named = placements.iter().map(|p| p.as_str().unwrap()).collect::<Vec<_>>().join(", ");
    assert!(why.contains(&format!("it is placed as {named}: give `\"placements\": \"delete\"`")), "{why}");
    assert_eq!(saved(&s), before, "a refusal changes nothing");
    assert!(refused(&mut s, DELETE, json!({"symbol": mark, "placements": "keep"})).contains("keep"));
    let reply = run(&mut s, DELETE, json!({"symbol": mark, "placements": "delete"}));
    assert_eq!(reply["placements"], json!(placements));
    let d = s.drawing("test").unwrap().clone();
    assert!(d.symbols.is_empty() && d.placed_symbols.is_empty());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(saved(&s), before, "one undo step brings both back");
}

/// What placing refuses, on both sides of every bound, each refusal changing nothing.
#[test]
fn hostile_placements_are_refused() {
    let (mut s, view, part, mark) = viewed();
    let before = saved(&s);
    let at = |p: Value| {
        let mut base = json!({"symbol": mark, "anchor": {"sheet": "Sheet 1"}, "at": [0, 0]});
        base.as_object_mut().unwrap().extend(p.as_object().unwrap().clone());
        base
    };
    let cases = [
        (at(json!({"scale": 0.0099})), "its scale is 0.01 to 100"),
        (at(json!({"scale": 100.01})), "its scale is 0.01 to 100"),
        (at(json!({"scale": 0})), "its scale is 0.01 to 100"),
        (at(json!({"scale": -2})), "its scale is 0.01 to 100"),
        (at(json!({"answers": {"weld": "x"}})), "it answers `weld`, which symbol `Mark` doesn't prompt for"),
        (at(json!({"answers": {"rev": "a\nb"}})), "its answer to `rev`"),
        (at(json!({"at": [0, 5000.001]})), "its place is at most 5000 mm on paper"),
        (at(json!({"symbol": ids::encode(1)})), "the drawing has no symbol"),
        (at(json!({"anchor": {"view": ids::encode(1)}})), "the drawing has no view"),
        (at(json!({"anchor": {"sheet": "Sheet 9"}})), "Sheet 9"),
        (at(json!({"anchor": {"edge": {"view": ids::encode(view), "edge": {"point": [1e9, 0, 0], "path": [part]}}}})), ""),
        (at(json!({"angle": "ninety"})), ""),
        // Past MAX_REAL radians, reading the drawing back would refuse it: about 5.7e10 degrees.
        (at(json!({"angle": 1e300})), "its angle is at most 1000000000 radians each way"),
        (at(json!({"angle": 6e10})), "its angle is at most 1000000000 radians each way"),
        (at(json!({"leader": true})), "leader"),
    ];
    for (p, why) in cases {
        let got = refused(&mut s, PLACE, p.clone());
        assert!(got.contains(why), "{p}: {got}");
        assert_eq!(saved(&s), before, "{p}: a refusal changes nothing");
    }
    // Every angle a drawing reads back is a turn, and the bounds themselves are kept.
    for p in [at(json!({"scale": 0.01})), at(json!({"scale": 100})), at(json!({"angle": 5e10})), at(json!({"angle": -720}))] {
        place_one(&mut s, p);
    }
    let id = place_one(&mut s, at(json!({})))["placement"].clone();
    let edited = |set: Value| json!({"placement": id, "set": set});
    assert!(refused(&mut s, PLACED_EDIT, edited(json!({"scale": 100.01}))).contains("its scale is 0.01 to 100"));
    assert!(refused(&mut s, PLACED_EDIT, edited(json!({"angle": 6e10}))).contains("its angle is at most"));
    assert!(refused(&mut s, PLACED_EDIT, edited(json!({"answers": {"weld": "x"}}))).contains("doesn't prompt for"));
    assert!(refused(&mut s, PLACED_EDIT, edited(json!({"symbol": mark}))).contains("symbol"), "what it places stays");
    assert!(refused(&mut s, PLACED_EDIT, json!({"placement": ids::encode(1), "set": {}})).contains("the drawing has no placed symbol"));
    assert!(refused(&mut s, PLACED_DELETE, json!({"placement": ids::encode(1)})).contains("the drawing has no placed symbol"));
}

/// Seeded random placements are kept and keep the drawing's rules, or are refused and change
/// nothing; never a panic.
#[test]
fn random_placements_are_kept_or_refused() {
    let (mut s, view, part, mark) = viewed();
    let mut state = 13063;
    let numbers = [json!(0), json!(0.01), json!(0.0099), json!(1), json!(100), json!(100.01), json!(-1), json!(1e300), json!(-1e-300)];
    let v = ids::encode(view);
    let anchors = [
        json!({"sheet": "Sheet 1"}),
        json!({"view": v}),
        json!({"edge": {"view": v, "edge": {"point": [40, 0, 0], "path": [part]}}}),
        json!({"corner": {"view": v, "corner": {"point": [80, 0, 30], "path": [part]}}}),
        json!({"view": ids::encode(1)}),
    ];
    let answers = [json!({}), json!({"rev": "A"}), json!({"rev": ""}), json!({"rev": "x\u{7}"}), json!({"other": "x"})];
    let (mut kept, mut refusals) = (0, 0);
    for _ in 0..300 {
        let mut pick = |n: usize| (splitmix(&mut state) % n as u64) as usize;
        let k = numbers.len();
        let (anchor, x, y, scale, angle, answer) = (pick(anchors.len()), pick(k), pick(k), pick(k), pick(k), pick(answers.len()));
        let p = json!({
            "symbol": mark,
            "anchor": anchors[anchor],
            "at": [numbers[x], numbers[y]],
            "scale": numbers[scale],
            "angle": numbers[angle],
            "answers": answers[answer],
        });
        let before = saved(&s);
        match s.execute(PLACE, &p) {
            Ok(_) => {
                s.drawing("test").unwrap().validate().unwrap();
                kept += 1;
            }
            Err(_) => {
                assert_eq!(saved(&s), before, "{p}");
                refusals += 1;
            }
        }
    }
    assert!(kept > 10 && refusals > 10, "{kept} kept, {refusals} refused");
}

// Placements on paper: what `drawing.scene` and the files written from it draw for each.

/// An L of two visible lines, 10 mm each way from its insertion point.
fn corner() -> Value {
    json!([{"stroke": {"line": "visible", "path": [line([0.0, 0.0], [10.0, 0.0]), line([10.0, 0.0], [10.0, 10.0])]}}])
}

/// The straight lines the placed symbols of `drawing.scene` for `sheet` draw, in order, each as its two ends.
fn drawn_lines(s: &mut Session, sheet: &str) -> Vec<[[f64; 2]; 2]> {
    let reply = run(s, "drawing.scene", json!({"sheet": sheet}));
    // The reply keeps to its published schema, whatever kinds of group the sheet holds.
    let schema = output_schema_for::<crate::schema::drawing_scene::SheetSceneResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    let mut lines = Vec::new();
    for group in reply["scene"]["groups"].as_array().unwrap().iter().filter(|group| group["kind"] == "placed_symbol") {
        for item in group["items"].as_array().unwrap() {
            let path: Vec<cad_values::Seg2> = serde_json::from_value(item["path"].clone()).unwrap();
            for seg in path {
                let cad_values::Seg2::Line { a, b } = seg else { panic!("a line expected: {seg:?}") };
                lines.push([[a.x, a.y], [b.x, b.y]]);
            }
        }
    }
    lines
}

fn near(got: &[[[f64; 2]; 2]], want: &[[[f64; 2]; 2]]) {
    assert_eq!(got.len(), want.len(), "{got:?} against {want:?}");
    for (got, want) in got.iter().flatten().flatten().zip(want.iter().flatten().flatten()) {
        assert!((got - want).abs() < 1e-9, "{got:?} against {want:?}");
    }
}

/// A symbol placed on a sheet draws its pieces at the placement's place: the L of the report, at
/// (60, 250), is two lines from (60, 250) to (70, 250) and on to (70, 260), the line the piece names.
#[test]
fn a_placed_symbol_is_drawn_where_it_is_placed() {
    let mut s = drawing();
    let symbol = run(&mut s, DEFINE, json!({"name": "corner", "pieces": corner()}))["symbol"].clone();
    place_one(&mut s, json!({"symbol": symbol, "anchor": {"sheet": "Sheet 1"}, "at": [60, 250]}));
    near(&drawn_lines(&mut s, "Sheet 1"), &[[[60.0, 250.0], [70.0, 250.0]], [[70.0, 250.0], [70.0, 260.0]]]);

    // Its line is the visible line of the sheet's group, and the drawing's other objects are still there.
    let scene = run(&mut s, "drawing.scene", json!({"sheet": "Sheet 1"}));
    let groups = scene["scene"]["groups"].as_array().unwrap();
    let group = groups.iter().find(|group| group["kind"] == "placed_symbol").unwrap();
    assert_eq!(group["items"][0]["width_mm"], json!(0.5), "{group}");
    assert!(group["items"][0].get("pattern").is_none(), "{group}");
    assert!(groups.iter().any(|group| group["kind"] == "drawing_border"));
    // It is one of the sheet's objects, so the sheet can pick, drag and open it (#32740).
    let placement = s.drawing("test").unwrap().placed_symbols.iter().next().unwrap().id;
    let objects = scene["objects"].as_array().unwrap();
    assert!(objects.iter().any(|o| o["kind"] == "placed_symbol" && o["object"] == json!(ids::encode(placement))), "{scene}");

    // A changed definition changes the placement, and deleting the placement takes it off the sheet.
    let hidden = json!([{"stroke": {"line": "hidden", "path": [line([0.0, 0.0], [10.0, 0.0])]}}]);
    run(&mut s, EDIT, json!({"symbol": symbol, "set": {"pieces": hidden}}));
    near(&drawn_lines(&mut s, "Sheet 1"), &[[[60.0, 250.0], [70.0, 250.0]]]);
    run(&mut s, PLACED_DELETE, json!({"placement": ids::encode(placement)}));
    near(&drawn_lines(&mut s, "Sheet 1"), &[]);
}

/// A turn is about the insertion point, counter-clockwise, and a scale is about it too. With a scale
/// of 2 the L's ends are (0, 0), (20, 0), (20, 20) from its insertion point. Turned 90 degrees,
/// (x, y) becomes (-y, x): (0, 0), (0, 20), (-20, 20). Placed at (60, 250) they are (60, 250),
/// (60, 270), (40, 270). A line keeps its width however it is scaled.
#[test]
fn a_placed_symbol_is_turned_and_scaled_about_its_insertion_point() {
    let mut s = drawing();
    let symbol = run(&mut s, DEFINE, json!({"name": "corner", "pieces": corner()}))["symbol"].clone();
    place_one(&mut s, json!({"symbol": symbol, "anchor": {"sheet": "Sheet 1"}, "at": [60, 250], "angle": 90, "scale": 2}));
    near(&drawn_lines(&mut s, "Sheet 1"), &[[[60.0, 250.0], [60.0, 270.0]], [[60.0, 270.0], [40.0, 270.0]]]);
    let scene = run(&mut s, "drawing.scene", json!({"sheet": "Sheet 1"}));
    let group = scene["scene"]["groups"].as_array().unwrap().iter().find(|group| group["kind"] == "placed_symbol").unwrap().clone();
    assert_eq!(group["items"][0]["width_mm"], json!(0.5), "{group}");
}

/// A symbol on a view is placed from the view's centre, so it is drawn where the view's centre is
/// and moves with the view.
#[test]
fn a_symbol_placed_on_a_view_is_drawn_from_the_views_centre() {
    let (mut s, view, _, _) = viewed();
    let corner = run(&mut s, DEFINE, json!({"name": "corner", "pieces": corner()}))["symbol"].clone();
    place_one(&mut s, json!({"symbol": corner, "anchor": {"view": ids::encode(view)}, "at": [10, 5]}));
    let centre = s.drawing("test").unwrap().view_centre(view).unwrap();
    let (x, y) = (centre.x + 10.0, centre.y + 5.0);
    near(&drawn_lines(&mut s, "Sheet 1"), &[[[x, y], [x + 10.0, y]], [[x + 10.0, y], [x + 10.0, y + 10.0]]]);
}

/// The files written from the sheet hold the L's lines where the scene draws them. The L at
/// (60, 250) runs to (70, 250) and on to (70, 260). A sheet is 297 mm high, and an SVG's y runs down
/// from its top, so its points are (60, 47), (70, 47), (70, 37); a DXF's y runs up, as the sheet's does;
/// a PDF's page is in points (1 mm is 72/25.4 of them) under a scale that makes its content mm, so its
/// path is `60 250 m 70 250 l 70 260 l` in the sheet's own numbers.
#[test]
fn a_placed_symbol_is_in_the_files_written_from_the_sheet() {
    let mut s = drawing();
    let symbol = run(&mut s, DEFINE, json!({"name": "corner", "pieces": corner()}))["symbol"].clone();
    let export = |s: &mut Session, format: &str| {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let folder = crate::tests::Folder::new(&format!("drawing-symbol-export-{}", NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        let path = folder.path(&format!("sheet.{format}"));
        run(s, "drawing.export", json!({"sheet": "Sheet 1", "format": format, "path": path}));
        std::fs::read(&path).unwrap()
    };
    let text = |bytes: Vec<u8>| String::from_utf8_lossy(&bytes).to_string();
    assert!(!text(export(&mut s, "svg")).contains("M60 47L70 47L70 37"), "nothing is placed yet");
    place_one(&mut s, json!({"symbol": symbol, "anchor": {"sheet": "Sheet 1"}, "at": [60, 250]}));

    let svg = text(export(&mut s, "svg"));
    assert!(svg.contains("M60 47L70 47L70 37"), "{svg}");

    let dxf = text(export(&mut s, "dxf"));
    let words: Vec<&str> = dxf.lines().map(str::trim).collect();
    let vertices: Vec<(f64, f64)> =
        words.windows(4).filter(|w| w[0] == "10" && w[2] == "20").filter_map(|w| Some((w[1].parse().ok()?, w[3].parse().ok()?))).collect();
    let at = vertices.iter().position(|v| *v == (60.0, 250.0)).unwrap_or_else(|| panic!("{dxf}"));
    assert_eq!(vertices[at..at + 3], [(60.0, 250.0), (70.0, 250.0), (70.0, 260.0)], "{dxf}");

    let pdf = export(&mut s, "pdf");
    let mut content = String::new();
    let mut from = 0;
    while let Some(found) = pdf[from..].windows(7).position(|w| w == b"stream\n") {
        let start = from + found + 7;
        let Some(len) = pdf[start..].windows(9).position(|w| w == b"endstream") else { break };
        let mut out = String::new();
        if std::io::Read::read_to_string(&mut flate2::read::ZlibDecoder::new(&pdf[start..start + len]), &mut out).is_ok() {
            content.push_str(&out);
        }
        from = start + len + 9;
    }
    assert!(content.contains("60 250 m") && content.contains("70 250 l") && content.contains("70 260 l"), "{content}");
}

/// A text piece is set as a note's text is, with its fields read and its prompts answered. The piece
/// at (4, 0) left aligned, its capitals 2.5 mm: placed at (60, 250) turned 90 degrees and scaled 2, its
/// place is (4, 0) -> (0, 4) -> (0, 8) -> (60, 258), its capitals 5 mm and its line runs up the sheet
/// (angle 90). A note's box is level with its place, so the line's baseline is half a capital to
/// the left of it: its origin is (60 + 2.5, 258).
#[test]
fn a_placed_symbols_text_is_drawn_turned_and_scaled() {
    let mut s = drawing();
    let pieces = json!([{"text": {"at": [4, 0], "content": [{"text": "Rev "}, {"field": {"source": "prompt", "key": "rev"}}], "cap_mm": 2.5}}]);
    let symbol = run(&mut s, DEFINE, json!({"name": "revision", "pieces": pieces}))["symbol"].clone();
    place_one(&mut s, json!({"symbol": symbol, "anchor": {"sheet": "Sheet 1"}, "at": [60, 250], "angle": 90, "scale": 2, "answers": {"rev": "C"}}));
    let scene = run(&mut s, "drawing.scene", json!({"sheet": "Sheet 1"}));
    let schema = output_schema_for::<crate::schema::drawing_scene::SheetSceneResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &scene), "{scene}");
    let group = scene["scene"]["groups"].as_array().unwrap().iter().find(|group| group["kind"] == "placed_symbol").expect("a group").clone();
    let runs: Vec<&Value> = group["items"].as_array().unwrap().iter().filter(|item| item["kind"] == "text").collect();
    let said: String = runs.iter().map(|run| run["text"].as_str().unwrap()).collect();
    assert_eq!(said, "Rev C", "{group}");
    let first = runs[0];
    assert!((first["angle"].as_f64().unwrap() - std::f64::consts::FRAC_PI_2).abs() < 1e-9, "{first}");
    let (x, y) = (first["origin"][0].as_f64().unwrap(), first["origin"][1].as_f64().unwrap());
    assert!((x - 62.5).abs() < 1e-6 && (y - 258.0).abs() < 1e-6, "{first}");
    assert!(scene["scene"]["fonts"].as_array().is_some_and(|fonts| !fonts.is_empty()), "{scene}");
    // A symbol of text alone is drawn, and a changed answer changes what it says.
    let placement = s.drawing("test").unwrap().placed_symbols.iter().next().unwrap().id;
    run(&mut s, PLACED_EDIT, json!({"placement": ids::encode(placement), "set": {"answers": {"rev": "D"}}}));
    let scene = run(&mut s, "drawing.scene", json!({"sheet": "Sheet 1"}));
    let group = scene["scene"]["groups"].as_array().unwrap().iter().find(|group| group["kind"] == "placed_symbol").expect("a group").clone();
    let said: String =
        group["items"].as_array().unwrap().iter().filter(|item| item["kind"] == "text").map(|run| run["text"].as_str().unwrap()).collect();
    assert_eq!(said, "Rev D", "{group}");
}

/// A placement the scene can't draw (here its lines would reach past the paper scene's limit of
/// 100 000 mm: 5 000 mm at scale 100 is 500 000) is named by Check Drawing as failed.
#[test]
fn check_drawing_names_a_placed_symbol_the_sheet_cannot_draw() {
    let mut s = drawing();
    let long = json!([{"stroke": {"line": "visible", "path": [line([0.0, 0.0], [5000.0, 0.0])]}}]);
    let symbol = run(&mut s, DEFINE, json!({"name": "long", "pieces": long}))["symbol"].clone();
    let placed = place_one(&mut s, json!({"symbol": symbol, "anchor": {"sheet": "Sheet 1"}, "at": [60, 250], "scale": 100}));
    let reply = run(&mut s, "drawing.check", json!({}));
    let found = reply["findings"].as_array().unwrap().iter().find(|f| f["kind"] == "failed" && f["object"]["kind"] == "symbol");
    assert_eq!(found.map(|f| f["object"]["id"].clone()), Some(placed["placement"].clone()), "{reply}");
}
