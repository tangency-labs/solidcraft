use super::*;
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

/// A turned part, Ø20 × 40 along Z, on a front view at 1:1, with datum A on its end face and its
/// Ø20 dimension between its silhouettes: the view's id and the dimension's.
fn turned() -> (Session, String, Value) {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"diameter": 20, "height": 40}));
    run(&mut s, "drawing.create", json!({}));
    let view = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "scale": "1:1"}))["view"].as_str().unwrap().to_owned();
    let dimension = run(&mut s, "drawing.dimension.add", json!({"view": view, "kind": {"cylinder": {"face": [10, 0, 20]}}}))["dimension"].clone();
    run(&mut s, DATUM_ADD, json!({"view": view, "controls": {"edge": [0, -10, 0]}, "at": [0, -25]}));
    (s, view, dimension)
}

/// The Ø and the R of the hole in [`fixture`]'s box, and the length of its top edge.
fn box_sizes(s: &mut Session, view: &str, top: usize, hole: usize) -> [Value; 3] {
    [
        json!({"radial": {"edge": {"body": "Box", "index": hole}, "diameter": true}}),
        json!({"radial": {"edge": {"body": "Box", "index": hole}, "diameter": false}}),
        json!({"length": {"edge": {"body": "Box", "index": top}, "direction": "horizontal"}}),
    ]
    .map(|kind| run(s, "drawing.dimension.add", json!({"view": view, "kind": kind}))["dimension"].clone())
}

/// #35504: a runout frame at a diameter dimension controls the surface the diameter measures, in
/// either standard. It takes no leader: it sits by its dimension.
#[test]
fn runout_goes_on_a_diameter_dimension_with_the_rules_it_has_on_a_face() {
    use solidcraft_geom::paper::{Item, ObjectKind};
    let (mut s, view, dimension) = turned();
    for (standard, characteristic, text) in [("iso", "circular_runout", "↗ | 0.05 | A"), ("asme", "total_runout", "⌰ | 0.05 | A")] {
        run(&mut s, STANDARD, json!({"standard": standard}));
        let frame = run(
            &mut s,
            FRAME_ADD,
            json!({"view": view, "controls": {"dimension": dimension}, "at": [20, 20], "characteristic": characteristic, "tolerance_mm": 0.05, "datums": [{"letters": "A"}]}),
        );
        assert_eq!((frame["text"].as_str(), frame["status"].as_str()), (Some(text), Some("ok")), "{frame}");
        assert!(frame["attention"].as_array().is_none_or(Vec::is_empty), "{frame}");
        assert_eq!(frame["record"]["controls"], json!({"dimension": dimension}), "it stays tied to its dimension");
    }
    let d = s.drawing("test").unwrap().clone();
    let built = crate::drawing_scene::build(&s, &d, d.sheets[0].id).unwrap();
    // Circular runout's symbol has one filled arrowhead and total runout's two: a leader's would be one more.
    for (characteristic, arrowheads) in [(Characteristic::CircularRunout, 1), (Characteristic::TotalRunout, 2)] {
        let id = d.feature_frames.iter().find(|f| f.characteristic == characteristic).unwrap().id;
        let group = built.scene.groups.iter().find(|g| g.kind == ObjectKind::FeatureFrame && g.object == id).expect("the frame is drawn");
        assert_eq!(group.items.iter().filter(|i| matches!(i, Item::Fill { .. })).count(), arrowheads, "{characteristic:?}");
    }
    // The other rules of runout are as on a face: a datum, a width zone and no material modifier.
    for (extra, why) in [
        (json!({"datums": []}), "requires a datum"),
        (json!({"diameter": true}), "diameter zone"),
        (json!({"material": "maximum"}), "material modifier"),
    ] {
        let mut p = json!({"view": view, "controls": {"dimension": dimension}, "at": [20, 20], "characteristic": "total_runout", "tolerance_mm": 0.05, "datums": [{"letters": "A"}]});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let refusal = refused(&mut s, FRAME_ADD, p);
        assert!(refusal.contains(why), "{refusal}");
    }
}

/// Runout on a radius or a length is refused with what to pick, by add and by edit. A frame whose
/// diameter dimension is later shown as a radius is kept, and needs attention until it is one again.
#[test]
fn runout_stays_refused_on_other_sizes_with_what_to_pick() {
    let (mut s, view, top, hole) = fixture();
    run(&mut s, DATUM_ADD, json!({"view": view, "controls": edge(top), "at": [0, 30]}));
    let [round, radius, length] = box_sizes(&mut s, &view, top, hole);
    let add = |dimension: &Value, characteristic: &str| json!({"view": view, "controls": {"dimension": dimension}, "at": [20, 20], "characteristic": characteristic, "tolerance_mm": 0.05, "datums": [{"letters": "A"}]});
    let before = s.drawing("test").unwrap().to_json().unwrap();
    for other in [&radius, &length] {
        for characteristic in ["circular_runout", "total_runout"] {
            let why = refused(&mut s, FRAME_ADD, add(other, characteristic));
            assert!(why.contains("pick") && why.contains("diameter dimension"), "{why}");
        }
    }
    // The other characteristics of a surface stay refused on the diameter too.
    for characteristic in ["line_profile", "surface_profile"] {
        assert!(refused(&mut s, FRAME_ADD, add(&round, characteristic)).contains("controls a surface"));
    }
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before, "a refusal changes nothing");
    // Editing keeps the same rule: runout goes on the diameter, and can't be moved to the radius.
    let frame = run(&mut s, FRAME_ADD, add(&round, "perpendicularity"))["frame"].clone();
    run(&mut s, FRAME_EDIT, json!({"frame": frame, "set": {"characteristic": "circular_runout"}}));
    assert_eq!(run(&mut s, FRAME_INSPECT, json!({"frame": frame}))["text"], "↗ | 0.05 | A");
    assert!(refused(&mut s, FRAME_EDIT, json!({"frame": frame, "set": {"controls": {"dimension": radius}}})).contains("diameter dimension"));
    // The dimension's own later change never refuses or removes the frame.
    let attention = |s: &mut Session| run(s, FRAME_INSPECT, json!({"frame": frame}))["attention"].to_string();
    run(&mut s, "drawing.dimension.edit", json!({"dimension": round, "set": {"diameter": false}}));
    let now = attention(&mut s);
    assert!(now.contains("diameter dimension"), "{now}");
    run(&mut s, "drawing.dimension.edit", json!({"dimension": round, "set": {"diameter": true}}));
    let now = attention(&mut s);
    assert!(!now.contains("diameter dimension"), "{now}");
}

/// `drawing.gdt.choices` says of each pick what adding a frame there does: a characteristic is open
/// when one of its simplest frames (a width or a diameter zone, with or without a datum) is taken.
#[test]
fn choices_agree_with_what_adding_takes_on_each_kind_of_pick() {
    let (mut s, view, top, hole) = fixture();
    run(&mut s, DATUM_ADD, json!({"view": view, "controls": edge(top), "at": [0, 30]}));
    let [round, radius, length] = box_sizes(&mut s, &view, top, hole);
    for standard in ["iso", "asme"] {
        run(&mut s, STANDARD, json!({"standard": standard}));
        for (pick, controls) in [
            ("surface", edge(top)),
            ("diameter", json!({"dimension": round})),
            ("size", json!({"dimension": radius})),
            ("size", json!({"dimension": length})),
        ] {
            let choices = run(&mut s, CHOICES, json!({"pick": pick, "characteristic": "circular_runout"}));
            for choice in choices["characteristics"].as_array().unwrap() {
                let taken = [(false, true), (false, false), (true, true), (true, false)].into_iter().any(|(diameter, datum)| {
                    let datums = if datum { json!([{"letters": "A"}]) } else { json!([]) };
                    let frame = json!({"view": view, "controls": controls, "at": [20, 20], "characteristic": choice["name"], "tolerance_mm": 0.05, "diameter": diameter, "datums": datums, "dry_run": true});
                    s.execute(FRAME_ADD, &frame).is_ok()
                });
                assert_eq!(choice.get("why_not").is_none(), taken, "{standard}, {pick}: {choice}");
            }
        }
    }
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

/// A saved design to compare with, in a folder of its own that goes with it.
struct SavedVersion {
    dir: std::path::PathBuf,
    path: String,
}

impl SavedVersion {
    /// `s` as it is now, saved as a design file; `s` goes on as a design without a file.
    fn of(s: &Session, name: &str) -> SavedVersion {
        let dir = std::env::temp_dir().join(format!("solidcraft-pmi-compare-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Before.sc").to_string_lossy().into_owned();
        run(&mut Session::new((*s.doc).clone()), "file.save_as", json!({"path": path}));
        SavedVersion { dir, path }
    }
}

impl Drop for SavedVersion {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The plate of RFC 0025 with a flat top: datums A (bottom), B (left) and C (back), the hole's
/// ⌀12 ±0.05, its position ⌀0.1 Ⓜ | A | B | C on that size, the hole wall's profile 0.1 | A, and
/// the top's flatness 0.02. The session, the plane, the dimension and the three frames.
fn annotated_plate() -> (Session, u64, String, [u64; 3]) {
    let mut s = model_fixture();
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    for at in [[40.0, 20.0, 0.0], [0.0, 20.0, 15.0], [40.0, 40.0, 25.0]] {
        run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"face": at}, "at": [0, -10]}));
    }
    run(
        &mut s,
        "sketch.dimension",
        json!({"sketch": plane, "entities": [{"edge": [46, 0, 15], "body": "Box"}], "type": "diameter", "text_at": [60, 30], "tolerance": {"plus": 0.05, "minus": 0.05}}),
    );
    let size = s.doc.annotations.planes[0].sketch.constraints.iter().find(|c| c.kind.is_dimension()).unwrap().id.clone();
    let frames = [
        json!({"plane": plane, "controls": {"dimension": size}, "at": [60, 40], "characteristic": "position", "tolerance_mm": 0.1,
               "diameter": true, "material": "maximum", "datums": [{"letters": "A"}, {"letters": "B"}, {"letters": "C"}]}),
        json!({"plane": plane, "controls": {"face": [46, 20, 15]}, "at": [50, 20], "characteristic": "surface_profile", "tolerance_mm": 0.1,
               "datums": [{"letters": "A"}]}),
        json!({"plane": plane, "controls": {"face": [20, 20, 30]}, "at": [20, 45], "characteristic": "flatness", "tolerance_mm": 0.02}),
    ]
    .map(|frame| run(&mut s, "annotation.frame.add", frame)["id"].as_u64().unwrap());
    (s, plane, size, frames)
}

/// The row of `reply` whose requirement has `id`, in the open design or else in the saved one.
fn compared(reply: &Value, kind: &str, id: impl Into<Value>) -> Value {
    let id = id.into();
    let of = |r: &Value| if r["after"].is_null() { r["before"]["id"].clone() } else { r["after"]["id"].clone() };
    reply["rows"].as_array().unwrap().iter().find(|r| r["kind"] == kind && of(r) == id).unwrap_or_else(|| panic!("no {kind} {id}: {reply}")).clone()
}

/// What a row's causes are and what each comes to.
fn reasons(row: &Value) -> Vec<(String, String)> {
    let word = |v: &Value| v.as_str().unwrap().to_owned();
    row["causes"].as_array().map(|c| c.iter().map(|c| (word(&c["what"]), word(&c["change"]))).collect()).unwrap_or_default()
}

fn reason(what: &str, change: &str) -> (String, String) {
    (what.into(), change.into())
}

/// `annotation.compare` (#36628): a tighter bore and a moved leader are two causes, on two
/// requirements or on one, and everything else is unchanged.
#[test]
fn annotation_compare_tells_a_tighter_bore_from_a_moved_leader() {
    let (mut s, plane, size, [position, profile, _]) = annotated_plate();
    let saved = SavedVersion::of(&s, "bore");
    let same = run(&mut s, "annotation.compare", json!({"path": saved.path}));
    // Three datums, one dimension, three frames.
    assert_eq!(same["counts"], json!([{"change": "unchanged", "count": 7}]), "{same}");
    assert!(same["rows"].as_array().unwrap().iter().all(|r| r["matched_by"] == "id" && r["causes"].is_null()), "{same}");
    assert_eq!((same["total"].as_u64(), same["next_offset"].is_null(), same["warnings"].is_null()), (Some(7), true, true), "{same}");

    // ±0.05 lets the hole be 11.95 to 12.05, 0.1 wide; ±0.02 11.98 to 12.02, 0.04 wide: 0.06 less.
    run(&mut s, "sketch.dimension_tolerance", json!({"sketch": plane, "dimension": size, "tolerance": {"plus": 0.02, "minus": 0.02}}));
    // The leader goes to the other side of the same hole wall.
    run(&mut s, "annotation.frame.edit", json!({"frame": profile, "set": {"controls": {"face": [34, 20, 15]}}}));
    let (doc, steps) = (s.doc.clone(), s.undo.len());
    let bytes = std::fs::read(&saved.path).unwrap();
    let reply = run(&mut s, "annotation.compare", json!({"path": saved.path}));
    assert_eq!(
        reply["counts"],
        json!([{"change": "tighter", "count": 1}, {"change": "presentation_only", "count": 1}, {"change": "unchanged", "count": 5}]),
        "{reply}"
    );
    let bore = compared(&reply, "dimension", size.as_str());
    assert_eq!((bore["change"].as_str(), reasons(&bore)), (Some("tighter"), vec![reason("tolerance", "tighter")]), "{bore}");
    let cause = &bore["causes"][0];
    assert_eq!(cause["before"], json!({"text": "±0.05", "upper": 0.05, "lower": -0.05, "max": 12.05, "min": 11.95}), "{bore}");
    assert_eq!(cause["after"], json!({"text": "±0.02", "upper": 0.02, "lower": -0.02, "max": 12.02, "min": 11.98}), "{bore}");
    assert_eq!((cause["delta"].as_f64(), cause["unit"].as_str()), (Some(-0.06), Some("mm")), "{bore}");
    assert_eq!((bore["before"]["text"].as_str(), bore["after"]["text"].as_str()), (Some("⌀12 ±0.05"), Some("⌀12 ±0.02")), "{bore}");
    let leader = compared(&reply, "frame", profile);
    assert_eq!((leader["change"].as_str(), reasons(&leader)), (Some("presentation_only"), vec![reason("leader", "presentation_only")]), "{leader}");
    assert_eq!((leader["causes"][0]["before"].clone(), leader["causes"][0]["after"].clone()), (json!([46.0, 20.0, 15.0]), json!([34.0, 20.0, 15.0])));
    // Read-only: neither design changed, nothing to undo, the file is as it was.
    assert_eq!((&s.doc, s.undo.len()), (&doc, steps));
    assert_eq!(std::fs::read(&saved.path).unwrap(), bytes);

    // Both on one requirement: a row reads as the graver one and lists both, and where it is shown.
    run(&mut s, "annotation.frame.edit", json!({"frame": profile, "set": {"tolerance_mm": 0.25, "at": [55, 20]}}));
    let reply = run(&mut s, "annotation.compare", json!({"path": saved.path}));
    let both = compared(&reply, "frame", profile);
    assert_eq!(both["change"], "looser", "{both}");
    assert_eq!(reasons(&both), vec![reason("tolerance", "looser"), reason("place", "presentation_only"), reason("leader", "presentation_only")]);
    let value = &both["causes"][0];
    assert_eq!((value["before"].as_f64(), value["after"].as_f64(), value["delta"].as_f64()), (Some(0.1), Some(0.25), Some(0.15)), "{both}");
    assert_eq!(compared(&reply, "frame", position)["change"], "unchanged", "{reply}");
}

/// Another unit alone changes no requirement, and a standard only where one was chosen.
#[test]
fn annotation_compare_reads_another_unit_as_equal_and_a_chosen_standard_as_a_change() {
    let (mut s, _, size, _) = annotated_plate();
    let saved = SavedVersion::of(&s, "units");
    run(&mut s, "document.units", json!({"units": "in"}));
    let reply = run(&mut s, "annotation.compare", json!({"path": saved.path}));
    assert_eq!(reply["counts"], json!([{"change": "unchanged", "count": 7}]), "{reply}");
    let warnings = reply["warnings"].to_string();
    assert!(warnings.contains("in mm and this one in in") && warnings.contains("ISO and ASME"), "{reply}");
    // Both texts are in the open design's unit: 12 mm are 0.4724 in.
    let bore = compared(&reply, "dimension", size.as_str());
    assert_eq!(bore["before"]["text"], bore["after"]["text"], "{bore}");
    assert!(bore["after"]["text"].as_str().unwrap().starts_with("⌀0.4724"), "{bore}");

    run(&mut s, "document.units", json!({"units": "mm"}));
    run(&mut s, "annotation.standard", json!({"standard": "asme"}));
    let reply = run(&mut s, "annotation.compare", json!({"path": saved.path}));
    let standard = &reply["rows"][0];
    assert_eq!((standard["kind"].as_str(), standard["change"].as_str()), (Some("standard"), Some("changed")), "{reply}");
    assert_eq!((standard["causes"][0]["before"].as_str(), standard["causes"][0]["after"].as_str()), (Some("iso"), Some("asme")), "{reply}");
}

/// A controlled face that was trimmed or grew says which area it lost and gained, though every
/// value stayed.
#[test]
fn annotation_compare_names_the_area_a_trimmed_face_lost_and_gained() {
    let (mut s, _, _, [.., flat]) = annotated_plate();
    let saved = SavedVersion::of(&s, "scope");
    let scope = |s: &mut Session| {
        let reply = run(s, "annotation.compare", json!({"path": saved.path}));
        let row = compared(&reply, "frame", flat);
        (reasons(&row), row["change"].clone(), row["causes"].as_array().unwrap().iter().find(|c| c["what"] == "scope").unwrap().clone())
    };
    let near = |v: &Value, mm2: f64| (v.as_f64().unwrap() - mm2).abs() < 1e-3;
    // The top is 80 × 40 = 3200 mm². A notch takes the last 20 mm of its length: 20 × 40 = 800.
    run(&mut s, "solid.box", json!({"corner": [60, -1, 20], "length": 21, "width": 42, "height": 11, "operation": "cut", "name": "Notch"}));
    let (why, change, cause) = scope(&mut s);
    assert_eq!((why, change), (vec![reason("scope", "changed")], json!("changed")), "{cause}");
    assert!(near(&cause["before"], 3200.0) && near(&cause["after"], 2400.0) && near(&cause["delta"], -800.0), "{cause}");
    assert!(near(&cause["lost_mm2"], 800.0) && near(&cause["added_mm2"], 0.0) && cause["unit"] == "mm2", "{cause}");
    run(&mut s, "edit.undo", json!({}));
    // The box 10 mm longer: 10 × 40 = 400 more, and nothing lost.
    let base = s.doc.features[0].id;
    run(&mut s, "timeline.edit", json!({"feature": base, "set": {"length": 90}}));
    let (why, change, cause) = scope(&mut s);
    assert_eq!((why, change), (vec![reason("scope", "changed")], json!("changed")), "{cause}");
    assert!(near(&cause["after"], 3600.0) && near(&cause["lost_mm2"], 0.0) && near(&cause["added_mm2"], 400.0), "{cause}");
    // Longer and notched at once: 10 × 40 gained, the last 20 mm of the old length lost.
    run(&mut s, "solid.box", json!({"corner": [60, -1, 20], "length": 20, "width": 42, "height": 11, "operation": "cut", "name": "Slot"}));
    let (why, change, cause) = scope(&mut s);
    // The slot leaves the top in two pieces, 60 × 40 and 10 × 40: which one the frame means isn't
    // known, so it stays open, with the areas beside it.
    assert_eq!((why, change), (vec![reason("reference", "unresolved"), reason("scope", "changed")], json!("unresolved")), "{cause}");
    assert!(near(&cause["after"], 2800.0) && near(&cause["lost_mm2"], 800.0) && near(&cause["added_mm2"], 400.0), "{cause}");
}

/// A curved face is measured, and an unchanged one on a body that changed elsewhere is unchanged.
#[test]
fn annotation_compare_measures_a_curved_face_and_leaves_an_untouched_one_unchanged() {
    let (mut s, _, size, [position, profile, _]) = annotated_plate();
    let saved = SavedVersion::of(&s, "curved");
    // The notch ends at x 60, clear of the hole (34 to 46): its wall and rim are as they were.
    run(&mut s, "solid.box", json!({"corner": [60, -1, 20], "length": 21, "width": 42, "height": 11, "operation": "cut", "name": "Notch"}));
    let reply = run(&mut s, "annotation.compare", json!({"path": saved.path}));
    for row in [compared(&reply, "frame", profile), compared(&reply, "frame", position), compared(&reply, "dimension", size.as_str())] {
        assert_eq!(row["change"], "unchanged", "{row}");
    }
    // The box 30 instead of 40 deep: the wall π × 12 × 40 = 1507.96 mm² is π × 12 × 30 = 1130.97.
    let base = s.doc.features[0].id;
    run(&mut s, "timeline.edit", json!({"feature": base, "set": {"width": 30}}));
    let reply = run(&mut s, "annotation.compare", json!({"path": saved.path}));
    let wall = compared(&reply, "frame", profile);
    assert_eq!((wall["change"].as_str(), reasons(&wall)), (Some("changed"), vec![reason("scope", "changed")]), "{wall}");
    let cause = &wall["causes"][0];
    let near = |v: &Value, want: f64| (v.as_f64().unwrap() - want).abs() < 1e-3;
    assert!(near(&cause["before"], 480.0 * std::f64::consts::PI) && near(&cause["after"], 360.0 * std::f64::consts::PI), "{wall}");
    assert!(cause["lost_mm2"].is_null(), "a curved face's lost and added parts aren't told apart: {wall}");
}

/// What can't be compared is `changed`, never tighter: another datum order, modifier or
/// characteristic, another size, a fit; the same limits written another way only look different.
#[test]
fn annotation_compare_calls_only_comparable_limits_tighter_or_looser() {
    let (mut s, plane, size, [position, ..]) = annotated_plate();
    let saved = SavedVersion::of(&s, "limits");
    let frame = |s: &mut Session, set: Value| {
        run(s, "annotation.frame.edit", json!({"frame": position, "set": set}));
        let reply = run(s, "annotation.compare", json!({"path": saved.path}));
        run(s, "edit.undo", json!({}));
        compared(&reply, "frame", position)
    };
    let swapped = frame(&mut s, json!({"datums": [{"letters": "A"}, {"letters": "C"}, {"letters": "B"}]}));
    assert_eq!((swapped["change"].as_str(), reasons(&swapped)), (Some("changed"), vec![reason("datums", "changed")]), "{swapped}");
    assert_eq!((swapped["causes"][0]["before"].clone(), swapped["causes"][0]["after"].clone()), (json!(["A", "B", "C"]), json!(["A", "C", "B"])));
    assert!(swapped["causes"][0]["why"].as_str().unwrap().contains("another order"), "{swapped}");
    let tighter = frame(&mut s, json!({"tolerance_mm": 0.04}));
    assert_eq!((tighter["change"].as_str(), tighter["causes"][0]["delta"].as_f64()), (Some("tighter"), Some(-0.06)), "{tighter}");
    // A smaller value with the modifier gone too: half as wide says nothing about which is tighter.
    let modifier = frame(&mut s, json!({"tolerance_mm": 0.05, "material": "none"}));
    assert_eq!(
        (modifier["change"].as_str(), reasons(&modifier)),
        (Some("changed"), vec![reason("material", "changed"), reason("tolerance", "changed")]),
        "{modifier}"
    );
    assert_eq!((modifier["causes"][0]["before"].as_str(), modifier["causes"][0]["after"].as_str()), (Some("maximum"), Some("none")), "{modifier}");

    let limits = |s: &mut Session, tolerance: Value| {
        run(s, "sketch.dimension_tolerance", json!({"sketch": plane, "dimension": size, "tolerance": tolerance}));
        let reply = run(s, "annotation.compare", json!({"path": saved.path}));
        run(s, "edit.undo", json!({}));
        let row = compared(&reply, "dimension", size.as_str());
        (row["change"].as_str().unwrap().to_owned(), row["causes"][0]["what"].as_str().unwrap().to_owned(), row["causes"][0]["delta"].as_f64())
    };
    let is = |change: &str, what: &str, delta: Option<f64>| (change.to_owned(), what.to_owned(), delta);
    // ⌀12 ±0.05 is 11.95 to 12.05, 0.1 wide.
    assert_eq!(limits(&mut s, json!({"upper": 12.05, "lower": 11.95})), is("presentation_only", "tolerance_form", Some(0.0)));
    assert_eq!(limits(&mut s, json!({"upper": 12.05, "lower": 11.9})), is("looser", "tolerance", Some(0.05)));
    assert_eq!(limits(&mut s, json!({"plus": 0.05, "minus": 0.0})), is("tighter", "tolerance", Some(-0.05)));
    // 12 to 12.08 allows what 11.95 to 12.05 doesn't, and the other way round.
    assert_eq!(limits(&mut s, json!({"plus": 0.08, "minus": 0.0})), is("changed", "tolerance", Some(-0.02)));
    assert_eq!(limits(&mut s, json!({"fit": "H7"})), is("changed", "tolerance", None));
    assert_eq!(limits(&mut s, Value::Null), is("changed", "tolerance", None));

    // The hole ⌀14 and its tolerance smaller: another size, so not a tighter one.
    let hole = s.doc.features.iter().find(|f| f.name == "Hole").unwrap().id;
    run(&mut s, "timeline.edit", json!({"feature": hole, "set": {"radius": 7}}));
    run(&mut s, "sketch.dimension_tolerance", json!({"sketch": plane, "dimension": size, "tolerance": {"plus": 0.02, "minus": 0.02}}));
    let reply = run(&mut s, "annotation.compare", json!({"path": saved.path}));
    let bore = compared(&reply, "dimension", size.as_str());
    assert_eq!(bore["change"], "changed", "{bore}");
    assert_eq!(reasons(&bore), vec![reason("scope", "changed"), reason("nominal", "changed"), reason("tolerance", "changed")], "{bore}");
    let nominal = &bore["causes"][1];
    assert_eq!((nominal["before"].as_f64(), nominal["after"].as_f64(), nominal["delta"].as_f64()), (Some(12.0), Some(14.0), Some(2.0)), "{bore}");
}

/// An angle's limits are compared and shown in degrees.
#[test]
fn annotation_compare_shows_an_angles_limits_in_degrees() {
    let mut s = model_fixture();
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    run(
        &mut s,
        "sketch.dimension",
        json!({"sketch": plane, "entities": [{"edge": [0, 0, 15], "body": "Box"}, {"edge": [40, 0, 0], "body": "Box"}], "type": "angle", "text_at": [10, 10], "tolerance": {"plus": 0.5, "minus": 0.25}}),
    );
    let id = s.doc.annotations.planes[0].sketch.constraints.iter().find(|c| c.kind.is_dimension()).unwrap().id.clone();
    let saved = SavedVersion::of(&s, "angle");
    // 89.75° to 90.5° is 0.75° wide; 89.75° to 91° is 1.25° wide and holds all of it: 0.5° more.
    run(&mut s, "sketch.dimension_tolerance", json!({"sketch": plane, "dimension": id, "tolerance": {"plus": 1, "minus": 0.25}}));
    let row = compared(&run(&mut s, "annotation.compare", json!({"path": saved.path})), "dimension", id.as_str());
    assert_eq!((row["change"].as_str(), reasons(&row)), (Some("looser"), vec![reason("tolerance", "looser")]), "{row}");
    let cause = &row["causes"][0];
    assert_eq!(cause["before"], json!({"text": "+0.5/-0.25", "upper": 0.5, "lower": -0.25, "max": 90.5, "min": 89.75}), "{row}");
    assert_eq!(cause["after"], json!({"text": "+1/-0.25", "upper": 1.0, "lower": -0.25, "max": 91.0, "min": 89.75}), "{row}");
    assert_eq!((cause["delta"].as_f64(), cause["unit"].as_str()), (Some(0.5), Some("deg")), "{row}");
}

/// Without an id in common, letters, type and faces propose a counterpart; where several fit, all of
/// them stay open and name each other.
#[test]
fn annotation_compare_proposes_one_counterpart_and_leaves_several_open() {
    let (mut s, plane, size, [position, profile, flat]) = annotated_plate();
    // Two flatness frames on the top, alike but for their value.
    let twin = run(
        &mut s,
        "annotation.frame.add",
        json!({"plane": plane, "controls": {"face": [20, 20, 30]}, "at": [40, 45], "characteristic": "flatness", "tolerance_mm": 0.05}),
    )["id"]
        .as_u64()
        .unwrap();
    let saved = SavedVersion::of(&s, "ids");
    // The same requirements with other ids, as a design built again has them.
    let annotations = &mut s.doc_mut().annotations.planes[0];
    for frame in &mut annotations.frames {
        frame.id += 1000;
    }
    for datum in &mut annotations.datums {
        datum.id += 1000;
    }
    annotations.sketch.constraints.iter_mut().filter(|c| c.id == size).for_each(|c| c.id = "again".into());
    annotations
        .frames
        .iter_mut()
        .filter(|f| f.id == position + 1000)
        .for_each(|f| f.controls = solidcraft_doc::annotations::ModelControls::Dimension { constraint: "again".into() });
    let reply = run(&mut s, "annotation.compare", json!({"path": saved.path}));
    for (kind, id, by) in [
        ("frame", json!(position + 1000), "type_and_faces"),
        ("frame", json!(profile + 1000), "type_and_faces"),
        ("dimension", json!("again"), "type_and_faces"),
    ] {
        let row = compared(&reply, kind, id);
        assert_eq!((row["change"].as_str(), row["matched_by"].as_str()), (Some("unchanged"), Some(by)), "{row}");
    }
    let datums: Vec<_> = reply["rows"].as_array().unwrap().iter().filter(|r| r["kind"] == "datum").map(|r| r["matched_by"].as_str()).collect();
    assert_eq!(datums, vec![Some("letters_and_faces"); 3], "{reply}");
    // The two flatness frames of each version: four open rows, each with the other version's two.
    let open: Vec<&Value> = reply["rows"].as_array().unwrap().iter().filter(|r| r["change"] == "unresolved").collect();
    assert_eq!((open.len(), reply["counts"][0]["count"].as_u64()), (4, Some(4)), "{reply}");
    let ids = |r: &Value| r["candidates"].as_array().unwrap().iter().map(|c| c["id"].as_u64().unwrap()).collect::<Vec<_>>();
    for row in &open {
        let theirs = if row["after"].is_null() { vec![flat + 1000, twin + 1000] } else { vec![flat, twin] };
        assert_eq!((ids(row), row["matched_by"].is_null()), (theirs, true), "{row}");
    }
}

/// Two copies of a design edited apart can give one id to two requirements: an id alone pairs only
/// what has something in common.
#[test]
fn annotation_compare_does_not_trust_an_id_on_two_things_that_have_nothing_in_common() {
    let (mut s, _, _, [_, profile, flat]) = annotated_plate();
    let saved = SavedVersion::of(&s, "apart");
    // The profile and the flatness swap their ids: each is found by its type and face instead.
    let annotations = &mut s.doc_mut().annotations.planes[0];
    for frame in &mut annotations.frames {
        frame.id = if frame.id == profile {
            flat
        } else if frame.id == flat {
            profile
        } else {
            frame.id
        };
    }
    // Datum A's id is on the top now, lettered E: another letter and another face.
    let top = annotations.frames.iter().find(|f| f.id == profile).unwrap().controls.clone();
    let datum = annotations.datums[0].id;
    (annotations.datums[0].letters, annotations.datums[0].controls) = ("E".into(), top);
    let reply = run(&mut s, "annotation.compare", json!({"path": saved.path}));
    let flatness = compared(&reply, "frame", profile);
    assert_eq!((flatness["change"].as_str(), flatness["matched_by"].as_str()), (Some("unchanged"), Some("type_and_faces")), "{flatness}");
    assert_eq!((flatness["before"]["id"].as_u64(), flatness["after"]["id"].as_u64()), (Some(flat), Some(profile)), "{flatness}");
    let row = compared(&reply, "datum", datum);
    assert_eq!((row["change"].as_str(), row["matched_by"].is_null()), (Some("unresolved"), true), "{row}");
    assert_eq!((row["before"]["text"].as_str(), row["after"]["text"].as_str()), (Some("A"), Some("E")), "{row}");
    assert!(row["why"].as_str().unwrap().contains("one id"), "{row}");
    // The profile names datum A, which the open design doesn't have any more: open, not unchanged.
    let wall = compared(&reply, "frame", flat);
    assert_eq!((wall["change"].as_str(), reasons(&wall)), (Some("unresolved"), vec![reason("datum_feature", "unresolved")]), "{wall}");
}

/// A cut through a neighbouring face names an edge anew. An edge that is still one is the same edge;
/// one that is in two pieces on its body stays open.
#[test]
fn annotation_compare_follows_an_edge_whose_face_was_cut_in_two() {
    let (mut s, plane, size, _) = annotated_plate();
    let edge =
        json!({"plane": plane, "controls": {"edge": {"edge": [20, 0, 30]}}, "at": [20, 55], "characteristic": "straightness", "tolerance_mm": 0.05});
    let edge = run(&mut s, "annotation.frame.add", edge)["id"].as_u64().unwrap();
    let saved = SavedVersion::of(&s, "sawn");
    // A groove 5 deep from x 55 to 57, clear of the hole (34 to 46): the front is two faces now, and
    // the hole's rim on it is where it was. The top's front edge, 80 long, is 55 and 23 long pieces.
    let cut = |width: u32| json!({"corner": [55, -1, -1], "length": 2, "width": width, "height": 32, "operation": "cut", "name": "Groove"});
    run(&mut s, "solid.box", cut(6));
    let reply = run(&mut s, "annotation.compare", json!({"path": saved.path}));
    let row = compared(&reply, "dimension", size.as_str());
    assert_eq!((row["change"].as_str(), row["causes"].is_null()), (Some("unchanged"), true), "{row}");
    let row = compared(&reply, "frame", edge);
    assert_eq!((row["change"].as_str(), reasons(&row)), (Some("unresolved"), vec![reason("reference", "unresolved")]), "{row}");
    run(&mut s, "edit.undo", json!({}));
    // Cut through the whole depth it parts the body in two: the one the frame is on keeps one piece
    // of the edge, so that is the edge, shorter now.
    run(&mut s, "solid.box", cut(42));
    let reply = run(&mut s, "annotation.compare", json!({"path": saved.path}));
    assert_eq!(compared(&reply, "dimension", size.as_str())["change"], "unchanged", "{reply}");
    let row = compared(&reply, "frame", edge);
    assert_eq!((row["change"].as_str(), reasons(&row)), (Some("changed"), vec![reason("scope", "changed")]), "{row}");
}

/// A pattern's copies are numbered along its second direction first: another quantity there gives a
/// copy's name to another hole, so a frame on one stays open; along the first it doesn't.
#[test]
fn annotation_compare_leaves_a_frame_on_a_renumbered_copy_open() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 12, "base": [10, 10, -1], "operation": "cut", "targets": ["Plate"], "name": "Hole"}));
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features": ["Hole"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 20, "dir2": [0, 1, 0], "count2": 2, "spacing2": 15, "name": "Grid"}),
    );
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "top"}}))["plane"].as_u64().unwrap();
    // The third copy: second along X, first along Y, its wall at x 33.
    let frame = run(
        &mut s,
        "annotation.frame.add",
        json!({"plane": plane, "controls": {"face": [33, 10, 5]}, "at": [50, 20], "characteristic": "cylindricity", "tolerance_mm": 0.05}),
    )["id"]
        .as_u64()
        .unwrap();
    let saved = SavedVersion::of(&s, "pattern");
    let compare = |s: &mut Session, set: Value| {
        run(s, "timeline.edit", json!({"feature": "Grid", "set": {"pattern": set}}));
        let reply = run(s, "annotation.compare", json!({"path": saved.path}));
        run(s, "edit.undo", json!({}));
        compared(&reply, "frame", frame)
    };
    // One more along X: the names of the holes there were stay with them.
    let more = compare(&mut s, json!({"count1": "3"}));
    assert_eq!((more["change"].as_str(), more["causes"].is_null()), (Some("unchanged"), true), "{more}");
    // One more along Y: the name is the hole's at x 10, y 40 now.
    let renumbered = compare(&mut s, json!({"count2": "3"}));
    assert_eq!((renumbered["change"].as_str(), reasons(&renumbered)), (Some("unresolved"), vec![reason("identity", "unresolved")]), "{renumbered}");
}

/// A frame says that it moved only where its new face or edge surely isn't the old one. One made
/// again another way in the same place, or cut and renamed, stays open.
#[test]
fn annotation_compare_calls_only_what_is_surely_elsewhere_moved() {
    let (mut s, plane, ..) = annotated_plate();
    let mut frame = |controls: Value, characteristic: &str| {
        let set = json!({"plane": plane, "controls": controls, "at": [20, 55], "characteristic": characteristic, "tolerance_mm": 0.1});
        run(&mut s, "annotation.frame.add", set)["id"].as_u64().unwrap()
    };
    let round = frame(json!({"face": [46, 20, 15]}), "cylindricity");
    let edge = frame(json!({"edge": {"edge": [20, 0, 30]}}), "straightness");
    let saved = SavedVersion::of(&s, "again");
    // The bore deleted and drilled again, and its frame put on the wall it leaves at `x`.
    let drilled = |base: Value, axis: Value, x: u32| {
        let mut s = Session::new((*s.doc).clone());
        run(&mut s, "timeline.delete", json!({"feature": "Hole"}));
        run(&mut s, "solid.cylinder", json!({"radius": 6, "height": 42, "base": base, "axis": axis, "operation": "cut", "targets": ["Box"]}));
        run(&mut s, "annotation.frame.edit", json!({"frame": round, "set": {"controls": {"face": [x, 20, 15]}}}));
        compared(&run(&mut s, "annotation.compare", json!({"path": saved.path})), "frame", round)
    };
    // From the back instead of the front: the same wall from y 0 to 40, its axis the other way.
    let back = drilled(json!([40, 41, 15]), json!([0, -1, 0]), 46);
    assert_eq!((back["change"].as_str(), reasons(&back)), (Some("unresolved"), vec![reason("identity", "unresolved")]), "{back}");
    assert!(back["causes"][0]["why"].as_str().unwrap().contains("exactly where the old one was"), "{back}");
    // 5 mm beside it, as large: another wall.
    let beside = drilled(json!([45, -1, 15]), json!([0, 1, 0]), 51);
    assert_eq!(
        (beside["change"].as_str(), reasons(&beside)),
        (Some("moved_to_other_faces"), vec![reason("faces", "moved_to_other_faces")]),
        "{beside}"
    );
    // A saw cut at x 55 leaves 55 of the edge's 80 mm on the body and renames it. Picked again it has
    // the new name, but the old one leads to the same edge: shorter, not another one.
    let groove = json!({"corner": [55, -1, -1], "length": 2, "width": 42, "height": 32, "operation": "cut"});
    run(&mut s, "solid.box", groove);
    run(&mut s, "annotation.frame.edit", json!({"frame": edge, "set": {"controls": {"edge": {"edge": [20, 0, 30]}}}}));
    let row = compared(&run(&mut s, "annotation.compare", json!({"path": saved.path})), "frame", edge);
    assert_ne!(row["before"]["references"], row["after"]["references"], "{row}");
    assert_eq!((row["change"].as_str(), reasons(&row)), (Some("unresolved"), vec![reason("identity", "unresolved")]), "{row}");
}

/// Rims whose curve is only fitted, where a bore leaves a round bar: drilled from the other side they
/// are written another way, which proves neither the same wall nor another one.
#[test]
fn annotation_compare_leaves_a_wall_with_fitted_rims_open() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 60, "body_name": "Bar"}));
    let bore = |from: i32, way: i32| json!({"radius": 5, "height": 60, "base": [from, 0, 30], "axis": [way, 0, 0], "operation": "cut", "targets": ["Bar"], "name": "Bore"});
    run(&mut s, "solid.cylinder", bore(-30, 1));
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    let wall = json!({"plane": plane, "controls": {"face": [0, 0, 35]}, "at": [30, 40], "characteristic": "cylindricity", "tolerance_mm": 0.05});
    let wall = run(&mut s, "annotation.frame.add", wall)["id"].as_u64().unwrap();
    let saved = SavedVersion::of(&s, "bar");
    run(&mut s, "timeline.delete", json!({"feature": "Bore"}));
    run(&mut s, "solid.cylinder", bore(30, -1));
    run(&mut s, "annotation.frame.edit", json!({"frame": wall, "set": {"controls": {"face": [0, 0, 35]}, "tolerance_mm": 0.02}}));
    let row = compared(&run(&mut s, "annotation.compare", json!({"path": saved.path})), "frame", wall);
    let open = vec![reason("identity", "unresolved"), reason("tolerance", "changed")];
    assert_eq!((row["change"].as_str(), reasons(&row)), (Some("unresolved"), open), "{row}");
}

/// A face turned over lies where it did and looks the other way: that is a change, round or flat.
#[test]
fn annotation_compare_sees_a_face_that_was_turned_over() {
    let sheet = |round: bool| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        if round {
            run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
        } else {
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
        }
        run(&mut s, "sketch.finish", json!({}));
        if round {
            run(&mut s, "surface.extrude", json!({"sketch": "S", "distance": 20, "body_name": "Sheet"}));
        } else {
            run(&mut s, "surface.patch", json!({"sketch": "S", "body_name": "Sheet"}));
        }
        s
    };
    for (round, at, characteristic) in [(true, [0, -10, 10], "cylindricity"), (false, [5, 5, 0], "flatness")] {
        let mut s = sheet(round);
        let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
        let frame = json!({"plane": plane, "controls": {"face": at}, "at": [30, 20], "characteristic": characteristic, "tolerance_mm": 0.05});
        let frame = run(&mut s, "annotation.frame.add", frame)["id"].as_u64().unwrap();
        let saved = SavedVersion::of(&s, characteristic);
        run(&mut s, "surface.reverse_normal", json!({"body": "Sheet"}));
        let row = compared(&run(&mut s, "annotation.compare", json!({"path": saved.path})), "frame", frame);
        assert_eq!((row["change"].as_str(), reasons(&row)), (Some("changed"), vec![reason("scope", "changed")]), "{row}");
        assert!(row["causes"][0]["why"].as_str().unwrap().contains("looks the other way"), "{row}");
        // Turned back, it is as it was.
        run(&mut s, "surface.reverse_normal", json!({"body": "Sheet"}));
        let row = compared(&run(&mut s, "annotation.compare", json!({"path": saved.path})), "frame", frame);
        assert_eq!((row["change"].as_str(), row["causes"].is_null()), (Some("unchanged"), true), "{row}");
    }
}

/// Two placements of one part have the same faces and edges by name: a dimension on the other one is on
/// another edge, and each edge of a distance has one counterpart, not both the same.
#[test]
fn annotation_compare_tells_the_placements_of_one_part_apart() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Part"}))["component"].clone();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": "Block"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.copy", json!({"component": part, "translate": [40, 0, 0]}));
    let first = s.doc.occurrences[0].id;
    let copy = s.doc.occurrences.iter().map(|o| o.id).find(|id| *id != first).unwrap();
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "top"}}))["plane"].as_u64().unwrap();
    // `was` measured in the saved design and `is` in the open one, on edges of the two placements.
    let mut row = |was: Value, is: Value| {
        let measure = |s: &mut Session, entities: Value| {
            let tolerance = json!({"plus": 0.05, "minus": 0.05});
            run(s, "sketch.dimension", json!({"sketch": plane, "entities": entities, "text_at": [10, -15], "tolerance": tolerance}));
        };
        measure(&mut s, was);
        let saved = SavedVersion::of(&s, "placed");
        run(&mut s, "edit.undo", json!({}));
        measure(&mut s, is);
        let reply = run(&mut s, "annotation.compare", json!({"path": saved.path}));
        run(&mut s, "edit.undo", json!({}));
        reply["rows"][0].clone()
    };
    let on = |x: u32, y: u32, z: u32, placement: u32| json!({"edge": [x, y, z], "body": format!("Block (Part:{placement})")});
    // The front edge of the first block, 20 long, then the second's.
    let other = row(json!([on(10, 0, 10, 1)]), json!([on(50, 0, 10, 2)]));
    assert_eq!(
        (other["change"].as_str(), reasons(&other)[0].clone()),
        (Some("moved_to_other_faces"), reason("faces", "moved_to_other_faces")),
        "{other}"
    );
    let path = |side: &str| other[side]["references"][0]["path"].clone();
    assert_eq!((path("before"), path("after")), (json!([first]), json!([copy])), "{other}");
    let same = row(json!([on(10, 0, 10, 1)]), json!([on(10, 0, 10, 1)]));
    assert_eq!((same["change"].as_str(), same["causes"].is_null()), (Some("unchanged"), true), "{same}");
    // From the first block's left edge to the second's is 40; to the edge under that one it is 40 too.
    let gap = |z: u32| json!([on(0, 10, 10, 1), on(40, 10, z, 2)]);
    let same = row(gap(10), gap(10));
    assert_eq!((same["change"].as_str(), same["causes"].is_null()), (Some("unchanged"), true), "{same}");
    let under = row(gap(10), gap(0));
    assert_eq!((under["change"].as_str(), reasons(&under)), (Some("moved_to_other_faces"), vec![reason("faces", "moved_to_other_faces")]), "{under}");
}

/// A frame's tolerance is tighter only on the same thing at the same size: not on a bore that grew,
/// whether the frame is on its size or on its wall.
#[test]
fn annotation_compare_calls_no_frame_tighter_on_a_bore_of_another_size() {
    let (mut s, _, _, [position, profile, _]) = annotated_plate();
    let saved = SavedVersion::of(&s, "grown");
    for frame in [position, profile] {
        run(&mut s, "annotation.frame.edit", json!({"frame": frame, "set": {"tolerance_mm": 0.05}}));
    }
    let reply = run(&mut s, "annotation.compare", json!({"path": saved.path}));
    for frame in [position, profile] {
        let row = compared(&reply, "frame", frame);
        assert_eq!((row["change"].as_str(), reasons(&row)), (Some("tighter"), vec![reason("tolerance", "tighter")]), "{row}");
    }
    // ⌀12 to ⌀14.
    let hole = s.doc.features.iter().find(|f| f.name == "Hole").unwrap().id;
    run(&mut s, "timeline.edit", json!({"feature": hole, "set": {"radius": 7}}));
    let reply = run(&mut s, "annotation.compare", json!({"path": saved.path}));
    let row = compared(&reply, "frame", position);
    let grown = vec![reason("scope", "changed"), reason("nominal", "changed"), reason("tolerance", "changed")];
    assert_eq!((row["change"].as_str(), reasons(&row)), (Some("changed"), grown), "{row}");
    let nominal = &row["causes"][1];
    assert_eq!((nominal["before"].as_f64(), nominal["after"].as_f64(), nominal["delta"].as_f64()), (Some(12.0), Some(14.0), Some(2.0)), "{row}");
    let row = compared(&reply, "frame", profile);
    assert_eq!((row["change"].as_str(), reasons(&row)), (Some("changed"), vec![reason("scope", "changed"), reason("tolerance", "changed")]), "{row}");
}

/// A frame is read from its datums: one that isn't certain leaves it open, one that moved changes it.
/// A flat datum face that was only trimmed gives the same plane, and its own row says so.
#[test]
fn annotation_compare_carries_a_datum_that_is_open_or_moved_to_the_frames_that_name_it() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 12, "base": [10, 10, -1], "operation": "cut", "targets": ["Plate"], "name": "Hole"}));
    let grid =
        json!({"features": ["Hole"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 20, "dir2": [0, 1, 0], "count2": 2, "spacing2": 15, "name": "Grid"});
    run(&mut s, "solid.pattern.rectangular", grid);
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "top"}}))["plane"].as_u64().unwrap();
    // Datum A is the hole at x 30, y 10; the plate's left side is parallel to it.
    let datum =
        run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"face": [33, 10, 5]}, "at": [50, 10]}))["id"].as_u64().unwrap();
    let side = json!({"plane": plane, "controls": {"face": [0, 30, 5]}, "at": [-20, 30], "characteristic": "parallelism", "tolerance_mm": 0.1, "datums": [{"letters": "A"}]});
    let side = run(&mut s, "annotation.frame.add", side)["id"].as_u64().unwrap();
    let saved = SavedVersion::of(&s, "datum");
    run(&mut s, "annotation.frame.edit", json!({"frame": side, "set": {"tolerance_mm": 0.05}}));
    let compare = |s: &mut Session, set: Value| {
        run(s, "timeline.edit", json!({"feature": "Grid", "set": {"pattern": set}}));
        let reply = run(s, "annotation.compare", json!({"path": saved.path}));
        run(s, "edit.undo", json!({}));
        (compared(&reply, "datum", datum), compared(&reply, "frame", side))
    };
    // One more along X leaves the datum's hole its name; one more along Y gives it to another hole.
    let (hole, row) = compare(&mut s, json!({"count1": "3"}));
    assert_eq!((hole["change"].as_str(), row["change"].as_str()), (Some("unchanged"), Some("tighter")), "{row}");
    let (hole, row) = compare(&mut s, json!({"count2": "3"}));
    assert_eq!(hole["change"], "unresolved", "{hole}");
    let open = vec![reason("datum_feature", "unresolved"), reason("tolerance", "changed")];
    assert_eq!((row["change"].as_str(), reasons(&row)), (Some("unresolved"), open), "{row}");
    assert!(row["causes"][0]["why"].as_str().unwrap().starts_with("datum A: "), "{row}");

    // The position names C, the plate's back at y 40, and is on the bore's rim at y 0.
    let (mut s, _, _, [position, ..]) = annotated_plate();
    let saved = SavedVersion::of(&s, "back");
    run(&mut s, "annotation.frame.edit", json!({"frame": position, "set": {"tolerance_mm": 0.05}}));
    run(&mut s, "solid.box", json!({"corner": [60, -1, 20], "length": 21, "width": 42, "height": 11, "operation": "cut", "name": "Notch"}));
    let back = s.doc.annotations.planes[0].datums[2].id;
    let reply = run(&mut s, "annotation.compare", json!({"path": saved.path}));
    let row = compared(&reply, "frame", position);
    assert_eq!((compared(&reply, "datum", back)["change"].as_str(), row["change"].as_str()), (Some("changed"), Some("tighter")), "{reply}");
    // The plate 30 deep instead of 40: the back is at y 30.
    let base = s.doc.features[0].id;
    run(&mut s, "timeline.edit", json!({"feature": base, "set": {"width": 30}}));
    let row = compared(&run(&mut s, "annotation.compare", json!({"path": saved.path})), "frame", position);
    let moved = vec![reason("datum_feature", "changed"), reason("tolerance", "changed")];
    assert_eq!((row["change"].as_str(), reasons(&row)), (Some("changed"), moved), "{row}");
    assert!(row["causes"][0]["why"].as_str().unwrap().starts_with("datum C: "), "{row}");
}

/// One face, but another side of it, and corners that moved together: the size and the names stay.
#[test]
fn annotation_compare_sees_another_side_of_a_face_and_corners_that_moved() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "body_name": "Pad", "name": "Pad"}));
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "top"}}))["plane"].as_u64().unwrap();
    run(&mut s, "sketch.project", json!({"sketch": plane, "refs": [{"face": [20, 20, 10], "body": "Pad"}]}));
    // The top's corners at x 0 and at x 40: its left and its right side, 40 long both.
    let corners = |s: &Session, x: f64| -> Vec<String> {
        let points = &s.doc.annotations.planes[0].sketch.points;
        points.iter().filter(|p| p.link.is_some() && (p.pos.x - x).abs() < 1e-6).map(|p| p.id.clone()).collect()
    };
    let (left, right) = (corners(&s, 0.0), corners(&s, 40.0));
    assert_eq!((left.len(), right.len()), (2, 2), "{:?}", s.doc.annotations.planes[0].sketch.points);
    run(&mut s, "sketch.dimension", json!({"sketch": plane, "entities": left, "text_at": [20, 20]}));
    let saved = SavedVersion::of(&s, "sides");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "sketch.dimension", json!({"sketch": plane, "entities": right, "text_at": [20, 20]}));
    let reply = run(&mut s, "annotation.compare", json!({"path": saved.path}));
    let row = &reply["rows"][0];
    assert_eq!((row["change"].as_str(), reasons(row)), (Some("changed"), vec![reason("measures", "changed")]), "{row}");
    assert_eq!(row["before"]["references"], row["after"]["references"], "one face: {row}");

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "body_name": "Pad", "name": "Pad"}));
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    let ends = json!([{"vertex": [0, 0, 10], "body": "Pad"}, {"vertex": [40, 0, 10], "body": "Pad"}]);
    run(&mut s, "sketch.dimension", json!({"sketch": plane, "entities": ends, "text_at": [20, 30]}));
    let saved = SavedVersion::of(&s, "corners");
    let reply = run(&mut s, "annotation.compare", json!({"path": saved.path}));
    assert_eq!(reply["counts"], json!([{"change": "unchanged", "count": 1}]), "{reply}");
    // The pad 15 high: both corners go up by 5 and stay 40 apart.
    run(&mut s, "timeline.edit", json!({"feature": "Pad", "set": {"height": 15}}));
    let reply = run(&mut s, "annotation.compare", json!({"path": saved.path}));
    let row = &reply["rows"][0];
    assert_eq!((row["change"].as_str(), reasons(row)), (Some("changed"), vec![reason("scope", "changed"); 2]), "{row}");
}

/// A projection whose placement was deleted keeps its last geometry: the dimension on it, and the datum
/// and frame on that dimension, measure nothing of the model and are open, never unchanged or tighter.
#[test]
fn annotation_compare_leaves_what_is_on_a_lost_projection_open() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Part"}))["component"].clone();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": "Block"}));
    run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 12, "base": [10, 10, -1], "operation": "cut", "targets": ["Block"]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let holder = run(&mut s, "component.create", json!({"name": "Holder"}))["component"].clone();
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.copy", json!({"component": part, "parent": holder, "translate": [40, 0, 0]}));
    let placed = |component: &Value, parent: &Value| {
        s.doc.occurrences.iter().find(|o| json!(o.component) == *component && json!(o.parent) == *parent).unwrap().id
    };
    let path = [placed(&holder, &json!(0)), placed(&part, &holder)];
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "top"}}))["plane"].as_u64().unwrap();
    // The rim of the second block's ⌀8 hole, whose middle is at x 50, y 10.
    let rim = json!([{"edge": [54, 10, 10], "body": "Block", "path": path}]);
    run(
        &mut s,
        "sketch.dimension",
        json!({"sketch": plane, "entities": rim, "type": "diameter", "text_at": [60, 30], "tolerance": {"plus": 0.05, "minus": 0.05}}),
    );
    let size = s.doc.annotations.planes[0].sketch.constraints.iter().find(|c| c.kind.is_dimension()).unwrap().id.clone();
    let on = json!({"dimension": size});
    let datum = run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": on, "at": [60, 20]}))["id"].as_u64().unwrap();
    let frame = json!({"plane": plane, "controls": on, "at": [60, 40], "characteristic": "straightness", "tolerance_mm": 0.1, "diameter": true});
    let frame = run(&mut s, "annotation.frame.add", frame)["id"].as_u64().unwrap();
    let saved = SavedVersion::of(&s, "lost");
    run(&mut s, "annotation.frame.edit", json!({"frame": frame, "set": {"tolerance_mm": 0.05}}));
    let rows = |s: &mut Session, path: &str| {
        let reply = run(s, "annotation.compare", json!({"path": path}));
        [compared(&reply, "dimension", size.as_str()), compared(&reply, "datum", datum), compared(&reply, "frame", frame)]
    };
    let words = |rows: &[Value; 3]| rows.each_ref().map(|r| r["change"].as_str().unwrap().to_owned());
    assert_eq!(words(&rows(&mut s, &saved.path)), ["unchanged", "unchanged", "tighter"]);
    // The part stays where it is placed first, so its body and the rim's name are still found.
    run(&mut s, "component.delete", json!({"component": "Holder"}));
    let lost = rows(&mut s, &saved.path);
    assert_eq!(words(&lost), ["unresolved"; 3], "{lost:?}");
    let gone = reason("reference", "unresolved");
    let causes = [vec![gone.clone()], vec![gone.clone()], vec![gone, reason("tolerance", "changed")]];
    assert_eq!(lost.each_ref().map(reasons), causes, "{lost:?}");
    for row in &lost {
        assert_eq!((row["before"]["status"].as_str(), row["after"]["status"].as_str()), (Some("ok"), Some("lost")), "{row}");
    }
    // Gone in both versions is no more known.
    let without = SavedVersion::of(&s, "without");
    assert_eq!(words(&rows(&mut s, &without.path)), ["unresolved"; 3]);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(words(&rows(&mut s, &saved.path)), ["unchanged", "unchanged", "tighter"]);
}

/// A corner is found by its name however an older build spelled it (`F2:blend:A|B` for `F2:blend(A|B)`),
/// and after a cut elsewhere renamed the faces that meet there.
#[test]
fn annotation_compare_finds_a_corner_by_an_older_spelling_of_its_name() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "body_name": "Pad", "name": "Pad"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 5]], "radius": 5, "body": "Pad"}));
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "top"}}))["plane"].as_u64().unwrap();
    // On the top's front side, from where the 5 mm fillet ends to the corner at x 40: 35 mm.
    let ends = json!([{"vertex": [5, 0, 10], "body": "Pad"}, {"vertex": [40, 0, 10], "body": "Pad"}]);
    run(&mut s, "sketch.dimension", json!({"sketch": plane, "entities": ends, "text_at": [20, -10]}));
    // The same design with the fillet's name as builds before the parentheses wrote it.
    let mut old = (*s.doc).clone();
    let names = old.annotations.planes[0].sketch.links.iter_mut().filter_map(|l| l.vertex_name.as_mut());
    let respelled: Vec<_> = names.filter(|n| n.contains(":blend(")).map(|n| *n = n.replace(":blend(", ":blend:").replace(')', "")).collect();
    assert_eq!(respelled.len(), 1);
    let mut old = Session::new(old);
    let (before, today) = (SavedVersion::of(&old, "spelled"), SavedVersion::of(&s, "today"));
    let row = |s: &mut Session, saved: &SavedVersion| run(s, "annotation.compare", json!({"path": saved.path}))["rows"][0].clone();
    for row in [row(&mut s, &before), row(&mut old, &today), row(&mut old, &before)] {
        assert_eq!((row["change"].as_str(), row["causes"].is_null()), (Some("unchanged"), true), "{row}");
    }
    // A groove from x 18 to 22 cuts the top in two and notches the front; neither corner is on it.
    let groove = json!({"corner": [18, -1, 5], "length": 4, "width": 42, "height": 6, "operation": "cut", "name": "Groove"});
    run(&mut s, "solid.box", groove);
    let cut = row(&mut s, &before);
    assert_eq!((cut["change"].as_str(), cut["causes"].is_null()), (Some("unchanged"), true), "{cut}");
    run(&mut s, "edit.undo", json!({}));
    // 15 high: both corners go up by 5 and stay 35 apart.
    run(&mut s, "timeline.edit", json!({"feature": "Pad", "set": {"height": 15}}));
    let up = row(&mut s, &before);
    assert_eq!((up["change"].as_str(), reasons(&up)), (Some("changed"), vec![reason("scope", "changed"); 2]), "{up}");
}

/// Added, removed, on another face, and on a face that is gone.
#[test]
fn annotation_compare_lists_added_removed_moved_and_lost_requirements() {
    let (mut s, plane, size, [position, profile, flat]) = annotated_plate();
    let saved = SavedVersion::of(&s, "moved");
    // The flatness goes from the top to the bottom, the profile goes, a new flatness is on the front.
    run(&mut s, "annotation.frame.edit", json!({"frame": flat, "set": {"controls": {"face": [20, 20, 0]}, "tolerance_mm": 0.01}}));
    run(&mut s, "annotation.frame.delete", json!({"frame": profile}));
    let front = run(
        &mut s,
        "annotation.frame.add",
        json!({"plane": plane, "controls": {"face": [10, 0, 5]}, "at": [10, 5], "characteristic": "flatness", "tolerance_mm": 0.02}),
    )["id"]
        .as_u64()
        .unwrap();
    let reply = run(&mut s, "annotation.compare", json!({"path": saved.path}));
    let moved = compared(&reply, "frame", flat);
    assert_eq!(moved["change"], "moved_to_other_faces", "{moved}");
    assert_eq!(
        reasons(&moved),
        vec![reason("faces", "moved_to_other_faces"), reason("tolerance", "changed")],
        "a smaller value elsewhere isn't tighter: {moved}"
    );
    assert_eq!(compared(&reply, "frame", profile)["change"], "removed", "{reply}");
    let added = compared(&reply, "frame", front);
    assert_eq!((added["change"].as_str(), added["before"].is_null()), (Some("added"), true), "{added}");
    // The rows come in the order a person needs them: what is open first, what is unchanged last.
    let order: Vec<&str> = reply["rows"].as_array().unwrap().iter().map(|r| r["change"].as_str().unwrap()).collect();
    assert_eq!(order, ["moved_to_other_faces", "added", "removed", "unchanged", "unchanged", "unchanged", "unchanged", "unchanged"], "{reply}");

    // The hole deleted and made again is another face by name, in the very same place: not a move,
    // and not taken for the same one either.
    let mut rebuilt = Session::new((*s.doc).clone());
    let bore = json!({"radius": 6, "height": 42, "base": [40, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Box"], "name": "Hole"});
    let wall = json!({"plane": plane, "controls": {"face": [46, 20, 15]}, "at": [50, 20], "characteristic": "cylindricity", "tolerance_mm": 0.1});
    let round = run(&mut rebuilt, "annotation.frame.add", wall)["id"].as_u64().unwrap();
    let with_round = SavedVersion::of(&rebuilt, "rebuilt");
    run(&mut rebuilt, "timeline.delete", json!({"feature": "Hole"}));
    run(&mut rebuilt, "solid.cylinder", bore);
    run(&mut rebuilt, "annotation.frame.edit", json!({"frame": round, "set": {"controls": {"face": [46, 20, 15]}, "tolerance_mm": 0.05}}));
    let reply = run(&mut rebuilt, "annotation.compare", json!({"path": with_round.path}));
    let row = compared(&reply, "frame", round);
    assert_eq!(
        (row["change"].as_str(), reasons(&row)),
        (Some("unresolved"), vec![reason("identity", "unresolved"), reason("tolerance", "changed")]),
        "{row}"
    );
    assert!(row["causes"][0]["why"].as_str().unwrap().contains("exactly where the old one was"), "{row}");

    // A body with another name is the same body; a hole that is gone leaves its size open.
    run(&mut s, "body.rename", json!({"body": "Box", "name": "Housing"}));
    let reply = run(&mut s, "annotation.compare", json!({"path": saved.path}));
    assert_eq!(compared(&reply, "dimension", size.as_str())["change"], "unchanged", "{reply}");
    assert!(reply["warnings"].to_string().contains("`Box` is `Housing` now"), "{reply}");
    run(&mut s, "timeline.delete", json!({"feature": "Hole"}));
    let reply = run(&mut s, "annotation.compare", json!({"path": saved.path}));
    for row in [compared(&reply, "dimension", size.as_str()), compared(&reply, "frame", position)] {
        assert_eq!((row["change"].as_str(), row["after"]["status"].as_str()), (Some("unresolved"), Some("lost")), "{row}");
        assert_eq!(row["causes"][0]["what"], "reference", "{row}");
    }
}

/// The design's own file is the default, a component narrows the reply, and a file that isn't there,
/// isn't a design or is of another design is said to be.
#[test]
fn annotation_compare_refuses_files_it_cannot_read_and_matches_nothing_of_another_design() {
    let (mut s, [a, b]) = two_part_fixture();
    for (plane, x) in [(a, 0), (b, 100)] {
        run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"face": [x + 5, 5, 10]}, "at": [0, 0]}));
    }
    assert!(refused(&mut s, "annotation.compare", json!({})).contains("give `path`"));
    let saved = SavedVersion::of(&s, "files");
    let own = saved.dir.join("Own.sc").to_string_lossy().into_owned();
    run(&mut s, "file.save_as", json!({"path": own}));
    let datum = s.doc.annotations.planes[1].datums[0].id;
    run(&mut s, "annotation.datum.edit", json!({"datum": datum, "set": {"letters": "D"}}));
    let reply = run(&mut s, "annotation.compare", json!({}));
    assert_eq!(reply["path"], json!(own));
    assert_eq!(reply["counts"], json!([{"change": "changed", "count": 1}, {"change": "unchanged", "count": 1}]), "{reply}");
    let component = s.doc.components.iter().find(|c| c.name == "PartA").unwrap().id;
    let reply = run(&mut s, "annotation.compare", json!({"component": component}));
    assert_eq!((reply["total"].as_u64(), reply["rows"][0]["component"].as_u64()), (Some(1), Some(component)), "{reply}");
    assert_eq!(reply["rows"][0]["change"], "unchanged", "{reply}");

    let file = |name: &str, bytes: &[u8]| {
        let path = saved.dir.join(name).to_string_lossy().into_owned();
        std::fs::write(&path, bytes).unwrap();
        path
    };
    let whole = std::fs::read(&saved.path).unwrap();
    let absent = saved.dir.join("absent.sc").to_string_lossy().into_owned();
    let doc = s.doc.clone();
    for (path, why) in [
        (absent, "can't be read"),
        (saved.dir.to_string_lossy().into_owned(), "can't be read"),
        (file("empty.sc", b""), "isn't a design"),
        (file("text.sc", b"not a design"), "isn't a design"),
        (file("other.json", b"{\"a\": 1}"), "isn't a design"),
        (file("cut.sc", &whole[..whole.len() / 2]), "isn't a design"),
        (" ".into(), "not blank"),
        ("x".repeat(5000), "4096"),
    ] {
        let said = refused(&mut s, "annotation.compare", json!({"path": path}));
        assert!(said.contains(why), "{path}: {said}");
    }
    for wrong in
        [json!({"limit": 0}), json!({"limit": 1001}), json!({"component": 999}), json!({"revision": 1}), json!({"path": 7}), json!({"offset": -1})]
    {
        refused(&mut s, "annotation.compare", wrong);
    }
    assert_eq!(s.doc, doc);

    // Another design with annotations of its own: some of its ids are this one's too, and nothing
    // is taken for its counterpart.
    let mut other = Session::default();
    run(&mut other, "solid.sphere", json!({"radius": 9, "name": "Ball"}));
    let other = SavedVersion::of(&other, "other");
    let reply = run(&mut s, "annotation.compare", json!({"path": other.path}));
    assert_eq!(reply["counts"], json!([{"change": "unresolved", "count": 2}]), "{reply}");
    assert!(reply["warnings"].to_string().contains("no feature in common"), "{reply}");
}

/// Thousands of annotations: every one is counted, a page lists at most `limit`, and a design with
/// more than one call compares is refused with the way to narrow it.
#[test]
fn annotation_compare_pages_thousands_of_annotations() {
    let (mut s, _, _, [.., flat]) = annotated_plate();
    let plane = s.doc.annotations.planes[0].clone();
    let frame = plane.frames.iter().find(|f| f.id == flat).unwrap().clone();
    // `planes` more planes, a thousand frames on each.
    let fill = |s: &mut Session, planes: u64| {
        let doc = s.doc_mut();
        doc.annotations.planes.truncate(1);
        for p in 0..planes {
            let base = 100_000 * (p + 1);
            let frames = (1..=1000).map(|i| solidcraft_doc::annotations::ModelFrame { id: base + i, ..frame.clone() }).collect();
            doc.annotations.planes.push(solidcraft_doc::annotations::AnnotationPlane {
                id: base,
                sketch: solidcraft_sketch::Sketch::new(),
                datums: Vec::new(),
                frames,
                ..plane.clone()
            });
        }
    };
    fill(&mut s, 3);
    let saved = SavedVersion::of(&s, "many");
    // Every other frame of the last plane is tighter.
    for frame in s.doc_mut().annotations.planes[3].frames.iter_mut().step_by(2) {
        frame.zone.value_mm = 0.01;
    }
    let first = run(&mut s, "annotation.compare", json!({"path": saved.path}));
    assert_eq!(first["counts"], json!([{"change": "tighter", "count": 500}, {"change": "unchanged", "count": 2507}]));
    assert_eq!((first["total"].as_u64(), first["next_offset"].as_u64(), first["rows"].as_array().unwrap().len()), (Some(3007), Some(200), 200));
    let mut seen = std::collections::BTreeSet::new();
    let (mut offset, mut pages) = (json!(0), 0);
    while !offset.is_null() {
        let page = run(&mut s, "annotation.compare", json!({"path": saved.path, "limit": 1000, "offset": offset}));
        for row in page["rows"].as_array().unwrap() {
            assert!(seen.insert(format!("{} {}", row["kind"], row["after"]["id"])), "listed twice: {row}");
        }
        offset = page["next_offset"].clone();
        pages += 1;
    }
    assert_eq!((seen.len(), pages), (3007, 4));
    let past = run(&mut s, "annotation.compare", json!({"path": saved.path, "offset": u64::from(u32::MAX)}));
    assert_eq!((past["rows"].clone(), past["next_offset"].is_null(), past["total"].as_u64()), (json!([]), true, Some(3007)));
    // The same three thousand with other ids: each could be any of them, so all stay open, and a row
    // names twenty of its candidates.
    for frame in s.doc_mut().annotations.planes.iter_mut().skip(1).flat_map(|p| &mut p.frames) {
        frame.id += 500_000;
    }
    let open = run(&mut s, "annotation.compare", json!({"path": saved.path, "limit": 1}));
    assert_eq!(open["counts"], json!([{"change": "unresolved", "count": 6000}, {"change": "unchanged", "count": 7}]));
    assert_eq!(open["rows"][0]["candidates"].as_array().unwrap().len(), 20);
    // Someone who stops waiting stops the comparison.
    let progress = Arc::new(solidcraft_doc::progress::Progress::default());
    progress.cancel();
    let stopped = solidcraft_doc::progress::watch(progress, || s.execute("annotation.compare", &json!({"path": saved.path})));
    assert!(stopped.unwrap_err().to_string().contains("cancelled"));
    fill(&mut s, 20);
    let said = refused(&mut s, "annotation.compare", json!({"path": saved.path}));
    assert!(said.contains("20007") && said.contains("component"), "{said}");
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
    assert_eq!((dim["text"].as_str(), dim["status"].as_str()), (Some("⌀12 ±0.05"), Some("ok")), "{dims}");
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

/// Two components, PartA with `BodyA` and PartB with `BodyB` 100 mm beside it, each a
/// 40 × 40 × 10 plate with a Ø12 hole through it, and an annotation plane for each seen from the
/// top: the session and the two planes.
fn two_part_fixture() -> (Session, [u64; 2]) {
    let mut s = Session::default();
    let planes = [("PartA", "BodyA", 0), ("PartB", "BodyB", 100)].map(|(part, body, x)| {
        run(&mut s, "component.create", json!({"name": part}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [x, 0, 0], "body_name": body}));
        run(&mut s, "solid.cylinder", json!({"radius": 6, "height": 12, "base": [x + 20, 20, -1], "operation": "cut", "targets": [body]}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        let component = s.doc.components.iter().find(|c| c.name == part).unwrap().id;
        run(&mut s, "annotation.plane.add", json!({"component": component, "on": {"view": "top"}}))["plane"].as_u64().unwrap()
    });
    (s, planes)
}

/// Exports `s` to STEP with PMI: the reply's `pmi` and the file's text.
fn export_pmi(s: &mut Session, mut params: Value) -> (Value, String) {
    let dir = std::env::temp_dir().join(format!("solidcraft-pmi-parts-{}-{:?}", std::process::id(), std::thread::current().id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Parts.step");
    params["path"] = json!(path.to_string_lossy());
    params["pmi"] = json!(true);
    let reply = run(s, "file.export_step", params);
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    (reply["pmi"].clone(), text)
}

/// Each parallelism tolerance of a STEP file: its name, the body its toleranced face is on, and
/// the body and surface of each face of the datum it names. Followed through the records: the
/// tolerance's datum system, its compartment, the datum, the datum feature, the face it
/// identifies, and the solid whose shell holds that face.
fn parallelism_ties(text: &str) -> Vec<(String, Vec<String>, Vec<(String, String)>)> {
    let ex = solidcraft_kernel::api::record::step::p21::parse(text).unwrap();
    let named = |kind: &str| ex.entities.iter().filter(|(_, e)| e.name() == kind).map(|(id, e)| (*id, e)).collect::<Vec<_>>();
    let refs = |id: u64, at: usize| -> Vec<u64> {
        let param = &ex.get(id).unwrap().params()[at];
        param.as_list().map_or_else(|| param.as_ref_id().into_iter().collect(), |l| l.iter().filter_map(|p| p.as_ref_id()).collect())
    };
    let faces = |aspect: u64| -> Vec<u64> {
        named("GEOMETRIC_ITEM_SPECIFIC_USAGE").into_iter().filter(|(id, _)| refs(*id, 2) == [aspect]).flat_map(|(id, _)| refs(id, 4)).collect()
    };
    let body_of = |face: u64| -> String {
        let (_, solid) = named("MANIFOLD_SOLID_BREP").into_iter().find(|(id, _)| refs(refs(*id, 1)[0], 1).contains(&face)).unwrap();
        solid.params()[0].as_str().unwrap().to_owned()
    };
    named("PARALLELISM_TOLERANCE")
        .into_iter()
        .map(|(tolerance, e)| {
            let datum_faces = refs(tolerance, 4)
                .into_iter()
                .flat_map(|system| refs(system, 4))
                .flat_map(|compartment| refs(compartment, 4))
                .flat_map(|datum| named("SHAPE_ASPECT_RELATIONSHIP").into_iter().filter(move |(_, r)| r.params()[3].as_ref_id() == Some(datum)))
                .flat_map(|(relation, _)| refs(relation, 2))
                .flat_map(&faces)
                .map(|face| (body_of(face), ex.get(refs(face, 2)[0]).unwrap().name().to_owned()))
                .collect();
            (e.params()[0].as_str().unwrap().to_owned(), faces(refs(tolerance, 3)[0]).into_iter().map(body_of).collect(), datum_faces)
        })
        .collect()
}

/// #38932: two components each have a datum A on a face, and a parallelism frame that names it.
/// The file holds one datum A, PartA's: PartA's tolerance is tied to it, and PartB's is listed with
/// why. Before the fix PartB's tolerance was written too, against the bottom face of BodyA.
#[test]
fn step_export_with_pmi_never_ties_a_tolerance_to_another_components_datum() {
    let (mut s, planes) = two_part_fixture();
    let frames = [(planes[0], 5), (planes[1], 105)].map(|(plane, x)| {
        run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"face": [x, 5, 0]}, "at": [x, -5], "letters": "A"}));
        run(
            &mut s,
            "annotation.frame.add",
            json!({"plane": plane, "controls": {"face": [x, 5, 10]}, "at": [x, 45], "characteristic": "parallelism", "tolerance_mm": 0.2, "datums": [{"letters": "A"}]}),
        )["id"]
            .as_u64()
            .unwrap()
    });
    let plane_face = |body: &str| (body.to_owned(), "PLANE".to_owned());
    let (pmi, text) = export_pmi(&mut s, json!({"visible_only": true}));
    assert_eq!(parallelism_ties(&text), [(frames[0].to_string(), vec!["BodyA".to_owned()], vec![plane_face("BodyA")])], "{text}");
    assert_eq!((pmi["datums"].as_u64(), pmi["tolerances"].as_u64()), (Some(1), Some(1)), "{pmi}");
    assert_eq!(
        pmi["not_written"],
        json!([
            "datum A on Top: another datum A is written already",
            format!(
                "∥ frame {} on Top: it names datum A of its own component, which is not written; the file's datum A is another component's",
                frames[1]
            ),
        ])
    );
    // PartB on its own: its datum A is the file's, and its tolerance is tied to it.
    let (pmi, text) = export_pmi(&mut s, json!({"bodies": ["BodyB"]}));
    assert_eq!(parallelism_ties(&text), [(frames[1].to_string(), vec!["BodyB".to_owned()], vec![plane_face("BodyB")])], "{pmi}\n{text}");
}

/// #38932 on a size: both components have their datum A on their hole's Ø12 dimension. Both sizes
/// are written, PartA's with the datum, and PartB's tolerance is listed. Before the fix it was
/// written against the hole of BodyA.
#[test]
fn step_export_with_pmi_never_ties_a_tolerance_to_another_components_datum_on_a_size() {
    let (mut s, planes) = two_part_fixture();
    let frames = [(planes[0], 0, "BodyA"), (planes[1], 100, "BodyB")].map(|(plane, x, body)| {
        run(
            &mut s,
            "sketch.dimension",
            json!({"sketch": plane, "entities": [{"edge": [x + 26, 20, 10], "body": body}], "type": "diameter", "text_at": [x + 30, 50]}),
        );
        let sketch = &s.doc.annotations.plane(plane).unwrap().sketch;
        let constraint = sketch.constraints.iter().find(|c| c.kind.is_dimension()).unwrap().id.clone();
        run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"dimension": constraint}, "at": [x + 30, 60], "letters": "A"}));
        run(
            &mut s,
            "annotation.frame.add",
            json!({"plane": plane, "controls": {"face": [x, 20, 5]}, "at": [x, 45], "characteristic": "parallelism", "tolerance_mm": 0.2, "datums": [{"letters": "A"}]}),
        )["id"]
            .as_u64()
            .unwrap()
    });
    let (pmi, text) = export_pmi(&mut s, json!({"visible_only": true}));
    let ties = parallelism_ties(&text);
    assert_eq!(ties.len(), 1, "{ties:?}\n{pmi}");
    let (name, toleranced, datum) = &ties[0];
    assert_eq!((name, toleranced.as_slice()), (&frames[0].to_string(), ["BodyA".to_owned()].as_slice()), "{text}");
    assert!(!datum.is_empty() && datum.iter().all(|(body, surface)| body == "BodyA" && surface == "CYLINDRICAL_SURFACE"), "{datum:?}\n{text}");
    assert_eq!((pmi["datums"].as_u64(), pmi["tolerances"].as_u64(), pmi["dimensions"].as_u64()), (Some(1), Some(1), Some(2)), "{pmi}");
    let left_out = format!("∥ frame {} on Top: it names datum A of its own component", frames[1]);
    assert!(pmi["not_written"].as_array().unwrap().iter().any(|line| line.as_str().unwrap().starts_with(&left_out)), "{pmi}");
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
    assert_eq!(text("mm").as_deref(), Some("⌀12 ±0.05"));
    assert_eq!(text("in").as_deref(), Some("⌀0.4724 ±0.05"));
}
