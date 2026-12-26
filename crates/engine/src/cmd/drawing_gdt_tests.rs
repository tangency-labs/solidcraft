use super::*;
use cad_geom::det::DetMath;
use solidcraft_derive::json;
use solidcraft_doc::drawing::view::{View, ViewKind, ViewPlace};
use solidcraft_doc::drawing_view::{ViewDirection, ViewOverrides};
use solidcraft_geom::{drawing_view::NamedView, prelude::*};
use solidcraft_kernel::api::record::{Vec2, Vec3};

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"))
}

fn refused(s: &mut Session, command: &str, params: Value) -> String {
    match s.execute(command, &params) {
        Ok(reply) => panic!("{command} should refuse: {reply}"),
        Err(e) => e.to_string(),
    }
}

/// An 80 × 40 × 30 box with a 6 mm hole along Y, on a front view at 1:1: its top front edge, and
/// the hole's circle.
fn fixture() -> (Session, String, usize, usize) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 6, "height": 42, "base": [40, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Box"], "name": "Hole"}),
    );
    let state = s.model.state();
    let mesh = state.body("Box").unwrap().mesh();
    let centre = Vec3::new(40.0, 0.0, 15.0);
    let hole = mesh.edges.iter().position(|line| line.iter().all(|p| (p.dist(centre) - 6.0).abs() < 1e-6)).unwrap();
    let top = mesh.edges.iter().position(|line| line.iter().all(|p| p.y.abs() < 1e-9 && (p.z - 30.0).abs() < 1e-9) && line.len() >= 2).unwrap();
    run(&mut s, "drawing.create", json!({}));
    let mut d = (**s.drawing("test").unwrap()).clone();
    let id = d.allocate_id(&mut ids::IdSource::seeded(26059)).unwrap();
    let (sheet, source) = (d.sheets[0].id, d.sources[0].id);
    d.add_views([Arc::new(View {
        id,
        sheet,
        kind: ViewKind::Base { source, view: ViewDirection::Named(NamedView::Front) },
        place: ViewPlace::At([200.0, 150.0]),
        settings: ViewOverrides { scale: Some("1:1".parse().unwrap()), ..ViewOverrides::default() },
        reference_shown_percent: 0.0,
        centre_marks: None,
        breaks: None,
        label: None,
        rotation: 0.0,
        name: String::new(),
    })]);
    d.validate().unwrap();
    s.doc_mut().put_drawing(Arc::new(d));
    (s, ids::encode(id), top, hole)
}

fn edge(index: usize) -> Value {
    json!({"edge": {"body": "Box", "index": index}})
}

#[test]
fn a_datum_takes_the_next_free_letter_and_a_frame_names_it_with_one_undo_step_each() {
    let (mut s, view, top, _) = fixture();
    let before = s.drawing("test").unwrap().to_json().unwrap();
    let a = run(&mut s, DATUM_ADD, json!({"view": view, "controls": edge(top), "at": [0, 30]}));
    assert_eq!((a["letters"].as_str(), a["status"].as_str()), (Some("A"), Some("ok")));
    let b = run(&mut s, DATUM_ADD, json!({"view": view, "controls": edge(top), "at": [20, 30]}));
    assert_eq!(b["letters"], "B");
    assert!(refused(&mut s, DATUM_ADD, json!({"view": view, "controls": edge(top), "at": [0, 0], "letters": "A"})).contains("already"));
    assert!(refused(&mut s, DATUM_ADD, json!({"view": view, "controls": edge(top), "at": [0, 0], "letters": "I"})).contains("excluding I"));
    let frame = run(
        &mut s,
        FRAME_ADD,
        json!({"view": view, "controls": edge(top), "at": [10, 40], "characteristic": "parallelism", "tolerance_mm": 0.05, "datums": [{"letters": "A"}]}),
    );
    assert_eq!(frame["text"], "∥ | 0.05 | A");
    assert_eq!(frame["status"], "ok");
    assert!(frame["attention"].as_array().is_none_or(Vec::is_empty), "{frame}");
    // Three steps back is the drawing as it was.
    for _ in 0..3 {
        run(&mut s, "edit.undo", json!({}));
    }
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
}

#[test]
fn a_frame_refuses_what_its_pick_and_standard_refuse_and_letters_not_on_the_drawing() {
    let (mut s, view, top, _) = fixture();
    run(&mut s, STANDARD, json!({"standard": "asme"}));
    let add = |characteristic: &str, extra: Value| {
        let mut p = json!({"view": view, "controls": edge(top), "at": [10, 40], "characteristic": characteristic, "tolerance_mm": 0.1});
        if let (Some(p), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
            p.extend(extra.clone());
        }
        p
    };
    let before = s.drawing("test").unwrap().to_json().unwrap();
    assert!(refused(&mut s, FRAME_ADD, add("position", json!({}))).contains("derived feature of size"));
    assert!(refused(&mut s, FRAME_ADD, add("flatness", json!({"diameter": true}))).contains("diameter zone"));
    assert!(refused(&mut s, FRAME_ADD, add("flatness", json!({"material": "maximum"}))).contains("material modifier"));
    assert!(refused(&mut s, FRAME_ADD, add("concentricity", json!({"diameter": true}))).contains("not supported by ASME"));
    assert!(refused(&mut s, FRAME_ADD, add("parallelism", json!({"datums": [{"letters": "A"}]}))).contains("add it first"));
    assert!(refused(&mut s, FRAME_ADD, add("perpendicularity", json!({}))).contains("requires a datum"));
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before, "a refusal changes nothing");
    run(&mut s, FRAME_ADD, add("flatness", json!({})));
}

#[test]
fn a_size_dimension_makes_a_feature_of_size_for_position() {
    let (mut s, view, top, hole) = fixture();
    run(&mut s, DATUM_ADD, json!({"view": view, "controls": edge(top), "at": [0, 30]}));
    let dimension = run(
        &mut s,
        "drawing.dimension.add",
        json!({"view": view, "kind": {"radial": {"edge": {"body": "Box", "index": hole}}}, "text_to_mm": [30, 30]}),
    )["dimension"]
        .clone();
    let frame = run(
        &mut s,
        FRAME_ADD,
        json!({"view": view, "controls": {"dimension": dimension}, "at": [20, 20], "characteristic": "position", "tolerance_mm": 0.1, "diameter": true, "material": "maximum", "datums": [{"letters": "A"}]}),
    );
    assert_eq!(frame["text"], "⌖ | ⌀0.1Ⓜ | A");
    // The frame goes with its dimension.
    let drawing = ids::encode(s.drawing("test").unwrap().id);
    let deleted = run(&mut s, "selection.delete", json!({"items": [{"type": "drawing", "drawing": drawing, "object": dimension}]}));
    assert_eq!(deleted["feature_frames"], json!([frame["frame"]]));
}

/// The fixture hole's rim on the front face (y = 0), each piece of it: the edges on the circle of
/// radius 6 about (40, 0, 15), found as the fixture finds the hole (the kernel may hold a circle as
/// one closed edge or in pieces). Together they go the whole way round once: their drawn lengths add
/// up to the circle's 12π, less what the chords cut off, and they reach its four quarters.
fn front_rims(s: &Session) -> Vec<usize> {
    let state = s.model.state();
    let mesh = state.body("Box").unwrap().mesh();
    let centre = Vec3::new(40.0, 0.0, 15.0);
    let on = |line: &Vec<Vec3>| line.len() >= 2 && line.iter().all(|p| (p.dist(centre) - 6.0).abs() < 1e-6);
    let rims: Vec<usize> = mesh.edges.iter().enumerate().filter(|(_, line)| on(line)).map(|(i, _)| i).collect();
    let length: f64 = rims.iter().map(|r| mesh.edges[*r].windows(2).map(|w| w[0].dist(w[1])).sum::<f64>()).sum();
    let circle = 12.0 * std::f64::consts::PI;
    assert!(length <= circle + 1e-9 && length > 0.99 * circle, "the rim's pieces {rims:?} go round {length} of {circle}");
    let points: Vec<Vec3> = rims.iter().flat_map(|r| mesh.edges[*r].iter().copied()).collect();
    let reaches = |f: &dyn Fn(&Vec3) -> bool| points.iter().any(f);
    assert!(reaches(&|p| p.x > 45.9) && reaches(&|p| p.x < 34.1) && reaches(&|p| p.z > 20.9) && reaches(&|p| p.z < 9.1), "{rims:?}");
    rims
}

/// A feature control frame of the drawing, put there as an older SolidCraft (or a hand edit) saved
/// it: the rules a command keeps aren't asked.
fn put_frame(s: &mut Session, frame: &Value, change: impl FnOnce(&mut FeatureFrame)) {
    let id = solidcraft_doc::ids::decode(frame.as_str().unwrap()).unwrap();
    let mut d = (**s.drawing("test").unwrap()).clone();
    let mut f = d.feature_frame(id).unwrap().clone();
    change(&mut f);
    let index = d.feature_frames.index_of(id).unwrap();
    *d.feature_frames.get_mut(index).unwrap() = Arc::new(f);
    s.doc_mut().put_drawing(Arc::new(d));
}

/// What a frame's record controls: `edge`, `face`, `dimension` or `axis`.
fn controls_kind(reply: &Value) -> String {
    let controls = &reply["record"]["controls"];
    controls.as_object().and_then(|o| o.keys().next().cloned()).unwrap_or_else(|| panic!("{reply}"))
}

/// #35507, as reported (0.68.0): a Ø6.4 through hole in a 40 × 30 × 5 plate, on a top view at 2:1,
/// with datums A and B on two of the plate's edges. A position frame picked by the hole's rim or
/// by its wall was refused as needing a derived feature of size; it now controls the hole's axis,
/// as it does on the hole's Ø dimension.
#[test]
fn a_position_frame_on_a_holes_rim_or_wall_controls_its_axis_as_reported() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 5}));
    run(&mut s, "solid.hole", json!({"position": [10, 10, 5], "direction": [0, 0, -1], "diameter": 6.4, "depth": 5}));
    run(&mut s, "drawing.create", json!({}));
    let view = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "top", "scale": "2:1"}))["view"].clone();
    run(&mut s, DATUM_ADD, json!({"view": view, "controls": {"edge": [20, 0, 5]}, "at": [0, -40], "letters": "A"}));
    run(&mut s, DATUM_ADD, json!({"view": view, "controls": {"edge": [0, 15, 5]}, "at": [-50, 0], "letters": "B"}));
    let frame = |controls: Value| {
        json!({"view": view, "characteristic": "position", "diameter": true, "tolerance_mm": 0.2, "material": "maximum",
               "datums": [{"letters": "A"}, {"letters": "B"}], "at": [30, 20], "controls": controls})
    };
    for controls in [json!({"edge": [13.2, 10, 5]}), json!({"face": {"face": [13.2, 10, 2.5], "end": [170, 175]}})] {
        let added = run(&mut s, FRAME_ADD, frame(controls.clone()));
        assert_eq!(added["text"], "⌖ | ⌀0.2Ⓜ | A | B", "{controls}: {added}");
        assert_eq!(controls_kind(&added), "axis", "{controls}: {added}");
        assert_eq!(added["status"], "ok", "{added}");
        assert!(added["attention"].as_array().is_none_or(Vec::is_empty), "{added}");
    }
}

/// A rim (each piece of it) or the wall of a whole round hole is its axis for position and ISO
/// concentricity, and stays the surface it shows for every other characteristic. A straight edge
/// is no axis, symmetry takes none, and a datum feature on a rim stays on the edge.
#[test]
fn a_holes_rim_or_wall_is_its_axis_only_for_position_and_concentricity() {
    let (mut s, view, top, _) = fixture();
    run(&mut s, STANDARD, json!({"standard": "iso"}));
    run(&mut s, DATUM_ADD, json!({"view": view, "controls": edge(top), "at": [0, 30]}));
    let wall = json!({"face": {"face": [46, 20, 15], "end": [6, 0]}});
    let add = |controls: &Value, characteristic: &str, extra: Value| {
        let mut p = json!({"view": view, "controls": controls, "at": [20, 20], "characteristic": characteristic, "tolerance_mm": 0.1});
        if let (Some(p), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
            p.extend(extra.clone());
        }
        p
    };
    let rims = front_rims(&s);
    let position = json!({"diameter": true, "material": "maximum", "datums": [{"letters": "A"}]});
    let mut picks: Vec<Value> = rims.iter().map(|r| edge(*r)).collect();
    picks.push(wall.clone());
    for pick in &picks {
        let added = run(&mut s, FRAME_ADD, add(pick, "position", position.clone()));
        assert_eq!((added["text"].as_str(), controls_kind(&added).as_str()), (Some("⌖ | ⌀0.1Ⓜ | A"), "axis"), "{pick}");
        let coaxial = run(&mut s, FRAME_ADD, add(pick, "concentricity", json!({"diameter": true, "datums": [{"letters": "A"}]})));
        assert_eq!((coaxial["text"].as_str(), controls_kind(&coaxial).as_str()), (Some("◎ | ⌀0.1 | A"), "axis"), "{pick}");
        assert!(
            refused(&mut s, FRAME_ADD, add(pick, "symmetry", json!({"datums": [{"letters": "A"}]}))).contains("derived feature of size"),
            "{pick}"
        );
    }
    // The same picks as surfaces.
    let flat = run(&mut s, FRAME_ADD, add(&edge(rims[0]), "flatness", json!({})));
    assert_eq!(controls_kind(&flat), "edge");
    let cylindricity = run(&mut s, FRAME_ADD, add(&wall, "cylindricity", json!({})));
    assert_eq!(controls_kind(&cylindricity), "face");
    assert!(refused(&mut s, FRAME_ADD, add(&edge(rims[0]), "flatness", json!({"diameter": true}))).contains("diameter zone"));
    // A straight edge is no rim, and the refusal says why.
    let why = refused(&mut s, FRAME_ADD, add(&edge(top), "position", position.clone()));
    assert!(why.contains("derived feature of size") && why.contains("isn't a rim of a whole round hole or boss"), "{why}");
    // A datum feature on a rim is on the edge.
    let datum = run(&mut s, DATUM_ADD, json!({"view": view, "controls": edge(rims[0]), "at": [0, -30]}));
    assert_eq!(datum["record"]["controls"].as_object().and_then(|o| o.keys().next().cloned()).as_deref(), Some("edge"), "{datum}");
    let other = run(&mut s, DATUM_ADD, json!({"view": view, "controls": edge(top), "at": [0, -40]}))["datum"].clone();
    run(&mut s, DATUM_EDIT, json!({"datum": other, "set": {"controls": edge(rims[0])}}));
    let moved = run(&mut s, DATUM_INSPECT, json!({"datum": other}));
    assert_eq!(moved["record"]["controls"].as_object().and_then(|o| o.keys().next().cloned()).as_deref(), Some("edge"), "{moved}");
    // ASME has no concentricity, on an axis as on a size dimension.
    run(&mut s, STANDARD, json!({"standard": "asme"}));
    assert!(
        refused(&mut s, FRAME_ADD, add(&edge(rims[0]), "concentricity", json!({"diameter": true, "datums": [{"letters": "A"}]}))).contains("ASME")
    );
}

/// An edit that changes the characteristic reads the pick again: position → flatness puts the
/// frame on the rim's surface, and back to position on its axis. An edit of other fields keeps it.
#[test]
fn an_edit_of_the_characteristic_reads_a_holes_rim_again() {
    let (mut s, view, top, _) = fixture();
    run(&mut s, DATUM_ADD, json!({"view": view, "controls": edge(top), "at": [0, 30]}));
    let rim = front_rims(&s)[0];
    let frame = run(
        &mut s,
        FRAME_ADD,
        json!({"view": view, "controls": edge(rim), "at": [20, 20], "characteristic": "position", "tolerance_mm": 0.1, "diameter": true, "datums": [{"letters": "A"}]}),
    )["frame"]
        .clone();
    let inspect = |s: &mut Session| run(s, FRAME_INSPECT, json!({"frame": frame}));
    let moved = run(&mut s, FRAME_EDIT, json!({"frame": frame, "set": {"at": [22, 20], "tolerance_mm": 0.2}}));
    assert_eq!(moved["changed"], json!(["at", "zone"]));
    assert_eq!(controls_kind(&inspect(&mut s)), "axis");
    // A flatness of the rim's surface takes no datum or diameter: the edit that keeps them is refused.
    let before = s.drawing("test").unwrap().to_json().unwrap();
    assert!(refused(&mut s, FRAME_EDIT, json!({"frame": frame, "set": {"characteristic": "flatness"}})).contains("no datum references"));
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before, "a refusal changes nothing");
    let flat = run(&mut s, FRAME_EDIT, json!({"frame": frame, "set": {"characteristic": "flatness", "diameter": false, "datums": []}}));
    assert_eq!(flat["changed"], json!(["controls", "characteristic", "zone", "datums"]));
    assert_eq!(controls_kind(&inspect(&mut s)), "edge");
    let back = run(&mut s, FRAME_EDIT, json!({"frame": frame, "set": {"characteristic": "position", "diameter": true}}));
    assert_eq!(back["changed"], json!(["controls", "characteristic", "zone"]));
    let now = inspect(&mut s);
    assert_eq!((now["text"].as_str(), controls_kind(&now).as_str()), (Some("⌖ | ⌀0.2"), "axis"));
    // A new pick alone is read for the characteristic the frame has: a straight edge is no axis.
    assert!(refused(&mut s, FRAME_EDIT, json!({"frame": frame, "set": {"controls": edge(top)}})).contains("isn't a rim"));
    // A new pick and characteristic in one edit: the straight edge's flatness, then the rim's
    // position again.
    // (It has no datums since the flatness edit: none given again is no change.)
    let both = json!({"controls": edge(top), "characteristic": "flatness", "diameter": false, "datums": []});
    assert_eq!(run(&mut s, FRAME_EDIT, json!({"frame": frame, "set": both}))["changed"], json!(["controls", "characteristic", "zone"]));
    assert_eq!(controls_kind(&inspect(&mut s)), "edge");
    let both = json!({"controls": edge(rim), "characteristic": "position", "diameter": true, "datums": [{"letters": "A"}]});
    assert_eq!(run(&mut s, FRAME_EDIT, json!({"frame": frame, "set": both}))["changed"], json!(["controls", "characteristic", "zone", "datums"]));
    assert_eq!(controls_kind(&inspect(&mut s)), "axis");
    // Undo puts the edge back, redo the axis.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(controls_kind(&inspect(&mut s)), "edge");
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(controls_kind(&inspect(&mut s)), "axis");
}

/// A position frame on a hole's rim saved before #35507 is on the edge, needing attention. Moving
/// it with its own characteristic given again (as the panel sends it) never changes what it
/// controls: the edit is refused as the frame's grammar is, and changes nothing. Picking the rim
/// again puts it on the axis. A saved axis frame of a characteristic that takes none shows no text.
#[test]
fn an_older_position_frame_on_a_rim_moves_to_the_axis_only_when_picked_again() {
    let (mut s, view, top, _) = fixture();
    run(&mut s, DATUM_ADD, json!({"view": view, "controls": edge(top), "at": [0, 30]}));
    let rim = front_rims(&s)[0];
    let frame = run(
        &mut s,
        FRAME_ADD,
        json!({"view": view, "controls": edge(rim), "at": [20, 20], "characteristic": "flatness", "tolerance_mm": 0.1}),
    )["frame"]
        .clone();
    put_frame(&mut s, &frame, |f| {
        f.characteristic = Characteristic::Position;
        f.zone.shape = ZoneShape::Diameter;
        f.datums = vec![DatumReference { identifier: "A".into(), material: None }];
    });
    let inspect = |s: &mut Session| run(s, FRAME_INSPECT, json!({"frame": frame}));
    let old = inspect(&mut s);
    assert_eq!((controls_kind(&old).as_str(), old["text"].is_null()), ("edge", true), "{old}");
    assert!(old["attention"].to_string().contains("derived feature of size"), "{old}");
    let before = s.drawing("test").unwrap().to_json().unwrap();
    assert!(
        refused(&mut s, FRAME_EDIT, json!({"frame": frame, "set": {"at": [25, 20], "characteristic": "position"}}))
            .contains("derived feature of size")
    );
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before, "a refusal changes nothing");
    let repicked = run(&mut s, FRAME_EDIT, json!({"frame": frame, "set": {"controls": edge(rim), "characteristic": "position"}}));
    assert_eq!(repicked["changed"], json!(["controls"]));
    let now = inspect(&mut s);
    assert_eq!((now["text"].as_str(), controls_kind(&now).as_str()), (Some("⌖ | ⌀0.1 | A"), "axis"), "{now}");
    // An axis saved with symmetry: kept, needing attention, with no text and no frame drawn.
    put_frame(&mut s, &frame, |f| {
        f.characteristic = Characteristic::Symmetry;
        f.zone.shape = ZoneShape::Width;
    });
    let symmetry = inspect(&mut s);
    assert_eq!((controls_kind(&symmetry).as_str(), symmetry["text"].is_null()), ("axis", true), "{symmetry}");
    assert!(symmetry["attention"].to_string().contains(gdt::AXIS_TAKES_ONLY), "{symmetry}");
    let d = s.drawing("test").unwrap().clone();
    let built = crate::drawing_scene::build(&s, &d, d.sheets[0].id).unwrap();
    let group = built.scene.groups.iter().find(|g| g.kind == solidcraft_geom::paper::ObjectKind::FeatureFrame);
    assert!(group.is_none(), "{group:?}");
}

/// A boss's rims and a blind hole's are axes as a through hole's are: a cylinder of a full turn
/// between two circles square to its axis, whatever closes it (the plate's top face, the hole's
/// bottom).
#[test]
fn a_bosss_rim_and_a_blind_holes_rim_are_their_axes() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 5, "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [10, 10, 5], "direction": [0, 0, -1], "diameter": 6, "depth": 3}));
    run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 6, "base": [28, 15, 5], "axis": "Z", "operation": "join", "targets": ["Plate"]}));
    run(&mut s, "drawing.create", json!({}));
    let view = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "top", "scale": "2:1"}))["view"].clone();
    run(&mut s, DATUM_ADD, json!({"view": view, "controls": {"edge": [20, 0, 5]}, "at": [0, -40], "letters": "A"}));
    for controls in [json!({"edge": [13, 10, 5]}), json!({"edge": [32, 15, 11]})] {
        let added = run(
            &mut s,
            FRAME_ADD,
            json!({"view": view, "controls": controls, "at": [30, 20], "characteristic": "position", "tolerance_mm": 0.1, "diameter": true, "datums": [{"letters": "A"}]}),
        );
        assert_eq!(
            (added["text"].as_str(), controls_kind(&added).as_str(), added["status"].as_str()),
            (Some("⌖ | ⌀0.1 | A"), "axis", Some("ok")),
            "{controls}: {added}"
        );
    }
}

/// A frame on a hole's axis whose hole is cut open stays, needing attention, and its leader goes:
/// it points at nothing it controls. Its rim is still there, whole.
#[test]
fn a_frame_on_an_axis_whose_hole_is_cut_open_keeps_its_box_without_a_leader() {
    use solidcraft_geom::paper::{Item, ObjectKind};
    let (mut s, view, top, _) = fixture();
    run(&mut s, DATUM_ADD, json!({"view": view, "controls": edge(top), "at": [0, 30]}));
    let rim = front_rims(&s)[0];
    let frame = run(
        &mut s,
        FRAME_ADD,
        json!({"view": view, "controls": edge(rim), "at": [20, 20], "characteristic": "position", "tolerance_mm": 0.1, "diameter": true, "datums": [{"letters": "A"}]}),
    )["frame"]
        .clone();
    // What is drawn for the frame: its box (the items its own layout has, drawn first) and after
    // them its leader, if any: how many items that is, and whether they are its line and filled
    // arrowhead.
    let id = solidcraft_doc::ids::decode(frame.as_str().unwrap()).unwrap();
    let drawn = |s: &Session| {
        let d = s.drawing("test").unwrap().clone();
        let built = crate::drawing_scene::build(s, &d, d.sheets[0].id).unwrap();
        let group = built.scene.groups.iter().find(|g| g.kind == ObjectKind::FeatureFrame).expect("the frame is drawn");
        let f = d.feature_frame(id).unwrap();
        let layout = crate::drawing_scene::gdt::frame_items_in(&f.frame(d.gdt_standard_in_use()), s.doc.drawing_units(&d)).unwrap();
        assert!(group.items.len() >= layout.items.len(), "the frame's box is drawn whole");
        let leader = &group.items[layout.items.len()..];
        let arrow = leader.iter().any(|i| matches!(i, Item::Fill { .. })) && leader.iter().any(|i| matches!(i, Item::Stroke { .. }));
        (leader.len(), arrow)
    };
    let (items, arrow) = drawn(&s);
    assert!(items > 0 && arrow, "a whole hole's axis has its box and its leader");
    // A slot from the top down to the hole's axis, away from its front rim.
    let drawing = ids::encode(s.drawing("test").unwrap().id);
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "solid.box", json!({"length": 12, "width": 10, "height": 16, "corner": [34, 15, 15], "operation": "cut", "targets": ["Box"]}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    let inspected = run(&mut s, FRAME_INSPECT, json!({"frame": frame}));
    assert_eq!(controls_kind(&inspected), "axis", "never read as a surface again: {inspected}");
    assert_eq!(inspected["status"], "unmeasurable", "{inspected}");
    assert!(inspected["attention"].to_string().contains("whole round hole or boss"), "{inspected}");
    assert_eq!(drawn(&s), (0, false), "its box stays, with no leader to a hole that is no longer whole");
}

#[test]
fn editing_reopens_any_field_and_a_moved_or_deleted_datum_leaves_its_frames_needing_attention() {
    let (mut s, view, top, _) = fixture();
    let a = run(&mut s, DATUM_ADD, json!({"view": view, "controls": edge(top), "at": [0, 30]}))["datum"].clone();
    let frame = run(
        &mut s,
        FRAME_ADD,
        json!({"view": view, "controls": edge(top), "at": [10, 40], "characteristic": "parallelism", "tolerance_mm": 0.05, "datums": [{"letters": "A"}]}),
    )["frame"]
        .clone();
    let changed =
        run(&mut s, FRAME_EDIT, json!({"frame": frame, "set": {"characteristic": "perpendicularity", "tolerance_mm": 0.02, "at": [12, 44]}}));
    assert_eq!(changed["changed"], json!(["at", "characteristic", "zone"]));
    assert_eq!(run(&mut s, FRAME_INSPECT, json!({"frame": frame}))["text"], "⟂ | 0.02 | A");
    // Moving the datum's box changes nothing for its frames; a new letter leaves them naming A.
    assert!(run(&mut s, DATUM_EDIT, json!({"datum": a, "set": {"at": [5, 35]}}))["needs_attention"].as_array().is_none_or(Vec::is_empty));
    let renamed = run(&mut s, DATUM_EDIT, json!({"datum": a, "set": {"letters": "B"}}));
    assert_eq!(renamed["needs_attention"], json!([frame]));
    let inspected = run(&mut s, FRAME_INSPECT, json!({"frame": frame}));
    assert_eq!(inspected["record"]["datums"][0]["identifier"], "A", "the frame is never changed by its datum");
    assert!(inspected["attention"].to_string().contains("lettered A"), "{inspected}");
    let check = run(&mut s, "drawing.check", json!({}));
    assert!(check["findings"].as_array().unwrap().iter().any(|f| f["kind"] == "missing_datum" && f["object"]["id"] == frame), "{check}");
    run(&mut s, "edit.undo", json!({}));
    assert!(run(&mut s, FRAME_INSPECT, json!({"frame": frame}))["attention"].as_array().is_none_or(Vec::is_empty));
    let removed = run(&mut s, DATUM_REMOVE, json!({"datum": a}));
    assert_eq!(removed["needs_attention"], json!([frame]));
    assert_eq!(run(&mut s, FRAME_INSPECT, json!({"frame": frame}))["frame"], frame, "the frame stays");
}

#[test]
fn switching_the_standard_flags_frames_it_refuses_and_choices_say_why() {
    let (mut s, view, top, _) = fixture();
    run(&mut s, STANDARD, json!({"standard": "iso"}));
    run(&mut s, DATUM_ADD, json!({"view": view, "controls": edge(top), "at": [0, 30]}));
    let dimension = run(
        &mut s,
        "drawing.dimension.add",
        json!({"view": view, "kind": {"length": {"edge": {"body": "Box", "index": top}, "direction": "horizontal"}}, "line_through_mm": [0, 30]}),
    )["dimension"]
        .clone();
    let frame = run(
        &mut s,
        FRAME_ADD,
        json!({"view": view, "controls": {"dimension": dimension}, "at": [20, 20], "characteristic": "symmetry", "tolerance_mm": 0.1, "datums": [{"letters": "A"}]}),
    )["frame"]
        .clone();
    let switched = run(&mut s, STANDARD, json!({"standard": "asme"}));
    assert_eq!(switched["needs_attention"], json!([frame]));
    assert!(run(&mut s, FRAME_INSPECT, json!({"frame": frame}))["attention"].to_string().contains("ASME"));
    let choices = run(&mut s, CHOICES, json!({"pick": "surface", "characteristic": "flatness"}));
    let why = |name: &str| choices["characteristics"].as_array().unwrap().iter().find(|c| c["name"] == name).unwrap()["why_not"].clone();
    assert!(why("flatness").is_null() && why("position").as_str().unwrap().contains("feature of size"));
    assert!(why("symmetry").as_str().unwrap().contains("ASME"));
    assert_eq!(choices["letters"], json!(["A"]));
    assert_eq!(choices["next_letter"], "B");
}

#[test]
fn hostile_params_are_refused_without_a_change() {
    let (mut s, view, top, _) = fixture();
    let before = s.drawing("test").unwrap().to_json().unwrap();
    for params in [
        json!({"view": view, "controls": edge(top), "at": [1e12, 0], "characteristic": "flatness", "tolerance_mm": 0.1}),
        json!({"view": view, "controls": edge(top), "at": [0, 0], "characteristic": "flatness", "tolerance_mm": f64::NAN}),
        json!({"view": view, "controls": edge(top), "at": [0, 0], "characteristic": "wobble", "tolerance_mm": 0.1}),
        json!({"view": view, "controls": edge(99_999), "at": [0, 0], "characteristic": "flatness", "tolerance_mm": 0.1}),
        json!({"view": view, "controls": {"dimension": "0000000000000"}, "at": [0, 0], "characteristic": "flatness", "tolerance_mm": 0.1}),
    ] {
        assert!(s.execute(FRAME_ADD, &params).is_err(), "{params}");
    }
    assert!(s.execute(STANDARD, &json!({"standard": "din"})).is_err());
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
}

#[test]
fn the_sheet_draws_each_frame_and_datum_with_its_leader() {
    use solidcraft_geom::paper::ObjectKind;
    let (mut s, view, top, _) = fixture();
    run(&mut s, DATUM_ADD, json!({"view": view, "controls": edge(top), "at": [0, 30]}));
    run(
        &mut s,
        FRAME_ADD,
        json!({"view": view, "controls": edge(top), "at": [10, 40], "characteristic": "parallelism", "tolerance_mm": 0.05, "datums": [{"letters": "A"}]}),
    );
    let d = s.drawing("test").unwrap().clone();
    let built = crate::drawing_scene::build(&s, &d, d.sheets[0].id).unwrap();
    for kind in [ObjectKind::FeatureFrame, ObjectKind::DatumFeature] {
        let group = built.scene.groups.iter().find(|g| g.kind == kind).unwrap_or_else(|| panic!("{kind:?} is drawn"));
        // The box's strokes, its lettering and the leader with its arrowhead or triangle (a fill).
        assert!(group.items.iter().any(|i| matches!(i, solidcraft_geom::paper::Item::Fill { .. })), "{kind:?} has its filled terminator");
        assert!(built.objects.iter().any(|o| o.kind == kind), "{kind:?} can be picked on the sheet");
    }
}

/// #31806: a datum feature on a size dimension was a bare box. Its triangle sits on the dimension
/// line, and a datum whose dimension is not drawn keeps its box alone.
#[test]
fn the_sheet_draws_a_datum_on_a_dimension_with_its_triangle_on_the_dimension_line() {
    use solidcraft_geom::paper::{Item, ObjectKind};
    let (mut s, view, _, hole) = fixture();
    let dimension = run(
        &mut s,
        "drawing.dimension.add",
        json!({"view": view, "kind": {"radial": {"edge": {"body": "Box", "index": hole}}}, "text_to_mm": [30, 30]}),
    )["dimension"]
        .clone();
    // Boxes on every side of the view, each far enough from the dimension for a leader.
    let places = [[0, 40], [0, -40], [45, 25], [45, -25], [-45, 25], [-45, -25]];
    for at in places {
        run(&mut s, DATUM_ADD, json!({"view": view, "controls": {"dimension": dimension}, "at": at}));
    }
    let d = s.drawing("test").unwrap().clone();
    let built = crate::drawing_scene::build(&s, &d, d.sheets[0].id).unwrap();
    let strokes: Vec<(Vec2, Vec2)> = built
        .scene
        .groups
        .iter()
        .filter(|g| g.kind == ObjectKind::Dimension)
        .flat_map(|g| &g.items)
        .filter_map(|i| match i {
            Item::Stroke { path, .. } => Some(path.iter().map(|seg| (seg.start(), seg.end()))),
            _ => None,
        })
        .flatten()
        .collect();
    let away = |foot: Vec2, (a, b): (Vec2, Vec2)| {
        let run = b - a;
        (a + run * ((foot - a).dot(run) / run.dot(run)).clamp(0.0, 1.0)).dist(foot)
    };
    let datums: Vec<_> = built.scene.groups.iter().filter(|g| g.kind == ObjectKind::DatumFeature).collect();
    assert_eq!(datums.len(), places.len());
    let mut on_a_stroke = 0;
    for datum in datums {
        let corners: Vec<Vec2> = datum
            .items
            .iter()
            .find_map(|i| match i {
                Item::Fill { region } => Some(region.outer.segs.iter().map(|seg| seg.start()).collect()),
                _ => None,
            })
            .expect("a datum on a dimension has its filled triangle");
        assert_eq!(corners.len(), 3);
        // The middle of the triangle's base is on the dimension line: on one of the dimension's own
        // strokes, or where its arrowhead stopped the stroke (3 mm at most).
        let foot = (corners[0] + corners[2]) * 0.5;
        let least = strokes.iter().map(|stroke| away(foot, *stroke)).fold(f64::INFINITY, f64::min);
        assert!(least < 3.0 + 1e-6, "the triangle's base at {foot:?} is {least} mm from the dimension line");
        on_a_stroke += usize::from(least < 1e-6);
        assert!(
            datum.items.iter().any(|i| matches!(i, Item::Stroke { closed: false, path, .. } if path.len() == 1)),
            "the leader joins the triangle to its box"
        );
    }
    assert!(on_a_stroke >= 2, "a box beside the dimension line has its triangle on the line's own stroke: {on_a_stroke}");
}

/// #31808: a datum whose box is close to the edge it names (3 mm here, where the triangle is 2.5 mm
/// high) is still drawn with its filled triangle, as one further away is.
#[test]
fn the_sheet_draws_a_datum_close_to_its_edge_with_its_triangle() {
    use solidcraft_geom::paper::{Item, ObjectKind};
    for (height, what) in [(18, "3 mm from its edge"), (16, "1 mm from its edge"), (30, "15 mm from its edge")] {
        let (mut s, view, top, _) = fixture();
        run(&mut s, DATUM_ADD, json!({"view": view, "controls": edge(top), "at": [0, height]}));
        let d = s.drawing("test").unwrap().clone();
        let built = crate::drawing_scene::build(&s, &d, d.sheets[0].id).unwrap();
        let group = built.scene.groups.iter().find(|g| g.kind == ObjectKind::DatumFeature).expect("the datum is drawn");
        assert!(group.items.iter().any(|i| matches!(i, Item::Fill { .. })), "a datum {what} has its filled triangle");
    }
}

/// A frame on the sheet writes its tolerance in the drawing's units, as the dimensions beside it
/// do: 0.127 mm on a drawing in inches draws as 0.005, the same strokes as a 0.005 mm frame on a
/// drawing in millimetres, not as 0.127.
#[test]
fn the_sheet_writes_a_frames_tolerance_in_the_drawings_units() {
    use solidcraft_geom::paper::{Item, ObjectKind};
    let drawn = |tolerance_mm: f64, units: &str| -> Vec<Item> {
        let (mut s, view, top, _) = fixture();
        run(&mut s, DATUM_ADD, json!({"view": view, "controls": edge(top), "at": [0, 30]}));
        let frame = json!({"view": view, "controls": edge(top), "at": [10, 40], "characteristic": "parallelism", "tolerance_mm": tolerance_mm, "datums": [{"letters": "A"}]});
        run(&mut s, FRAME_ADD, frame);
        run(&mut s, "drawing.set", json!({"units": units}));
        let d = s.drawing("test").unwrap().clone();
        let built = crate::drawing_scene::build(&s, &d, d.sheets[0].id).unwrap();
        let group = built.scene.groups.iter().find(|g| g.kind == ObjectKind::FeatureFrame).expect("the frame is drawn");
        group.items.clone()
    };
    assert_eq!(drawn(0.127, "in"), drawn(0.005, "mm"), "0.127 mm reads 0.005 in inches");
    assert_ne!(drawn(0.127, "in"), drawn(0.127, "mm"), "not 0.127");
}

/// A view copied to a sheet brings its feature control frames, as it brings its dimensions, each on
/// the copy and a frame on a size on the copy's dimension. A datum feature isn't copied: its letter
/// names one feature on the drawing, and the copied frames still name it.
#[test]
fn a_view_copied_to_a_sheet_takes_its_feature_control_frames() {
    let (mut s, view, top, hole) = fixture();
    run(&mut s, DATUM_ADD, json!({"view": view, "controls": edge(top), "at": [0, 30]}));
    let dimension = run(
        &mut s,
        "drawing.dimension.add",
        json!({"view": view, "kind": {"radial": {"edge": {"body": "Box", "index": hole}}}, "text_to_mm": [30, 30]}),
    )["dimension"]
        .clone();
    let frame = |controls: Value, characteristic: &str| json!({"view": view, "controls": controls, "at": [20, 20], "characteristic": characteristic, "tolerance_mm": 0.1, "datums": [{"letters": "A"}]});
    run(&mut s, FRAME_ADD, frame(edge(top), "parallelism"));
    run(&mut s, FRAME_ADD, frame(json!({"dimension": dimension}), "position"));
    let sheet = run(&mut s, "drawing.sheet.add", json!({}))["sheet"].clone();
    let before = s.drawing("test").unwrap().to_json().unwrap();
    let copy = run(&mut s, "drawing.view.copy_to_sheet", json!({"view": view, "sheet": sheet}))["view"].clone();

    let d = s.drawing("test").unwrap().clone();
    let copy = ids::decode(copy.as_str().unwrap()).unwrap();
    let copied: Vec<_> = d.feature_frames.iter().filter(|f| f.view == copy).collect();
    assert_eq!(copied.len(), 2, "both frames are on the copy");
    let size = d.dimensions.iter().find(|x| x.view == copy).unwrap().id;
    assert_eq!(copied.iter().filter_map(|f| f.controls.dimension()).collect::<Vec<_>>(), [size]);
    assert_eq!(d.feature_frames.len(), 4, "the originals stay");
    assert_eq!(d.datum_features.len(), 1, "a datum letter names one feature");
    assert!(d.gdt_findings().is_empty(), "{:?}", d.gdt_findings());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
}

/// The fixture's box and hole, with no drawing: model annotations (RFC 0025) need none.
fn model_fixture() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 6, "height": 42, "base": [40, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Box"], "name": "Hole"}),
    );
    s
}

#[test]
fn model_datums_and_a_position_frame_attach_to_faces_by_name_save_reopen_and_undo_step_by_step() {
    let mut s = model_fixture();
    let before = s.doc.annotations.clone();
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}));
    assert_eq!((plane["name"].as_str(), plane["status"].as_str(), plane["component"].as_u64()), (Some("Front"), Some("ok"), Some(0)));
    let plane = plane["plane"].as_u64().unwrap();
    // Datum A on the bottom, B on the left side, C on the back: faces picked by a point on them.
    for (at, letters) in [([40.0, 20.0, 0.0], "A"), ([0.0, 20.0, 15.0], "B"), ([40.0, 40.0, 25.0], "C")] {
        let datum = run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"face": at}, "at": [0, -10]}));
        assert_eq!((datum["text"].as_str(), datum["status"].as_str()), (Some(letters), Some("ok")), "{datum}");
        assert_eq!(datum["references"][0]["kind"], "face");
        assert_eq!(datum["references"][0]["body"], "Box");
    }
    assert!(
        refused(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"face": [40, 20, 0]}, "at": [0, 0], "letters": "A"}))
            .contains("already")
    );
    // The hole's surface profiled to A | B | C. A position of the hole is a frame on its size
    // dimension (a derived feature of size), which the grammar refuses on its bare surface.
    let frame = run(
        &mut s,
        "annotation.frame.add",
        json!({"plane": plane, "controls": {"face": [46, 20, 15]}, "at": [50, 20], "characteristic": "surface_profile", "tolerance_mm": 0.1,
               "datums": [{"letters": "A"}, {"letters": "B"}, {"letters": "C"}]}),
    );
    assert_eq!(frame["status"], "ok", "{frame}");
    assert_eq!(frame["text"], "⌓ | 0.1 | A | B | C");
    assert!(frame["attention"].as_array().is_none_or(Vec::is_empty), "{frame}");
    assert!(refused(&mut s, "annotation.frame.add", json!({"plane": plane, "controls": {"face": [46, 20, 15]}, "at": [0, 0], "characteristic": "position", "tolerance_mm": 0.1, "diameter": true, "datums": [{"letters": "A"}]})).contains("feature of size"));
    assert!(refused(&mut s, "annotation.frame.add", json!({"plane": plane, "controls": {"face": [46, 20, 15]}, "at": [0, 0], "characteristic": "surface_profile", "tolerance_mm": 0.1, "datums": [{"letters": "D"}]})).contains("lettered D"));
    // The read API: every datum and the frame, with the faces they reference by persistent name.
    let list = run(&mut s, "annotation.list", json!({}));
    let items = list["items"].as_array().unwrap();
    assert_eq!(items.iter().filter(|i| i["kind"] == "datum").count(), 3);
    assert_eq!(items.iter().filter(|i| i["kind"] == "frame").count(), 1);
    assert!(items.iter().all(|i| i["references"][0]["name"].as_str().is_some_and(|n| !n.is_empty())), "{list}");
    let frames = run(&mut s, "annotation.list", json!({"kind": "frame"}));
    assert_eq!(frames["items"].as_array().map(Vec::len), Some(1));
    // Saved and opened again, the annotations are the same.
    let saved = serde_json::to_string(&*s.doc).unwrap();
    let reopened: solidcraft_doc::Document = serde_json::from_str(&saved).unwrap();
    assert_eq!(reopened.annotations, s.doc.annotations);
    // One undo step each: five steps back is the design as it was.
    for _ in 0..5 {
        run(&mut s, "edit.undo", json!({}));
    }
    assert_eq!(s.doc.annotations, before);
}

/// Annotate mode: what is done in it is one undo step at Finish; Cancel puts the design back as
/// it was when the mode began, in one step Undo brings back; another edit finishes it first.
#[test]
fn annotate_mode_finishes_as_one_undo_step_cancels_back_and_ends_for_another_edit() {
    let mut s = model_fixture();
    let before = s.doc.annotations.clone();
    let steps = s.undo.len();
    assert!(refused(&mut s, "annotation.finish", json!({})).contains("not in Annotate mode"));
    let entered = run(&mut s, "annotation.begin", json!({}));
    assert_eq!((entered["annotating"].as_bool(), entered["plane"].as_u64()), (Some(true), None));
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    assert_eq!(run(&mut s, "annotation.begin", json!({"plane": plane}))["plane"].as_u64(), Some(plane), "the active plane");
    assert!(refused(&mut s, "annotation.begin", json!({"plane": 99999})).contains("no annotation plane"));
    run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"face": [40, 20, 0]}, "at": [0, -10]}));
    run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"face": [0, 20, 15]}, "at": [20, -10]}));
    let finished = run(&mut s, "annotation.finish", json!({}));
    assert_eq!((finished["annotating"].as_bool(), finished["steps"].as_u64()), (Some(false), Some(3)));
    assert_eq!(s.undo.len(), steps + 1, "one step for the whole mode");
    assert_eq!(s.undo.last().map(|step| step.label.as_str()), Some("Annotate"));
    let kept = s.doc.annotations.clone();
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.annotations, before, "one Undo takes it all back");
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.annotations, kept);

    // Cancel: back to the entry, and Undo brings the cancelled work back.
    run(&mut s, "annotation.begin", json!({"plane": plane}));
    run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"face": [40, 40, 25]}, "at": [40, -10]}));
    let cancelled = run(&mut s, "annotation.cancel", json!({}));
    assert_eq!((cancelled["annotating"].as_bool(), cancelled["steps"].as_u64()), (Some(false), Some(1)));
    assert_eq!(s.doc.annotations, kept);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.annotations.planes[0].datums.len(), 3, "Undo brings the cancelled datum back");

    // Another edit finishes the mode first, keeping what it did.
    run(&mut s, "annotation.begin", json!({}));
    let third = s.doc.annotations.planes[0].datums[2].id;
    run(&mut s, "annotation.datum.delete", json!({"datum": third}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    assert!(!s.annotating(), "Create Sketch ends Annotate mode");
    assert_eq!(s.doc.annotations.planes[0].datums.len(), 2);
    assert!(refused(&mut s, "annotation.cancel", json!({})).contains("not in Annotate mode"));
}

#[test]
fn a_model_frame_whose_face_is_lost_is_kept_and_marked_lost_and_a_deleted_datum_leaves_it_needing_attention() {
    let mut s = model_fixture();
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"plane": "XZ"}, "name": "Front"}))["plane"].as_u64().unwrap();
    let datum =
        run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"face": [40, 20, 0]}, "at": [0, -10]}))["id"].as_u64().unwrap();
    let frame = run(
        &mut s,
        "annotation.frame.add",
        json!({"plane": plane, "controls": {"face": [46, 20, 15]}, "at": [50, 20], "characteristic": "surface_profile", "tolerance_mm": 0.1, "datums": [{"letters": "A"}]}),
    )["id"]
        .as_u64()
        .unwrap();
    // The hole goes: its frame stays, lost, and nothing moves to other geometry.
    run(&mut s, "timeline.delete", json!({"feature": "Hole"}));
    let inspected = run(&mut s, "annotation.frame.inspect", json!({"frame": frame}));
    assert_eq!(inspected["status"], "lost", "{inspected}");
    assert!(!inspected["attention"].as_array().unwrap().is_empty());
    // Deleting datum A keeps the frame and says it needs attention.
    let removed = run(&mut s, "annotation.datum.delete", json!({"datum": datum}));
    assert_eq!(removed["needs_attention"], json!([frame]));
    let listed = run(&mut s, "annotation.list", json!({"kind": "frame"}));
    let attention = listed["items"][0]["attention"].as_array().unwrap();
    assert!(attention.iter().any(|a| a.as_str().is_some_and(|a| a.contains("lettered A"))), "{listed}");
    // Deleting the plane takes everything on it, in one step.
    run(&mut s, "annotation.plane.delete", json!({"plane": plane}));
    assert!(s.doc.annotations.planes.is_empty());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.annotations.planes.len(), 1);
}

/// `annotation.check` (RFC 0025, S5): every finding with its fix, and nothing refused or changed.
#[test]
fn annotation_check_lists_what_breaks_each_rule_with_its_fix_and_changes_nothing() {
    let mut s = model_fixture();
    let plate = run(&mut s, "component.create", json!({"name": "Plate"}))["component"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"corner": [100, 0, 0], "length": 40, "width": 20, "height": 10, "body_name": "Plate"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    let a = run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"face": [40, 20, 0]}, "at": [0, -10]}))["id"].as_u64().unwrap();
    let frame = run(
        &mut s,
        "annotation.frame.add",
        json!({"plane": plane, "controls": {"face": [46, 20, 15]}, "at": [50, 20], "characteristic": "surface_profile", "tolerance_mm": 0.1, "datums": [{"letters": "A"}]}),
    )["id"]
        .as_u64()
        .unwrap();
    let clean = run(&mut s, "annotation.check", json!({}));
    assert_eq!((clean["findings"].clone(), clean["counts"].clone()), (json!([]), json!([])), "{clean}");

    // A datum of the root on the plate's face; the hole gone; datum A deleted.
    let b = run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"face": [120, 0, 5]}, "at": [20, -10]}))["id"].as_u64().unwrap();
    run(&mut s, "timeline.delete", json!({"feature": "Hole"}));
    run(&mut s, "annotation.datum.delete", json!({"datum": a}));
    let before = s.doc.annotations.clone();
    let steps = s.undo.len();
    let checked = run(&mut s, "annotation.check", json!({}));
    let found: Vec<(&str, &str, u64)> = checked["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (f["kind"].as_str().unwrap(), f["object"]["kind"].as_str().unwrap(), f["object"]["id"].as_u64().unwrap()))
        .collect();
    assert_eq!(found, vec![("other_component", "datum", b), ("lost", "frame", frame), ("missing_datum", "frame", frame)], "{checked}");
    let findings = checked["findings"].as_array().unwrap();
    assert!(findings.iter().all(|f| f["plane"] == plane && f["component"] == 0 && !f["why"].as_str().unwrap().is_empty()), "{checked}");
    assert!(findings[0]["why"].as_str().unwrap().contains(&format!("component {plate}")), "{checked}");
    assert!(findings[1]["fix"].as_str().unwrap().contains("annotation.frame.edit"), "{checked}");
    assert!(findings[2]["fix"].as_str().unwrap().contains("annotation.datum.add"), "{checked}");
    assert_eq!(
        checked["counts"],
        json!([{"kind": "lost", "count": 1}, {"kind": "missing_datum", "count": 1}, {"kind": "other_component", "count": 1}])
    );
    // Read-only: nothing changed, no undo step; one component's check lists only its own.
    assert_eq!((s.doc.annotations.clone(), s.undo.len()), (before, steps));
    assert_eq!(run(&mut s, "annotation.check", json!({"component": plate}))["findings"], json!([]));
    assert!(refused(&mut s, "annotation.check", json!({"sheet": 1})).contains("sheet"));
}

#[test]
fn annotation_check_lists_a_frame_on_a_dimension_that_measures_no_feature_of_size() {
    // The plate with a notch cut from its top right: its top (z 30) and the notch's floor (z 20)
    // face the same way; its bottom and top face each other.
    let mut s = model_fixture();
    run(&mut s, "solid.box", json!({"corner": [60, -1, 20], "length": 21, "width": 42, "height": 11, "operation": "cut"}));
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    let dimension = |s: &mut Session, entities: Value| {
        let made = run(s, "sketch.dimension", json!({"sketch": plane, "entities": entities, "type": "vertical", "text_at": [-20, 15]}));
        let id = s.doc.annotations.planes[0].sketch.constraints.iter().rev().find(|c| c.kind.is_dimension()).unwrap().id.clone();
        (made, id)
    };
    let (height, size) = dimension(&mut s, json!([{"vertex": [0, 0, 0], "body": "Box"}, {"vertex": [0, 0, 30], "body": "Box"}]));
    assert!((height["measured"].as_f64().unwrap() - 30.0).abs() < 1e-6, "{height}");
    let (step, location) = dimension(&mut s, json!([{"vertex": [0, 0, 30], "body": "Box"}, {"vertex": [80, 0, 20], "body": "Box"}]));
    assert!((step["measured"].as_f64().unwrap() - 10.0).abs() < 1e-6, "{step}");
    // The hole's rim, then from its centre down to the bottom corner: a location.
    run(
        &mut s,
        "sketch.dimension",
        json!({"sketch": plane, "entities": [{"edge": [46, 0, 15], "body": "Box"}], "type": "diameter", "text_at": [60, 30]}),
    );
    let sketch = &s.doc.annotations.planes[0].sketch;
    let centre = sketch
        .curves
        .iter()
        .find_map(|c| match c.kind {
            solidcraft_sketch::CurveKind::Circle { c, .. } => sketch.points.get(c).map(|p| p.id.clone()),
            _ => None,
        })
        .unwrap();
    let (_, centred) = dimension(&mut s, json!([centre, {"vertex": [0, 0, 0], "body": "Box"}]));
    let frame_on = |s: &mut Session, constraint: &str| {
        run(
            s,
            "annotation.frame.add",
            json!({"plane": plane, "controls": {"dimension": constraint}, "at": [90, 10], "characteristic": "straightness", "tolerance_mm": 0.05}),
        )["id"]
            .as_u64()
            .unwrap()
    };
    let frames = [frame_on(&mut s, &size), frame_on(&mut s, &location), frame_on(&mut s, &centred)];
    let checked = run(&mut s, "annotation.check", json!({}));
    let found: Vec<(&str, u64)> =
        checked["findings"].as_array().unwrap().iter().map(|f| (f["kind"].as_str().unwrap(), f["object"]["id"].as_u64().unwrap())).collect();
    assert_eq!(found, vec![("not_a_size", frames[1]), ("not_a_size", frames[2])], "{checked}");
    let findings = checked["findings"].as_array().unwrap();
    assert!(findings[0]["why"].as_str().unwrap().contains("face the same way"), "{checked}");
    assert!(findings[1]["why"].as_str().unwrap().contains("centre"), "{checked}");
    assert!(findings.iter().all(|f| f["fix"].as_str().unwrap().contains("annotation.frame.edit")), "{checked}");
}

#[test]
fn a_components_standard_decides_what_a_frame_may_be() {
    let mut s = model_fixture();
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "top"}}))["plane"].as_u64().unwrap();
    let choices = run(&mut s, "annotation.choices", json!({"pick": "surface", "characteristic": "flatness"}));
    assert_eq!(choices["standard"], "iso");
    assert_eq!(choices["next_letter"], "A");
    let flat = run(
        &mut s,
        "annotation.frame.add",
        json!({"plane": plane, "controls": {"face": [40, 20, 30]}, "at": [0, 0], "characteristic": "flatness", "tolerance_mm": 0.02}),
    );
    assert_eq!(flat["text"], "⏥ | 0.02");
    let changed = run(&mut s, "annotation.standard", json!({"standard": "asme"}));
    assert_eq!((changed["standard"].as_str(), changed["changed"].as_bool()), (Some("asme"), Some(true)));
    assert!(refused(&mut s, "annotation.plane.add", json!({"component": 999, "on": {"view": "front"}})).contains("no component"));
    assert!(refused(&mut s, "annotation.plane.add", json!({"on": {"view": "sideways"}})).contains("a view is"));
}

/// A datum feature on the face at `at`, by id.
fn datum_on(s: &mut Session, plane: u64, at: [f64; 3]) -> u64 {
    run(s, "annotation.datum.add", json!({"plane": plane, "controls": {"face": at}, "at": [0, -10]}))["id"].as_u64().unwrap()
}

/// A frame on `controls` that names the datums `letters`, by id.
fn tolerance_on(s: &mut Session, plane: u64, controls: Value, characteristic: &str, tolerance_mm: f64, letters: &[&str]) -> u64 {
    let datums: Vec<Value> = letters.iter().map(|l| json!({"letters": l})).collect();
    let frame = json!({"plane": plane, "controls": controls, "at": [50, 20], "characteristic": characteristic, "tolerance_mm": tolerance_mm, "datums": datums});
    run(s, "annotation.frame.add", frame)["id"].as_u64().unwrap()
}

/// `command` with `params`, which leaves the design and its undo steps as they were.
fn read_only(s: &mut Session, command: &str, params: Value) -> Value {
    let before = (serde_json::to_string(&*s.doc).unwrap(), s.undo.len(), s.redo.len());
    let reply = run(s, command, params);
    assert_eq!((serde_json::to_string(&*s.doc).unwrap(), s.undo.len(), s.redo.len()), before, "{command} only reads");
    reply
}

fn zone(s: &mut Session, params: Value) -> Value {
    read_only(s, "annotation.zone", params)
}

/// The zone's middle plane goes through `point` with the normal `normal`.
fn assert_middle(zone: &Value, point: [f64; 3], normal: [f64; 3]) {
    assert_eq!((zone["status"].as_str(), zone["shape"].as_str()), (Some("ok"), Some("between_two_planes")), "{zone}");
    for (key, expected) in [("point", point), ("normal", normal)] {
        for (i, want) in expected.into_iter().enumerate() {
            let got = zone["middle"][key][i].as_f64().unwrap();
            assert!((got - want).abs() < 1e-9, "{key}[{i}] is {got}, not {want}: {zone}");
        }
    }
}

/// There is no zone: the status, and a reason with `why` in it, in place of a guess.
fn assert_no_zone(zone: &Value, status: &str, why: &str) {
    assert_eq!(zone["status"], status, "{zone}");
    assert!(zone["why"].as_str().is_some_and(|w| w.contains(why)), "{zone}");
    for key in ["shape", "width_mm", "middle", "angle_deg", "covers", "held", "free"] {
        assert!(zone.get(key).is_none(), "{key} is a guess: {zone}");
    }
}

/// `annotation.zone` (#36626) on the 80 × 40 × 30 box, whose faces have their middles where half
/// its sizes put them (the hole through the front is centred on that face).
#[test]
fn a_flat_faces_tolerance_zone_is_centred_on_it_and_says_what_its_datums_hold() {
    let mut s = model_fixture();
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    datum_on(&mut s, plane, [40.0, 20.0, 0.0]); // A, the bottom
    datum_on(&mut s, plane, [0.0, 20.0, 15.0]); // B, the left side
    let (front, top) = (json!({"face": [5, 0, 5]}), json!({"face": [40, 20, 30]}));

    // Square to A alone: the zone keeps that angle, and can still turn about A's normal.
    let id = tolerance_on(&mut s, plane, front.clone(), "perpendicularity", 0.1, &["A"]);
    let reply = zone(&mut s, json!({"frame": id}));
    assert_middle(&reply, [40.0, 0.0, 15.0], [0.0, -1.0, 0.0]);
    assert_eq!(reply["width_mm"], json!(0.1), "the whole width, exactly");
    assert_eq!((&reply["frame"], &reply["datums"]), (&json!(id), &json!(["A"])));
    assert_eq!((&reply["held"], &reply["free"]), (&json!(["angle"]), &json!(["turn", "position"])));
    let face = run(&mut s, "annotation.frame.inspect", json!({"frame": id}))["references"][0]["name"].clone();
    assert_eq!(reply["covers"], json!({"body": "Box", "face": face}));
    assert!(reply.get("why").is_none() && reply.get("angle_deg").is_none(), "{reply}");

    // B isn't parallel to A, so the two hold the turn too.
    let id = tolerance_on(&mut s, plane, front, "perpendicularity", 0.1, &["A", "B"]);
    let reply = zone(&mut s, json!({"frame": id}));
    assert_eq!((&reply["held"], &reply["free"], &reply["datums"]), (&json!(["direction"]), &json!(["position"]), &json!(["A", "B"])));

    // Parallel to A: a turn about A's normal changes nothing. Flatness: no datum holds anything.
    let id = tolerance_on(&mut s, plane, top.clone(), "parallelism", 0.05, &["A"]);
    let reply = zone(&mut s, json!({"frame": id}));
    assert_middle(&reply, [40.0, 20.0, 30.0], [0.0, 0.0, 1.0]);
    assert_eq!((&reply["held"], &reply["free"]), (&json!(["direction"]), &json!(["position"])));
    let id = tolerance_on(&mut s, plane, top, "flatness", 0.02, &[]);
    let reply = zone(&mut s, json!({"frame": id}));
    assert_middle(&reply, [40.0, 20.0, 30.0], [0.0, 0.0, 1.0]);
    assert_eq!((&reply["width_mm"], &reply["datums"]), (&json!(0.02), &json!([])));
    assert_eq!((&reply["held"], &reply["free"]), (&json!([]), &json!(["direction", "position"])));

    // A chamfer from (70, y, 30) to (80, y, 10): its middle is halfway, its normal (2, 0, 1)/√5, and
    // its angle to the bottom has the tangent 20/10.
    run(&mut s, "solid.chamfer", json!({"edges": [[80, 20, 30]], "distance": 10, "distance2": 20}));
    let slope = json!({"face": [75, 20, 20]});
    let id = tolerance_on(&mut s, plane, slope.clone(), "angularity", 0.1, &["A"]);
    let reply = zone(&mut s, json!({"frame": id}));
    let fifth = 5.0_f64.sqrt().recip();
    assert_middle(&reply, [75.0, 20.0, 20.0], [2.0 * fifth, 0.0, fifth]);
    assert!((reply["angle_deg"].as_f64().unwrap() - 63.434_948_822_922).abs() < 1e-9, "{reply}");
    assert_eq!((&reply["held"], &reply["free"]), (&json!(["angle"]), &json!(["turn", "position"])));
    let id = tolerance_on(&mut s, plane, slope, "angularity", 0.1, &["A", "B"]);
    let reply = zone(&mut s, json!({"frame": id}));
    assert_eq!((&reply["held"], &reply["free"]), (&json!(["direction"]), &json!(["position"])));
}

/// The 0° or 90° of a parallelism or perpendicularity is to the first datum. The box's top has the
/// normal Z, as its bottom (A) has, and its left side (B) has X: the top is at 0° to A and 90° to B.
#[test]
fn a_tolerance_zones_first_datum_decides_whether_its_type_fits() {
    let mut s = model_fixture();
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    datum_on(&mut s, plane, [40.0, 20.0, 0.0]); // A, the bottom
    datum_on(&mut s, plane, [0.0, 20.0, 15.0]); // B, the left side
    let cases: [(&str, [&str; 2], Option<&str>); 4] = [
        ("perpendicularity", ["A", "B"], Some("perpendicularity is for 90° to the first datum, and A is at 0°")),
        ("perpendicularity", ["B", "A"], None),
        ("parallelism", ["A", "B"], None),
        ("parallelism", ["B", "A"], Some("parallelism is for 0° to the first datum, and B is at 90°")),
    ];
    for (characteristic, datums, wrong) in cases {
        let id = tolerance_on(&mut s, plane, json!({"face": [40, 20, 30]}), characteristic, 0.1, &datums);
        let reply = zone(&mut s, json!({"frame": id}));
        if let Some(why) = wrong {
            assert_no_zone(&reply, "invalid", why);
            assert_eq!(reply["why"], why, "only the first datum's angle is named");
            continue;
        }
        // With A the zone is parallel to a datum, so its direction is held whichever comes first.
        assert_middle(&reply, [40.0, 20.0, 30.0], [0.0, 0.0, 1.0]);
        assert_eq!((&reply["held"], &reply["free"]), (&json!(["direction"]), &json!(["position"])), "{characteristic} {datums:?}");
    }
}

#[test]
fn a_placed_parts_tolerance_zone_is_where_that_placement_stands() {
    let mut s = Session::default();
    let made = run(&mut s, "component.create", json!({"name": "Plate"}));
    let (plate, first) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "body_name": "Plate"}));
    let plane = run(&mut s, "annotation.plane.add", json!({"component": plate, "on": {"view": "front"}}))["plane"].as_u64().unwrap();
    datum_on(&mut s, plane, [20.0, 10.0, 0.0]);
    let id = tolerance_on(&mut s, plane, json!({"face": [40, 10, 5]}), "perpendicularity", 0.1, &["A"]);
    run(&mut s, "component.activate", json!({"component": 0}));
    // The right side's middle in the part, where the first placement leaves it.
    assert_middle(&zone(&mut s, json!({"frame": id})), [40.0, 10.0, 5.0], [1.0, 0.0, 0.0]);

    // A third of a turn about (1, 1, 1) takes X to Y, Y to Z and Z to X, so (x, y, z) goes to
    // (z, x, y): the middle to (5, 40, 10), then on by (100, 200, 30).
    let copy = run(&mut s, "occurrence.copy", json!({"component": plate}))["occurrence"].as_u64().unwrap();
    let to = json!({"position": [100, 200, 30], "axis": [1, 1, 1], "angle": "120 deg"});
    run(&mut s, "occurrence.move", json!({"occurrence": copy, "to": to, "capture": true}));
    let reply = zone(&mut s, json!({"frame": id, "occurrence": [copy]}));
    assert_middle(&reply, [105.0, 240.0, 40.0], [0.0, 1.0, 0.0]);
    assert_eq!((&reply["width_mm"], &reply["covers"]["path"]), (&json!(0.1), &json!([copy])));
    assert_eq!((&reply["held"], &reply["free"]), (&json!(["angle"]), &json!(["turn", "position"])), "a placement turns the datum too");
    assert_middle(&zone(&mut s, json!({"frame": id, "occurrence": [first]})), [40.0, 10.0, 5.0], [1.0, 0.0, 0.0]);

    // A datum picked on the turned copy, B on the left side (its middle (0, 10, 5) is at
    // (105, 200, 40) there), is still parallel to the right side: both are read in one placement.
    let on_copy = json!({"face": {"point": [105, 200, 40], "path": [copy]}});
    run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": on_copy, "at": [0, -10]}));
    let across = tolerance_on(&mut s, plane, json!({"face": [40, 10, 5]}), "parallelism", 0.1, &["B"]);
    let reply = zone(&mut s, json!({"frame": across}));
    assert_middle(&reply, [40.0, 10.0, 5.0], [1.0, 0.0, 0.0]);
    assert_eq!((&reply["held"], &reply["free"]), (&json!(["direction"]), &json!(["position"])));
    assert_middle(&zone(&mut s, json!({"frame": across, "occurrence": [copy]})), [105.0, 240.0, 40.0], [0.0, 1.0, 0.0]);

    // Inside another component, 500 up: the part's own 1000 along X counts, until that placement
    // has a pose of its own for it (a flexible subassembly), 2000 along X.
    let sub = run(&mut s, "component.create", json!({"name": "Sub", "activate": false}));
    let (sub, outer) = (sub["component"].as_u64().unwrap(), sub["occurrence"].as_u64().unwrap());
    run(&mut s, "occurrence.move", json!({"occurrence": outer, "to": {"position": [0, 0, 500]}, "capture": true}));
    let inner = run(&mut s, "occurrence.copy", json!({"component": plate, "parent": sub}))["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence": inner, "to": {"position": [1000, 0, 0]}, "capture": true}));
    assert_middle(&zone(&mut s, json!({"frame": id, "occurrence": [outer, inner]})), [1040.0, 10.0, 505.0], [1.0, 0.0, 0.0]);
    let mut transform = solidcraft_doc::IDENTITY;
    transform[3][0] = 2000.0;
    s.doc_mut().assembly.poses = vec![solidcraft_doc::joints::PlacedPose { occurrence: outer, through: Vec::new(), inner, transform }];
    assert_middle(&zone(&mut s, json!({"frame": id, "occurrence": [outer, inner]})), [2040.0, 10.0, 505.0], [1.0, 0.0, 0.0]);

    // A path that places nothing, or another component, is the caller's mistake.
    assert!(refused(&mut s, "annotation.zone", json!({"frame": id, "occurrence": [99999]})).contains("not in the design"));
    assert!(refused(&mut s, "annotation.zone", json!({"frame": id, "occurrence": [outer]})).contains("places component"));
    assert!(refused(&mut s, "annotation.zone", json!({"frame": id, "occurrence": []})).contains("occurrence"));
}

#[test]
fn a_tolerance_zone_whose_face_or_datum_is_lost_gives_the_reason_and_no_zone() {
    // A notch in the top right corner, with its floor at z 20 and its wall at x 60.
    let mut s = model_fixture();
    run(&mut s, "solid.box", json!({"corner": [60, -1, 20], "length": 21, "width": 42, "height": 11, "operation": "cut", "name": "Notch"}));
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    let a = datum_on(&mut s, plane, [40.0, 20.0, 0.0]);
    datum_on(&mut s, plane, [60.0, 20.0, 25.0]); // B, the notch's wall
    let floor = tolerance_on(&mut s, plane, json!({"face": [70, 20, 20]}), "parallelism", 0.1, &["A"]);
    let top = tolerance_on(&mut s, plane, json!({"face": [30, 20, 30]}), "perpendicularity", 0.1, &["B"]);
    let front = tolerance_on(&mut s, plane, json!({"face": [5, 0, 5]}), "perpendicularity", 0.1, &["A"]);
    assert_middle(&zone(&mut s, json!({"frame": floor})), [70.0, 20.0, 20.0], [0.0, 0.0, 1.0]);
    assert_middle(&zone(&mut s, json!({"frame": top})), [30.0, 20.0, 30.0], [0.0, 0.0, 1.0]);

    run(&mut s, "timeline.suppress", json!({"feature": "Notch", "suppressed": true}));
    assert_no_zone(&zone(&mut s, json!({"frame": floor})), "suppressed", "the frame's face");
    assert_no_zone(&zone(&mut s, json!({"frame": top})), "suppressed", "datum B");
    run(&mut s, "timeline.suppress", json!({"feature": "Notch", "suppressed": false}));
    assert_eq!(zone(&mut s, json!({"frame": floor}))["status"], "ok");

    run(&mut s, "timeline.delete", json!({"feature": "Notch"}));
    assert_no_zone(&zone(&mut s, json!({"frame": floor})), "lost", "the frame's face");
    assert_no_zone(&zone(&mut s, json!({"frame": top})), "lost", "datum B");
    assert_eq!(zone(&mut s, json!({"frame": front}))["status"], "ok", "datum A is still there");
    run(&mut s, "annotation.datum.delete", json!({"datum": a}));
    let reply = zone(&mut s, json!({"frame": front}));
    assert_no_zone(&reply, "lost", "lettered A");
    assert_eq!(reply["datums"], json!(["A"]), "the letter the frame still names");
}

#[test]
fn a_tolerance_that_gives_no_zone_says_whether_it_is_wrong_or_not_described_yet() {
    let mut s = model_fixture();
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    datum_on(&mut s, plane, [40.0, 20.0, 0.0]); // A, the bottom
    datum_on(&mut s, plane, [46.0, 20.0, 15.0]); // B, the hole's wall
    datum_on(&mut s, plane, [0.0, 20.0, 15.0]); // C, the left side
    let (bottom, front) = (json!({"face": [40, 20, 0]}), json!({"face": [5, 0, 5]}));
    let (top, wall) = (json!({"face": [40, 20, 30]}), json!({"face": [46, 20, 15]}));
    let cases: [(&Value, &str, &[&str], &str, &str); 9] = [
        (&top, "surface_profile", &["A"], "not_yet", "of this type"),
        (&wall, "cylindricity", &[], "not_yet", "of this type"),
        (&wall, "parallelism", &["A"], "not_yet", "isn't flat"),
        (&front, "perpendicularity", &["B"], "not_yet", "datum B isn't a flat face"),
        (&wall, "flatness", &[], "invalid", "flatness is for a flat face"),
        (&bottom, "parallelism", &["A"], "invalid", "its own datum"),
        // The top is parallel to A, and the front square to it.
        (&top, "perpendicularity", &["A"], "invalid", "A is at 0°"),
        (&front, "parallelism", &["A"], "invalid", "A is at 90°"),
        (&front, "parallelism", &["A", "C"], "invalid", "to the first datum, and A is at 90°"),
    ];
    for (controls, characteristic, datums, status, why) in cases {
        let id = tolerance_on(&mut s, plane, controls.clone(), characteristic, 0.1, datums);
        assert_no_zone(&zone(&mut s, json!({"frame": id})), status, why);
    }

    // On an edge and on a size dimension: not one flat face.
    let edge = tolerance_on(&mut s, plane, json!({"edge": {"edge": [40, 0, 30]}}), "perpendicularity", 0.1, &["A"]);
    assert_no_zone(&zone(&mut s, json!({"frame": edge})), "not_yet", "on an edge");
    let height = json!([{"vertex": [0, 0, 0], "body": "Box"}, {"vertex": [0, 0, 30], "body": "Box"}]);
    run(&mut s, "sketch.dimension", json!({"sketch": plane, "entities": height, "type": "vertical", "text_at": [-20, 15]}));
    let size = s.doc.annotations.planes[0].sketch.constraints.iter().find(|c| c.kind.is_dimension()).unwrap().id.clone();
    let middle = tolerance_on(&mut s, plane, json!({"dimension": size}), "perpendicularity", 0.1, &["C"]);
    assert_no_zone(&zone(&mut s, json!({"frame": middle})), "not_yet", "middle plane");

    // A datum the part may shift on, then a letter two datum features share.
    let id = tolerance_on(&mut s, plane, front, "perpendicularity", 0.1, &["A"]);
    run(&mut s, "annotation.frame.edit", json!({"frame": id, "set": {"datums": [{"letters": "A", "material": "maximum"}]}}));
    assert_no_zone(&zone(&mut s, json!({"frame": id})), "not_yet", "material modifier");
    s.doc_mut().annotations.planes[0].datums[2].letters = "A".into();
    assert_no_zone(&zone(&mut s, json!({"frame": id})), "ambiguous", "two datum features");
    // An angularity that lost its datum has nothing to be at an angle to.
    let frame = s.doc_mut().annotations.planes[0].frames.iter_mut().find(|f| f.id == id).unwrap();
    (frame.characteristic, frame.datums) = (solidcraft_geom::gdt::Characteristic::Angularity, Vec::new());
    assert_no_zone(&zone(&mut s, json!({"frame": id})), "invalid", "requires a datum");

    assert!(refused(&mut s, "annotation.zone", json!({"frame": 99999})).contains("no feature control frame"));
    assert!(refused(&mut s, "annotation.zone", json!({"frame": id, "sheet": 1})).contains("sheet"));
}

/// `annotation.zone.check` (#36630) of `points` against the frame `id`.
fn check_points(s: &mut Session, id: u64, points: &[[f64; 3]]) -> Value {
    read_only(s, "annotation.zone.check", json!({"frame": id, "points": points}))
}

/// `n` by `n` points at the shares `(s, t)` of a face's sides, from 0 to 1.
fn grid(n: usize, at: impl Fn(f64, f64) -> [f64; 3]) -> Vec<[f64; 3]> {
    let share = |i: usize| i as f64 / (n - 1) as f64;
    (0..n * n).map(|i| at(share(i % n), share(i / n))).collect()
}

/// The verdict, and the width of the narrowest zone to a billionth of a mm.
fn assert_width(checked: &Value, verdict: &str, width: f64) {
    assert_eq!(checked["verdict"], verdict, "{checked}");
    let got = checked["width_mm"].as_f64().unwrap();
    assert!((got - width).abs() < 1e-9, "{got}, not {width}: {checked}");
    assert!(checked.get("width_at_least_mm").is_none(), "the search is done: {checked}");
    assert_eq!(checked.get("reason").is_some(), verdict == "undecided", "{checked}");
}

/// No verdict, for `reason`, with `why` in its words, and no width that means nothing.
fn assert_undecided(checked: &Value, reason: &str, why: &str) {
    assert_eq!((checked["verdict"].as_str(), checked["reason"].as_str()), (Some("undecided"), Some(reason)), "{checked}");
    assert!(checked["why"].as_str().is_some_and(|w| w.contains(why)), "{checked}");
    for key in ["width_mm", "middle"] {
        assert!(checked.get(key).is_none(), "{key} is a guess: {checked}");
    }
    assert_eq!(checked["worst"], json!([]), "{checked}");
}

/// The box's top, 80 by 40 at z 30, twisted: 0.08 s t up at the shares s and t of its sides. Its
/// corners are at 0, 0, 0 and 0.08. Level with A, the bottom, they need 0.08. Free to lean by 0.04
/// along each side, the zone leaves 0.08 (s - 1/2)(t - 1/2) of the twist, ±0.02 at the most, times
/// 1/√(1 + (0.04/80)² + (0.04/40)²) for the lean.
#[test]
fn measured_points_fit_when_the_narrowest_zone_the_datums_allow_is_within_the_tolerance() {
    let mut s = model_fixture();
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    datum_on(&mut s, plane, [40.0, 20.0, 0.0]); // A, the bottom
    let top = json!({"face": [40, 20, 30]});
    let twisted = |s: f64, t: f64| [80.0 * s, 40.0 * t, 30.0 + 0.08 * s * t];
    let (all, corners) = (grid(5, twisted), grid(2, twisted));
    let leaning = 0.04 / 1.000_001_25_f64.sqrt();

    // The limit itself is within the tolerance.
    let level = tolerance_on(&mut s, plane, top.clone(), "parallelism", 0.08, &["A"]);
    let checked = check_points(&mut s, level, &all);
    assert_width(&checked, "fits", 0.08);
    assert_eq!((&checked["datums"], &checked["held"], &checked["free"]), (&json!(["A"]), &json!(["direction"]), &json!(["position"])));
    assert_eq!((&checked["tolerance_mm"], &checked["points"]), (&json!(0.08), &json!(25)));
    assert_eq!(checked["coverage"], json!({"parts": 9, "measured": 9, "empty": []}));
    let middle: Vec<f64> = serde_json::from_value(checked["middle"]["point"].clone()).unwrap();
    assert!((middle[0] - 40.0).abs() + (middle[1] - 20.0).abs() + (middle[2] - 30.04).abs() < 1e-9, "{checked}");
    assert_eq!(checked["middle"]["normal"], json!([0.0, 0.0, 1.0]));
    // Point 24, the far corner, is as far above the middle as the nine at s = 0 or t = 0 are below.
    let worst = checked["worst"].as_array().unwrap();
    assert_eq!(worst.len(), 10);
    for point in worst {
        let expected = if point["index"] == 24 { 0.04 } else { -0.04 };
        assert!((point["deviation_mm"].as_f64().unwrap() - expected).abs() < 1e-9, "{checked}");
    }
    assert!(worst.iter().any(|p| p["index"] == 24 && p["point"] == json!([80.0, 40.0, 30.08])), "{checked}");
    let tighter = tolerance_on(&mut s, plane, top.clone(), "parallelism", 0.079, &["A"]);
    assert_width(&check_points(&mut s, tighter, &all), "does_not_fit", 0.08);

    let flat = tolerance_on(&mut s, plane, top.clone(), "flatness", 0.04, &[]);
    let checked = check_points(&mut s, flat, &all);
    assert_width(&checked, "fits", leaning);
    assert_eq!((&checked["held"], &checked["free"]), (&json!([]), &json!(["direction", "position"])));
    let tighter = tolerance_on(&mut s, plane, top.clone(), "flatness", 0.039, &[]);
    assert_width(&check_points(&mut s, tighter, &all), "does_not_fit", leaning);

    // The four corners alone need the same, but say nothing about the five other parts, whether
    // they are within the tolerance or not.
    for (id, width) in [(level, 0.08), (flat, leaning), (tighter, leaning)] {
        let checked = check_points(&mut s, id, &corners);
        assert_width(&checked, "undecided", width);
        assert_eq!(checked["reason"], "missing_sector");
        assert_eq!((&checked["coverage"]["parts"], &checked["coverage"]["measured"]), (&json!(9), &json!(4)));
        let empty: Vec<[f64; 3]> = serde_json::from_value(checked["coverage"]["empty"].clone()).unwrap();
        assert_eq!(empty.len(), 5);
        // Measured there too, nothing is missing.
        let places = corners.iter().copied().chain(empty.iter().map(|p| twisted(p[0] / 80.0, p[1] / 40.0))).collect::<Vec<_>>();
        assert_eq!(check_points(&mut s, id, &places)["coverage"]["measured"], json!(9));
    }

    // Points up to u off can make the width wrong by 2 u: 0.04 is 0.032 to 0.048 with 0.004, and
    // 0.028 to 0.052 with 0.006.
    let (wide, narrow) = (tolerance_on(&mut s, plane, top.clone(), "flatness", 0.05, &[]), tolerance_on(&mut s, plane, top, "flatness", 0.03, &[]));
    for (id, uncertainty, verdict) in
        [(wide, 0.004, "fits"), (wide, 0.006, "undecided"), (narrow, 0.004, "does_not_fit"), (narrow, 0.006, "undecided")]
    {
        let checked = read_only(&mut s, "annotation.zone.check", json!({"frame": id, "points": all, "point_uncertainty_mm": uncertainty}));
        assert_width(&checked, verdict, leaning);
        assert_eq!(checked["point_uncertainty_mm"], json!(uncertainty));
        if verdict == "undecided" {
            assert_eq!(checked["reason"], "uncertainty", "{checked}");
        }
    }
}

/// The front, 80 by 30 with the hole in it, leans by 0.06 up its height and is turned by 0.1 along
/// its length. A alone, the bottom, leaves the turn free, and what is left of the lean is seen from
/// above between two lines that rise 0.1 in 80. With B, the left side, neither is free.
#[test]
fn measured_points_are_checked_with_what_the_datums_hold_and_no_more() {
    let mut s = model_fixture();
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    datum_on(&mut s, plane, [40.0, 20.0, 0.0]); // A, the bottom
    datum_on(&mut s, plane, [0.0, 20.0, 15.0]); // B, the left side
    let front = json!({"face": [5, 0, 5]});
    let points = grid(6, |s, t| [80.0 * s, 0.1 * s + 0.06 * t, 30.0 * t]);
    let turning = 0.06 * 80.0 / (80.0_f64 * 80.0 + 0.1 * 0.1).sqrt();
    for (characteristic, datums, width) in
        [("flatness", &[][..], 0.0), ("perpendicularity", &["A"][..], turning), ("perpendicularity", &["A", "B"][..], 0.16)]
    {
        let id = tolerance_on(&mut s, plane, front.clone(), characteristic, 0.1, datums);
        let checked = check_points(&mut s, id, &points);
        assert_width(&checked, if width > 0.1 { "does_not_fit" } else { "fits" }, width);
        // The hole is inside the middle part, which the face still reaches around it.
        assert_eq!(checked["coverage"]["parts"], json!(9));
        let around: Vec<[f64; 3]> = points.iter().copied().filter(|p| (p[0] - 40.0).abs() > 10.0 || (p[2] - 15.0).abs() > 4.0).collect();
        let checked = check_points(&mut s, id, &around);
        assert_eq!((checked["reason"].as_str(), &checked["coverage"]["measured"]), (Some("missing_sector"), &json!(8)), "{checked}");
        let empty: [f64; 3] = serde_json::from_value(checked["coverage"]["empty"][0].clone()).unwrap();
        assert!((empty[0] - 40.0).det_hypot(empty[2] - 15.0) > 6.0 && empty[1].abs() < 1e-9, "a place on the face, not in the hole: {checked}");
        // A point in the hole's middle is 6 from the face.
        let in_hole: Vec<[f64; 3]> = points.iter().copied().chain([[40.0, 0.0, 15.0]]).collect();
        assert_undecided(&check_points(&mut s, id, &in_hole), "off_the_face", "1 of 37 points are more than 1 mm from the face, point 36");
    }

    // A chamfer from (70, y, 30) to (80, y, 10), 0.05 out at its top and 0.05 in at its foot: flat,
    // and at the wrong angle to A, which no turn about A's normal takes out.
    run(&mut s, "solid.chamfer", json!({"edges": [[80, 20, 30]], "distance": 10, "distance2": 20}));
    let fifth = 5.0_f64.sqrt().recip();
    let slope = grid(6, |s, t| {
        let out = 0.05 - 0.1 * s;
        [70.0 + 10.0 * s + 2.0 * fifth * out, 40.0 * t, 30.0 - 20.0 * s + fifth * out]
    });
    for (characteristic, datums, width) in [("flatness", &[][..], 0.0), ("angularity", &["A"][..], 0.1), ("angularity", &["A", "B"][..], 0.1)] {
        let id = tolerance_on(&mut s, plane, json!({"face": [75, 20, 20]}), characteristic, 0.08, datums);
        let checked = check_points(&mut s, id, &slope);
        assert_width(&checked, if width > 0.0 { "does_not_fit" } else { "fits" }, width);
    }
}

/// The same part and points in two placements: a copy turned a third about (1, 1, 1), which takes
/// (x, y, z) to (z, x, y), and moved.
#[test]
fn measured_points_are_checked_on_the_placement_they_were_measured_on() {
    let mut s = Session::default();
    let made = run(&mut s, "component.create", json!({"name": "Plate"}));
    let (plate, first) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "body_name": "Plate"}));
    let plane = run(&mut s, "annotation.plane.add", json!({"component": plate, "on": {"view": "front"}}))["plane"].as_u64().unwrap();
    datum_on(&mut s, plane, [20.0, 10.0, 0.0]); // A, the bottom
    let side = json!({"face": [40, 10, 5]});
    let square = tolerance_on(&mut s, plane, side.clone(), "perpendicularity", 0.05, &["A"]);
    let flat = tolerance_on(&mut s, plane, side, "flatness", 0.02, &[]);
    run(&mut s, "component.activate", json!({"component": 0}));
    let copy = run(&mut s, "occurrence.copy", json!({"component": plate}))["occurrence"].as_u64().unwrap();
    let to = json!({"position": [100, 200, 30], "axis": [1, 1, 1], "angle": "120 deg"});
    run(&mut s, "occurrence.move", json!({"occurrence": copy, "to": to, "capture": true}));

    // The right side, x = 40, a little rough, leaning and turned.
    let here = grid(7, |s, t| [40.0 + 0.03 * s + 0.02 * t + 0.01 * (7.0 * s * t).fract(), 20.0 * s, 10.0 * t]);
    let there: Vec<[f64; 3]> = here.iter().map(|p| [p[2] + 100.0, p[0] + 200.0, p[1] + 30.0]).collect();
    for id in [square, flat] {
        let mut on = |occurrence: u64, points: &[[f64; 3]]| {
            read_only(&mut s, "annotation.zone.check", json!({"frame": id, "occurrence": [occurrence], "points": points}))
        };
        let (at_first, at_copy) = (on(first, &here), on(copy, &there));
        assert!(at_first["width_mm"].as_f64().unwrap() > 0.005, "{at_first}");
        assert_width(&at_copy, at_first["verdict"].as_str().unwrap(), at_first["width_mm"].as_f64().unwrap());
        assert_eq!(at_copy["coverage"]["measured"], json!(9));
        // Each set is nowhere near the other placement's face.
        assert_undecided(&on(first, &there), "off_the_face", "49 of 49");
        assert_undecided(&on(copy, &here), "off_the_face", "49 of 49");
        assert_eq!(check_points(&mut s, id, &here), at_first, "the frame's own placement when none is asked for");
    }
}

/// The end of a tube, a rim 0.5 wide and 100 across. It runs through all the parts of its box but
/// the middle one: the four at its sides, up to 19.5° each way, and the four at the corners.
#[test]
fn a_thin_rim_needs_measured_points_all_the_way_round() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 50, "height": 10, "body_name": "Tube"}));
    run(&mut s, "solid.cylinder", json!({"radius": 49.5, "height": 12, "base": [0, 0, -1], "operation": "cut", "targets": ["Tube"]}));
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    let id = tolerance_on(&mut s, plane, json!({"face": [49.75, 0, 10]}), "flatness", 0.05, &[]);
    let round: Vec<[f64; 3]> = (0..24)
        .map(|i| f64::from(i) * 15.0_f64.to_radians())
        .map(|turn| [49.75 * turn.det_cos(), 49.75 * turn.det_sin(), 10.0 + 0.01 * (2.0 * turn).det_cos()])
        .collect();
    let checked = check_points(&mut s, id, &round);
    assert_width(&checked, "fits", 0.02);
    assert_eq!(checked["coverage"], json!({"parts": 8, "measured": 8, "empty": []}));
    // Without 30° to 60°, the one corner has none.
    let gap: Vec<[f64; 3]> = round.iter().enumerate().filter(|(i, _)| !(2..=4).contains(i)).map(|(_, p)| *p).collect();
    let checked = check_points(&mut s, id, &gap);
    assert_eq!((checked["reason"].as_str(), &checked["coverage"]["measured"]), (Some("missing_sector"), &json!(7)), "{checked}");
    let [x, y, z]: [f64; 3] = serde_json::from_value(checked["coverage"]["empty"][0].clone()).unwrap();
    assert!(
        (49.6..49.9).contains(&x.det_hypot(y)) && x > 17.0 && y > 17.0 && (z - 10.0).abs() < 1e-9,
        "on the rim there, clear of its edges: {checked}"
    );
}

/// A 90 by 90 plate cut open in the middle, with a peg 3 by 3 left in one corner of its middle part,
/// 30 to 60 each way. That part's own middle is nearer to the edge of the part above it, at y 60.
#[test]
fn a_face_that_only_pokes_into_a_part_needs_a_measured_point_there() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 90, "width": 90, "height": 10, "body_name": "Plate"}));
    for (corner, length, width) in [([25, 25, -1], 40, 32), ([25, 56, -1], 32, 4)] {
        run(&mut s, "solid.box", json!({"corner": corner, "length": length, "width": width, "height": 12, "operation": "cut"}));
    }
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    let id = tolerance_on(&mut s, plane, json!({"face": [10, 10, 10]}), "flatness", 0.05, &[]);
    let opened = |c: f64| (25.0..60.0).contains(&c);
    let mut points: Vec<[f64; 3]> = grid(6, |s, t| [90.0 * s, 90.0 * t, 10.0]).into_iter().filter(|p| !(opened(p[0]) && opened(p[1]))).collect();
    let checked = check_points(&mut s, id, &points);
    assert_width(&checked, "undecided", 0.0);
    assert_eq!((&checked["points"], &checked["reason"]), (&json!(32), &json!("missing_sector")));
    assert_eq!((&checked["coverage"]["parts"], &checked["coverage"]["measured"]), (&json!(9), &json!(8)));
    let place: [f64; 3] = serde_json::from_value(checked["coverage"]["empty"][0].clone()).unwrap();
    assert!(place[..2].iter().all(|c| (57.0..60.0).contains(c)), "on the peg: {checked}");
    points.push(place);
    assert_width(&check_points(&mut s, id, &points), "fits", 0.0);
}

#[test]
fn measured_points_that_decide_nothing_say_why() {
    let mut s = model_fixture();
    run(&mut s, "solid.box", json!({"corner": [60, -1, 20], "length": 21, "width": 42, "height": 11, "operation": "cut", "name": "Notch"}));
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    datum_on(&mut s, plane, [40.0, 20.0, 0.0]); // A, the bottom
    datum_on(&mut s, plane, [60.0, 20.0, 25.0]); // B, the notch's wall
    // The top is 60 by 40 beside the notch.
    let top = json!({"face": [30, 20, 30]});
    let flat = tolerance_on(&mut s, plane, top.clone(), "flatness", 0.05, &[]);
    let level = tolerance_on(&mut s, plane, top.clone(), "parallelism", 0.05, &["A"]);
    let square = tolerance_on(&mut s, plane, top.clone(), "perpendicularity", 0.05, &["B"]);
    let profile = tolerance_on(&mut s, plane, top, "surface_profile", 0.05, &["A"]);
    let good = grid(5, |s, t| [60.0 * s, 40.0 * t, 30.0]);
    for id in [flat, level, square] {
        assert_width(&check_points(&mut s, id, &good), "fits", 0.0);
        for few in 0..4 {
            assert_undecided(&check_points(&mut s, id, &good[..few]), "too_few_points", "at least 4 points");
        }
        // In inches, and one point 1.5 up. The limit is 1 mm, more than ten times the tolerance.
        let inches: Vec<[f64; 3]> = good.iter().map(|p| p.map(|c| c / 25.4)).collect();
        assert_undecided(&check_points(&mut s, id, &inches), "off_the_face", "25 of 25 points");
        let mut one_up = good.clone();
        one_up[7][2] += 1.5;
        assert_undecided(&check_points(&mut s, id, &one_up), "off_the_face", "point 7 the farthest at 1.5 mm");
    }
    // Points on a line fix no plane, and a strip 0.01 wide with points 0.5 up and down is narrowest
    // on its side.
    let line: Vec<[f64; 3]> = (0..9).map(|i| [6.0 * f64::from(i), 20.0, 30.0]).collect();
    assert_undecided(&check_points(&mut s, flat, &line), "too_few_points", "on one line");
    let strip: Vec<[f64; 3]> = (0..9).map(|i| [6.0 * f64::from(i), 20.0 + 0.01 * f64::from(i % 2), 30.0 + 0.5 * f64::from(i % 3 - 1)]).collect();
    assert_undecided(&check_points(&mut s, flat, &strip), "not_along_the_face", "too narrow a strip");

    // No zone to check against: the reason `annotation.zone` gives.
    assert_undecided(&check_points(&mut s, profile, &good), "not_yet", "of this type");
    run(&mut s, "timeline.suppress", json!({"feature": "Notch", "suppressed": true}));
    assert_undecided(&check_points(&mut s, square, &good), "suppressed", "datum B");
    run(&mut s, "timeline.delete", json!({"feature": "Notch"}));
    assert_undecided(&check_points(&mut s, square, &good), "lost", "datum B");

    for (params, why) in [
        (json!({"frame": 99999, "points": good}), "no feature control frame"),
        (json!({"frame": flat}), "points"),
        (json!({"frame": flat, "points": [[1, 2]]}), "point 0"),
        (json!({"frame": flat, "points": [[1, 2, 3], [1, 2, 2e6]]}), "point 1"),
        (json!({"frame": flat, "points": good, "point_uncertainty_mm": -0.1}), "from 0 to 1000"),
        (json!({"frame": flat, "points": good, "occurrence": [99999]}), "not in the design"),
        (json!({"frame": flat, "points": good, "tolerance": 1}), "tolerance"),
    ] {
        let refusal = refused(&mut s, "annotation.zone.check", params);
        assert!(refusal.contains(why), "{refusal}");
    }
    // Stopped, it gives no answer at all.
    let stop = solidcraft_kernel::Stop::new();
    stop.stop();
    let stopped = stop.within(|| s.execute("annotation.zone.check", &json!({"frame": flat, "points": good})));
    assert!(matches!(stopped, Err(crate::EngineError::Cancelled(_))), "{stopped:?}");
}

#[test]
fn a_sketch_dimension_carries_a_tolerance_typed_once() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
    let made =
        run(&mut s, "sketch.dimension", json!({"entities": ["c1"], "type": "diameter", "value": 10, "tolerance": {"plus": 0.05, "minus": 0.05}}));
    assert!(made["param"].is_string(), "{made}");
    let sketch = s.doc.features.iter().find_map(|f| match &f.kind {
        solidcraft_doc::FeatureKind::Sketch { sketch, .. } => Some(sketch.clone()),
        _ => None,
    });
    let c = sketch.unwrap().constraints.into_iter().find(|c| c.kind.is_dimension()).unwrap();
    assert_eq!(c.tolerance, Some(solidcraft_sketch::DimensionTolerance::PlusMinus { plus: 0.05, minus: 0.05 }));
    // Set without typing the value again: a fit, then exact, which takes none.
    let fit = run(&mut s, "sketch.dimension_tolerance", json!({"dimension": c.id, "tolerance": {"fit": "H7"}}));
    assert_eq!((fit["tolerance"]["fit"].as_str(), fit["changed"].as_bool()), (Some("H7"), Some(true)));
    assert!(refused(&mut s, "sketch.dimension_tolerance", json!({"dimension": c.id, "role": "exact"})).contains("no tolerance"));
    let exact = run(&mut s, "sketch.dimension_tolerance", json!({"dimension": c.id, "tolerance": null, "role": "exact"}));
    assert_eq!((exact["role"].as_str(), exact["tolerance"].is_null()), (Some("exact"), true));
    assert!(refused(&mut s, "sketch.dimension_tolerance", json!({"dimension": "nope", "tolerance": null})).contains("no dimension"));
}

#[test]
fn a_plane_dimension_is_a_driven_sketch_dimension_and_a_position_frame_goes_on_its_size() {
    // RFC 0025's S1a plate: datums A, B and C, a ⌀12 ±0.05 hole dimension on the Front plane, and
    // a position of the hole ⌀0.1 Ⓜ | A | B | C on that dimension.
    let mut s = model_fixture();
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    for at in [[40.0, 20.0, 0.0], [0.0, 20.0, 15.0], [40.0, 40.0, 25.0]] {
        run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"face": at}, "at": [0, -10]}));
    }
    // The plane's id is a sketch id: the sketch Dimension projects the hole's rim and measures it.
    let made = run(
        &mut s,
        "sketch.dimension",
        json!({"sketch": plane, "entities": [{"edge": [46, 0, 15], "body": "Box"}], "type": "diameter", "text_at": [60, 30], "tolerance": {"plus": 0.05, "minus": 0.05}}),
    );
    assert_eq!(made["driven"], true, "a plane dimension measures and never drives: {made}");
    assert!((made["measured"].as_f64().unwrap() - 12.0).abs() < 1e-6, "{made}");
    assert!(s.doc.params.iter().all(|p| p.name != made["param"].as_str().unwrap_or("-")), "no parameter: {made}");
    assert!(
        refused(
            &mut s,
            "sketch.dimension",
            json!({"sketch": plane, "entities": [{"edge": [46, 0, 15], "body": "Box"}], "type": "diameter", "value": 13})
        )
        .contains("annotation plane")
    );
    let dims = run(&mut s, "annotation.list", json!({"kind": "dimension"}));
    let dim = &dims["items"][0];
    assert_eq!((dim["text"].as_str(), dim["status"].as_str()), (Some("Ø12 ±0.05"), Some("ok")), "{dims}");
    assert_eq!(dim["references"][0]["kind"], "edge", "{dims}");
    let constraint = dim["id"].as_str().unwrap().to_owned();
    let frame = run(
        &mut s,
        "annotation.frame.add",
        json!({"plane": plane, "controls": {"dimension": constraint}, "at": [60, 40], "characteristic": "position", "tolerance_mm": 0.1,
               "diameter": true, "material": "maximum", "datums": [{"letters": "A"}, {"letters": "B"}, {"letters": "C"}]}),
    );
    assert_eq!(frame["text"], "⌖ | ⌀0.1Ⓜ | A | B | C", "{frame}");
    assert_eq!(frame["status"], "ok");
    // Saved and opened again; then the hole goes: the dimension and its frame are kept, lost.
    let reopened: solidcraft_doc::Document = serde_json::from_str(&serde_json::to_string(&*s.doc).unwrap()).unwrap();
    assert_eq!(reopened.annotations, s.doc.annotations);
    run(&mut s, "timeline.delete", json!({"feature": "Hole"}));
    let dims = run(&mut s, "annotation.list", json!({"kind": "dimension"}));
    assert_eq!(dims["items"][0]["status"], "lost", "{dims}");
    assert_eq!(s.doc.annotations.planes[0].frames.len(), 1);
    // The frame on that dimension is lost with it (its own record names only the dimension).
    let inspected = run(&mut s, "annotation.frame.inspect", json!({"frame": frame["id"]}));
    assert_eq!(inspected["status"], "lost", "{inspected}");
    assert!(inspected["attention"].to_string().contains("dimension measures is gone"), "{inspected}");
    // Every step is one undo: the delete, the frame, the dimension, three datums, the plane.
    for _ in 0..7 {
        run(&mut s, "edit.undo", json!({}));
    }
    assert!(s.doc.annotations.planes.is_empty());
}

/// RFC 0025 S3: `file.export_step {pmi: true}` writes the datums and frames as AP242 semantic PMI
/// on the faces and edges they control (the hole's position on its Ø dimension's cylinder, datum D
/// on an edge's `EDGE_CURVE`), and the file still imports as the same box.
#[test]
fn step_export_with_pmi_writes_datums_and_frames_on_their_faces_and_lists_the_rest() {
    let mut s = model_fixture();
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    for at in [[40.0, 20.0, 0.0], [0.0, 20.0, 15.0], [40.0, 40.0, 25.0]] {
        run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"face": at}, "at": [0, -10]}));
    }
    run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"edge": {"edge": [20, 0, 30]}}, "at": [20, 40]}));
    let made = run(
        &mut s,
        "sketch.dimension",
        json!({"sketch": plane, "entities": [{"edge": [46, 0, 15], "body": "Box"}], "type": "diameter", "text_at": [60, 30]}),
    );
    let constraint = run(&mut s, "annotation.list", json!({"kind": "dimension"}))["items"][0]["id"].as_str().unwrap().to_owned();
    assert!(made["driven"].as_bool().unwrap_or(false), "{made}");
    run(
        &mut s,
        "annotation.frame.add",
        json!({"plane": plane, "controls": {"dimension": constraint}, "at": [60, 40], "characteristic": "position", "tolerance_mm": 0.1,
               "diameter": true, "material": "maximum", "datums": [{"letters": "A"}, {"letters": "B"}, {"letters": "C"}]}),
    );
    run(
        &mut s,
        "annotation.frame.add",
        json!({"plane": plane, "controls": {"face": [40, 20, 0]}, "at": [0, -20], "characteristic": "flatness", "tolerance_mm": 0.05}),
    );
    let dir = std::env::temp_dir().join(format!("solidcraft-pmi-export-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Box.step");
    let reply = run(&mut s, "file.export_step", json!({"path": path.to_string_lossy(), "pmi": true}));
    assert_eq!(
        (reply["pmi"]["datums"].as_u64(), reply["pmi"]["tolerances"].as_u64(), reply["pmi"]["dimensions"].as_u64()),
        (Some(4), Some(2), Some(1)),
        "{reply}"
    );
    assert!(reply["pmi"].get("not_written").is_none(), "nothing is left out: {reply}");
    let text = std::fs::read_to_string(&path).unwrap();
    for (entity, count) in
        [("DATUM(", 4), ("DATUM_FEATURE(", 4), ("FLATNESS_TOLERANCE(", 1), ("POSITION_TOLERANCE(", 1), ("DATUM_SYSTEM(", 1), ("TOLERANCE_ZONE(", 1)]
    {
        assert_eq!(text.matches(entity).count(), count, "{entity}\n{text}");
    }
    assert!(text.contains("GEOMETRIC_TOLERANCE_WITH_MODIFIERS((.MAXIMUM_MATERIAL_REQUIREMENT.))"), "{text}");
    let ex = solidcraft_kernel::step_import(&text).unwrap();
    assert_eq!(ex.bodies.len(), 1);
    // Without `pmi` the file has none, as before.
    let plain = dir.join("Plain.step");
    run(&mut s, "file.export_step", json!({"path": plain.to_string_lossy()}));
    let plain_text = std::fs::read_to_string(&plain).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(!plain_text.contains("DATUM"));
    assert!(refused(&mut s, "file.export_step", json!({"path": plain.to_string_lossy(), "pmi": "yes"})).contains("`pmi` must be true or false"));
}

/// #34415: a STEP export with PMI writes no notes (they are personal documentation, not PMI),
/// and its reply says how many it left out, one `not_written` line, so a manufacturing
/// instruction kept as a note is never dropped unseen. Before the fix the reply had no
/// `not_written` at all: nothing in the export looked at the design's notes.
#[test]
fn step_export_with_pmi_lists_the_notes_it_leaves_out() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10}));
    let dir = std::env::temp_dir().join(format!("solidcraft-pmi-notes-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Noted.step");
    // No notes: nothing is left out, as before.
    let reply = run(&mut s, "file.export_step", json!({"path": path.to_string_lossy(), "pmi": true}));
    assert!(reply["pmi"].get("not_written").is_none(), "{reply}");
    run(&mut s, "note.add", json!({"text": "Ream after plating", "anchor": [10, 5, 10]}));
    let reply = run(&mut s, "file.export_step", json!({"path": path.to_string_lossy(), "pmi": true}));
    assert_eq!(reply["pmi"]["not_written"], json!(["1 note: notes are not written to STEP"]), "{reply}");
    assert!(!std::fs::read_to_string(&path).unwrap().contains("Ream after plating"));
    run(&mut s, "note.add", json!({"text": "Deburr", "anchor": [0, 0, 10], "hidden": true}));
    let reply = run(&mut s, "file.export_step", json!({"path": path.to_string_lossy(), "pmi": true}));
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(reply["pmi"]["not_written"], json!(["2 notes: notes are not written to STEP"]), "{reply}");
}

/// RFC 0025 S4: export with PMI, insert the file with `pmi: true`, export again: the datums
/// (on faces and an edge) and the frames come back on the imported faces and edges, with their
/// letters, characteristics, zones, modifiers and datums, every reference found; the second
/// export writes the same datums and tolerances. Dimensions are listed as not brought in yet.
#[test]
fn step_insert_with_pmi_brings_the_datums_and_frames_an_export_wrote_back_in() {
    let mut s = model_fixture();
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    for at in [[40.0, 20.0, 0.0], [0.0, 20.0, 15.0], [40.0, 40.0, 25.0]] {
        run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"face": at}, "at": [0, -10]}));
    }
    run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"edge": {"edge": [20, 0, 30]}}, "at": [20, 40]}));
    run(
        &mut s,
        "annotation.frame.add",
        json!({"plane": plane, "controls": {"face": [46, 20, 15]}, "at": [60, 40], "characteristic": "cylindricity", "tolerance_mm": 0.02}),
    );
    run(
        &mut s,
        "annotation.frame.add",
        json!({"plane": plane, "controls": {"face": [80, 20, 15]}, "at": [90, 0], "characteristic": "perpendicularity", "tolerance_mm": 0.1,
               "datums": [{"letters": "A"}, {"letters": "B", "material": "least"}]}),
    );
    run(
        &mut s,
        "annotation.frame.add",
        json!({"plane": plane, "controls": {"edge": {"edge": [20, 0, 0]}}, "at": [20, -20], "characteristic": "straightness", "tolerance_mm": 0.01}),
    );
    run(
        &mut s,
        "sketch.dimension",
        json!({"sketch": plane, "entities": [{"edge": [46, 0, 15], "body": "Box"}], "type": "diameter", "text_at": [60, 30]}),
    );
    let dir = std::env::temp_dir().join(format!("solidcraft-pmi-import-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Box.step");
    let wrote = run(&mut s, "file.export_step", json!({"path": path.to_string_lossy(), "pmi": true}));
    assert_eq!((wrote["pmi"]["datums"].as_u64(), wrote["pmi"]["tolerances"].as_u64()), (Some(4), Some(3)), "{wrote}");

    let mut t = Session::default();
    let plain = run(&mut t, "file.insert_step", json!({"path": path.to_string_lossy()}));
    assert!(plain.get("pmi").is_none(), "no PMI without `pmi`: {plain}");
    assert!(t.doc.annotations.planes.is_empty());
    let mut t = Session::default();
    let reply = run(&mut t, "file.insert_step", json!({"path": path.to_string_lossy(), "pmi": true}));
    let pmi = &reply["pmi"];
    assert_eq!((pmi["datums"].as_u64(), pmi["tolerances"].as_u64()), (Some(4), Some(3)), "{reply}");
    let not_read: Vec<&str> = pmi["not_read"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert_eq!(not_read.len(), 1, "{not_read:?}");
    assert!(not_read[0].contains("dimensions are not brought in yet"), "{not_read:?}");
    let list = run(&mut t, "annotation.list", json!({}));
    let items = list["items"].as_array().unwrap();
    assert_eq!(items.len(), 7, "{list}");
    assert!(items.iter().all(|i| i["status"] == "ok"), "every reference is found: {list}");
    let mut letters: Vec<&str> = items.iter().filter(|i| i["kind"] == "datum").filter_map(|i| i["text"].as_str()).collect();
    letters.sort_unstable();
    assert_eq!(letters, ["A", "B", "C", "D"], "{list}");
    let mut texts: Vec<&str> = items.iter().filter(|i| i["kind"] == "frame").filter_map(|i| i["text"].as_str()).collect();
    texts.sort_unstable();
    assert_eq!(texts, ["⌭ | 0.02", "⏤ | 0.01", "⟂ | 0.1 | A | BⓁ"], "{list}");
    // Exported again, the same datums and tolerances are written.
    let again = dir.join("Again.step");
    let rewrote = run(&mut t, "file.export_step", json!({"path": again.to_string_lossy(), "pmi": true, "bodies": reply["bodies"]}));
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!((rewrote["pmi"]["datums"].as_u64(), rewrote["pmi"]["tolerances"].as_u64()), (Some(4), Some(3)), "{rewrote}");
    assert!(rewrote["pmi"].get("not_written").is_none(), "{rewrote}");
    assert!(refused(&mut t, "file.insert_step", json!({"path": path.to_string_lossy(), "pmi": "yes"})).contains("`pmi` must be true"));
}

/// RFC 0025 S3: a datum and a frame on model edges are written on those edges: datum A's
/// feature and the straightness frame's toleranced feature each have one usage, of an
/// `EDGE_CURVE`, the frame's a different one from the datum's.
#[test]
fn step_export_with_pmi_writes_datums_and_frames_on_edges_on_their_edge_curves() {
    let mut s = model_fixture();
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"edge": {"edge": [20, 0, 30]}}, "at": [20, 40]}));
    run(
        &mut s,
        "annotation.frame.add",
        json!({"plane": plane, "controls": {"edge": {"edge": [20, 0, 0]}}, "at": [20, -20], "characteristic": "straightness", "tolerance_mm": 0.02}),
    );
    let dir = std::env::temp_dir().join(format!("solidcraft-pmi-edges-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Box.step");
    let reply = run(&mut s, "file.export_step", json!({"path": path.to_string_lossy(), "pmi": true}));
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!((reply["pmi"]["datums"].as_u64(), reply["pmi"]["tolerances"].as_u64()), (Some(1), Some(1)), "{reply}");
    assert!(reply["pmi"].get("not_written").is_none(), "nothing is left out: {reply}");
    let ex = solidcraft_kernel::api::record::step::p21::parse(&text).unwrap();
    let named = |kind: &str| ex.entities.iter().filter(|(_, e)| e.name() == kind).map(|(id, e)| (*id, e)).collect::<Vec<_>>();
    let items = |aspect: u64| -> Vec<u64> {
        named("GEOMETRIC_ITEM_SPECIFIC_USAGE")
            .iter()
            .filter(|(_, u)| u.params()[2].as_ref_id() == Some(aspect))
            .map(|(_, u)| u.params()[4].as_ref_id().unwrap())
            .collect()
    };
    let features = named("DATUM_FEATURE");
    let [(feature, _)] = features.as_slice() else { panic!("one datum feature\n{text}") };
    let tolerances = named("STRAIGHTNESS_TOLERANCE");
    let [(_, tolerance)] = tolerances.as_slice() else { panic!("one straightness tolerance\n{text}") };
    let (datum_edges, frame_edges) = (items(*feature), items(tolerance.params()[3].as_ref_id().unwrap()));
    assert_eq!((datum_edges.len(), frame_edges.len()), (1, 1), "{text}");
    assert_ne!(datum_edges, frame_edges);
    for id in datum_edges.iter().chain(&frame_edges) {
        assert_eq!(ex.get(*id).unwrap().name(), "EDGE_CURVE", "{text}");
    }
}

/// RFC 0025 S3: a dimension is written with what it measures on the model exported, not the
/// value it was saved with: the 80 between the box's side edges reads 100 after the box grows.
#[test]
fn step_export_with_pmi_writes_what_a_dimension_measures_now() {
    let mut s = model_fixture();
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    run(
        &mut s,
        "sketch.dimension",
        json!({"sketch": plane, "entities": [{"edge": [0, 0, 15], "body": "Box"}, {"edge": [80, 0, 15], "body": "Box"}], "text_at": [40, -15]}),
    );
    let block = s.doc.features[0].id;
    run(&mut s, "timeline.edit", json!({"feature": block.to_string(), "set": {"length": 100}}));
    let dir = std::env::temp_dir().join(format!("solidcraft-pmi-now-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Box.step");
    let reply = run(&mut s, "file.export_step", json!({"path": path.to_string_lossy(), "pmi": true}));
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(reply["pmi"]["dimensions"].as_u64(), Some(1), "{reply}");
    let ex = solidcraft_kernel::api::record::step::p21::parse(&text).unwrap();
    let nominal: Vec<f64> = ex
        .entities
        .values()
        .filter(|e| e.record("REPRESENTATION_ITEM").is_some_and(|r| r[0].as_str() == Some("nominal value")))
        .map(|e| e.record("MEASURE_WITH_UNIT").unwrap()[0].as_f64().unwrap())
        .collect();
    assert_eq!(nominal.len(), 1, "{text}");
    assert!((nominal[0] - 100.0).abs() < 1e-9, "{nominal:?}");
}

/// RFC 0025 S3: a datum on the hole's Ø12 dimension is written with the size as one
/// `DIMENSIONAL_SIZE_WITH_DATUM_FEATURE` (no separate datum feature or size), and a frame on the
/// bottom face names that datum.
#[test]
fn step_export_with_pmi_writes_a_datum_on_a_size_as_a_size_with_datum_feature() {
    let mut s = model_fixture();
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    run(
        &mut s,
        "sketch.dimension",
        json!({"sketch": plane, "entities": [{"edge": [46, 0, 15], "body": "Box"}], "type": "diameter", "text_at": [60, 30], "tolerance": {"plus": 0.1, "minus": 0.05}}),
    );
    let constraint = run(&mut s, "annotation.list", json!({"kind": "dimension"}))["items"][0]["id"].as_str().unwrap().to_owned();
    let datum = run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"dimension": constraint}, "at": [60, 50]}));
    let letters = datum["text"].as_str().unwrap().to_owned();
    run(
        &mut s,
        "annotation.frame.add",
        json!({"plane": plane, "controls": {"face": [40, 20, 0]}, "at": [0, -20], "characteristic": "perpendicularity", "tolerance_mm": 0.05, "datums": [{"letters": letters}]}),
    );
    let dir = std::env::temp_dir().join(format!("solidcraft-pmi-datum-size-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Box.step");
    let reply = run(&mut s, "file.export_step", json!({"path": path.to_string_lossy(), "pmi": true}));
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(
        (reply["pmi"]["datums"].as_u64(), reply["pmi"]["tolerances"].as_u64(), reply["pmi"]["dimensions"].as_u64()),
        (Some(1), Some(1), Some(1)),
        "{reply}"
    );
    assert!(reply["pmi"].get("not_written").is_none(), "{reply}");
    for (entity, count) in [
        ("DIMENSIONAL_SIZE_WITH_DATUM_FEATURE(", 1),
        ("=DIMENSIONAL_SIZE(", 0),
        ("=DATUM_FEATURE(", 0),
        ("=DATUM(", 1),
        ("PERPENDICULARITY_TOLERANCE(", 1),
        ("PLUS_MINUS_TOLERANCE(", 1),
    ] {
        assert_eq!(text.matches(entity).count(), count, "{entity}\n{text}");
    }
    assert!(text.contains(&format!("DIMENSIONAL_SIZE_WITH_DATUM_FEATURE('{letters}','',")), "{text}");
    assert!(text.contains(",.T.,*,'diameter')"), "{text}");
    assert_eq!(solidcraft_kernel::step_import(&text).unwrap().bodies.len(), 1);
}

/// RFC 0025 S3: `file.export_step {pmi: true}` writes an angle between two projected model edges
/// as an AP242 angular location between those very edges: the 90° +0.5°/-0.25° between the box's
/// left side edge and its bottom front edge, value and limits in radians, `.SMALL.`.
#[test]
fn step_export_with_pmi_writes_an_angle_between_two_model_edges() {
    let mut s = model_fixture();
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    run(
        &mut s,
        "sketch.dimension",
        json!({"sketch": plane, "entities": [{"edge": [0, 0, 15], "body": "Box"}, {"edge": [40, 0, 0], "body": "Box"}], "type": "angle", "text_at": [10, 10], "tolerance": {"plus": 0.5, "minus": 0.25}}),
    );
    let dir = std::env::temp_dir().join(format!("solidcraft-pmi-angle-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Box.step");
    let reply = run(&mut s, "file.export_step", json!({"path": path.to_string_lossy(), "pmi": true}));
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(reply["pmi"]["dimensions"].as_u64(), Some(1), "{reply}");
    assert!(reply["pmi"].get("not_written").is_none(), "{reply}");
    let ex = solidcraft_kernel::api::record::step::p21::parse(&text).unwrap();
    let named = |kind: &str| ex.entities.iter().filter(|(_, e)| e.name() == kind).map(|(id, e)| (*id, e)).collect::<Vec<_>>();
    let angles = named("ANGULAR_LOCATION");
    let [(angle, location)] = angles.as_slice() else { panic!("one angle\n{text}") };
    assert_eq!(location.params()[4].as_enum(), Some("SMALL"), "{text}");
    // Each end is one EDGE_CURVE: the vertical side edge and the horizontal bottom edge.
    let mut ends: Vec<bool> = [2, 3]
        .iter()
        .map(|end| {
            let aspect = location.params()[*end].as_ref_id().unwrap();
            let usages = named("GEOMETRIC_ITEM_SPECIFIC_USAGE");
            let [(_, usage)] = usages.iter().filter(|(_, u)| u.params()[2].as_ref_id() == Some(aspect)).copied().collect::<Vec<_>>()[..] else {
                panic!("one usage per end\n{text}")
            };
            let edge = ex.get(usage.params()[4].as_ref_id().unwrap()).unwrap();
            assert_eq!(edge.name(), "EDGE_CURVE");
            let point = |at: usize| {
                let vertex = ex.get(edge.params()[at].as_ref_id().unwrap()).unwrap();
                let xyz = ex.get(vertex.params()[1].as_ref_id().unwrap()).unwrap().params()[1].as_list().unwrap().to_vec();
                xyz.iter().map(|v| v.as_f64().unwrap()).collect::<Vec<_>>()
            };
            let (a, b) = (point(1), point(2));
            assert!(a[1].abs() < 1e-9 && b[1].abs() < 1e-9, "{a:?} {b:?}");
            (a[0] - b[0]).abs() < 1e-9
        })
        .collect();
    ends.sort();
    assert_eq!(ends, [false, true], "one vertical and one horizontal edge");
    // Nominal 90° and limits -0.25° / +0.5°, as plane angles in radians.
    let (_, dcr) = named("DIMENSIONAL_CHARACTERISTIC_REPRESENTATION").into_iter().find(|(_, d)| d.params()[0].as_ref_id() == Some(*angle)).unwrap();
    let shape = ex.get(dcr.params()[1].as_ref_id().unwrap()).unwrap();
    let radians = |id: u64| {
        let e = ex.get(id).unwrap();
        assert!(e.has("PLANE_ANGLE_MEASURE_WITH_UNIT"), "{text}");
        e.record("MEASURE_WITH_UNIT").unwrap()[0].as_f64().unwrap()
    };
    assert!((radians(shape.params()[1].as_list().unwrap()[0].as_ref_id().unwrap()) - std::f64::consts::FRAC_PI_2).abs() < 1e-9, "{text}");
    let tolerances = named("PLUS_MINUS_TOLERANCE");
    let [(_, tolerance)] = tolerances.as_slice() else { panic!("one tolerance\n{text}") };
    let range = ex.get(tolerance.params()[0].as_ref_id().unwrap()).unwrap();
    let limits = [radians(range.params()[0].as_ref_id().unwrap()), radians(range.params()[1].as_ref_id().unwrap())];
    assert!((limits[0] + 0.25f64.to_radians()).abs() < 1e-12 && (limits[1] - 0.5f64.to_radians()).abs() < 1e-12, "{limits:?}");
}

/// RFC 0025 S3: `file.export_step {pmi: true}` writes plane dimensions as AP242 dimensions: the
/// hole's Ø12 +0.1/-0.05 as a diameter size on its cylinder face, the 80 ±0.2 between the box's
/// two side edges as a linear distance between those very edges, and the vertex-to-vertex height
/// as a linear distance between the two corners' `VERTEX_POINT`s. Then the Ø gets the class H7 and the 80 becomes basic: the class is a
/// limits-and-fits tolerance and the 80 is qualified as theoretical, with no tolerance.
#[test]
fn step_export_with_pmi_writes_plane_dimensions_on_their_faces_and_edges() {
    let mut s = model_fixture();
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    run(
        &mut s,
        "sketch.dimension",
        json!({"sketch": plane, "entities": [{"edge": [46, 0, 15], "body": "Box"}], "type": "diameter", "text_at": [60, 30], "tolerance": {"plus": 0.1, "minus": 0.05}}),
    );
    run(
        &mut s,
        "sketch.dimension",
        json!({"sketch": plane, "entities": [{"edge": [0, 0, 15], "body": "Box"}, {"edge": [80, 0, 15], "body": "Box"}], "text_at": [40, -15], "tolerance": {"plus": 0.2, "minus": 0.2}}),
    );
    run(
        &mut s,
        "sketch.dimension",
        json!({"sketch": plane, "entities": [{"vertex": [0, 0, 0], "body": "Box"}, {"vertex": [0, 0, 30], "body": "Box"}], "type": "vertical", "text_at": [-20, 15]}),
    );
    let kinds: Vec<String> = s.doc.annotations.planes[0]
        .sketch
        .constraints
        .iter()
        .filter(|c| c.kind.is_dimension())
        .map(|c| serde_json::to_value(&c.kind).unwrap()["type"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(kinds, ["diameter", "point_line_distance", "distance_y"]);
    let dir = std::env::temp_dir().join(format!("solidcraft-pmi-dims-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Box.step");
    let reply = run(&mut s, "file.export_step", json!({"path": path.to_string_lossy(), "pmi": true}));
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(reply["pmi"]["dimensions"].as_u64(), Some(3), "{reply}");
    assert!(reply["pmi"].get("not_written").is_none(), "{reply}");
    let ex = solidcraft_kernel::api::record::step::p21::parse(&text).unwrap();
    let named = |kind: &str| ex.entities.iter().filter(|(_, e)| e.name() == kind).map(|(id, e)| (*id, e)).collect::<Vec<_>>();
    // The entity each shape aspect's usage identifies.
    let items = |aspect: u64| -> Vec<String> {
        named("GEOMETRIC_ITEM_SPECIFIC_USAGE")
            .iter()
            .filter(|(_, u)| u.params()[2].as_ref_id() == Some(aspect))
            .map(|(_, u)| ex.get(u.params()[4].as_ref_id().unwrap()).unwrap().name().to_owned())
            .collect()
    };
    let sizes = named("DIMENSIONAL_SIZE");
    assert_eq!(sizes.len(), 1, "{text}");
    assert_eq!(sizes[0].1.params()[1].as_str(), Some("diameter"));
    let faces = items(sizes[0].1.params()[0].as_ref_id().unwrap());
    assert!(!faces.is_empty() && faces.iter().all(|f| f == "ADVANCED_FACE"), "{faces:?}");
    let locations = named("DIMENSIONAL_LOCATION");
    assert_eq!(locations.len(), 2, "{text}");
    for end in [2, 3] {
        assert_eq!(items(locations[0].1.params()[end].as_ref_id().unwrap()), ["EDGE_CURVE"], "{text}");
        // The height is between the two corners it was projected from.
        assert_eq!(items(locations[1].1.params()[end].as_ref_id().unwrap()), ["VERTEX_POINT"], "{text}");
    }
    // Each end is the vertical side edge it was projected from: x 0 and x 80 at y 0.
    let xs: Vec<f64> = [2, 3]
        .iter()
        .map(|end| {
            let aspect = locations[0].1.params()[*end].as_ref_id().unwrap();
            let (_, usage) = named("GEOMETRIC_ITEM_SPECIFIC_USAGE").into_iter().find(|(_, u)| u.params()[2].as_ref_id() == Some(aspect)).unwrap();
            let edge = ex.get(usage.params()[4].as_ref_id().unwrap()).unwrap();
            let point = |at: usize| {
                let vertex = ex.get(edge.params()[at].as_ref_id().unwrap()).unwrap();
                let xyz = ex.get(vertex.params()[1].as_ref_id().unwrap()).unwrap().params()[1].as_list().unwrap().to_vec();
                xyz.iter().map(|v| v.as_f64().unwrap()).collect::<Vec<_>>()
            };
            let (a, b) = (point(1), point(2));
            assert!((a[0] - b[0]).abs() < 1e-9 && a[1].abs() < 1e-9 && b[1].abs() < 1e-9 && (a[2] - b[2]).abs() > 29.0, "{a:?} {b:?}");
            a[0]
        })
        .collect();
    let mut sorted = xs.clone();
    sorted.sort_by(f64::total_cmp);
    assert_eq!(sorted, [0.0, 80.0], "{xs:?}");
    // Limits: Ø12 -0.05/+0.1 and 80 -0.2/+0.2.
    for (entity, count) in [("PLUS_MINUS_TOLERANCE(", 2), ("TOLERANCE_VALUE(", 2), ("SHAPE_DIMENSION_REPRESENTATION(", 3)] {
        assert_eq!(text.matches(entity).count(), count, "{entity}\n{text}");
    }
    for limit in ["LENGTH_MEASURE(-0.05)", "LENGTH_MEASURE(0.1)", "LENGTH_MEASURE(-0.2)", "LENGTH_MEASURE(0.2)"] {
        assert!(text.contains(limit), "{limit}\n{text}");
    }
    // An ISO 286 class and a basic dimension.
    let ids: Vec<String> = s.doc.annotations.planes[0].sketch.constraints.iter().filter(|c| c.kind.is_dimension()).map(|c| c.id.clone()).collect();
    run(&mut s, "sketch.dimension_tolerance", json!({"sketch": plane, "dimension": ids[0], "tolerance": {"fit": "H7"}}));
    run(&mut s, "sketch.dimension_tolerance", json!({"sketch": plane, "dimension": ids[1], "tolerance": null, "role": "exact"}));
    std::fs::create_dir_all(&dir).unwrap();
    let reply = run(&mut s, "file.export_step", json!({"path": path.to_string_lossy(), "pmi": true}));
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(reply["pmi"]["dimensions"].as_u64(), Some(3), "{reply}");
    assert!(text.contains("LIMITS_AND_FITS('H','hole','7','')"), "{text}");
    assert!(text.contains("DESCRIPTIVE_REPRESENTATION_ITEM('dimensional note','theoretical')"), "{text}");
    assert_eq!((text.matches("PLUS_MINUS_TOLERANCE(").count(), text.matches("TOLERANCE_VALUE(").count()), (1, 0), "{text}");
}

/// A distance from the hole's centre (its projected circle's centre point) to the left side edge
/// ends on the hole's axis, a centre of symmetry derived from its cylinder face.
#[test]
fn step_export_with_pmi_writes_a_distance_from_a_hole_s_centre_on_its_axis() {
    let mut s = model_fixture();
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    run(
        &mut s,
        "sketch.dimension",
        json!({"sketch": plane, "entities": [{"edge": [46, 0, 15], "body": "Box"}], "type": "diameter", "text_at": [60, 30]}),
    );
    let circle =
        s.doc.annotations.planes[0].sketch.curves.iter().find(|c| matches!(c.kind, solidcraft_sketch::CurveKind::Circle { .. })).unwrap().id.clone();
    run(
        &mut s,
        "sketch.dimension",
        json!({"sketch": plane, "entities": [format!("{circle}.center"), {"edge": [0, 0, 15], "body": "Box"}], "text_at": [20, -15]}),
    );
    let dir = std::env::temp_dir().join(format!("solidcraft-pmi-centre-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Box.step");
    let reply = run(&mut s, "file.export_step", json!({"path": path.to_string_lossy(), "pmi": true}));
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(reply["pmi"]["dimensions"].as_u64(), Some(2), "{reply}");
    let ex = solidcraft_kernel::api::record::step::p21::parse(&text).unwrap();
    let named = |kind: &str| ex.entities.iter().filter(|(_, e)| e.name() == kind).map(|(id, e)| (*id, e)).collect::<Vec<_>>();
    let centres = named("CENTRE_OF_SYMMETRY");
    let [(centre, _)] = centres.as_slice() else { panic!("one centre\n{text}") };
    let locations = named("DIMENSIONAL_LOCATION");
    let [(_, location)] = locations.as_slice() else { panic!("one distance\n{text}") };
    let ends = [location.params()[2].as_ref_id(), location.params()[3].as_ref_id()];
    assert!(ends.contains(&Some(*centre)), "{text}");
    // Its axis: x 40, z 15, along y.
    let usage = named("GEOMETRIC_ITEM_SPECIFIC_USAGE").into_iter().find(|(_, u)| u.params()[2].as_ref_id() == Some(*centre)).unwrap().1;
    let axis = ex.get(usage.params()[4].as_ref_id().unwrap()).unwrap();
    assert_eq!(axis.name(), "AXIS1_PLACEMENT");
    let numbers = |id: u64| -> Vec<f64> { ex.get(id).unwrap().params()[1].as_list().unwrap().iter().map(|x| x.as_f64().unwrap()).collect() };
    let point = numbers(axis.params()[1].as_ref_id().unwrap());
    let direction = numbers(axis.params()[2].as_ref_id().unwrap());
    assert!((point[0] - 40.0).abs() < 1e-9 && (point[2] - 15.0).abs() < 1e-9, "{point:?}");
    assert!((direction[1].abs() - 1.0).abs() < 1e-12, "{direction:?}");
}

/// A Ø with a count (`2×`) is written on a pattern of the body's like holes, which the kernel finds;
/// a count that does not match them is listed, not written.
#[test]
fn step_export_with_pmi_writes_a_counted_diameter_on_a_pattern_of_like_holes() {
    let mut s = model_fixture();
    for x in [15, 65] {
        run(
            &mut s,
            "solid.cylinder",
            json!({"radius": 4, "height": 42, "base": [x, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Box"], "name": format!("Hole{x}")}),
        );
    }
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    run(
        &mut s,
        "sketch.dimension",
        json!({"sketch": plane, "entities": [{"edge": [19, 0, 15], "body": "Box"}], "type": "diameter", "text_at": [15, 30]}),
    );
    let id = s.doc.annotations.planes[0].sketch.constraints.iter().find(|c| c.kind.is_dimension()).unwrap().id.clone();
    let export = |s: &mut Session| {
        let dir = std::env::temp_dir().join(format!("solidcraft-pmi-count-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Box.step");
        let reply = run(s, "file.export_step", json!({"path": path.to_string_lossy(), "pmi": true}));
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        (reply, text)
    };
    run(&mut s, "sketch.dimension_tolerance", json!({"sketch": plane, "dimension": id, "count": 2}));
    let (reply, text) = export(&mut s);
    assert_eq!(reply["pmi"]["dimensions"].as_u64(), Some(1), "{reply}");
    let ex = solidcraft_kernel::api::record::step::p21::parse(&text).unwrap();
    let named = |kind: &str| ex.entities.iter().filter(|(_, e)| e.name() == kind).map(|(id, e)| (*id, e)).collect::<Vec<_>>();
    let groups = named("COMPOSITE_GROUP_SHAPE_ASPECT");
    let [(group, g)] = groups.as_slice() else { panic!("one pattern\n{text}") };
    assert_eq!(g.params()[1].as_str(), Some("pattern of features"));
    let sizes = named("DIMENSIONAL_SIZE");
    assert_eq!(sizes.iter().map(|(_, d)| d.params()[0].as_ref_id()).collect::<Vec<_>>(), [Some(*group)], "{text}");
    // Two members, each the faces of one Ø8 hole: cylinders of radius 4.
    let members: Vec<u64> = named("SHAPE_ASPECT_RELATIONSHIP")
        .iter()
        .filter(|(_, r)| r.params()[2].as_ref_id() == Some(*group))
        .map(|(_, r)| r.params()[3].as_ref_id().unwrap())
        .collect();
    assert_eq!(members.len(), 2, "{text}");
    for m in members {
        let faces: Vec<u64> = named("GEOMETRIC_ITEM_SPECIFIC_USAGE")
            .iter()
            .filter(|(_, u)| u.params()[2].as_ref_id() == Some(m))
            .map(|(_, u)| u.params()[4].as_ref_id().unwrap())
            .collect();
        assert!(!faces.is_empty(), "{text}");
        for f in faces {
            let surface = ex.get(ex.get(f).unwrap().params()[2].as_ref_id().unwrap()).unwrap();
            assert_eq!(surface.name(), "CYLINDRICAL_SURFACE", "{text}");
            assert!(surface.params()[2].as_f64().is_some_and(|r| (r - 4.0).abs() < 1e-9), "{text}");
        }
    }
    // Three would be one too many: listed with the number found.
    run(&mut s, "sketch.dimension_tolerance", json!({"sketch": plane, "dimension": id, "count": 3}));
    let (reply, _) = export(&mut s);
    assert_eq!(reply["pmi"]["dimensions"].as_u64(), Some(0), "{reply}");
    assert!(reply["pmi"]["not_written"][0].as_str().unwrap().contains("has 2 like features"), "{reply}");
}

#[test]
fn sketch_project_names_an_annotation_plane_and_a_spacing_is_measured_between_centres() {
    // RFC 0025: `sketch.project {sketch: <plane>}` brings model edges onto a plane that is never
    // opened for editing; a dimension between the projected circles' centres is the hole spacing.
    let mut s = model_fixture();
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 4, "height": 42, "base": [15, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Box"], "name": "Hole 2"}),
    );
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    let curve = |reply: &Value| reply["links"][0]["curves"][0].as_str().unwrap().to_owned();
    let a = curve(&run(&mut s, "sketch.project", json!({"sketch": plane, "refs": [{"edge": [46, 0, 15], "body": "Box"}]})));
    let b = curve(&run(&mut s, "sketch.project", json!({"sketch": plane, "refs": [{"edge": [19, 0, 15], "body": "Box"}]})));
    let spacing = run(
        &mut s,
        "sketch.dimension",
        json!({"sketch": plane, "entities": [format!("{a}.center"), format!("{b}.center")], "type": "horizontal", "text_at": [27, 30]}),
    );
    assert!((spacing["measured"].as_f64().unwrap() - 25.0).abs() < 1e-6, "{spacing}");
    assert_eq!(spacing["driven"], true);
    // With a sketch open, its own line can still go onto the plane: the plane is the target, and
    // planes come after the timeline. The open sketch still can't project its own line.
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XZ"}))["sketch"].as_u64().unwrap();
    let line = run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]]}))["curves"][0].as_str().unwrap_or_default().to_owned();
    let onto_plane = run(&mut s, "sketch.project", json!({"sketch": plane, "refs": [{"sketch": sketch, "curve": line}]}));
    assert!(onto_plane["links"][0]["curves"].as_array().is_some_and(|c| !c.is_empty()), "{onto_plane}");
    assert!(refused(&mut s, "sketch.project", json!({"refs": [{"sketch": sketch, "curve": line}]})).contains("its own geometry"));
}

/// RFC 0025 §5.2: the Annotations folder's type filter hides one kind at a time by its own key, one
/// undo step each; a kind the folder doesn't have, or a deeper key, is refused.
#[test]
fn the_annotations_type_filter_hides_one_kind_by_its_key() {
    let mut s = Session::new(solidcraft_doc::Document::default());
    run(&mut s, "browser.visibility", json!({"tree_folders": ["c0/annotations/frames"], "visible": false}));
    assert!(s.folder_hidden("c0/annotations/frames"));
    assert!(!s.folder_hidden("c0/annotations"), "the folder keeps its own state");
    run(&mut s, "edit.undo", json!({}));
    assert!(!s.folder_hidden("c0/annotations/frames"));
    // Weld symbols are a kind of the folder too (RFC 0025 §4.6), so their key is taken.
    run(&mut s, "browser.visibility", json!({"tree_folders": ["c0/annotations/welds"], "visible": false}));
    assert!(s.folder_hidden("c0/annotations/welds"));
    // and so is one weld's symbol, by its weld's id (W87)
    run(&mut s, "browser.visibility", json!({"tree_folders": ["c0/annotations/welds/3"], "visible": false}));
    assert!(s.folder_hidden("c0/annotations/welds/3"));
    let wrong = ["c0/annotations/widgets", "c0/annotations/frames/x", "o:4/annotations/frames", "c0/annotations/welds/x", "c0/annotations/frames/3"];
    for key in wrong {
        refused(&mut s, "browser.visibility", json!({"tree_folders": [key], "visible": false}));
    }
}

/// A view's feature control frames and datum features turn with it, as its notes and balloons do:
/// their places, and a face's leader end, are paper offsets from its centre, so a turn of 90 degrees
/// takes one at (10, 40) to (-40, 10), and turning back takes it home. Left unturned, a frame stood
/// where it was on the sheet while the edge it points at turned away.
#[test]
fn a_turned_views_frames_and_datums_turn_with_it() {
    let (mut s, view, top, _) = fixture();
    let id = |reply: Value, key: &str| ids::decode(reply[key].as_str().unwrap()).unwrap();
    let datum = id(run(&mut s, DATUM_ADD, json!({"view": view, "controls": edge(top), "at": [0, 30]})), "datum");
    let on_edge = json!({"view": view, "controls": edge(top), "at": [10, 40], "characteristic": "flatness", "tolerance_mm": 0.05});
    let frame = id(run(&mut s, FRAME_ADD, on_edge), "frame");
    let on_face = json!({"view": view, "controls": {"face": {"face": [46, 20, 15], "end": [6, 0]}}, "at": [20, -40], "characteristic": "cylindricity", "tolerance_mm": 0.05});
    let face = id(run(&mut s, FRAME_ADD, on_face), "frame");
    let places = |s: &Session| {
        let d = s.drawing("test").unwrap();
        let end = match &d.feature_frame(face).unwrap().controls {
            solidcraft_doc::drawing::gdt::Controls::Face { end, .. } => *end,
            other => panic!("not a face: {other:?}"),
        };
        [d.datum_feature(datum).unwrap().at, d.feature_frame(frame).unwrap().at, d.feature_frame(face).unwrap().at, end]
    };
    for (rotation, want) in [
        (90, [[-30.0, 0.0], [-40.0, 10.0], [40.0, 20.0], [0.0, 6.0]]),
        (450, [[-30.0, 0.0], [-40.0, 10.0], [40.0, 20.0], [0.0, 6.0]]),
        (0, [[0.0, 30.0], [10.0, 40.0], [20.0, -40.0], [6.0, 0.0]]),
    ] {
        run(&mut s, "drawing.view.edit", json!({"view": view, "set": {"rotation": rotation}}));
        assert_eq!(places(&s), want, "{rotation}");
    }
}

/// #35507: a frame on a hole's axis picked by its wall keeps that outline's leader end, and it
/// turns with the view as a face's does: (6, 0) by 90° to (0, 6), and back again.
#[test]
fn a_turned_views_frame_on_a_holes_axis_turns_its_leader_end_with_it() {
    let (mut s, view, _, _) = fixture();
    let id = |reply: Value, key: &str| ids::decode(reply[key].as_str().unwrap()).unwrap();
    let on_axis = json!({"view": view, "controls": {"face": {"face": [46, 20, 15], "end": [6, 0]}}, "at": [20, -40], "characteristic": "position", "tolerance_mm": 0.05});
    let axis = id(run(&mut s, FRAME_ADD, on_axis), "frame");
    let places = |s: &Session| {
        use solidcraft_doc::drawing::gdt::{AxisPick, Controls};
        let d = s.drawing("test").unwrap();
        let end = match &d.feature_frame(axis).unwrap().controls {
            Controls::Axis(AxisPick::Face { end, .. }) => *end,
            other => panic!("not an axis picked by its wall: {other:?}"),
        };
        [d.feature_frame(axis).unwrap().at, end]
    };
    for (rotation, want) in [(90, [[40.0, 20.0], [0.0, 6.0]]), (450, [[40.0, 20.0], [0.0, 6.0]]), (0, [[20.0, -40.0], [6.0, 0.0]])] {
        run(&mut s, "drawing.view.edit", json!({"view": view, "set": {"rotation": rotation}}));
        assert_eq!(places(&s), want, "{rotation}");
    }
}

#[test]
fn a_plane_dimensions_text_reads_in_the_designs_unit_as_the_window_does() {
    // The same hole in a millimetre and an inch design: its Ø12 mm is `Ø12` in the one and
    // 12 / 25.4 = `Ø0.4724` in the other, and a tolerance typed as 0.05 in the inch design (1.27 mm)
    // reads `±0.05`, not `±1.27` beside a diameter in inches.
    let text = |units: &str| {
        let mut s = model_fixture();
        run(&mut s, "document.units", json!({"units": units}));
        let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
        run(
            &mut s,
            "sketch.dimension",
            json!({"sketch": plane, "entities": [{"edge": [46, 0, 15], "body": "Box"}], "type": "diameter", "text_at": [60, 30], "tolerance": {"plus": 0.05, "minus": 0.05}}),
        );
        run(&mut s, "annotation.list", json!({"kind": "dimension"}))["items"][0]["text"].as_str().map(str::to_string)
    };
    assert_eq!(text("mm").as_deref(), Some("Ø12 ±0.05"));
    assert_eq!(text("in").as_deref(), Some("Ø0.4724 ±0.05"));
}
