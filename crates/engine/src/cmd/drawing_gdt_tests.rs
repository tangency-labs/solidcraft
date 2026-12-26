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

/// An ISO 21920-1 indication asking for `parameter` at most `limit_um`, by the maximum rule.
fn at_most(parameter: &str, limit_um: f64) -> Value {
    json!({"specification": {"standard": "iso_21920_1_2021", "lines": [{"parameter": parameter, "tolerance": "upper", "limit_um": limit_um, "acceptance": "maximum"}]},
           "kind": "removal_required"})
}

/// A front annotation plane, and `indication` on the face at `face`: the texture's reply.
fn textured(s: &mut Session, face: Value, indication: Value) -> (u64, Value) {
    let plane = run(s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    let texture = run(s, "annotation.texture.add", json!({"plane": plane, "controls": {"face": face}, "at": [40, 40], "indication": indication}));
    (plane, texture)
}

/// #36560: a surface texture stays on its face with its value in its own unit, 0.8 µm, when the
/// design changes to inches and is saved and opened, and is one undo step.
#[test]
fn a_surface_texture_stays_0_8_um_in_inches_and_after_saving_and_is_one_undo_step() {
    let mut s = model_fixture();
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    let mut indication = at_most("Ra", 0.8);
    (indication["lay"], indication["process"]) = (json!("perpendicular"), json!("ground"));
    let mut params = json!({"plane": plane, "controls": {"face": [10, 20, 30]}, "at": [40, 40], "indication": indication, "dry_run": true});
    let (before, steps) = (s.doc.clone(), s.undo.len());
    let tried = run(&mut s, "annotation.texture.add", params.clone());
    assert_eq!((tried["dry_run"].as_bool(), tried["status"].as_str()), (Some(true), Some("ok")), "{tried}");
    assert_eq!((s.undo.len(), *s.doc == *before), (steps, true), "a dry run changes nothing");

    params["dry_run"] = json!(false);
    let added = run(&mut s, "annotation.texture.add", params);
    let text = "ISO 21920-1:2021; um; default rule=maximum; material removal required; Ra 0.8; lay=perpendicular; process=\"ground\"";
    assert_eq!((added["kind"].as_str(), added["status"].as_str(), added["text"].as_str()), (Some("texture"), Some("ok"), Some(text)), "{added}");
    assert_eq!((&added["references"][0]["kind"], &added["references"][0]["body"]), (&json!("face"), &json!("Box")));
    indication["all_round"] = json!(false);
    assert_eq!(added["record"]["indication"], indication, "saved as given");
    assert_eq!(added["id"], tried["id"], "the dry run answers with what adding gives");
    assert_eq!(s.undo.len(), steps + 1);
    let id = added["id"].as_u64().unwrap();
    assert_eq!(run(&mut s, "annotation.plane.list", json!({}))["planes"][0]["textures"], 1);
    let listed = run(&mut s, "annotation.list", json!({}));
    assert_eq!(listed["items"].as_array().map(Vec::len), Some(1));
    assert_eq!(listed["items"], run(&mut s, "annotation.list", json!({"kind": "texture"}))["items"]);
    assert_eq!(run(&mut s, "annotation.list", json!({"kind": "frame"}))["items"], json!([]));

    // The design in inches, saved and opened: the same record, the same words.
    run(&mut s, "document.units", json!({"units": "in"}));
    let inspect = |s: &mut Session| run(s, "annotation.texture.inspect", json!({"texture": id}));
    assert_eq!(inspect(&mut s), added);
    let dir = std::env::temp_dir().join(format!("solidcraft-texture-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Textured.solidcraft").to_string_lossy().to_string();
    run(&mut s, "file.save", json!({"path": path}));
    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": path}));
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(opened.doc.units, "in");
    assert_eq!(inspect(&mut opened), added);
    assert_eq!(opened.doc.annotations.texture(id).unwrap().1.indication, s.doc.annotations.texture(id).unwrap().1.indication);

    // Units, then the texture: one step each.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(inspect(&mut s), added);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.annotations, before.annotations);
}

#[test]
fn a_surface_texture_is_edited_and_deleted_as_a_frame_is() {
    let mut s = model_fixture();
    let (plane, added) = textured(&mut s, json!([10, 20, 30]), at_most("Ra", 0.8));
    let id = added["id"].as_u64().unwrap();
    let edit = |s: &mut Session, set: Value, dry_run: bool| run(s, "annotation.texture.edit", json!({"texture": id, "set": set, "dry_run": dry_run}));
    let (before, steps) = (s.doc.annotations.clone(), s.undo.len());
    // Nothing given, the same again, and a dry run: no change and no undo step.
    assert_eq!(edit(&mut s, json!({}), false)["changed"], json!([]));
    assert_eq!(edit(&mut s, json!({"at": [40, 40], "indication": added["record"]["indication"]}), false)["changed"], json!([]));
    let tried = edit(&mut s, json!({"indication": at_most("Rz", 6.3)}), true);
    assert_eq!((&tried["changed"], tried["dry_run"].as_bool()), (&json!(["indication"]), Some(true)));
    assert_eq!((s.doc.annotations.clone(), s.undo.len()), (before.clone(), steps));
    // The face, the place and the whole indication, in one step.
    let mut inch = json!({"specification": {"standard": "asme_y14_36_2018", "unit": "microinch", "lines": [{"parameter": "Ra", "maximum": 32, "minimum": 16}]},
                          "kind": "removal_prohibited"});
    let changed = edit(&mut s, json!({"controls": {"face": [40, 20, 0]}, "at": [0, -10], "indication": inch}), false);
    assert_eq!(changed["changed"], json!(["controls", "at", "indication"]));
    assert_eq!(s.undo.len(), steps + 1);
    let now = run(&mut s, "annotation.texture.inspect", json!({"texture": id}));
    assert_eq!(now["text"], "ASME Y14.36-2018; uin; material removal prohibited; Ra 16-32");
    assert_eq!((&now["record"]["at"], &now["record"]["indication"]["lay"]), (&json!([0.0, -10.0]), &Value::Null), "nothing of the old one is kept");
    assert_ne!(now["references"], added["references"]);
    // An edit the record refuses changes nothing.
    inch["specification"]["lines"][0]["minimum"] = json!(64);
    let why = refused(&mut s, "annotation.texture.edit", json!({"texture": id, "set": {"indication": inch}}));
    assert!(why.contains("ASME minimum must be positive, finite and no greater than maximum"), "{why}");
    assert_eq!(run(&mut s, "annotation.texture.inspect", json!({"texture": id})), now);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.annotations, before);

    let removed = run(&mut s, "annotation.texture.delete", json!({"texture": id}));
    assert_eq!((&removed["id"], &removed["changed"]), (&json!(id), &json!(["removed"])));
    assert!(s.doc.annotations.planes[0].textures.is_empty());
    for (command, params) in [
        ("annotation.texture.inspect", json!({"texture": id})),
        ("annotation.texture.delete", json!({"texture": id})),
        ("annotation.texture.edit", json!({"texture": id, "set": {}})),
    ] {
        assert!(refused(&mut s, command, params).contains(&format!("no surface texture {id}")));
    }
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.annotations, before);
    run(&mut s, "annotation.plane.delete", json!({"plane": plane}));
    assert_eq!(run(&mut s, "annotation.list", json!({}))["items"], json!([]), "a plane takes its textures with it");
}

/// A texture's face that is split or gone is reported and the texture kept with its reference: it
/// never goes to a piece, or to the face that took its place. Undo brings the face back.
#[test]
fn a_surface_texture_whose_face_is_split_or_gone_is_reported_and_never_moves() {
    // A 4 mm slot along Y cuts the top in two; the top 5 mm cut away leave a new face at z 25.
    let slot = json!({"corner": [38, -1, 25], "length": 4, "width": 42, "height": 6, "operation": "cut"});
    let skim = json!({"corner": [-1, -1, 25], "length": 82, "width": 42, "height": 6, "operation": "cut"});
    for cut in [slot, skim] {
        let mut s = model_fixture();
        let (_, added) = textured(&mut s, json!([10, 20, 30]), at_most("Ra", 0.8));
        let id = added["id"].as_u64().unwrap();
        assert_eq!(run(&mut s, "annotation.check", json!({}))["findings"], json!([]));
        run(&mut s, "solid.box", cut.clone());
        let now = run(&mut s, "annotation.texture.inspect", json!({"texture": id}));
        assert_eq!(
            (now["status"].as_str(), &now["record"], &now["references"]),
            (Some("lost"), &added["record"], &added["references"]),
            "{cut}: {now}"
        );
        assert!(now["attention"][0].as_str().unwrap().contains("not found as one face"), "{now}");
        let checked = run(&mut s, "annotation.check", json!({}));
        let findings = checked["findings"].as_array().unwrap();
        assert_eq!(findings.len(), 1, "{checked}");
        assert_eq!((&findings[0]["kind"], &findings[0]["object"]), (&json!("lost"), &json!({"kind": "texture", "id": id})));
        assert!(findings[0]["fix"].as_str().unwrap().contains("annotation.texture.edit"), "{checked}");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(run(&mut s, "annotation.texture.inspect", json!({"texture": id})), added, "undo finds the face again");
    }
}

/// `annotation.check` finds two textures that ask for different things of one parameter on one
/// face, whichever planes they are on, and nothing where they agree or the faces differ.
#[test]
fn annotation_check_finds_two_values_of_one_parameter_on_one_face() {
    let line = |parameter: &str, tolerance: &str, limit_um: f64, acceptance: &str| json!({"parameter": parameter, "tolerance": tolerance, "limit_um": limit_um, "acceptance": acceptance});
    let iso = |lines: Value| json!({"specification": {"standard": "iso_21920_1_2021", "lines": lines}, "kind": "any_process"});
    let asme =
        |unit: &str, line: Value| json!({"specification": {"standard": "asme_y14_36_2018", "unit": unit, "lines": [line]}, "kind": "any_process"});
    let top = [10.0, 20.0, 30.0];
    // The first texture asks for Ra at most 0.8 µm by the maximum rule. The second one, and what it
    // is told: 32 µin are 0.8128 µm, and 0.8 µm are 31.496062992125985 µin, rounded.
    for (at, second, told) in [
        (top, at_most("Ra", 1.6), Some("Ra at most 1.6 µm (maximum rule)")),
        (top, iso(json!([line("Ra", "upper", 0.8, "sixteen_percent")])), Some("Ra at most 0.8 µm (16% rule)")),
        (top, iso(json!([line("Rz", "upper", 6.3, "median"), line("Ra", "lower", 1.0, "maximum")])), Some("Ra at least 1 µm (maximum rule)")),
        // One indication refuses an upper and a lower limit with different rules, and so do two textures.
        (top, iso(json!([line("Ra", "lower", 0.2, "median")])), Some("Ra at least 0.2 µm (median rule)")),
        (top, asme("microinch", json!({"parameter": "Ra", "maximum": 32})), Some("Ra at most 32 µin")),
        (top, at_most("Ra", 0.8), None),
        (top, at_most("Rz", 6.3), None),
        (top, iso(json!([line("Ra", "lower", 0.2, "maximum")])), None),
        (top, asme("microinch", json!({"parameter": "Ra", "maximum": 31.496062992125985})), None),
        (top, asme("micrometre", json!({"parameter": "Ra", "maximum": 0.8, "minimum": 0.4})), None),
        ([40.0, 20.0, 0.0], at_most("Ra", 1.6), None),
    ] {
        let mut s = model_fixture();
        let (_, first) = textured(&mut s, json!(top), at_most("Ra", 0.8));
        let (plane, added) = textured(&mut s, json!(at), second.clone());
        let checked = run(&mut s, "annotation.check", json!({}));
        let Some(told) = told else {
            assert_eq!(checked["findings"], json!([]), "{second}");
            continue;
        };
        let findings = checked["findings"].as_array().unwrap();
        assert_eq!(findings.len(), 1, "{second}: {checked}");
        assert_eq!((&findings[0]["kind"], &findings[0]["plane"]), (&json!("conflicting_texture"), &json!(plane)));
        assert_eq!(findings[0]["object"], json!({"kind": "texture", "id": added["id"]}));
        let why = format!("it asks for {told}, and surface texture {} on the same face for at most 0.8 µm (maximum rule)", first["id"]);
        assert_eq!(findings[0]["why"], why.as_str());
        assert_eq!(checked["counts"], json!([{"kind": "conflicting_texture", "count": 1}]));
        // Changed as the finding says, nothing is left to find.
        run(&mut s, "annotation.texture.edit", json!({"texture": added["id"], "set": {"indication": at_most("Ra", 0.8)}}));
        assert_eq!(run(&mut s, "annotation.check", json!({}))["findings"], json!([]));
    }
}

/// Two textures that contradict each other are found whatever a third one on the face says, and in
/// any order. An ASME maximum of 0.8 µm agrees with ISO's 0.8 µm by either rule, but the two ISO ones
/// contradict each other. At least 0.2 µm agrees with at most 0.3 µm, and at most 0.1 µm with neither.
#[test]
fn annotation_check_finds_contradicting_textures_in_any_order() {
    let ra = |tolerance: &str, limit_um: f64, acceptance: &str| {
        let line = json!({"parameter": "Ra", "tolerance": tolerance, "limit_um": limit_um, "acceptance": acceptance});
        json!({"specification": {"standard": "iso_21920_1_2021", "lines": [line]}, "kind": "any_process"})
    };
    let asme = json!({"specification": {"standard": "asme_y14_36_2018", "unit": "micrometre", "lines": [{"parameter": "Ra", "maximum": 0.8}]}, "kind": "any_process"});
    // Three textures, and the pairs of them that contradict each other.
    let by_rule = ([asme, ra("upper", 0.8, "maximum"), ra("upper", 0.8, "sixteen_percent")], vec![[1, 2]]);
    let by_value = ([ra("lower", 0.2, "maximum"), ra("upper", 0.1, "maximum"), ra("upper", 0.3, "maximum")], vec![[0, 1], [1, 2]]);
    for (textures, pairs) in [by_rule, by_value] {
        for order in [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
            let mut s = model_fixture();
            let ids = order.map(|i| textured(&mut s, json!([10, 20, 30]), textures[i].clone()).1["id"].clone());
            // A texture is told of when it contradicts an earlier one: the first of those.
            let told: Vec<(Value, Value)> = (0..3)
                .filter_map(|later| {
                    let first = (0..later).find(|&n| pairs.iter().any(|p| p.contains(&order[later]) && p.contains(&order[n])))?;
                    Some((ids[later].clone(), ids[first].clone()))
                })
                .collect();
            assert!(!told.is_empty());
            let checked = run(&mut s, "annotation.check", json!({}));
            let findings = checked["findings"].as_array().unwrap();
            assert_eq!(findings.len(), told.len(), "{order:?}: {checked}");
            for (later, first) in &told {
                let found = findings.iter().find(|f| f["object"]["id"] == *later).unwrap_or_else(|| panic!("{order:?}: {later} in {checked}"));
                assert_eq!(found["kind"], "conflicting_texture");
                assert!(found["why"].as_str().unwrap().contains(&format!("surface texture {first} on the same face")), "{order:?}: {found}");
            }
        }
    }
}

/// A face without a path is the one at its component's own placement, the first: a texture there and
/// one with that placement's path contradict each other. On another placement of the same part they
/// are on another face, and don't.
#[test]
fn annotation_check_reads_a_face_without_a_path_as_at_its_first_placement() {
    let mut s = Session::default();
    let plate = run(&mut s, "component.create", json!({"name": "Plate"}));
    let first = plate["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "body_name": "Plate"}));
    let copied = run(&mut s, "occurrence.copy", json!({"component": plate["component"], "translate": [100, 0, 0]}));
    let second = copied["occurrence"].as_u64().unwrap();
    // The plate's top, 40 × 20 mm at z 10, and 100 mm further along X at its second placement.
    let plain = json!([10, 10, 10]);
    let at_first = json!({"point": [10, 10, 10], "path": [first]});
    let at_second = json!({"point": [110, 10, 10], "path": [second]});
    for (one, other, same) in [(&plain, &at_first, true), (&at_first, &plain, true), (&plain, &at_second, false), (&at_first, &at_second, false)] {
        let (_, earlier) = textured(&mut s, one.clone(), at_most("Ra", 0.8));
        let (_, later) = textured(&mut s, other.clone(), at_most("Ra", 1.6));
        let checked = run(&mut s, "annotation.check", json!({}));
        let conflicts = checked["findings"].as_array().unwrap().iter().filter(|f| f["kind"] == "conflicting_texture");
        let told: Vec<_> = conflicts.map(|f| &f["object"]["id"]).collect();
        assert_eq!(told, if same { vec![&later["id"]] } else { Vec::new() }, "{one} and {other}: {checked}");
        for texture in [earlier, later] {
            run(&mut s, "annotation.texture.delete", json!({"texture": texture["id"]}));
        }
    }
}

/// A body given another name keeps what is on it: a datum, a frame on a face and one on an edge, a
/// surface texture, and an annotation plane on its face. Undo and redo keep them too.
#[test]
fn renaming_a_body_keeps_the_annotations_on_it() {
    let mut s = model_fixture();
    let (plane, texture) = textured(&mut s, json!([10, 20, 30]), at_most("Ra", 0.8));
    run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"face": [40, 20, 0]}, "at": [0, -10]}));
    for controls in [json!({"face": [10, 0, 15]}), json!({"edge": {"edge": [40, 0, 30]}})] {
        let flat = json!({"plane": plane, "controls": controls, "at": [50, 20], "characteristic": "flatness", "tolerance_mm": 0.1});
        let straight = json!({"plane": plane, "controls": controls, "at": [50, 20], "characteristic": "straightness", "tolerance_mm": 0.1});
        run(&mut s, "annotation.frame.add", if controls.get("face").is_some() { flat } else { straight });
    }
    run(&mut s, "annotation.plane.add", json!({"on": {"face": [40, 20, 30]}}));
    let whole = |s: &mut Session, body: &str| {
        assert_eq!(run(s, "annotation.check", json!({}))["findings"], json!([]), "{body}");
        let planes = run(s, "annotation.plane.list", json!({}));
        assert!(planes["planes"].as_array().unwrap().iter().all(|p| p["status"] == "ok"), "{planes}");
        let now = run(s, "annotation.texture.inspect", json!({"texture": texture["id"]}));
        assert_eq!((&now["status"], &now["references"][0]["body"]), (&json!("ok"), &json!(body)), "{now}");
    };
    whole(&mut s, "Box");
    run(&mut s, "body.rename", json!({"body": "Box", "name": "Housing"}));
    whole(&mut s, "Housing");
    run(&mut s, "edit.undo", json!({}));
    whole(&mut s, "Box");
    run(&mut s, "edit.redo", json!({}));
    whole(&mut s, "Housing");
}

/// A texture on another component's body is found as a frame there is.
#[test]
fn annotation_check_finds_a_surface_texture_on_another_components_body() {
    let mut s = model_fixture();
    let plate = run(&mut s, "component.create", json!({"name": "Plate"}))["component"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"corner": [100, 0, 0], "length": 40, "width": 20, "height": 10, "body_name": "Plate"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    textured(&mut s, json!([120, 0, 5]), at_most("Ra", 0.8));
    let checked = run(&mut s, "annotation.check", json!({}));
    let findings = checked["findings"].as_array().unwrap();
    assert_eq!(
        (findings.len(), &findings[0]["kind"], &findings[0]["object"]["kind"]),
        (1, &json!("other_component"), &json!("texture")),
        "{checked}"
    );
    let fix = "pick a face of component 0 with annotation.texture.edit {texture, set: {controls}}, or add it again on a plane of component";
    assert!(findings[0]["fix"].as_str().unwrap().starts_with(&format!("{fix} {plate}")), "{checked}");
}

/// What the record can't hold is refused with why, never left out or replaced; a missing acceptance
/// rule is asked for; and no input, however wrong, changes the design or crashes.
#[test]
fn a_surface_texture_refuses_what_it_cannot_hold_and_says_why() {
    let mut s = model_fixture();
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    let before = s.doc.annotations.clone();
    let good = json!({"plane": plane, "controls": {"face": [10, 20, 30]}, "at": [40, 40], "indication": at_most("Ra", 0.8)});
    let line = "/indication/specification/lines/0";
    // Each a place in the good call, what goes there (none: the key goes), and what the refusal says.
    let cases: Vec<(String, Option<Value>, &str)> = vec![
        (format!("{line}/acceptance"), None, "line 1 needs `acceptance`, one of maximum, sixteen_percent, median: the rule is never filled in"),
        (format!("{line}/filter"), Some(json!({"lambda_c_mm": 0.8})), "not `filter`. A filter, an evaluation length"),
        (format!("{line}/parameter"), Some(json!("Sa")), "`Sa` is an areal parameter (ISO 25178), which isn't supported yet"),
        (
            format!("{line}/parameter"),
            Some(json!("Rsm")),
            "`Rsm` isn't supported yet: ISO 21920-1 takes Ra, Rz, Rp, Rv, Rq, Rmax, Rt, Pt, and none of them stands in for it",
        ),
        (format!("{line}/parameter"), Some(json!({"Ra": null})), "line 1 needs `parameter`, one of Ra"),
        (format!("{line}/tolerance"), None, "line 1 needs `tolerance`, one of upper, lower"),
        (format!("{line}/limit_um"), Some(json!("0.8")), "line 1 needs `limit_um`, a number of micrometres"),
        (format!("{line}/limit_um"), Some(json!(0)), "ISO limit must be finite, above zero"),
        (format!("{line}/limit_um"), Some(json!(1e300)), "at most 1e6 micrometres"),
        ("/indication/specification/standard".into(), Some(json!("iso_1302_2002")), "standard `iso_1302_2002` isn't supported yet"),
        ("/indication/specification/standard".into(), Some(json!("jis_b_0031")), "isn't converted to one of them"),
        ("/indication/specification/standard".into(), None, "`specification` needs `standard`"),
        ("/indication/specification/unit".into(), Some(json!("microinch")), "`specification` takes standard, lines, not `unit`"),
        ("/indication/specification/lines".into(), Some(json!([])), "a list of 1 to 16"),
        ("/indication/specification/lines".into(), Some(json!(vec![json!(1); 17])), "a list of 1 to 16"),
        ("/indication/specification".into(), Some(json!([])), "`specification` needs `standard`"),
        ("/indication/kind".into(), None, "an indication needs `kind`, one of any_process"),
        ("/indication/lay".into(), Some(json!("spiral")), "an indication needs `lay`, one of parallel"),
        ("/indication/process".into(), Some(json!("ground\nlapped")), "plain single-line text"),
        ("/indication/process".into(), Some(json!("g".repeat(257))), "one to 256 UTF-8 bytes"),
        ("/indication/process".into(), Some(json!(1)), "`process` is text"),
        ("/indication/all_round".into(), Some(json!("yes")), "`all_round` is true or false"),
        ("/indication/allowance_mm".into(), Some(json!(0.5)), "not `allowance_mm`"),
        ("/indication".into(), Some(json!("Ra 0.8")), "an indication is an object with specification"),
        ("/indication".into(), None, "`indication` is required"),
        (
            "/controls".into(),
            Some(json!({"edge": {"edge": [20, 0, 30]}})),
            "a surface texture goes on one face, not on an edge, a dimension or several faces",
        ),
        ("/controls".into(), Some(json!({"dimension": "d1"})), "a surface texture goes on one face"),
        ("/controls".into(), Some(json!({"face": [10, 20, 30], "edge": [20, 0, 30]})), "a surface texture goes on one face"),
        ("/controls/face".into(), Some(json!([10, 20, 1000])), "face"),
        ("/at".into(), Some(json!([1e300, 0])), "its place is at most"),
        ("/at".into(), Some(json!([1])), "`at`"),
        ("/plane".into(), Some(json!(999)), "no annotation plane 999"),
        ("/colour".into(), Some(json!("red")), "colour"),
    ];
    for (place, value, says) in cases {
        let mut params = good.clone();
        let (parent, key) = place.rsplit_once('/').unwrap();
        let at = params.pointer_mut(parent).and_then(Value::as_object_mut);
        match (at, value) {
            (Some(at), Some(value)) => drop(at.insert(key.to_owned(), value)),
            (Some(at), None) => drop(at.remove(key)),
            (None, value) => params.pointer_mut(parent).unwrap()[key.parse::<usize>().unwrap()] = value.unwrap(),
        }
        let why = refused(&mut s, "annotation.texture.add", params.clone());
        assert!(why.contains(says), "{place}: {why}");
        assert!(why.len() < 600, "{place}: {why}");
        // An edit reads the same values by the same rules.
        if place.starts_with("/indication/") {
            let id = run(&mut s, "annotation.texture.add", good.clone())["id"].clone();
            let why = refused(&mut s, "annotation.texture.edit", json!({"texture": id, "set": {"indication": params["indication"]}}));
            assert!(why.contains(says), "{place}: {why}");
            run(&mut s, "edit.undo", json!({}));
        }
        assert_eq!(s.doc.annotations, before, "{place}");
    }
    // Text of any length is cut in what is said back.
    let long = "S".repeat(100_000);
    for place in ["/indication/specification/standard", "/indication/specification/lines/0/parameter"] {
        let mut params = good.clone();
        *params.pointer_mut(place).unwrap() = json!(long);
        assert!(refused(&mut s, "annotation.texture.add", params).len() < 600, "{place}");
    }
}

/// No public STEP practice holds a surface texture as data: an export with PMI writes the rest and
/// says so for each one, whether or not it has other PMI to write.
#[test]
fn step_export_with_pmi_lists_the_surface_textures_it_leaves_out() {
    let mut s = model_fixture();
    let (plane, first) = textured(&mut s, json!([10, 20, 30]), at_most("Ra", 0.8));
    let dir = std::env::temp_dir().join(format!("solidcraft-pmi-texture-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Textured.step");
    let left_out = |id: &Value| format!("surface texture {id} on Front: no public STEP practice for it as data");
    let reply = run(&mut s, "file.export_step", json!({"path": path.to_string_lossy(), "pmi": true}));
    assert_eq!(reply["pmi"], json!({"datums": 0, "tolerances": 0, "dimensions": 0, "not_written": [left_out(&first["id"])]}));
    run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"face": [40, 20, 0]}, "at": [0, -10]}));
    let second = json!({"plane": plane, "controls": {"face": [46, 20, 15]}, "at": [60, 40], "indication": at_most("Rz", 6.3)});
    let second = run(&mut s, "annotation.texture.add", second);
    let reply = run(&mut s, "file.export_step", json!({"path": path.to_string_lossy(), "pmi": true}));
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(reply["pmi"]["datums"], 1);
    assert_eq!(reply["pmi"]["not_written"], json!([left_out(&first["id"]), left_out(&second["id"])]));
}

/// #36560: a surface texture's symbol with its lettering, at the drawing's 3.5 mm: whatever it says,
/// all of it is in its box and its tip is at the one place its leader starts from. The reference
/// line, from the shoulder of the long leg, is over the widest of its texts. A text no font can set
/// leaves an ellipsis and a reason. A limit too long to write out is in powers of ten, its unit
/// counted: 1e-125 has 127 characters, 0 and a point before 124 zeros and the 1, of the 128 a number
/// may have.
#[test]
fn a_surface_texture_symbol_holds_its_lettering_and_its_tip_never_moves() {
    use crate::drawing_scene::texture::{TIP_MM, lettered, number, symbol};
    use solidcraft_geom::paper::Item;
    use solidcraft_geom::surface_texture::Indication;
    use solidcraft_sketch::PaperFonts;

    let fonts = PaperFonts::new("", "en", true);
    let iso = |lines: Value| json!({"standard": "iso_21920_1_2021", "lines": lines});
    let limit = |parameter: &str, tolerance: &str, um: f64| json!({"parameter": parameter, "tolerance": tolerance, "limit_um": um, "acceptance": "sixteen_percent"});
    let asme = json!({"standard": "asme_y14_36_2018", "unit": "microinch", "lines": [{"parameter": "Ra", "maximum": 32, "minimum": 16}]});
    let specifications = [
        iso(json!([limit("Ra", "upper", 0.8)])),
        iso(json!([limit("Ra", "upper", 3.2), limit("Ra", "lower", 1.6), limit("Rmax", "upper", 12.5)])),
        asme,
    ];
    for specification in &specifications {
        for kind in ["any_process", "removal_required", "removal_prohibited"] {
            for lay in [Value::Null, json!("parallel"), json!("circular"), json!("multidirectional")] {
                for process in [Value::Null, json!("cylindrical grinding, then polished")] {
                    let indication = json!({"specification": specification, "kind": kind, "lay": lay, "process": process, "all_round": true});
                    let indication: Indication = serde_json::from_value(indication).unwrap();
                    let symbol = symbol(&indication, &fonts).unwrap();
                    assert!(!symbol.pending && symbol.refused.is_none(), "{indication:?}");
                    symbol.scene.validate().unwrap();
                    let [group] = &symbol.scene.groups[..] else { panic!("one group") };
                    let bounds = crate::drawing_scene::group_bounds(group, &symbol.scene.fonts);
                    assert!(bounds.min.x >= 0.0 && bounds.min.y >= 0.0, "{indication:?}: {bounds:?}");
                    assert!(bounds.max.x < symbol.scene.size_mm.x && bounds.max.y < symbol.scene.size_mm.y, "{indication:?}: {bounds:?}");
                    // The first stroke runs from the short leg over the tip and the shoulder along the reference line.
                    let Item::Stroke { path, .. } = &group.items[0] else { panic!("the legs first") };
                    let (tip, shoulder, end) = (path[1].start(), path[2].start(), path[2].end());
                    assert_eq!(tip, TIP_MM);
                    let texts: Vec<_> = group.items.iter().filter_map(|i| if let Item::Text(run) = i { Some(run) } else { None }).collect();
                    assert!(!texts.is_empty());
                    for run in texts {
                        assert!(
                            run.origin.x > shoulder.x && run.origin.x + run.reach() < end.x,
                            "{indication:?}: {run:?} between {shoulder:?} and {end:?}"
                        );
                    }
                }
            }
        }
    }
    let mut one = at_most("Ra", 0.8);
    one["all_round"] = json!(false);
    let one: Indication = serde_json::from_value(one).unwrap();
    // A noncharacter: no font has a glyph for it.
    let unset = lettered(&one, &["\u{10ffff}".to_owned()], &fonts).unwrap();
    assert!(unset.refused.is_some());
    assert!(unset.scene.groups[0].items.iter().any(|i| matches!(i, Item::Text(_))), "an ellipsis stands for it");

    let written = |value: f64, unit: &str| number(value, unit).unwrap().0;
    assert_eq!(written(1e-125, ""), format!("0.{}1", "0".repeat(124)));
    assert_eq!((written(1e-125, " µm").as_str(), written(1e-130, "").as_str()), ("1e-125 µm", "1e-130"));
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
    // The size applies to the record itself, the datum feature it also is.
    let sized = text.lines().find(|l| l.contains("=DIMENSIONAL_SIZE_WITH_DATUM_FEATURE(")).unwrap();
    let id = sized.split('=').next().unwrap();
    assert!(sized.starts_with(&format!("{id}=DIMENSIONAL_SIZE_WITH_DATUM_FEATURE('{letters}','',")), "{sized}");
    assert!(sized.ends_with(&format!(",.T.,{id},'diameter');")), "{sized}");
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
    // and surface textures (#36560)
    run(&mut s, "browser.visibility", json!({"tree_folders": ["c0/annotations/textures"], "visible": false}));
    assert!(s.folder_hidden("c0/annotations/textures"));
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
