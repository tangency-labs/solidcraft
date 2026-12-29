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

/// A point of a reply, `[x, y]`.
fn xy(v: &Value) -> Vec2 {
    Vec2::new(v[0].as_f64().unwrap(), v[1].as_f64().unwrap())
}

/// The points a reply's `list` holds.
fn points(list: &Value) -> Vec<Vec2> {
    list.as_array().unwrap_or_else(|| panic!("no list: {list}")).iter().map(xy).collect()
}

fn near(a: &[Vec2], b: &[[f64; 2]]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(p, q)| p.dist(Vec2::new(q[0], q[1])) < 1e-9)
}

/// What sheet 1 draws for the frame or datum feature `id`: its box's corners, and the three corners
/// of its arrowhead or triangle, if it has one.
fn drawn_box_and_head(s: &Session, id: &Value) -> (Vec<Vec2>, Option<Vec<Vec2>>) {
    use solidcraft_geom::paper::Item;
    let d = s.drawing("test").unwrap().clone();
    let built = crate::drawing_scene::build(s, &d, d.sheets[0].id).unwrap();
    let id = ids::decode(id.as_str().unwrap()).unwrap();
    let group = built.scene.groups.iter().find(|g| g.object == id).expect("it is drawn");
    // The box is the one rectangle; letters are open strokes with round ends, and only a terminator is
    // filled with three sides.
    let corners = |segs: &[solidcraft_kernel::api::record::Seg2]| segs.iter().map(|seg| seg.start()).collect::<Vec<_>>();
    let boxed = group.items.iter().rev().find_map(|i| match i {
        Item::Stroke { path, closed: true, .. } if path.len() == 4 => Some(corners(path)),
        _ => None,
    });
    let head = group.items.iter().find_map(|i| match i {
        Item::Fill { region } if region.outer.segs.len() == 3 => Some(corners(&region.outer.segs)),
        _ => None,
    });
    (boxed.expect("a box"), head)
}

/// Whether two boxes have the same corners, in whatever order each lists them.
fn same_corners(a: &[Vec2], b: &[Vec2]) -> bool {
    a.len() == b.len() && a.iter().all(|p| b.iter().any(|q| p.dist(*q) < 1e-9))
}

/// #35508: a frame and a datum feature answer where they sit, in paper mm from the sheet's lower-left
/// corner, as a note does. The front view at 1:1 has the Box's middle (40, 15) on its centre (200,
/// 150), so the top front edge runs from (160, 165) to (240, 165). A datum at (0, 30) has the middle of
/// its 7 x 7 box's foot at (200, 180) and drops square to the edge at (200, 165), where its triangle is
/// 5 wide and 2.5 high. A frame at (10, 40) has its lower-left corner at (210, 190), is 7 high, and
/// drops from the middle of its foot. The sheet draws the same boxes, arrowhead and triangle.
#[test]
fn a_frame_and_a_datum_answer_where_the_sheet_draws_them() {
    let (mut s, view, top, _) = fixture();
    let datum = run(&mut s, DATUM_ADD, json!({"view": view, "controls": edge(top), "at": [0, 30]}));
    let layout = &datum["layout"];
    assert!(near(&points(&layout["text_box"]), &[[196.5, 180.0], [203.5, 180.0], [203.5, 187.0], [196.5, 187.0]]), "{datum}");
    assert!(near(&points(&layout["leaders"][0]), &[[200.0, 165.0], [200.0, 180.0]]), "{datum}");
    assert!(near(&points(&layout["triangle"]), &[[202.5, 165.0], [200.0, 167.5], [197.5, 165.0]]), "{datum}");
    assert!(layout["arrows"] == json!([]) && datum.get("layout_why").is_none(), "{datum}");
    assert_eq!(run(&mut s, DATUM_INSPECT, json!({"datum": datum["datum"]})), datum, "inspect answers what add did");
    let (boxed, head) = drawn_box_and_head(&s, &datum["datum"]);
    assert!(same_corners(&boxed, &points(&layout["text_box"])), "{boxed:?} {datum}");
    assert_eq!(head, Some(points(&layout["triangle"])));

    let params = json!({"view": view, "controls": edge(top), "at": [10, 40], "characteristic": "parallelism", "tolerance_mm": 0.05, "datums": [{"letters": "A"}]});
    let mut asked = params.clone();
    asked["dry_run"] = json!(true);
    let asked = run(&mut s, FRAME_ADD, asked);
    let frame = run(&mut s, FRAME_ADD, params);
    let layout = &frame["layout"];
    assert_eq!(&asked["layout"], layout, "a dry run answers where it would go");
    let corners = points(&layout["text_box"]);
    let right = corners[1].x;
    assert!(right > 217.0, "wider than its symbol's compartment: {frame}");
    assert!(near(&corners, &[[210.0, 190.0], [right, 190.0], [right, 197.0], [210.0, 197.0]]), "{frame}");
    let middle = (210.0 + right) / 2.0;
    assert!(near(&points(&layout["leaders"][0]), &[[middle, 165.0], [middle, 190.0]]), "{frame}");
    let arrow = &layout["arrows"][0];
    assert!(xy(&arrow["tip"]).dist(Vec2::new(middle, 165.0)) < 1e-9 && xy(&arrow["points"]).dist(Vec2::new(0.0, -1.0)) < 1e-9, "{frame}");
    assert!(layout.get("triangle").is_none() && frame.get("layout_why").is_none(), "{frame}");
    assert_eq!(run(&mut s, FRAME_INSPECT, json!({"frame": frame["frame"]})), frame, "inspect answers what add did");
    let (boxed, head) = drawn_box_and_head(&s, &frame["frame"]);
    assert!(same_corners(&boxed, &corners), "{boxed:?} {frame}");
    assert_eq!(head.unwrap()[0], xy(&arrow["tip"]), "the arrowhead's tip");
}

/// #35508: an edit answers where the frame or datum sits after it, a dry run of it where it would sit
/// with nothing changed, and an edit that changes nothing where it is.
#[test]
fn an_edited_frame_and_datum_answer_where_they_sit_after_the_change() {
    let (mut s, view, top, _) = fixture();
    let datum = run(&mut s, DATUM_ADD, json!({"view": view, "controls": edge(top), "at": [0, 30]}))["datum"].clone();
    let frame = json!({"view": view, "controls": edge(top), "at": [10, 40], "characteristic": "parallelism", "tolerance_mm": 0.05, "datums": [{"letters": "A"}]});
    let frame = run(&mut s, FRAME_ADD, frame)["frame"].clone();
    for (edit, inspect, key, id, foot) in
        [(FRAME_EDIT, FRAME_INSPECT, "frame", frame, [170.0, 195.0]), (DATUM_EDIT, DATUM_INSPECT, "datum", datum, [166.5, 195.0])]
    {
        let before = run(&mut s, inspect, json!({key: id}))["layout"].clone();
        let asked = run(&mut s, edit, json!({key: id, "set": {"at": [-30, 45]}, "dry_run": true}));
        assert_eq!(run(&mut s, inspect, json!({key: id}))["layout"], before, "a dry run changes nothing");
        let edited = run(&mut s, edit, json!({key: id, "set": {"at": [-30, 45]}}));
        assert_eq!(asked["layout"], edited["layout"]);
        assert!(xy(&edited["layout"]["text_box"][0]).dist(Vec2::new(foot[0], foot[1])) < 1e-9, "{edited}");
        assert_eq!(run(&mut s, inspect, json!({key: id}))["layout"], edited["layout"]);
        let again = run(&mut s, edit, json!({key: id, "set": {"at": [-30, 45]}}));
        assert_eq!((&again["changed"], &again["layout"]), (&json!([]), &edited["layout"]));
        assert!(refused(&mut s, edit, json!({key: id, "set": {"at": [1e12, 0]}, "dry_run": true})).contains("paper"));
    }
}

/// #35508: a frame on a size dimension sits by it with no leader; a datum on one has its triangle where
/// the sheet puts it on the dimension line. A frame its standard refuses, or one whose view isn't
/// drawn, has no layout and says why.
#[test]
fn a_layout_follows_the_sheet_on_a_dimension_and_says_why_there_is_none() {
    let (mut s, view, top, _) = fixture();
    run(&mut s, STANDARD, json!({"standard": "iso"}));
    let dimension = run(
        &mut s,
        "drawing.dimension.add",
        json!({"view": view, "kind": {"length": {"edge": {"body": "Box", "index": top}, "direction": "horizontal"}}, "line_through_mm": [200, 180]}),
    )["dimension"]
        .clone();
    // The dimension line is level at y 180, from x 160 to 240: the datum's box above it at x 220.
    let datum = run(&mut s, DATUM_ADD, json!({"view": view, "controls": {"dimension": dimension}, "at": [20, 45]}));
    assert!(near(&points(&datum["layout"]["leaders"][0]), &[[220.0, 180.0], [220.0, 195.0]]), "{datum}");
    let (_, head) = drawn_box_and_head(&s, &datum["datum"]);
    assert_eq!(head, Some(points(&datum["layout"]["triangle"])), "{datum}");
    let frame = run(
        &mut s,
        FRAME_ADD,
        json!({"view": view, "controls": {"dimension": dimension}, "at": [20, 20], "characteristic": "symmetry", "tolerance_mm": 0.1, "datums": [{"letters": "A"}]}),
    );
    assert_eq!((&frame["layout"]["leaders"], &frame["layout"]["arrows"]), (&json!([]), &json!([])), "{frame}");
    assert!(xy(&frame["layout"]["text_box"][0]).dist(Vec2::new(220.0, 170.0)) < 1e-9 && frame.get("layout_why").is_none(), "{frame}");

    run(&mut s, STANDARD, json!({"standard": "asme"}));
    let refused = run(&mut s, FRAME_INSPECT, json!({"frame": frame["frame"]}));
    assert!(refused.get("layout").is_none() && refused["layout_why"].as_str().unwrap().contains("ASME"), "{refused}");

    crate::drawing_scene::tests::not_drawable_yet(&mut s, ids::decode(&view).unwrap());
    let hidden = run(&mut s, DATUM_INSPECT, json!({"datum": datum["datum"]}));
    assert!(hidden.get("layout").is_none() && hidden["layout_why"] == "its view isn't drawn", "{hidden}");
}

/// #35508: `drawing.inspect` lists each sheet's feature control frames and datum features, with their
/// view and what they say, so a drawing opened later is read without its ids.
#[test]
fn inspecting_a_drawing_lists_each_sheets_frames_and_datums() {
    let (mut s, view, top, _) = fixture();
    let gdt = |s: &mut Session, sheet: usize| run(s, "drawing.inspect", json!({}))["sheets"][sheet]["gdt"].clone();
    assert_eq!(gdt(&mut s, 0), json!({"frames": [], "datums": []}));
    run(&mut s, STANDARD, json!({"standard": "iso"}));
    let datum = run(&mut s, DATUM_ADD, json!({"view": view, "controls": edge(top), "at": [0, 30]}))["datum"].clone();
    let frame = json!({"view": view, "controls": edge(top), "at": [10, 40], "characteristic": "parallelism", "tolerance_mm": 0.05, "datums": [{"letters": "A"}]});
    let frame = run(&mut s, FRAME_ADD, frame)["frame"].clone();
    let listed = json!({"frames": [{"id": frame, "view": view, "text": "∥ | 0.05 | A"}], "datums": [{"id": datum, "view": view, "letters": "A"}]});
    assert_eq!(gdt(&mut s, 0), listed);
    // A copy of the view on another sheet brings its frame there; the datum feature stays.
    let sheet = run(&mut s, "drawing.sheet.add", json!({}))["sheet"].clone();
    let copy = run(&mut s, "drawing.view.copy_to_sheet", json!({"view": view, "sheet": sheet}))["view"].clone();
    assert_eq!(gdt(&mut s, 0), listed);
    let copied = gdt(&mut s, 1);
    assert_eq!((&copied["frames"][0]["view"], &copied["frames"][0]["text"]), (&copy, &json!("∥ | 0.05 | A")), "{copied}");
    assert!(copied["frames"].as_array().map(Vec::len) == Some(1) && copied["datums"] == json!([]), "{copied}");
    // Opening a drawing answers the same list.
    let drawing = ids::encode(s.drawing("test").unwrap().id);
    run(&mut s, "drawing.close", json!({}));
    assert_eq!(run(&mut s, "drawing.open", json!({"drawing": drawing}))["sheets"][0]["gdt"], listed);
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
    // #36558: whether a tolerance to that datum fits isn't told from another component's face, though
    // the plate's front is square to the box's top. The face itself still can't name it.
    for (at, unchecked, rule) in [(json!([60, 20, 30]), true, json!(null)), (json!([120, 0, 5]), false, json!("self_datum"))] {
        let params = json!({"plane": plane, "controls": {"face": at}, "characteristic": "parallelism", "datums": [{"letters": "B"}]});
        let choices = run(&mut s, "annotation.choices", params);
        let own = choices["characteristics"].as_array().unwrap().iter().find(|c| c["name"] == "parallelism").unwrap();
        assert_eq!((own.get("unchecked").is_some(), &own["rule"]), (unchecked, &rule), "{at}: {own}");
    }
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
        json!([{"change": "tighter", "count": 2}, {"change": "presentation_only", "count": 1}, {"change": "unchanged", "count": 4}]),
        "{reply}"
    );
    // The position is at maximum material: a hole may be off by 0.1 and by what it is over its lower
    // limit, 11.95 before and 11.98 now, so 0.03 less at every size.
    let place = compared(&reply, "frame", position);
    assert_eq!((place["change"].as_str(), reasons(&place)), (Some("tighter"), vec![reason("material", "tighter")]), "{place}");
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
    assert_eq!(compared(&reply, "frame", position)["change"], "tighter", "{reply}");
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

/// At maximum material a frame's zone and the limits of its size decide together: how far a hole may
/// be off is the zone's 0.1 and what the hole is over its lower limit. So a frame is tighter only
/// where both are, or one is and the other stayed; so is one read from a datum on a size.
#[test]
fn annotation_compare_reads_a_material_condition_with_the_limits_of_its_size() {
    let (mut s, plane, size, [position, ..]) = annotated_plate();
    let on_size = json!({"plane": plane, "controls": {"dimension": size}, "at": [60, 20]});
    assert_eq!(run(&mut s, "annotation.datum.add", on_size)["record"]["letters"], "D");
    let side = |s: &mut Session, letters: &str, material: &str, y: i32| {
        let datums = json!([{"letters": letters, "material": material}]);
        let frame = json!({"plane": plane, "controls": {"face": [80, 20, 15]}, "at": [90, y], "characteristic": "parallelism", "tolerance_mm": 0.1, "datums": datums});
        run(s, "annotation.frame.add", frame)["id"].as_u64().unwrap()
    };
    let (bored, plain, faced) = (side(&mut s, "D", "maximum", 0), side(&mut s, "D", "none", 10), side(&mut s, "B", "maximum", 20));
    let rows = |s: &mut Session, saved: &SavedVersion, tolerance: Option<Value>, zone: f64, frame: u64| {
        if let Some(tolerance) = tolerance {
            run(s, "sketch.dimension_tolerance", json!({"sketch": plane, "dimension": size, "tolerance": tolerance}));
        }
        run(s, "annotation.frame.edit", json!({"frame": frame, "set": {"tolerance_mm": zone}}));
        let row = compared(&run(s, "annotation.compare", json!({"path": saved.path})), "frame", frame);
        (row["change"].as_str().unwrap().to_owned(), reasons(&row))
    };
    let saved = SavedVersion::of(&s, "material");
    let within = |mm: f64| json!({"plus": mm, "minus": mm});
    let both = |limits: &str, zone: &str| vec![reason("material", limits), reason("tolerance", zone)];
    let zone = |change: &str| vec![reason("tolerance", change)];
    // From a zone of 0.1 on 12 ±0.05.
    for (limits, mm, change, causes) in [
        (Some(within(0.02)), 0.1, "tighter", vec![reason("material", "tighter")]),
        (Some(within(0.02)), 0.05, "tighter", both("tighter", "tighter")),
        (Some(within(0.08)), 0.15, "looser", both("looser", "looser")),
        // A 12 mm hole could be off by 0.1 + 0.05 = 0.15 and can be by 0.09 + 0.08 = 0.17: a smaller
        // zone, and more room.
        (Some(within(0.08)), 0.09, "changed", both("looser", "changed")),
        (Some(within(0.02)), 0.15, "changed", both("tighter", "changed")),
        (Some(json!({"upper": 12.05, "lower": 11.95})), 0.05, "tighter", zone("tighter")),
        (Some(json!({"fit": "H7"})), 0.05, "changed", both("changed", "changed")),
        (Some(Value::Null), 0.05, "changed", both("changed", "changed")),
    ] {
        let mut s = s.scratch();
        let what = format!("{limits:?}, {mm}");
        assert_eq!(rows(&mut s, &saved, limits, mm, position), (change.to_owned(), causes), "{what}");
    }
    // A face held to the bore as its datum: at maximum material the datum may move by what the bore is
    // over its own limit, else its limits don't matter. Datum B is a face, whose limits nothing says.
    let datum = reason("datum_feature", "changed");
    for (frame, limits, mm, change, causes) in [
        (bored, None, 0.05, "tighter", zone("tighter")),
        (bored, Some(within(0.02)), 0.1, "changed", vec![datum.clone()]),
        (bored, Some(within(0.02)), 0.05, "changed", vec![datum, reason("tolerance", "changed")]),
        (plain, Some(within(0.02)), 0.05, "tighter", zone("tighter")),
        (faced, None, 0.05, "changed", zone("changed")),
    ] {
        let mut s = s.scratch();
        let what = format!("frame {frame}, {limits:?}, {mm}");
        assert_eq!(rows(&mut s, &saved, limits, mm, frame), (change.to_owned(), causes), "{what}");
    }
    // Without the condition the position reads no limits.
    run(&mut s, "annotation.frame.edit", json!({"frame": position, "set": {"material": "none"}}));
    let saved = SavedVersion::of(&s, "no_material");
    assert_eq!(rows(&mut s, &saved, Some(within(0.02)), 0.05, position), ("tighter".to_owned(), zone("tighter")));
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

/// A datum that only one of the two frames names is open as well when it isn't found: what that frame
/// asks for isn't known then. Found, it is one more datum.
#[test]
fn annotation_compare_opens_a_frame_with_a_datum_of_its_own_that_is_not_found() {
    let (mut s, _, _, [_, profile, _]) = annotated_plate();
    let saved = SavedVersion::of(&s, "one_datum");
    let row = |s: &mut Session, saved: &SavedVersion| compared(&run(s, "annotation.compare", json!({"path": saved.path})), "frame", profile);
    let name = |s: &mut Session, letters: &[&str]| {
        let datums: Vec<Value> = letters.iter().map(|l| json!({"letters": l})).collect();
        run(s, "annotation.frame.edit", json!({"frame": profile, "set": {"datums": datums}}));
    };
    name(&mut s, &["A", "B"]);
    let other = reason("datums", "changed");
    let found = row(&mut s, &saved);
    assert_eq!((found["change"].as_str(), reasons(&found)), (Some("changed"), vec![other.clone()]), "{found}");

    let left = s.doc.annotations.planes[0].datums[1].id;
    run(&mut s, "annotation.datum.delete", json!({"datum": left}));
    let gone = SavedVersion::of(&s, "datum_gone");
    let causes = vec![other, reason("datum_feature", "unresolved")];
    let added = row(&mut s, &saved);
    assert_eq!((added["change"].as_str(), reasons(&added)), (Some("unresolved"), causes.clone()), "{added}");
    assert_eq!(added["causes"][1]["why"], "in the open design: no datum feature B", "{added}");
    name(&mut s, &["A"]);
    let dropped = row(&mut s, &gone);
    assert_eq!((dropped["change"].as_str(), reasons(&dropped)), (Some("unresolved"), causes), "{dropped}");
    assert_eq!(dropped["causes"][1]["why"], "in the saved design: no datum feature B", "{dropped}");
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

/// A horizontal or vertical size measures along its plane's axes: the plane turned by a quarter turn
/// in itself, the corners of a cube are still 10 apart, but along Y of the model and not along X. Its
/// limits aren't compared then, nor those of what is on it. Half a turn measures along the same line, and
/// a size between the corners themselves stays what it is.
#[test]
fn annotation_compare_sees_a_size_that_measures_another_way_on_a_turned_plane() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
    let point = |p: [i32; 3]| json!({"point": p});
    let axes = json!({"a": point([0, 0, 10]), "b": point([10, 0, 10]), "c": point([0, 10, 10]), "name": "Reading"});
    run(&mut s, "construct.plane.three_points", axes);
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"plane": "Reading"}}))["plane"].as_u64().unwrap();
    let corners = json!([{"vertex": [0, 0, 10], "body": "Cube"}, {"vertex": [10, 10, 10], "body": "Cube"}]);
    for (kind, at) in [("horizontal", [5, 15]), ("vertical", [15, 5]), ("aligned", [2, 8])] {
        let limits = json!({"plus": 0.1, "minus": 0.1});
        run(&mut s, "sketch.dimension", json!({"sketch": plane, "entities": corners, "type": kind, "text_at": at, "tolerance": limits}));
    }
    let on_size = |at: [i32; 2]| json!({"plane": plane, "controls": {"dimension": "k1"}, "at": at});
    let datum = run(&mut s, "annotation.datum.add", on_size([5, 20]))["id"].clone();
    let mut middle = on_size([20, 20]);
    middle["characteristic"] = json!("position");
    middle["tolerance_mm"] = json!(0.1);
    let middle = run(&mut s, "annotation.frame.add", middle)["id"].clone();
    let side = json!({"plane": plane, "controls": {"face": [10, 5, 5]}, "at": [20, 0], "characteristic": "perpendicularity", "tolerance_mm": 0.1, "datums": [{"letters": "A"}]});
    let side = run(&mut s, "annotation.frame.add", side)["id"].clone();
    let saved = SavedVersion::of(&s, "turned_plane");
    let rows = |s: &mut Session| {
        let reply = run(s, "annotation.compare", json!({"path": saved.path}));
        let ids = [("dimension", json!("k1")), ("dimension", json!("k2")), ("datum", datum.clone()), ("frame", middle.clone())];
        let along = ids.map(|(kind, id)| compared(&reply, kind, id));
        (along, compared(&reply, "dimension", "k3"), compared(&reply, "frame", side.clone()))
    };
    let turn = |s: &mut Session, b: [i32; 3], c: [i32; 3]| {
        run(s, "timeline.edit", json!({"feature": "Reading", "set": {"plane": {"b": {"p": b}, "c": {"p": c}}}}));
    };
    let tighten = |s: &mut Session| {
        for size in ["k1", "k2", "k3"] {
            run(s, "sketch.dimension_tolerance", json!({"sketch": plane, "dimension": size, "tolerance": {"plus": 0.05, "minus": 0.05}}));
        }
    };
    let is = |row: &Value, change: &str, causes: Vec<(String, String)>| {
        assert_eq!((row["change"].as_str(), reasons(row)), (Some(change), causes), "{row}");
    };
    let (turned, other_way) = (reason("plane", "presentation_only"), reason("measures", "changed"));

    // A quarter turn: x along the model's Y, y against its X.
    turn(&mut s, [0, 10, 10], [-10, 0, 10]);
    let (along, across, face) = rows(&mut s);
    along.iter().for_each(|row| is(row, "changed", vec![other_way.clone(), turned.clone()]));
    let ways = |row: &Value| (row["causes"][0]["before"].clone(), row["causes"][0]["after"].clone());
    assert_eq!(ways(&along[0]), (json!([1.0, 0.0, 0.0]), json!([0.0, 1.0, 0.0])), "{along:?}");
    assert_eq!(ways(&along[1]), (json!([0.0, 1.0, 0.0]), json!([-1.0, 0.0, 0.0])), "{along:?}");
    is(&across, "presentation_only", vec![turned.clone()]);
    is(&face, "changed", vec![turned.clone(), reason("datum_feature", "changed")]);
    tighten(&mut s);
    let (along, across, _) = rows(&mut s);
    let (limits, tighter) = (reason("tolerance", "changed"), reason("tolerance", "tighter"));
    along[..2].iter().for_each(|row| is(row, "changed", vec![other_way.clone(), turned.clone(), limits.clone()]));
    is(&across, "tighter", vec![turned.clone(), tighter.clone()]);

    // Half a turn, with the narrower limits still on.
    turn(&mut s, [-10, 0, 10], [0, -10, 10]);
    let (along, across, face) = rows(&mut s);
    along[..2].iter().for_each(|row| is(row, "tighter", vec![turned.clone(), tighter.clone()]));
    along[2..].iter().for_each(|row| is(row, "presentation_only", vec![turned.clone()]));
    is(&across, "tighter", vec![turned.clone(), tighter]);
    is(&face, "presentation_only", vec![turned]);
}

/// A plate with two bores of radius 5, 40 apart along X, and an annotation plane through three points on
/// its top.
fn two_equal_bores() -> (Session, u64) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 10, "body_name": "Plate"}));
    for (x, name) in [(20, "Left"), (60, "Right")] {
        let bore = json!({"radius": 5, "height": 12, "base": [x, 20, -1], "operation": "cut", "targets": ["Plate"], "name": name});
        run(&mut s, "solid.cylinder", bore);
    }
    let point = |p: [i32; 3]| json!({"point": p});
    let axes = json!({"a": point([0, 0, 10]), "b": point([80, 0, 10]), "c": point([0, 40, 10]), "name": "Reading"});
    run(&mut s, "construct.plane.three_points", axes);
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"plane": "Reading"}}))["plane"].as_u64().unwrap();
    (s, plane)
}

/// From the far edge of one bore to the near edge of another: the order the two were picked in is no
/// change, and the far edge of the other one is, though it is 40 off between equal bores too. It is so
/// for their rims and for the circles of a face projected whole.
#[test]
fn annotation_compare_tells_which_of_two_circles_is_measured_to_its_far_edge() {
    let (s, plane) = two_equal_bores();
    // The dimension from the far edge of one of the two to the other, and a frame on it.
    let measure = |s: &mut Session, two: [&Value; 2], far: &Value| {
        let size = json!({"sketch": plane, "entities": two, "far": [far], "type": "aligned", "text_at": [40, 50]});
        run(s, "sketch.dimension", size);
        let id = s.doc.annotations.planes[0].sketch.constraints.last().unwrap().id.clone();
        let frame = json!({"plane": plane, "controls": {"dimension": id}, "at": [40, 60], "characteristic": "position", "tolerance_mm": 0.1});
        (id, run(s, "annotation.frame.add", frame)["id"].clone())
    };
    let change = |row: &Value| (row["change"].as_str().unwrap().to_owned(), reasons(row));
    let is = |change: &str, causes: Vec<(String, String)>| (change.to_owned(), causes);
    let other = reason("measures", "changed");

    let rim = |x: i32| json!({"edge": [x, 20, 10], "body": "Plate"});
    let whole = {
        let mut s = s.scratch();
        run(&mut s, "sketch.project", json!({"sketch": plane, "refs": [{"face": [40, 20, 10], "body": "Plate"}]}));
        let sketch = &s.doc.annotations.planes[0].sketch;
        let at = |x: f64| {
            let round = |c: &&solidcraft_sketch::Curve| matches!(c.kind, solidcraft_sketch::CurveKind::Circle { c, .. } if sketch.point(c).is_some_and(|p| (p.x - x).abs() < 1e-6));
            json!(sketch.curves.iter().find(round).unwrap().id)
        };
        let two = [at(20.0), at(60.0)];
        (s, two)
    };
    for (what, (base, [left, right])) in [("rims", (s, [rim(25), rim(65)])), ("a face", whole)] {
        let mut s = base.scratch();
        measure(&mut s, [&left, &right], &left);
        let saved = SavedVersion::of(&s, "far_edge");
        for (two, far, expected) in [
            ([&right, &left], &left, is("unchanged", vec![])),
            ([&left, &right], &right, is("changed", vec![other.clone()])),
            ([&right, &left], &right, is("changed", vec![other.clone()])),
        ] {
            let mut s = base.scratch();
            let (size, frame) = measure(&mut s, two, far);
            let reply = run(&mut s, "annotation.compare", json!({"path": saved.path}));
            let (size, frame) = (compared(&reply, "dimension", size), compared(&reply, "frame", frame));
            assert_eq!(size["after"]["text"], "40", "{size}");
            assert_eq!((change(&size), change(&frame)), (expected.clone(), expected), "{what}, {two:?}, {far}: {reply}");
        }
    }
}

/// Without an id in common a dimension to the far edge of a bore goes with the one to the same bore's,
/// in whichever order the two were picked, and only without such a one with the other's. Where the bores
/// are on the plane doesn't matter: turned by half a turn it shows each where the other was.
#[test]
fn annotation_compare_finds_a_far_edge_by_its_own_circle() {
    let (mut s, plane) = two_equal_bores();
    let rim = |x: i32| json!({"edge": [x, 20, 10], "body": "Plate"});
    let (left, right) = (rim(25), rim(65));
    let far = |s: &mut Session, two: [&Value; 2], far: &Value| {
        run(s, "sketch.dimension", json!({"sketch": plane, "entities": two, "far": [far], "type": "aligned", "text_at": [40, 50]}));
    };
    let base = s.scratch();
    far(&mut s, [&left, &right], &left);
    let saved = SavedVersion::of(&s, "far_circle");
    let row = |s: &mut Session, id: &str| {
        let row = compared(&run(s, "annotation.compare", json!({"path": saved.path})), "dimension", id);
        (row["change"].as_str().unwrap().to_owned(), row["matched_by"].as_str().map(str::to_owned), reasons(&row))
    };
    let is = |change: &str, by: Option<&str>, causes: Vec<(String, String)>| (change.to_owned(), by.map(str::to_owned), causes);

    // The plate's front edge takes the id the saved dimension had.
    let mut other = base.scratch();
    run(&mut other, "sketch.dimension", json!({"sketch": plane, "entities": [{"edge": [40, 0, 10], "body": "Plate"}], "text_at": [40, -10]}));
    far(&mut other, [&left, &right], &right);
    assert_eq!(row(&mut other, "k2"), is("changed", Some("type_and_faces"), vec![reason("measures", "changed")]));
    far(&mut other, [&right, &left], &left);
    assert_eq!(row(&mut other, "k3"), is("unchanged", Some("type_and_faces"), vec![]));
    assert_eq!((row(&mut other, "k1"), row(&mut other, "k2")), (is("added", None, vec![]), is("added", None, vec![])));

    let turned = json!({"feature": "Reading", "set": {"plane": {"a": {"p": [80, 40, 10]}, "b": {"p": [0, 40, 10]}, "c": {"p": [80, 0, 10]}}}});
    let plane_turned = reason("plane", "presentation_only");
    run(&mut s, "timeline.edit", turned.clone());
    assert_eq!(row(&mut s, "k1"), is("presentation_only", Some("id"), vec![plane_turned.clone()]));
    let mut other = base.scratch();
    far(&mut other, [&left, &right], &right);
    run(&mut other, "timeline.edit", turned);
    // Its text, put where the saved one was, is elsewhere on the plane once that is turned.
    let shown = reason("place", "presentation_only");
    assert_eq!(row(&mut other, "k1"), is("changed", Some("id"), vec![reason("measures", "changed"), plane_turned, shown]));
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

/// A hole that goes from a face projected whole takes its diameter out of the plane as it is now. It is
/// still compared as it was saved, and left open with the datum and the frame on it: another hole that
/// takes its place in the outline is no counterpart. The other hole's diameter still reads.
#[test]
fn annotation_compare_leaves_a_diameter_gone_from_a_face_projected_whole_open() {
    let (mut s, plane, frames) = two_diameters_on_a_face_projected_whole();
    let on = json!({"plane": plane, "controls": {"dimension": "k1"}, "at": [20, 60]});
    let datum = run(&mut s, "annotation.datum.add", on)["id"].clone();
    let saved = SavedVersion::of(&s, "projected_whole");
    let rows = |s: &mut Session, path: &str| {
        let reply = run(s, "annotation.compare", json!({"path": path}));
        [("dimension", json!("k1")), ("datum", datum.clone()), ("frame", frames[0].clone()), ("dimension", json!("k2")), ("frame", frames[1].clone())]
            .map(|(kind, id)| compared(&reply, kind, id))
    };
    let words = |rows: &[Value; 5]| rows.each_ref().map(|r| r["change"].as_str().unwrap().to_owned());
    assert_eq!(words(&rows(&mut s, &saved.path)), ["unchanged"; 5]);

    run(&mut s, "timeline.delete", json!({"feature": "Left"}));
    let gone = rows(&mut s, &saved.path);
    // The face has one hole less too, for each of the five.
    assert_eq!(words(&gone), ["unresolved", "unresolved", "unresolved", "changed", "changed"], "{gone:?}");
    let (open, face) = (reason("reference", "unresolved"), reason("scope", "changed"));
    let lost = vec![open, face.clone()];
    assert_eq!(gone.each_ref().map(reasons), [lost.clone(), lost.clone(), lost, vec![face.clone()], vec![face]], "{gone:?}");
    let read = |row: &Value, side: &str| (row[side]["text"].as_str().unwrap().to_owned(), row[side]["status"].as_str().unwrap().to_owned());
    let is = |text: &str, status: &str| (text.to_owned(), status.to_owned());
    assert_eq!((read(&gone[0], "before"), read(&gone[0], "after")), (is("⌀12", "ok"), is("⌀12", "lost")));
    assert_eq!((read(&gone[3], "before"), read(&gone[3], "after")), (is("⌀10", "ok"), is("⌀10", "ok")));
    // Gone in both versions is no more known, and the other hole is as it was.
    let without = SavedVersion::of(&s, "projected_without");
    assert_eq!(words(&rows(&mut s, &without.path)), ["unresolved", "unresolved", "unresolved", "unchanged", "unchanged"]);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(words(&rows(&mut s, &saved.path)), ["unchanged"; 5]);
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

/// #36558: a line drawn between two projected corners is no edge of the model, so the step between them
/// stays no size. The model's own edge between the same two faces is one, and its length is a size.
#[test]
fn a_line_drawn_between_two_corners_leaves_a_step_no_size_and_an_edge_there_is_one() {
    // The plate with a notch cut from its top right: its top (z 30) and the notch's floor (z 20) both
    // face up, 10 apart. The notch's upright edge at x 60 runs from one to the other.
    let notch = json!({"corner": [60, -1, 20], "length": 21, "width": 42, "height": 11, "operation": "cut"});
    let corners = json!([{"vertex": [0, 0, 30], "body": "Box"}, {"vertex": [80, 0, 20], "body": "Box"}]);
    let edge = json!([{"edge": [60, 0, 25], "body": "Box"}]);
    for (entities, drawn, shape, found) in
        [(&corners, false, "unknown", "not_a_size"), (&corners, true, "unknown", "not_a_size"), (&edge, false, "width", "zone_shape")]
    {
        let row = format!("{entities}, with a line drawn: {drawn}");
        let mut s = model_fixture();
        run(&mut s, "solid.box", notch.clone());
        let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
        let step = run(&mut s, "sketch.dimension", json!({"sketch": plane, "entities": entities, "type": "vertical", "text_at": [-20, 15]}));
        assert!((step["measured"].as_f64().unwrap() - 10.0).abs() < 1e-6, "{row}: {step}");
        if drawn {
            let sketch = &s.doc.annotations.planes[0].sketch;
            let (ends, _) = sketch.constraints.iter().find(|c| c.id == "k1").unwrap().kind.indices();
            let points: Vec<String> = ends.iter().map(|p| sketch.points[*p].id.clone()).collect();
            run(&mut s, "sketch.line", json!({"sketch": plane, "points": points, "construction": true}));
            let line = s.doc.annotations.planes[0].sketch.curves.last().unwrap();
            assert_eq!((line.kind.ends(), line.link.as_deref()), (Some((ends[0], ends[1])), None), "{row}: it runs between the same two points");
        }
        let on = json!({"dimension": "k1"});
        let choices = run(&mut s, "annotation.choices", json!({"plane": plane, "controls": on, "characteristic": "position"}));
        assert_eq!(choices["shape"], shape, "{row}: {choices}");
        // A diameter zone fits no distance between two faces, and nothing is asked of a step's.
        run(
            &mut s,
            "annotation.frame.add",
            json!({"plane": plane, "controls": on, "at": [-60, 15], "characteristic": "position", "tolerance_mm": 0.1, "diameter": true}),
        );
        let checked = run(&mut s, "annotation.check", json!({}));
        assert_eq!(checked["counts"], json!([{"kind": found, "count": 1}]), "{row}: {checked}");
        assert!(checked.get("unchecked").is_none(), "{row}: {checked}");
    }
}

/// [`model_fixture`]'s box with its hole along Y, and one more of each shape a tolerance can be on:
/// a counterbore on the hole's axis, a countersink in the top, a face at 45° and, on a second body,
/// a free-form wall. On a front plane, datum A is the bottom (square to Z) and B the hole's wall (its
/// axis along Y); the counterbore's diameter and the box's height are dimensions. Returns the
/// plane's id and the two dimensions'.
fn rules_fixture() -> (Session, u64, String, String) {
    let mut s = model_fixture();
    let cut = |more: Value| {
        let mut params = json!({"operation": "cut", "targets": ["Box"]});
        params.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        params
    };
    run(&mut s, "solid.cylinder", cut(json!({"radius": 10, "height": 6, "base": [40, -1, 15], "axis": "Y"})));
    run(&mut s, "solid.cone", cut(json!({"radius": 5, "top_radius": 2, "height": 5, "base": [15, 20, 30], "axis": [0, 0, -1]})));
    run(&mut s, "solid.chamfer", json!({"edges": [[80, 20, 30]], "distance": 10, "body": "Box"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 100], [20, 108], [40, 100]]}));
    run(&mut s, "sketch.line", json!({"points": [[40, 100], [0, 100]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5, "operation": "new", "body_name": "Wave"}));
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    for at in [[60, 20, 0], [46, 20, 15]] {
        run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"face": at}, "at": [0, -10]}));
    }
    let mut dimension = |entities: Value, kind: &str| {
        run(&mut s, "sketch.dimension", json!({"sketch": plane, "entities": entities, "type": kind, "text_at": [-20, 15]}));
        s.doc.annotations.planes[0].sketch.constraints.iter().rev().find(|c| c.kind.is_dimension()).unwrap().id.clone()
    };
    let diameter = dimension(json!([{"edge": [50, 0, 15], "body": "Box"}]), "diameter");
    let height = dimension(json!([{"vertex": [0, 0, 0], "body": "Box"}, {"vertex": [0, 0, 30], "body": "Box"}]), "vertical");
    (s, plane, diameter, height)
}

/// #36558: which tolerances fit which shapes and datums, one table for both standards. Each row is
/// asked of `annotation.choices` and, as a frame, of `annotation.check`: they answer by the same
/// rule with the same reason, and `annotation.frame.add` takes every row.
#[test]
fn choices_and_check_judge_a_tolerance_by_the_same_rule_on_each_shape_and_datum() {
    let (mut s, plane, diameter, height) = rules_fixture();
    // Datum C is a sphere, which gives no direction, D a free-form wall, whose direction isn't known,
    // and E the rim where the hole leaves the back, a circle about the hole's axis: along Y, as B is.
    run(&mut s, "solid.sphere", json!({"diameter": 20, "center": [60, 20, 60], "operation": "new", "body_name": "Ball"}));
    for at in [json!([60, 20, 70]), json!([20, 108, 2.5])] {
        run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"face": at}, "at": [0, -10]}));
    }
    let top = json!({"face": [60, 20, 30]});
    let bottom = json!({"face": [60, 20, 0]});
    let side = json!({"face": [0, 20, 10]});
    let front = json!({"face": [10, 0, 10]});
    let slope = json!({"face": [75, 20, 25]});
    let hole = json!({"face": [46, 20, 15]});
    let counterbore = json!({"face": [50, 2.5, 15]});
    let cone = json!({"face": [18.5, 20, 27.5]});
    let wave = json!({"face": [20, 108, 2.5]});
    let edge = json!({"edge": {"edge": [20, 0, 30]}});
    let rim = json!({"edge": {"edge": [46, 40, 15]}});
    run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": rim, "at": [0, -10]}));
    let (diameter, height) = (json!({"dimension": diameter}), json!({"dimension": height}));
    // What the frame is on, its type, ⌀ zone, datums, what the pick is, and the rule it breaks ("" for none).
    let table: &[(&Value, &str, bool, &[&str], &str, &str)] = &[
        (&top, "flatness", false, &[], "flat_face", ""),
        (&top, "straightness", false, &[], "flat_face", ""),
        (&top, "surface_profile", false, &[], "flat_face", ""),
        (&top, "roundness", false, &[], "flat_face", "shape_mismatch"),
        (&top, "cylindricity", false, &[], "flat_face", "shape_mismatch"),
        // A parallel datum plane, then a datum axis that lies along the face.
        (&top, "parallelism", false, &["A"], "flat_face", ""),
        (&top, "perpendicularity", false, &["A"], "flat_face", "angle_mismatch"),
        (&top, "angularity", false, &["A"], "flat_face", ""),
        (&top, "parallelism", false, &["B"], "flat_face", ""),
        (&top, "perpendicularity", false, &["B"], "flat_face", "angle_mismatch"),
        (&top, "circular_runout", false, &["A"], "flat_face", "no_datum_axis"),
        (&top, "circular_runout", false, &["A", "B"], "flat_face", ""),
        // A square datum plane, and a square datum axis.
        (&side, "perpendicularity", false, &["A"], "flat_face", ""),
        (&side, "parallelism", false, &["A"], "flat_face", "angle_mismatch"),
        (&front, "perpendicularity", false, &["B"], "flat_face", ""),
        (&front, "perpendicularity", false, &["A", "B"], "flat_face", ""),
        (&front, "parallelism", false, &["A", "B"], "flat_face", "angle_mismatch"),
        // Of several datums the first decides, so their order does: A is square to the side, B along it.
        (&side, "parallelism", false, &["A", "B"], "flat_face", "angle_mismatch"),
        (&side, "parallelism", false, &["B", "A"], "flat_face", ""),
        (&side, "perpendicularity", false, &["A", "B"], "flat_face", ""),
        (&side, "perpendicularity", false, &["B", "A"], "flat_face", "angle_mismatch"),
        // A sphere leaves it to the next one; one whose direction isn't known doesn't.
        (&side, "perpendicularity", false, &["C", "A"], "flat_face", ""),
        (&side, "parallelism", false, &["C", "A", "B"], "flat_face", "angle_mismatch"),
        (&side, "perpendicularity", false, &["C"], "flat_face", "unchecked"),
        (&side, "perpendicularity", false, &["D", "A"], "flat_face", "unchecked"),
        // A sloped datum plane.
        (&slope, "angularity", false, &["A"], "flat_face", ""),
        (&slope, "parallelism", false, &["A"], "flat_face", "angle_mismatch"),
        (&slope, "perpendicularity", false, &["A"], "flat_face", "angle_mismatch"),
        // A round edge as a datum gives its axis: it lies along the top and is square to the front.
        (&top, "parallelism", false, &["E"], "flat_face", ""),
        (&top, "perpendicularity", false, &["E"], "flat_face", "angle_mismatch"),
        (&top, "circular_runout", false, &["E"], "flat_face", ""),
        (&front, "perpendicularity", false, &["E"], "flat_face", ""),
        (&front, "parallelism", false, &["E"], "flat_face", "angle_mismatch"),
        (&counterbore, "parallelism", false, &["E"], "cylinder_face", ""),
        // The datum's own face.
        (&bottom, "flatness", false, &[], "flat_face", ""),
        (&bottom, "parallelism", false, &["A"], "flat_face", "self_datum"),
        (&bottom, "surface_profile", false, &["A"], "flat_face", "self_datum"),
        (&hole, "total_runout", false, &["B"], "cylinder_face", "self_datum"),
        // A hole's wall.
        (&hole, "cylindricity", false, &[], "cylinder_face", ""),
        (&hole, "roundness", false, &[], "cylinder_face", ""),
        (&hole, "straightness", false, &[], "cylinder_face", ""),
        (&hole, "flatness", false, &[], "cylinder_face", "shape_mismatch"),
        (&hole, "parallelism", false, &["A"], "cylinder_face", ""),
        (&hole, "perpendicularity", false, &["A"], "cylinder_face", "angle_mismatch"),
        (&hole, "total_runout", false, &["A"], "cylinder_face", "no_datum_axis"),
        (&counterbore, "total_runout", false, &["B"], "cylinder_face", ""),
        (&counterbore, "parallelism", false, &["B"], "cylinder_face", ""),
        (&counterbore, "perpendicularity", false, &["B"], "cylinder_face", "angle_mismatch"),
        // A cone, whose surface has no one direction.
        (&cone, "roundness", false, &[], "cone_face", ""),
        (&cone, "surface_profile", false, &[], "cone_face", ""),
        (&cone, "circular_runout", false, &["B"], "cone_face", ""),
        (&cone, "flatness", false, &[], "cone_face", "shape_mismatch"),
        (&cone, "cylindricity", false, &[], "cone_face", "shape_mismatch"),
        (&cone, "parallelism", false, &["A"], "cone_face", "unchecked"),
        // A free-form face isn't flat, but a spline can be an exact cylinder.
        (&wave, "surface_profile", false, &[], "freeform_face", ""),
        (&wave, "line_profile", false, &[], "freeform_face", ""),
        (&wave, "flatness", false, &[], "freeform_face", "shape_mismatch"),
        (&wave, "cylindricity", false, &[], "freeform_face", "unchecked"),
        // Edges.
        (&edge, "straightness", false, &[], "straight_edge", ""),
        (&edge, "line_profile", false, &[], "straight_edge", ""),
        (&edge, "flatness", false, &[], "straight_edge", "shape_mismatch"),
        (&edge, "cylindricity", false, &[], "straight_edge", "shape_mismatch"),
        (&edge, "parallelism", false, &["A"], "straight_edge", ""),
        (&edge, "perpendicularity", false, &["A"], "straight_edge", "angle_mismatch"),
        (&rim, "roundness", false, &[], "round_edge", ""),
        (&rim, "flatness", false, &[], "round_edge", "shape_mismatch"),
        (&rim, "cylindricity", false, &[], "round_edge", "unchecked"),
        // With a tolerance on it a round edge has no direction of its own.
        (&rim, "parallelism", false, &["A"], "round_edge", "unchecked"),
        (&rim, "parallelism", false, &["E"], "round_edge", "self_datum"),
        // Sizes: a diameter has an axis, the distance between two flat faces a middle plane.
        (&diameter, "straightness", true, &[], "diameter", ""),
        (&diameter, "position", true, &["A"], "diameter", ""),
        (&diameter, "flatness", false, &[], "diameter", "shape_mismatch"),
        (&diameter, "parallelism", true, &["A"], "diameter", ""),
        (&diameter, "perpendicularity", true, &["A"], "diameter", "angle_mismatch"),
        (&height, "flatness", false, &[], "width", ""),
        (&height, "position", false, &["A"], "width", ""),
        (&height, "position", true, &["A"], "width", "zone_shape"),
        (&height, "parallelism", false, &["A"], "width", ""),
    ];
    let clean = run(&mut s, "annotation.check", json!({}));
    assert_eq!((clean["findings"].clone(), clean.get("unchecked")), (json!([]), None), "{clean}");
    for standard in ["iso", "asme"] {
        run(&mut s, "annotation.standard", json!({"standard": standard}));
        for (controls, characteristic, round, datums, shape, rule) in table {
            let row = format!("{standard}: {characteristic} (⌀ {round}) on {controls} to {datums:?}");
            let datums: Vec<Value> = datums.iter().map(|d| json!({"letters": d})).collect();
            let choices =
                run(&mut s, "annotation.choices", json!({"plane": plane, "controls": controls, "characteristic": characteristic, "datums": datums}));
            assert_eq!((choices["standard"].as_str(), choices["shape"].as_str()), (Some(standard), Some(*shape)), "{row}");
            let named = |list: &str, name: &str| choices[list].as_array().unwrap().iter().find(|c| c["name"] == name).unwrap().clone();
            // A round zone is an option of its own, for a type that fits.
            let own = named("characteristics", characteristic);
            let choice = if *round && own.get("why_not").is_none() { named("options", "diameter") } else { own };
            let answered = match (choice["rule"].as_str(), choice.get("unchecked"), choice.get("why_not")) {
                (Some(rule), None, Some(_)) => rule,
                (None, Some(_), None) => "unchecked",
                (None, None, None) => "",
                _ => panic!("{row}: {choice}"),
            };
            assert_eq!(answered, *rule, "{row}: {choice}");
            let frame = run(
                &mut s,
                "annotation.frame.add",
                json!({"plane": plane, "controls": controls, "at": [90, 10], "characteristic": characteristic, "tolerance_mm": 0.1, "diameter": round, "datums": datums}),
            )["id"]
                .clone();
            let checked = run(&mut s, "annotation.check", json!({}));
            let findings = checked["findings"].as_array().unwrap();
            let unchecked = checked.get("unchecked").and_then(Value::as_array).cloned().unwrap_or_default();
            let found = match (findings.as_slice(), unchecked.as_slice()) {
                ([one], []) => {
                    assert!(one["fix"].as_str().unwrap().contains("annotation.frame.edit"), "{row}: {one}");
                    assert_eq!((&one["object"]["id"], &one["why"]), (&frame, &choice["why_not"]), "{row}");
                    one["kind"].as_str().unwrap()
                }
                ([], [one]) => {
                    assert_eq!((&one["object"]["id"], &one["why"]), (&frame, &choice["unchecked"]), "{row}");
                    "unchecked"
                }
                ([], []) => "",
                _ => panic!("{row}: {checked}"),
            };
            assert_eq!(found, *rule, "{row}: {checked}");
            run(&mut s, "annotation.frame.delete", json!({"frame": frame}));
        }
    }
    // The reason names the datum that decides, and no other.
    let datums = json!([{"letters": "C"}, {"letters": "A"}, {"letters": "B"}]);
    let choices = run(&mut s, "annotation.choices", json!({"plane": plane, "controls": side, "characteristic": "parallelism", "datums": datums}));
    let own = choices["characteristics"].as_array().unwrap().iter().find(|c| c["name"] == "parallelism").unwrap();
    assert_eq!(own["why_not"], "parallelism is for 0° to the first datum with a direction, and A is at 90°");
}

/// #36558: a diameter gives a datum axis where the model has that axis: a round edge, taken by itself
/// or with the whole face it bounds, and a cylinder about its own centre line. A ball's outline is a
/// circle and no edge, and a line beside a cylinder's axis isn't that axis: whether those give one
/// can't be told, and neither can an angle to them.
#[test]
fn a_diameter_gives_a_datum_axis_only_where_the_model_has_one() {
    use solidcraft_sketch::CurveKind;
    // On a front plane: the rim of the box's hole (⌀ 12, along Y), and of a pin (⌀ 20, along Z, its
    // axis at x 120) what is at x 110, about a line at its axis or 5 beside it. The box's top is square
    // to Z: a runout there needs an axis, and it lies along the hole and square to the pin.
    let (hole, front) = (json!({"edge": [46, 0, 15], "body": "Box"}), json!({"face": [10, 0, 10], "body": "Box"}));
    let (wall, rim) = (json!({"face": [120, 10, 15], "body": "Pin"}), json!({"edge": [120, 10, 30], "body": "Pin"}));
    let ball = json!({"face": [60, 10, 60], "body": "Ball"});
    let untold = ("unchecked no_datum_axis", "unchecked angle_mismatch");
    for (picked, about, measured, (runout, parallelism)) in [
        (&hole, None, 12.0, ("", "")),
        (&front, None, 12.0, ("", "")),
        (&wall, Some(120), 20.0, ("", "angle_mismatch")),
        (&rim, Some(120), 20.0, ("", "angle_mismatch")),
        (&wall, Some(125), 30.0, untold),
        (&ball, None, 20.0, untold),
    ] {
        let row = format!("{picked} about {about:?}");
        let mut s = model_fixture();
        run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 30, "base": [120, 20, 0], "axis": "Z", "operation": "new", "body_name": "Pin"}));
        run(&mut s, "solid.sphere", json!({"diameter": 20, "center": [60, 20, 60], "operation": "new", "body_name": "Ball"}));
        let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
        run(&mut s, "sketch.project", json!({"sketch": plane, "refs": [picked]}));
        let sketch = &s.doc.annotations.planes[0].sketch;
        let entities = match about {
            None => {
                let round = sketch.curves.iter().find(|c| matches!(c.kind, CurveKind::Circle { .. } | CurveKind::Arc { .. }));
                json!([round.unwrap_or_else(|| panic!("{row}: {:?}", sketch.curves)).id.clone()])
            }
            Some(x) => {
                let left = sketch.points.iter().find(|p| p.link.is_some() && (p.pos.x - 110.0).abs() < 1e-6);
                let left = left.unwrap_or_else(|| panic!("{row}: {:?}", sketch.points)).id.clone();
                let line = run(&mut s, "sketch.line", json!({"sketch": plane, "points": [[x, -5], [x, 35]], "construction": true}));
                json!([left, line["curves"][0]])
            }
        };
        let size = run(&mut s, "sketch.dimension", json!({"sketch": plane, "entities": entities, "type": "diameter", "text_at": [150, 40]}));
        assert!((size["measured"].as_f64().unwrap() - measured).abs() < 1e-6, "{row}: {size}");
        let on = json!({"dimension": s.doc.annotations.planes[0].sketch.constraints.iter().rev().find(|c| c.kind.is_dimension()).unwrap().id});
        let choices = run(&mut s, "annotation.choices", json!({"plane": plane, "controls": on, "characteristic": "position"}));
        assert_eq!(choices["shape"], "diameter", "{row}: {choices}");
        run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": on, "at": [150, 60]}));
        for (characteristic, expected) in [("circular_runout", runout), ("parallelism", parallelism)] {
            let params = json!({"plane": plane, "controls": {"face": [60, 20, 30]}, "at": [90, 10], "characteristic": characteristic, "tolerance_mm": 0.1, "datums": [{"letters": "A"}]});
            let frame = run(&mut s, "annotation.frame.add", params)["id"].clone();
            let checked = run(&mut s, "annotation.check", json!({}));
            let listed = |list: &str| checked.get(list).and_then(Value::as_array).cloned().unwrap_or_default();
            let mut told: Vec<String> = listed("findings").iter().map(|f| f["kind"].as_str().unwrap().to_owned()).collect();
            told.extend(listed("unchecked").iter().map(|u| format!("unchecked {}", u["rule"].as_str().unwrap())));
            assert_eq!(told.join(", "), expected, "{row}, {characteristic}: {checked}");
            run(&mut s, "annotation.frame.delete", json!({"frame": frame}));
        }
    }
}

/// #36558: a cylinder that leans out of the plane is drawn there about the shadow of its axis. A diameter
/// about that line has the axis itself: the pin leans back by 45°, so the box's top is at 45° to it,
/// where it would be at 90° to the shadow. A line beside the shadow is no axis of the pin's.
#[test]
fn a_diameter_on_a_cylinder_leaning_out_of_the_plane_has_the_cylinders_own_axis() {
    let mut s = model_fixture();
    // ⌀ 20 from (120, 20, 0) along (0, 1, 1). On the front plane, x to the right and z up, that runs
    // straight up at x 120, and the rims are ellipses as wide as the pin, from x 110 to x 130.
    let pin = json!({"radius": 10, "height": 30, "base": [120, 20, 0], "axis": [0, 1, 1], "operation": "new", "body_name": "Pin"});
    run(&mut s, "solid.cylinder", pin);
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    // On the wall, 10 to the right of the axis where that is 10 back and 10 up.
    run(&mut s, "sketch.project", json!({"sketch": plane, "refs": [{"face": [130, 30, 10], "body": "Pin"}]}));
    let points = &s.doc.annotations.planes[0].sketch.points;
    let side = points.iter().find(|p| p.link.is_some() && ((p.pos.x - 120.0).abs() - 10.0).abs() < 1e-6);
    let side = side.unwrap_or_else(|| panic!("{points:?}")).id.clone();
    let rows: [(i32, &str, &[&str]); 2] = [(120, "A", &[]), (125, "B", &["no_datum_axis"])];
    for (x, letters, untold) in rows {
        let line = run(&mut s, "sketch.line", json!({"sketch": plane, "points": [[x, -5], [x, 35]], "construction": true}))["curves"][0].clone();
        run(&mut s, "sketch.dimension", json!({"sketch": plane, "entities": [side, line], "type": "diameter", "text_at": [150, 40]}));
        let on = json!({"dimension": s.doc.annotations.planes[0].sketch.constraints.iter().rev().find(|c| c.kind.is_dimension()).unwrap().id});
        run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": on, "at": [150, 60], "letters": letters}));
        let top = json!({"plane": plane, "controls": {"face": [60, 20, 30]}, "at": [90, 10], "characteristic": "circular_runout", "tolerance_mm": 0.1, "datums": [{"letters": letters}]});
        let frame = run(&mut s, "annotation.frame.add", top)["id"].clone();
        let checked = run(&mut s, "annotation.check", json!({}));
        let unchecked = checked.get("unchecked").and_then(Value::as_array).cloned().unwrap_or_default();
        let rules: Vec<&str> = unchecked.iter().map(|u| u["rule"].as_str().unwrap()).collect();
        assert_eq!((&checked["findings"], rules.as_slice()), (&json!([]), untold), "x {x}: {checked}");
        run(&mut s, "annotation.frame.delete", json!({"frame": frame}));
    }
    let asked = json!({"plane": plane, "controls": {"face": [60, 20, 30]}, "characteristic": "parallelism", "datums": [{"letters": "A"}]});
    let choices = run(&mut s, "annotation.choices", asked);
    let own = choices["characteristics"].as_array().unwrap().iter().find(|c| c["name"] == "parallelism").unwrap();
    assert_eq!(own["why_not"], "parallelism is for 0° to a datum, and A is at 45°", "{choices}");
}

/// #36558: a size is what it measures on the model. A hole dimensioned on two planes is one feature, by
/// either rim, as a diameter or a radius, or across its wall about its centre line, so a tolerance on
/// the one size can't name the datum on the other. Nor on a height between the same two faces, from
/// either end. Alike isn't the same: two holes of one size on one axis are two, and so are one hole on
/// two placements of its part, and two heights that share only the bottom.
#[test]
fn a_feature_dimensioned_on_two_planes_is_its_own_datum_and_two_alike_are_not() {
    // A size on a plane of its own: the plane, and the dimension.
    let last = |s: &Session, plane: u64| {
        let saved = s.doc.annotations.planes.iter().find(|p| p.id == plane).unwrap();
        json!({"dimension": saved.sketch.constraints.iter().rev().find(|c| c.kind.is_dimension()).unwrap().id})
    };
    let size = |s: &mut Session, view: &str, entities: Value, kind: &str| {
        let plane = run(s, "annotation.plane.add", json!({"on": {"view": view}}))["plane"].as_u64().unwrap();
        run(s, "sketch.dimension", json!({"sketch": plane, "entities": entities, "type": kind, "text_at": [-20, 45]}));
        (plane, last(s, plane))
    };
    // The rule that parallelism on `on` breaks when datum A is on `datum`, by the choices and by the check.
    let broken = |s: &mut Session, datum: (u64, Value), on: (u64, Value)| {
        run(s, "annotation.datum.add", json!({"plane": datum.0, "controls": datum.1, "at": [0, -10], "letters": "A"}));
        let mut params = json!({"plane": on.0, "controls": on.1, "characteristic": "parallelism", "datums": [{"letters": "A"}]});
        let choices = run(s, "annotation.choices", params.clone());
        let own = choices["characteristics"].as_array().unwrap().iter().find(|c| c["name"] == "parallelism").unwrap();
        params["at"] = json!([90, 10]);
        params["tolerance_mm"] = json!(0.1);
        let frame = run(s, "annotation.frame.add", params)["id"].clone();
        let checked = run(s, "annotation.check", json!({}));
        assert_eq!((own.get("unchecked"), checked.get("unchecked")), (None, None), "{own}, {checked}");
        let found: Vec<_> = checked["findings"].as_array().unwrap().iter().map(|f| (f["kind"].clone(), f["object"]["id"].clone())).collect();
        let rule = own.get("rule").cloned();
        assert_eq!(found, rule.iter().map(|rule| (rule.clone(), frame.clone())).collect::<Vec<_>>(), "{own}, {checked}");
        rule.map(|rule| rule.as_str().unwrap().to_owned())
    };
    let itself = Some("self_datum".to_owned());
    let rim = |y: i32| json!([{"edge": [46, y, 15], "body": "Box"}]);
    let height = |[x, y]: [i32; 2], [from, to]: [i32; 2]| json!([{"vertex": [x, y, from], "body": "Box"}, {"vertex": [x, y, to], "body": "Box"}]);

    // The box's hole goes through, from its front at y 0 to its back at y 40.
    for (view, y, kind) in [("back", 40, "diameter"), ("front", 0, "radius")] {
        let mut s = model_fixture();
        let (datum, on) = (size(&mut s, "front", rim(0), "diameter"), size(&mut s, view, rim(y), kind));
        assert_eq!(broken(&mut s, datum, on), itself, "one hole, {kind} on the {view}");
    }
    // Two holes 10 deep from there, with 20 of the box between them.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    for (y, way) in [(-1, 1), (41, -1)] {
        let bore = json!({"radius": 6, "height": 11, "base": [40, y, 15], "axis": [0, way, 0], "operation": "cut", "targets": ["Box"]});
        run(&mut s, "solid.cylinder", bore);
    }
    let (datum, on) = (size(&mut s, "front", rim(0), "diameter"), size(&mut s, "back", rim(40), "diameter"));
    assert_eq!(broken(&mut s, datum, on), None, "two holes on one axis");

    // A pin along Z, its axis at x 120: across its wall about that line on the front, and its rim on top.
    let mut s = model_fixture();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 30, "base": [120, 20, 0], "axis": "Z", "operation": "new", "body_name": "Pin"}));
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    run(&mut s, "sketch.project", json!({"sketch": plane, "refs": [{"face": [120, 10, 15], "body": "Pin"}]}));
    let points = &s.doc.annotations.planes[0].sketch.points;
    let left = points.iter().find(|p| p.link.is_some() && (p.pos.x - 110.0).abs() < 1e-6).unwrap_or_else(|| panic!("{points:?}")).id.clone();
    let line = run(&mut s, "sketch.line", json!({"sketch": plane, "points": [[120, -5], [120, 35]], "construction": true}));
    let across = json!([left, line["curves"][0]]);
    run(&mut s, "sketch.dimension", json!({"sketch": plane, "entities": across, "type": "diameter", "text_at": [150, 40]}));
    let datum = (plane, last(&s, plane));
    let on = size(&mut s, "top", json!([{"edge": [130, 20, 30], "body": "Pin"}]), "diameter");
    assert_eq!(broken(&mut s, datum, on), itself, "one pin");

    // The box is 30 high, from the bottom up at one corner and from the top down at another.
    let mut s = model_fixture();
    let (datum, on) = (size(&mut s, "front", height([0, 0], [0, 30]), "vertical"), size(&mut s, "back", height([80, 40], [30, 0]), "vertical"));
    assert_eq!(broken(&mut s, datum, on), itself, "one height");
    // And 20 at its right end, once that is cut down.
    let mut s = model_fixture();
    let step = json!({"corner": [60, -1, 20], "length": 21, "width": 42, "height": 11, "operation": "cut", "targets": ["Box"]});
    run(&mut s, "solid.box", step);
    let (datum, on) = (size(&mut s, "front", height([0, 0], [0, 30]), "vertical"), size(&mut s, "front", height([80, 0], [0, 20]), "vertical"));
    assert_eq!(broken(&mut s, datum, on), None, "two heights");

    // A plate 12 thick with a hole at (40, 25), and a copy of it 200 to the right.
    for (x, view, z, wanted) in [(48, "top", 12, None), (248, "bottom", 0, itself)] {
        let mut s = Session::default();
        let part = run(&mut s, "component.create", json!({"name": "Plate"}));
        run(&mut s, "solid.box", json!({"length": 80, "width": 50, "height": 12, "body_name": "Plate"}));
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [40, 25, -1], "axis": "Z", "radius": 8, "height": 14, "operation": "cut", "targets": ["Plate"]}),
        );
        run(&mut s, "component.activate", json!({"component": 0}));
        let copy = run(&mut s, "occurrence.copy", json!({"occurrence": part["occurrence"], "translate": [200, 0, 0]}))["occurrence"].clone();
        let rim = |x: i32, z: i32| {
            let placement = if x == 48 { &part["occurrence"] } else { &copy };
            json!([{"edge": [x, 25, z], "body": "Plate", "path": [placement]}])
        };
        let (datum, on) = (size(&mut s, "top", rim(248, 12), "diameter"), size(&mut s, view, rim(x, z), "diameter"));
        assert_eq!(broken(&mut s, datum, on), wanted, "the copy's hole and the one at x {x}");
    }
}

/// #36558: without the pick itself `annotation.choices` answers as it did, for a kind of pick only.
/// With it, and no datums, a type fits when a datum feature of the component does.
#[test]
fn choices_answer_for_a_pick_only_when_it_is_given_and_look_through_the_components_datums() {
    let (mut s, plane, diameter, _) = rules_fixture();
    for (pick, characteristic, feature, asked) in [
        ("surface", "cylindricity", Feature::Surface, Characteristic::Cylindricity),
        ("size", "position", Feature::DerivedFeatureOfSize, Characteristic::Position),
    ] {
        let choices = run(&mut s, "annotation.choices", json!({"pick": pick, "characteristic": characteristic}));
        let keys: Vec<&str> = choices.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["characteristics", "letters", "needs_datum", "next_letter", "options", "standard"], "{choices}");
        let grammar = solidcraft_doc::drawing::gdt::choices(Standard::Iso1101_2017Iso5459_2024, feature, asked);
        for (choice, (_, why)) in choices["characteristics"].as_array().unwrap().iter().zip(grammar.characteristics) {
            assert_eq!(choice.get("why_not").and_then(Value::as_str), why.as_deref(), "{choice}");
            assert!(choice.get("rule").is_none() && choice.get("unchecked").is_none(), "{choice}");
        }
    }
    let rule = |s: &mut Session, controls: Value, characteristic: &str| {
        let choices = run(s, "annotation.choices", json!({"plane": plane, "controls": controls, "characteristic": characteristic}));
        let list = choices["characteristics"].as_array().unwrap();
        list.iter().find(|c| c["name"] == characteristic).unwrap()["rule"].as_str().unwrap_or("").to_owned()
    };
    // The top: A is parallel to it, B's axis gives a runout; nothing is square to it.
    let top = json!({"face": [60, 20, 30]});
    assert_eq!(rule(&mut s, top.clone(), "parallelism"), "");
    assert_eq!(rule(&mut s, top.clone(), "perpendicularity"), "angle_mismatch");
    assert_eq!(rule(&mut s, top.clone(), "circular_runout"), "");
    // A side: A is square to it, but B's axis lies along it, and a frame could name B first.
    assert_eq!(rule(&mut s, json!({"face": [0, 20, 10]}), "parallelism"), "");
    // The bottom is datum A itself, which it can't name: B is left.
    assert_eq!(rule(&mut s, json!({"face": [60, 20, 0]}), "parallelism"), "");
    // The hole is datum B itself: no other datum gives an axis.
    assert_eq!(rule(&mut s, json!({"face": [46, 20, 15]}), "circular_runout"), "no_datum_axis");
    for (params, why) in [
        (json!({"characteristic": "flatness"}), "give `pick`"),
        (json!({"plane": plane, "characteristic": "flatness"}), "go together"),
        (json!({"pick": "surface", "controls": top, "characteristic": "flatness"}), "go together"),
        (json!({"pick": "surface", "datums": [{"letters": "A"}], "characteristic": "flatness"}), "with them"),
        (json!({"pick": "surface", "plane": plane, "controls": {"dimension": diameter}, "characteristic": "flatness"}), "leave it out"),
        (json!({"component": 7, "plane": plane, "controls": top, "characteristic": "flatness"}), "component 0, not 7"),
        (json!({"plane": plane, "controls": {"face": [500, 0, 0]}, "characteristic": "flatness"}), "annotation.choices"),
        (json!({"plane": plane, "controls": top, "datums": [{"letters": "Z"}], "characteristic": "parallelism"}), "lettered Z"),
    ] {
        let refusal = refused(&mut s, "annotation.choices", params.clone());
        assert!(refusal.contains(why), "{params}: {refusal}");
    }
}

/// #36558: a dimension's direction and a face's are compared as the part is placed, so turning the part
/// changes no answer; and the face a datum is on is known by either way to name where it is.
#[test]
fn the_rules_answer_the_same_for_a_turned_part_and_know_its_face_with_or_without_a_path() {
    let mut s = Session::default();
    let block = run(&mut s, "component.create", json!({"name": "Block"}));
    let (occurrence, component) = (block["occurrence"].clone(), block["component"].clone());
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    run(&mut s, "solid.cylinder", json!({"radius": 6, "height": 42, "base": [40, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Box"]}));
    let plane = run(&mut s, "annotation.plane.add", json!({"component": component, "on": {"view": "front"}}))["plane"].as_u64().unwrap();
    run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"face": [60, 20, 0]}, "at": [0, -10]}));
    // The hole runs along the bottom, datum A, and the height is square to it.
    let mut expected = Vec::new();
    for (entities, kind, breaks) in [
        (json!([{"edge": [46, 0, 15], "body": "Box"}]), "diameter", "perpendicularity"),
        (json!([{"vertex": [0, 0, 0], "body": "Box"}, {"vertex": [0, 0, 30], "body": "Box"}]), "vertical", "perpendicularity"),
    ] {
        run(&mut s, "sketch.dimension", json!({"sketch": plane, "entities": entities, "type": kind, "text_at": [-20, 15]}));
        let size = s.doc.annotations.planes[0].sketch.constraints.iter().rev().find(|c| c.kind.is_dimension()).unwrap().id.clone();
        for characteristic in ["parallelism", "perpendicularity"] {
            let params = json!({"plane": plane, "controls": {"dimension": size}, "at": [90, 10], "characteristic": characteristic, "tolerance_mm": 0.1, "datums": [{"letters": "A"}]});
            let frame = run(&mut s, "annotation.frame.add", params)["id"].clone();
            if characteristic == breaks {
                expected.push(("angle_mismatch".to_owned(), frame));
            }
        }
    }
    let found = |s: &mut Session| -> Vec<(String, Value)> {
        let checked = run(s, "annotation.check", json!({}));
        assert!(checked.get("unchecked").is_none(), "{checked}");
        checked["findings"].as_array().unwrap().iter().map(|f| (f["kind"].as_str().unwrap().to_owned(), f["object"]["id"].clone())).collect()
    };
    assert_eq!(found(&mut s), expected);
    run(&mut s, "component.activate", json!({"component": 0}));
    run(
        &mut s,
        "occurrence.move",
        json!({"occurrence": occurrence, "axis": [1, 0, 0], "angle": "90 deg", "origin": [0, 0, 0], "space": "world", "move_grounded": true}),
    );
    assert_eq!(found(&mut s), expected, "turned");
    // The bottom is at y = 0 now. Named with its path it is datum A all the same.
    for face in [json!([60, 0, 20]), json!({"point": [60, 0, 20], "path": [occurrence]})] {
        let params = json!({"plane": plane, "controls": {"face": face}, "characteristic": "parallelism", "datums": [{"letters": "A"}]});
        let choices = run(&mut s, "annotation.choices", params);
        let own = choices["characteristics"].as_array().unwrap().iter().find(|c| c["name"] == "parallelism").unwrap();
        assert_eq!(own["rule"], "self_datum", "{face}: {own}");
    }
}

/// #36558: a torus gives its axis as a datum, as a cylinder does. A ring about Z is datum A: the
/// block's top, square to Z, is at 90° to it, and a side of the block lies along it. A quarter turn of
/// the whole part about X takes (x, y, z) to (x, -z, y) and changes neither.
#[test]
fn a_torus_gives_its_axis_as_a_datum_on_a_turned_part_too() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    run(&mut s, "solid.torus", json!({"major": 20, "minor": 5, "center": [40, 20, 60], "operation": "new", "body_name": "Ring"}));
    let plane = run(&mut s, "annotation.plane.add", json!({"component": part["component"], "on": {"view": "front"}}))["plane"].as_u64().unwrap();
    run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"face": [52, 36, 65]}, "at": [0, -10]}));
    let to_a = json!({"plane": plane, "controls": {"face": [40, 20, 30]}, "at": [90, 10], "characteristic": "parallelism", "tolerance_mm": 0.1, "datums": [{"letters": "A"}]});
    run(&mut s, "annotation.frame.add", to_a);
    run(&mut s, "component.activate", json!({"component": 0}));
    for turned in [false, true] {
        if turned {
            let turn = json!({"occurrence": part["occurrence"], "axis": [1, 0, 0], "angle": "90 deg", "origin": [0, 0, 0], "space": "world", "move_grounded": true});
            run(&mut s, "occurrence.move", turn);
        }
        let checked = run(&mut s, "annotation.check", json!({}));
        assert_eq!(checked["counts"], json!([{"kind": "angle_mismatch", "count": 1}]), "turned: {turned}: {checked}");
        assert!(checked.get("unchecked").is_none(), "turned: {turned}: {checked}");
        for ([x, y, z], angle) in [([40, 20, 30], 90), ([0, 20, 15], 0)] {
            let point = if turned { [x, -z, y] } else { [x, y, z] };
            let controls = json!({"face": {"point": point, "path": [part["occurrence"]]}});
            for (characteristic, needed) in [("parallelism", 0), ("perpendicularity", 90)] {
                let row = format!("{characteristic} at {point:?}, turned: {turned}");
                let params = json!({"plane": plane, "controls": controls, "characteristic": characteristic, "datums": [{"letters": "A"}]});
                let choices = run(&mut s, "annotation.choices", params);
                let own = choices["characteristics"].as_array().unwrap().iter().find(|c| c["name"] == characteristic).unwrap();
                let rule = (angle != needed).then_some("angle_mismatch");
                assert_eq!((own.get("rule").and_then(Value::as_str), own.get("unchecked")), (rule, None), "{row}: {own}");
                if rule.is_some() {
                    assert!(own["why_not"].as_str().unwrap().contains(&format!("A is at {angle}°")), "{row}: {own}");
                }
            }
        }
    }
}

/// #36558: the length of an edge is the distance between the faces at its ends on a part that was
/// moved, and after the part got so short that the point the edge was picked at is a corner.
#[test]
fn an_edges_length_is_a_width_on_a_moved_part_and_on_a_shorter_one() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "30 mm"}));
    let block = run(&mut s, "component.create", json!({"name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": "h", "body_name": "Box"}));
    let plane = run(&mut s, "annotation.plane.add", json!({"component": block["component"], "on": {"view": "front"}}))["plane"].as_u64().unwrap();
    let picked = json!([{"edge": [0, 0, 15], "body": "Box"}]);
    run(&mut s, "sketch.dimension", json!({"sketch": plane, "entities": picked, "type": "vertical", "text_at": [-20, 15]}));
    run(
        &mut s,
        "annotation.frame.add",
        json!({"plane": plane, "controls": {"dimension": "k1"}, "at": [-60, 15], "characteristic": "position", "tolerance_mm": 0.1, "diameter": true}),
    );
    let told = |s: &mut Session, when: &str| {
        let checked = run(s, "annotation.check", json!({}));
        assert_eq!(checked["counts"], json!([{"kind": "zone_shape", "count": 1}]), "{when}: {checked}");
        assert!(checked.get("unchecked").is_none(), "{when}: {checked}");
    };
    told(&mut s, "as made");
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": block["occurrence"], "translate": [200, 0, 0], "move_grounded": true}));
    told(&mut s, "moved");
    for height in ["50 mm", "10 mm"] {
        run(&mut s, "parameters.change", json!({"name": "h", "expression": height}));
        told(&mut s, height);
    }
}

/// #36558: a height on a plane of the whole design is told from the faces of a part that is moved or
/// turned there, by its two corners or by the edge between them.
#[test]
fn a_height_on_an_assemblys_plane_is_a_width_on_a_moved_and_on_a_turned_part() {
    let corners = |x: i32, top: i32| json!([{"vertex": [x, 0, 0], "body": "Box"}, {"vertex": [x, 0, top], "body": "Box"}]);
    let edge = |x: i32, middle: i32| json!([{"edge": [x, 0, middle], "body": "Box"}]);
    let turn = json!({"axis": [1, 0, 0], "angle": "90 deg", "origin": [0, 0, 0], "space": "world"});
    // Turned about X, the part's width of 50 stands up and its height lies along -Y.
    for (placed, picks) in [(json!({"translate": [200, 0, 0]}), [corners(200, 30), edge(200, 15)]), (turn, [corners(0, 50), edge(0, 25)])] {
        for picked in picks {
            let mut s = Session::default();
            let part = run(&mut s, "component.create", json!({"name": "Block"}));
            run(&mut s, "solid.box", json!({"length": 80, "width": 50, "height": 30, "body_name": "Box"}));
            run(&mut s, "component.activate", json!({"component": 0}));
            let mut params = placed.clone();
            params["occurrence"] = part["occurrence"].clone();
            params["move_grounded"] = json!(true);
            run(&mut s, "occurrence.move", params);
            let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
            run(&mut s, "sketch.dimension", json!({"sketch": plane, "entities": picked, "type": "vertical", "text_at": [-20, 15]}));
            let on = json!({"dimension": "k1"});
            run(
                &mut s,
                "annotation.frame.add",
                json!({"plane": plane, "controls": on, "at": [-60, 15], "characteristic": "position", "tolerance_mm": 0.1, "diameter": true}),
            );
            let checked = run(&mut s, "annotation.check", json!({}));
            assert_eq!(checked["counts"], json!([{"kind": "zone_shape", "count": 1}]), "{picked}: {checked}");
            assert!(checked.get("unchecked").is_none(), "{picked}: {checked}");
        }
    }
}

/// #36558: a part shown away from where the design has it, after a move that isn't captured, is measured
/// where it is shown. The height of 30 there is the distance between the same two faces as before.
#[test]
fn a_height_on_an_assemblys_plane_stays_a_width_after_a_move_that_is_not_captured() {
    let corners = json!([{"vertex": [0, 0, 0], "body": "Box"}, {"vertex": [0, 0, 30], "body": "Box"}]);
    for picked in [corners, json!([{"edge": [0, 0, 15], "body": "Box"}])] {
        let mut s = Session::default();
        let part = run(&mut s, "component.create", json!({"name": "Block"}));
        run(&mut s, "solid.box", json!({"length": 80, "width": 50, "height": 30, "body_name": "Box"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
        run(&mut s, "sketch.dimension", json!({"sketch": plane, "entities": picked, "type": "vertical", "text_at": [-20, 15]}));
        let on = json!({"dimension": "k1"});
        let position = json!({"plane": plane, "controls": on, "at": [-60, 15], "characteristic": "position", "tolerance_mm": 0.1, "diameter": true});
        run(&mut s, "annotation.frame.add", position);
        for moved in [false, true] {
            if moved {
                let away = json!({"occurrence": part["occurrence"], "translate": [200, 0, 0], "move_grounded": true, "capture": false});
                run(&mut s, "occurrence.move", away);
                assert_eq!(s.pending_moves.len(), 1);
            }
            let row = format!("{picked}, moved: {moved}");
            let choices = run(&mut s, "annotation.choices", json!({"plane": plane, "controls": on, "characteristic": "position"}));
            assert_eq!(choices["shape"], "width", "{row}: {choices}");
            let checked = run(&mut s, "annotation.check", json!({}));
            assert_eq!(checked["counts"], json!([{"kind": "zone_shape", "count": 1}]), "{row}: {checked}");
            assert!(checked.get("unchecked").is_none(), "{row}: {checked}");
        }
    }
}

/// #36558: a plane's sketch is read from the placement its component is active at, and what its
/// dimensions measure is looked for there. The block is placed again 200 further along X and active
/// there, and a post of the design stays at x 300. The height of either is 30 between its bottom and its
/// top, by two corners or by the edge between them, and still is with the whole design active again.
#[test]
fn a_height_stays_a_width_on_a_plane_of_a_part_that_is_active_at_its_second_placement() {
    for (body, x) in [("Box", 200), ("Post", 300)] {
        let corners = json!([{"vertex": [x, 0, 0], "body": body}, {"vertex": [x, 0, 30], "body": body}]);
        for picked in [corners, json!([{"edge": [x, 0, 15], "body": body}])] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"corner": [300, 0, 0], "length": 20, "width": 50, "height": 30, "body_name": "Post"}));
            let part = run(&mut s, "component.create", json!({"name": "Block"}));
            run(&mut s, "solid.box", json!({"length": 80, "width": 50, "height": 30, "operation": "new", "body_name": "Box"}));
            run(&mut s, "component.activate", json!({"component": 0}));
            let copy = run(&mut s, "occurrence.copy", json!({"occurrence": part["occurrence"], "translate": [200, 0, 0]}))["occurrence"].clone();
            run(&mut s, "component.activate", json!({"component": part["component"], "occurrence": copy, "path": [copy]}));
            let plane =
                run(&mut s, "annotation.plane.add", json!({"component": part["component"], "on": {"view": "front"}}))["plane"].as_u64().unwrap();
            run(&mut s, "sketch.dimension", json!({"sketch": plane, "entities": picked, "type": "vertical", "text_at": [-20, 15]}));
            let on = json!({"dimension": "k1"});
            let position =
                json!({"plane": plane, "controls": on, "at": [-60, 15], "characteristic": "position", "tolerance_mm": 0.1, "diameter": true});
            run(&mut s, "annotation.frame.add", position);
            for active in ["the second placement", "the design"] {
                if active == "the design" {
                    run(&mut s, "component.activate", json!({"component": 0}));
                }
                let row = format!("{picked}, active: {active}");
                let choices = run(&mut s, "annotation.choices", json!({"plane": plane, "controls": on, "characteristic": "position"}));
                let round = choices["options"].as_array().unwrap().iter().find(|option| option["name"] == "diameter").unwrap();
                assert_eq!((&choices["shape"], &round["rule"]), (&json!("width"), &json!("zone_shape")), "{row}: {choices}");
                let checked = run(&mut s, "annotation.check", json!({}));
                assert_eq!(checked["counts"], json!([{"kind": "zone_shape", "count": 1}]), "{row}: {checked}");
                assert!(checked.get("unchecked").is_none(), "{row}: {checked}");
            }
        }
    }
}

/// #36558: a part shown turned after a move that isn't captured has other faces above each other. From
/// the corner at the origin up to the one across the block is its height of 30 as made, between the top
/// and the bottom, which is datum A. Turned a quarter about X it is the block's width of 50, between two
/// faces square to the bottom.
#[test]
fn a_distance_on_a_part_turned_without_a_capture_is_judged_by_the_faces_it_runs_between_now() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 80, "width": 50, "height": 30, "body_name": "Box"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    let bottom = json!({"point": [40, 25, 0], "path": [part["occurrence"]]});
    run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"face": bottom}, "at": [0, -10]}));
    let corners = json!([{"vertex": [0, 0, 0], "body": "Box"}, {"vertex": [0, 50, 30], "body": "Box"}]);
    run(&mut s, "sketch.dimension", json!({"sketch": plane, "entities": corners, "type": "vertical", "text_at": [-20, 15]}));
    let [parallel, square] = ["parallelism", "perpendicularity"].map(|characteristic| {
        let to_a = json!({"plane": plane, "controls": {"dimension": "k1"}, "at": [90, 10], "characteristic": characteristic, "tolerance_mm": 0.1, "datums": [{"letters": "A"}]});
        run(&mut s, "annotation.frame.add", to_a)["id"].clone()
    });
    // Faces square to A can't be parallel to it, and faces parallel to it can't be square to it.
    let finds = |s: &mut Session, reads: &str, mismatch: &Value| {
        let listed = run(s, "annotation.list", json!({"kind": "dimension"}));
        assert_eq!(listed["items"][0]["text"], reads, "{listed}");
        let checked = run(s, "annotation.check", json!({}));
        let found: Vec<_> = checked["findings"].as_array().unwrap().iter().map(|f| (&f["kind"], &f["object"]["id"])).collect();
        assert_eq!(found, [(&json!("angle_mismatch"), mismatch)], "{reads}: {checked}");
        assert!(checked.get("unchecked").is_none(), "{reads}: {checked}");
    };
    finds(&mut s, "30", &square);
    let turned = json!({"occurrence": part["occurrence"], "axis": [1, 0, 0], "angle": "90 deg", "origin": [0, 0, 0], "space": "world", "move_grounded": true, "capture": false});
    run(&mut s, "occurrence.move", turned);
    assert_eq!(s.pending_moves.len(), 1);
    finds(&mut s, "50", &parallel);
}

/// #36558: a point asked about is looked for where the part is shown. A block's top and its top front
/// edge are 200 further along X after a move by that much that isn't captured: they answer there as
/// they did before it, and nothing is left where they were.
#[test]
fn choices_find_a_point_where_its_part_is_shown_after_a_move_that_is_not_captured() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 80, "width": 50, "height": 30, "body_name": "Box"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    let path = json!([part["occurrence"]]);
    let asked = |x: i32| {
        [json!({"face": {"point": [x, 25, 30], "path": path}}), json!({"edge": {"edge": {"point": [x, 0, 30], "path": path}}})]
            .map(|on| json!({"plane": plane, "controls": on, "characteristic": "straightness"}))
    };
    let made = asked(40).map(|on| run(&mut s, "annotation.choices", on));
    assert_eq!([&made[0]["shape"], &made[1]["shape"]], ["flat_face", "straight_edge"]);
    let away = json!({"occurrence": part["occurrence"], "translate": [200, 0, 0], "move_grounded": true, "capture": false});
    run(&mut s, "occurrence.move", away);
    assert_eq!(s.pending_moves.len(), 1);
    assert_eq!(asked(240).map(|on| run(&mut s, "annotation.choices", on)), made);
    for (on, gone) in asked(40).into_iter().zip(["no face at", "no edge at"]) {
        let why = refused(&mut s, "annotation.choices", on);
        assert!(why.contains(gone), "{why}");
    }
}

/// #36558: listing works out what a plane's dimensions measure now once, however many frames and
/// datums are on them, and not at all for the ones on faces and edges.
#[test]
fn listing_works_out_a_planes_dimensions_once_and_only_when_they_are_asked_about() {
    use crate::cmd::sketch_project::refresh_count;
    // Datums A and B are on faces.
    let (mut s, plane, diameter, height) = rules_fixture();
    let frame = |on: Value| json!({"plane": plane, "controls": on, "at": [90, 10], "characteristic": "line_profile", "tolerance_mm": 0.1});
    for on in [json!({"face": [60, 20, 30]}), json!({"edge": {"edge": [20, 0, 30]}})] {
        run(&mut s, "annotation.frame.add", frame(on));
    }
    let mut listed = |only: Value| {
        refresh_count::take();
        let items = run(&mut s, "annotation.list", only)["items"].as_array().unwrap().len();
        (items, refresh_count::take())
    };
    assert_eq!(listed(json!({"kind": "datum"})), (2, 0));
    assert_eq!(listed(json!({"kind": "frame"})), (2, 0));
    assert_eq!(listed(json!({"kind": "dimension"})), (2, 1));
    for on in [&diameter, &height] {
        let position = json!({"plane": plane, "controls": {"dimension": on}, "at": [90, 10], "characteristic": "position", "tolerance_mm": 0.1, "datums": [{"letters": "A"}]});
        run(&mut s, "annotation.frame.add", position);
        run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"dimension": on}, "at": [0, -10]}));
    }
    let mut listed = |only: Value| {
        refresh_count::take();
        let items = run(&mut s, "annotation.list", only)["items"].as_array().unwrap().len();
        (items, refresh_count::take())
    };
    assert_eq!(listed(json!({"kind": "datum"})), (4, 1));
    assert_eq!(listed(json!({"kind": "frame"})), (4, 1));
    assert_eq!(listed(json!({})), (10, 1));
}

/// #36558: a height between two upright edges is told from the ends it is measured to, not from the
/// points the edges were picked at, which are halfway up; on the part as made and where it was moved.
#[test]
fn a_height_between_two_upright_edges_is_told_from_the_ends_it_is_measured_to() {
    // A 30 mm cube, and one whose right third was cut down to 20: the right edge ends there. On the
    // cube, 30 is the bottom to the top. On the other, 20 is the bottom to the cut's floor, which face
    // each other, and 10 is that floor to the top, which both face up: a step, no size.
    let cut = json!({"corner": [20, -1, 20], "length": 11, "width": 32, "height": 11, "operation": "cut", "targets": ["Box"]});
    let rows = [(None, 0.0, 30.0, "width"), (Some(&cut), 0.0, 20.0, "width"), (Some(&cut), 30.0, 20.0, "unknown")];
    for moved in [0, 200] {
        for (cut, left, right, shape) in rows {
            let row = format!("moved {moved}, from {left} to {right}");
            let mut s = Session::default();
            let part = run(&mut s, "component.create", json!({"name": "Block"}));
            run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 30, "body_name": "Box"}));
            if let Some(cut) = cut {
                run(&mut s, "solid.box", cut.clone());
            }
            run(&mut s, "component.activate", json!({"component": 0}));
            if moved != 0 {
                run(&mut s, "occurrence.move", json!({"occurrence": part["occurrence"], "translate": [moved, 0, 0], "move_grounded": true}));
            }
            let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
            let top = if cut.is_some() { 20.0 } else { 30.0 };
            for (x, middle) in [(moved, 15.0), (moved + 30, top / 2.0)] {
                run(&mut s, "sketch.project", json!({"sketch": plane, "refs": [{"edge": [x, 0, middle], "body": "Box"}]}));
            }
            let end = |s: &Session, x: i32, z: f64| {
                let points = &s.doc.annotations.planes[0].sketch.points;
                let there = |p: Vec2| (p.x - f64::from(x)).abs() < 1e-6 && (p.y - z).abs() < 1e-6;
                // The projected corner, not the sketch's own origin, which is at the same place on the first cube.
                points.iter().find(|p| p.link.is_some() && there(p.pos)).unwrap_or_else(|| panic!("{row}: no point at {x}, {z}")).id.clone()
            };
            let ends = json!([end(&s, moved, left), end(&s, moved + 30, right)]);
            let height = run(&mut s, "sketch.dimension", json!({"sketch": plane, "entities": ends, "type": "vertical", "text_at": [moved - 20, 15]}));
            assert!((height["measured"].as_f64().unwrap() - (right - left).abs()).abs() < 1e-6, "{row}: {height}");
            let on = json!({"dimension": "k1"});
            let choices = run(&mut s, "annotation.choices", json!({"plane": plane, "controls": on, "characteristic": "position"}));
            assert_eq!(choices["shape"], shape, "{row}: {choices}");
            // A diameter zone fits no distance between two faces, and nothing is asked of a step's.
            run(
                &mut s,
                "annotation.frame.add",
                json!({"plane": plane, "controls": on, "at": [moved - 60, 15], "characteristic": "position", "tolerance_mm": 0.1, "diameter": true}),
            );
            let found = if shape == "width" { "zone_shape" } else { "not_a_size" };
            let checked = run(&mut s, "annotation.check", json!({}));
            assert_eq!(checked["counts"], json!([{"kind": found, "count": 1}]), "{row}: {checked}");
            assert!(checked.get("unchecked").is_none(), "{row}: {checked}");
        }
    }
}

/// #36558: a datum that isn't found could be the feature itself, so that rule doesn't pass; and the
/// choices for a pick are read off the model as it is now, never as it was before an edit.
#[test]
fn a_datum_not_found_leaves_self_datum_unchecked_and_choices_bring_the_model_up_to_date() {
    let mut s = model_fixture();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let sketch = s.active_sketch.unwrap();
    let line = run(&mut s, "sketch.line", json!({"points": [[0, 100], [40, 100]]}))["curves"][0].as_str().unwrap().to_owned();
    run(&mut s, "sketch.finish", json!({}));
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    for at in [[60, 20, 0], [46, 20, 15]] {
        run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"face": at}, "at": [0, -10]}));
    }
    let top = json!({"face": [60, 20, 30]});
    let datums = json!([{"letters": "A"}, {"letters": "B"}]);
    let params = json!({"plane": plane, "controls": top, "at": [90, 10], "characteristic": "surface_profile", "tolerance_mm": 0.1, "datums": datums});
    let frame = run(&mut s, "annotation.frame.add", params)["id"].clone();
    assert!(run(&mut s, "annotation.check", json!({})).get("unchecked").is_none());
    run(&mut s, "timeline.delete", json!({"feature": "Hole"}));
    let checked = run(&mut s, "annotation.check", json!({}));
    let unchecked = checked["unchecked"].as_array().unwrap();
    assert_eq!((unchecked.len(), &unchecked[0]["rule"], &unchecked[0]["object"]["id"]), (1, &json!("self_datum"), &frame), "{checked}");
    assert!(unchecked[0]["why"].as_str().unwrap().contains("datum B"), "{checked}");

    run(&mut s, "sketch.edit", json!({"sketch": sketch}));
    run(&mut s, "sketch.drag", json!({"entity": format!("{line}.end"), "from": [40, 100], "to": [45, 103], "live": true}));
    assert!(s.model.is_stale(), "an unfinished drag");
    run(&mut s, "annotation.choices", json!({"plane": plane, "controls": top, "characteristic": "flatness"}));
    assert!(!s.model.is_stale());
}

/// #36558: a diameter on one placement of a part is lost when that placement is deleted, though the
/// part and its hole are still there. As a datum it gives no axis then that a runout is judged by.
#[test]
fn a_diameter_on_a_deleted_placement_is_lost_and_gives_no_datum_axis() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 80, "width": 50, "height": 12, "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"base": [40, 25, -1], "axis": "Z", "radius": 8, "height": 14, "operation": "cut", "targets": ["Plate"]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let copy = run(&mut s, "occurrence.copy", json!({"occurrence": part["occurrence"], "translate": [200, 0, 0]}))["occurrence"].clone();
    run(&mut s, "solid.cylinder", json!({"base": [240, 25, 40], "axis": "Z", "radius": 10, "height": 30, "body_name": "Shaft"}));
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "top"}}))["plane"].as_u64().unwrap();
    let rim = json!([{"edge": [248, 25, 12], "body": "Plate", "path": [copy]}]);
    run(&mut s, "sketch.dimension", json!({"sketch": plane, "entities": rim, "type": "diameter", "text_at": [300, 60]}));
    run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"dimension": "k1"}, "at": [300, 80]}));
    let runout = json!({"plane": plane, "controls": {"face": [250, 25, 55]}, "at": [260, -20], "characteristic": "circular_runout", "tolerance_mm": 0.1, "datums": [{"letters": "A"}]});
    let frame = run(&mut s, "annotation.frame.add", runout)["id"].clone();
    let checked = run(&mut s, "annotation.check", json!({}));
    assert_eq!((&checked["findings"], checked.get("unchecked")), (&json!([]), None), "{checked}");

    run(&mut s, "selection.delete", json!({"occurrences": [copy]}));
    let checked = run(&mut s, "annotation.check", json!({}));
    assert_eq!(checked["counts"], json!([{"kind": "lost", "count": 2}]), "the dimension and the datum on it: {checked}");
    let unchecked = checked["unchecked"].as_array().unwrap();
    assert_eq!((unchecked.len(), &unchecked[0]["rule"], &unchecked[0]["object"]["id"]), (1, &json!("no_datum_axis"), &frame), "{checked}");
    let listed = run(&mut s, "annotation.list", json!({"kind": "dimension"}));
    assert_eq!(listed["items"][0]["status"], "lost", "{listed}");
}

/// #36558: a frozen link isn't found again on the model: its circle stays, and the diameter on it is
/// never lost, when the hole goes or the placement it was picked on does. It gives an axis that a
/// runout is judged by only while the model has that rim there.
#[test]
fn a_diameter_on_a_frozen_link_gives_a_datum_axis_only_while_the_model_has_its_rim() {
    // The rim (⌀ 16, along Z) on the copy of the plate at x 200, by itself and with the top it bounds.
    for (picked, gone) in [
        (json!({"edge": [248, 25, 12]}), "placement"),
        (json!({"edge": [248, 25, 12]}), "hole"),
        (json!({"face": [210, 5, 12]}), "placement"),
        (json!({"face": [210, 5, 12]}), "hole"),
    ] {
        let row = format!("{picked}, without its {gone}");
        let mut s = Session::default();
        let part = run(&mut s, "component.create", json!({"name": "Plate"}));
        run(&mut s, "solid.box", json!({"length": 80, "width": 50, "height": 12, "body_name": "Plate"}));
        let hole = json!({"base": [40, 25, -1], "axis": "Z", "radius": 8, "height": 14, "operation": "cut", "targets": ["Plate"], "name": "Hole"});
        run(&mut s, "solid.cylinder", hole);
        run(&mut s, "component.activate", json!({"component": 0}));
        let copy = run(&mut s, "occurrence.copy", json!({"occurrence": part["occurrence"], "translate": [200, 0, 0]}))["occurrence"].clone();
        run(&mut s, "solid.cylinder", json!({"base": [240, 25, 40], "axis": "Z", "radius": 10, "height": 30, "body_name": "Shaft"}));
        let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "top"}}))["plane"].as_u64().unwrap();
        let mut reference = picked.clone();
        reference["body"] = json!("Plate");
        reference["path"] = json!([copy]);
        let link = run(&mut s, "sketch.project", json!({"sketch": plane, "refs": [reference]}))["links"][0]["link"].clone();
        let curves = &s.doc.annotations.planes[0].sketch.curves;
        let rim = curves.iter().find(|c| matches!(c.kind, solidcraft_sketch::CurveKind::Circle { .. })).unwrap().id.clone();
        run(&mut s, "sketch.dimension", json!({"sketch": plane, "entities": [rim], "type": "diameter", "text_at": [300, 60]}));
        run(&mut s, "sketch.freeze_link", json!({"sketch": plane, "link": link}));
        assert!(s.doc.annotations.planes[0].sketch.links[0].frozen, "{row}");
        run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"dimension": "k1"}, "at": [300, 80]}));
        let runout = json!({"plane": plane, "controls": {"face": [250, 25, 55]}, "at": [260, -20], "characteristic": "circular_runout", "tolerance_mm": 0.1, "datums": [{"letters": "A"}]});
        let frame = run(&mut s, "annotation.frame.add", runout)["id"].clone();
        let checked = run(&mut s, "annotation.check", json!({}));
        assert_eq!((&checked["findings"], checked.get("unchecked")), (&json!([]), None), "{row}: {checked}");

        match gone {
            "hole" => run(&mut s, "timeline.delete", json!({"feature": "Hole"})),
            _ => run(&mut s, "selection.delete", json!({"occurrences": [copy]})),
        };
        let checked = run(&mut s, "annotation.check", json!({}));
        assert_eq!(checked["findings"], json!([]), "{row}: {checked}");
        let unchecked = checked["unchecked"].as_array().unwrap_or_else(|| panic!("{row}: {checked}"));
        assert_eq!((unchecked.len(), &unchecked[0]["rule"], &unchecked[0]["object"]["id"]), (1, &json!("no_datum_axis"), &frame), "{row}: {checked}");
    }
}

/// An 80 × 40 × 30 box with two holes along Y, ⌀ 12 at x 20 (its step is Left) and ⌀ 10 at x 60 (Right).
/// Its front face is projected whole onto a front plane, and has there the holes' diameters k1 and k2,
/// each with a straightness frame. The plane, and the two frames.
fn two_diameters_on_a_face_projected_whole() -> (Session, u64, Vec<Value>) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    for (x, radius, name) in [(20, 6, "Left"), (60, 5, "Right")] {
        let bore = json!({"radius": radius, "height": 42, "base": [x, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Box"], "name": name});
        run(&mut s, "solid.cylinder", bore);
    }
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    run(&mut s, "sketch.project", json!({"sketch": plane, "refs": [{"face": [40, 0, 25], "body": "Box"}]}));
    let rim = |s: &Session, radius: f64| {
        let round = |c: &&solidcraft_sketch::Curve| matches!(c.kind, solidcraft_sketch::CurveKind::Circle { r, .. } if (r - radius).abs() < 1e-6);
        s.doc.annotations.planes[0].sketch.curves.iter().find(round).unwrap().id.clone()
    };
    let mut frames = Vec::new();
    for (curve, x, size) in [(rim(&s, 6.0), 20, "k1"), (rim(&s, 5.0), 60, "k2")] {
        run(&mut s, "sketch.dimension", json!({"sketch": plane, "entities": [curve], "type": "diameter", "text_at": [x, 40]}));
        let straight =
            json!({"plane": plane, "controls": {"dimension": size}, "at": [x, 50], "characteristic": "straightness", "tolerance_mm": 0.05});
        frames.push(run(&mut s, "annotation.frame.add", straight)["id"].clone());
    }
    (s, plane, frames)
}

/// The id, the text and the status of each annotation listed.
fn listed(s: &mut Session) -> Vec<(Value, String, String)> {
    let listed = run(s, "annotation.list", json!({}));
    let items = listed["items"].as_array().unwrap().iter();
    items.map(|i| (i["id"].clone(), i["text"].as_str().unwrap().to_owned(), i["status"].as_str().unwrap().to_owned())).collect()
}

/// #36558: a hole that goes from a face projected whole leaves the face, and its outline is read again
/// without the hole. The diameter on it stays in the list with what it read, lost, and so is what is
/// on that diameter; the other hole's still reads. A lost one can be deleted, as its fix says.
#[test]
fn a_diameter_on_a_face_projected_whole_stays_and_is_lost_when_its_hole_goes() {
    let (mut s, plane, frames) = two_diameters_on_a_face_projected_whole();
    let before = listed(&mut s);
    let sizes: Vec<_> = before.iter().map(|(id, text, status)| (id.clone(), text.as_str(), status.as_str())).take(2).collect();
    assert_eq!(sizes, [(json!("k1"), "⌀12", "ok"), (json!("k2"), "⌀10", "ok")]);
    assert_eq!(
        before.iter().skip(2).map(|(id, _, status)| (id.clone(), status.as_str())).collect::<Vec<_>>(),
        [(frames[0].clone(), "ok"), (frames[1].clone(), "ok")]
    );

    run(&mut s, "timeline.delete", json!({"feature": "Left"}));
    let with_left = |(id, text, _): &(Value, String, String)| {
        let status = if *id == "k1" || *id == frames[0] { "lost" } else { "ok" };
        (id.clone(), text.clone(), status.to_owned())
    };
    let after: Vec<_> = before.iter().map(with_left).collect();
    assert_eq!(listed(&mut s), after, "the same four, two of them lost");
    let checked = run(&mut s, "annotation.check", json!({}));
    let found: Vec<_> = checked["findings"].as_array().unwrap().iter().map(|f| (f["kind"].as_str().unwrap(), f["object"]["id"].clone())).collect();
    assert_eq!(found, [("lost", json!("k1")), ("lost", frames[0].clone())], "{checked}");
    // The hole back, both are found again.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(listed(&mut s), before);

    run(&mut s, "timeline.delete", json!({"feature": "Left"}));
    run(&mut s, "annotation.frame.delete", json!({"frame": frames[0]}));
    assert_eq!(run(&mut s, "sketch.delete", json!({"sketch": plane, "entities": ["k1"]}))["deleted"], 1);
    assert_eq!(listed(&mut s).into_iter().map(|(id, ..)| id).collect::<Vec<_>>(), [json!("k2"), frames[1].clone()]);
    assert_eq!(run(&mut s, "annotation.check", json!({}))["findings"], json!([]));
    assert!(refused(&mut s, "sketch.delete", json!({"sketch": plane, "entities": ["k1"]})).contains("unknown sketch entity"));
}

/// #36558: `sketch.delete` on an annotation plane takes what it names and nothing else. A diameter whose
/// hole is suppressed isn't in the outline as it is found then, and stays saved with its tolerance when
/// the other diameter goes, lost too or not, or a line drawn beside them. With the hole back it reads
/// again, and so does its frame.
#[test]
fn a_lost_diameter_stays_with_its_tolerance_when_something_else_on_its_plane_is_deleted() {
    const SIZES: [&str; 2] = ["k1", "k2"];
    let tolerance = solidcraft_sketch::DimensionTolerance::PlusMinus { plus: 0.1, minus: 0.1 };
    // What is suppressed, what is deleted, and which of the two diameters stay.
    let rows: [(&[&str], &[&str], &[usize]); 4] = [
        (&["Left", "Right"], &["k1"], &[1]),
        // k1 still reads.
        (&["Right"], &["k1"], &[1]),
        // One lost and one that still reads, both named.
        (&["Left"], &["k1", "k2"], &[]),
        (&["Left", "Right"], &["line"], &[0, 1]),
    ];
    for (suppressed, deleted, left) in rows {
        let row = format!("{suppressed:?} suppressed, {deleted:?} deleted");
        let (mut s, plane, frames) = two_diameters_on_a_face_projected_whole();
        for size in SIZES {
            run(&mut s, "sketch.dimension_tolerance", json!({"sketch": plane, "dimension": size, "tolerance": {"plus": 0.1, "minus": 0.1}}));
        }
        let line = run(&mut s, "sketch.line", json!({"sketch": plane, "points": [[-20, -20], [-20, 50]], "construction": true}));
        let line = line["curves"][0].as_str().unwrap().to_owned();
        let staying: Vec<Value> = left.iter().flat_map(|i| [Value::from(SIZES[*i]), frames[*i].clone()]).collect();
        let stays = |s: &mut Session| {
            let mut items = listed(s);
            items.retain(|(id, ..)| staying.contains(id));
            items
        };
        let before = stays(&mut s);
        assert!(before.len() == staying.len() && before.iter().all(|(.., status)| status == "ok"), "{row}: {before:?}");

        run(&mut s, "timeline.suppress", json!({"features": suppressed, "suppressed": true}));
        let named: Vec<&str> = deleted.iter().map(|id| if *id == "line" { line.as_str() } else { *id }).collect();
        assert_eq!(run(&mut s, "sketch.delete", json!({"sketch": plane, "entities": named}))["deleted"], named.len(), "{row}");
        let sketch = &s.doc.annotations.planes[0].sketch;
        let saved: Vec<_> = sketch.constraints.iter().filter(|c| c.kind.is_dimension()).map(|c| (c.id.as_str(), c.tolerance.as_ref())).collect();
        assert_eq!(saved, left.iter().map(|i| (SIZES[*i], Some(&tolerance))).collect::<Vec<_>>(), "{row}");
        assert_eq!(sketch.curve_index(&line).is_none(), deleted == ["line"], "{row}");
        // Each that stays is one whose hole is suppressed.
        let lost = stays(&mut s);
        assert!(lost.len() == staying.len() && lost.iter().all(|(.., status)| status != "ok"), "{row}: {lost:?}");

        run(&mut s, "timeline.suppress", json!({"features": suppressed, "suppressed": false}));
        assert_eq!(stays(&mut s), before, "{row}");
    }
}

/// #36558: an edit of an annotation plane loses no dimension it doesn't name. With a diameter's hole
/// suppressed, a new dimension, a tolerance for the other diameter and a line drawn beside them each
/// leave it saved, lost, with its tolerance and its frame, and the new dimension has an id of its own,
/// so the frame stays on the diameter. With the hole back it reads again, before and after the next
/// edit.
#[test]
fn a_lost_diameter_stays_with_its_tolerance_when_its_plane_is_edited() {
    use solidcraft_sketch::{ConstraintKind, DimensionTolerance};
    for suppressed in [&["Left"][..], &["Left", "Right"]] {
        let row = format!("{suppressed:?} suppressed");
        let (mut s, plane, frames) = two_diameters_on_a_face_projected_whole();
        let toleranced = |size: &str, by: f64| json!({"sketch": plane, "dimension": size, "tolerance": {"plus": by, "minus": by}});
        run(&mut s, "sketch.dimension_tolerance", toleranced("k1", 0.1));
        let of_k1 = |s: &mut Session| {
            let mut items = listed(s);
            items.retain(|(id, ..)| *id == "k1" || *id == frames[0]);
            items
        };
        let before = of_k1(&mut s);
        assert!(before.len() == 2 && before.iter().all(|(.., status)| status == "ok"), "{row}: {before:?}");

        run(&mut s, "timeline.suppress", json!({"features": suppressed, "suppressed": true}));
        // The right side of the front face, 30 high.
        let side = json!({"sketch": plane, "entities": [{"edge": [80, 0, 15], "body": "Box"}], "type": "length", "text_at": [90, 15]});
        let line = json!({"sketch": plane, "points": [[-20, -20], [-20, 50]], "construction": true});
        for (command, params) in [("sketch.dimension", side), ("sketch.dimension_tolerance", toleranced("k2", 0.2)), ("sketch.line", line)] {
            run(&mut s, command, params);
            let k1 = s.doc.annotations.planes[0].sketch.constraints.iter().find(|c| c.id == "k1");
            let k1 = k1.unwrap_or_else(|| panic!("{row}: {command} took k1"));
            assert!(matches!(k1.kind, ConstraintKind::Diameter { .. }), "{row}, {command}: {k1:?}");
            assert_eq!(k1.tolerance, Some(DimensionTolerance::PlusMinus { plus: 0.1, minus: 0.1 }), "{row}, {command}");
            let lost = of_k1(&mut s);
            assert!(lost.len() == 2 && lost.iter().all(|(.., status)| status != "ok"), "{row}, {command}: {lost:?}");
        }
        let sketch = &s.doc.annotations.planes[0].sketch;
        let ids: Vec<&str> = sketch.constraints.iter().filter(|c| c.kind.is_dimension()).map(|c| c.id.as_str()).collect();
        assert!(matches!(ids[..], ["k1", "k2", new] if new != "k1" && new != "k2"), "{row}: {ids:?}");
        let new = Value::from(ids[2]);

        run(&mut s, "timeline.suppress", json!({"features": suppressed, "suppressed": false}));
        assert_eq!(of_k1(&mut s), before, "{row}");
        run(&mut s, "sketch.dimension_tolerance", toleranced("k2", 0.3));
        assert_eq!(of_k1(&mut s), before, "{row}");
        let all = listed(&mut s);
        assert!(all.len() == 5 && all.iter().all(|(.., status)| status == "ok"), "{row}: {all:?}");
        assert!(all.iter().any(|(id, text, _)| *id == new && text == "30"), "{row}: {all:?}");
        // Back on the projection, nothing is kept beside it.
        assert!(s.doc.annotations.planes[0].sketch.links.iter().all(|l| l.kept_from().is_none()), "{row}");
    }
}

/// #36558: a lost diameter is that of its own hole, and never of one that comes to lie in its place.
/// Left, ⌀ 12 at x 20, is suppressed, and Right is bored ⌀ 12 at x 20 then: its own diameter reads
/// ⌀ 12, and Left's stays lost with its frame, after the next edit of the plane too. With Right back at
/// x 60 and Left there again, all read as at first.
#[test]
fn a_lost_diameter_never_goes_to_another_hole_that_comes_to_lie_in_its_place() {
    let (mut s, plane, frames) = two_diameters_on_a_face_projected_whole();
    let before = listed(&mut s);
    // An edit of the plane saves what is on it as it is then.
    let edit = |s: &mut Session, x: i32| {
        run(s, "sketch.line", json!({"sketch": plane, "points": [[x, -20], [x, 50]], "construction": true}));
    };
    run(&mut s, "timeline.suppress", json!({"features": ["Left"], "suppressed": true}));
    edit(&mut s, -20);
    run(&mut s, "timeline.edit", json!({"feature": "Right", "set": {"radius": 6, "base": [20, -1, 15]}}));
    for edited in [false, true] {
        if edited {
            edit(&mut s, -30);
        }
        let now = listed(&mut s);
        let sizes: Vec<_> = now.iter().take(2).map(|(_, text, _)| text.as_str()).collect();
        assert_eq!(sizes, ["⌀12", "⌀12"], "edited: {edited}");
        let read: Vec<_> = now.iter().map(|(id, _, status)| (id.clone(), status == "ok")).collect();
        let wanted = [(json!("k1"), false), (json!("k2"), true), (frames[0].clone(), false), (frames[1].clone(), true)];
        assert_eq!(read, wanted, "edited: {edited}");
    }
    run(&mut s, "timeline.edit", json!({"feature": "Right", "set": {"radius": 5, "base": [60, -1, 15]}}));
    edit(&mut s, -40);
    run(&mut s, "timeline.suppress", json!({"features": ["Left"], "suppressed": false}));
    assert_eq!(listed(&mut s), before);
}

/// #36558: a lost diameter's hole can come back with another name on its rim. Left is at x 25 now, and
/// a pocket inside the box, from y 15 to 25, cuts its wall in two: the rim on the front face is that of
/// a piece of the wall, and the diameter is on it with its frame, before the plane is edited and after.
#[test]
fn a_lost_diameter_is_found_again_on_its_hole_moved_and_cut_in_two() {
    let (mut s, plane, _) = two_diameters_on_a_face_projected_whole();
    let before = listed(&mut s);
    let edit = |s: &mut Session, x: i32| {
        run(s, "sketch.line", json!({"sketch": plane, "points": [[x, -20], [x, 50]], "construction": true}));
    };
    run(&mut s, "timeline.suppress", json!({"features": ["Left"], "suppressed": true}));
    edit(&mut s, -20);
    run(&mut s, "timeline.suppress", json!({"features": ["Left"], "suppressed": false}));
    run(&mut s, "timeline.edit", json!({"feature": "Left", "set": {"base": [25, -1, 15]}}));
    let pocket = json!({"corner": [5, 15, 5], "length": 40, "width": 10, "height": 20, "operation": "cut", "targets": ["Box"]});
    run(&mut s, "solid.box", pocket);
    let kept = |s: &Session| s.doc.annotations.planes[0].sketch.links.iter().any(|l| l.kept_from().is_some());
    assert!(kept(&s));
    assert_eq!(listed(&mut s), before);
    edit(&mut s, -30);
    assert!(!kept(&s));
    let links = &s.doc.annotations.planes[0].sketch.links;
    assert!(links.iter().flat_map(|l| &l.curve_edges).any(|name| name.contains("#[")), "{links:?}");
    assert_eq!(listed(&mut s), before);
}

/// #36558: a slot cut into a dimensioned hole leaves an arc of its rim, and the diameter reads on that,
/// before the plane is edited and after. Without the slot the rim is a whole circle again, and the
/// diameter is on it. The slot is 4 wide, from the hole's axis up through the top of the box, and
/// leaves the rest of the rim, where the wall still has a radius of 6.
#[test]
fn a_diameter_stays_on_its_hole_when_a_slot_is_cut_into_it_and_when_that_goes() {
    use solidcraft_sketch::{ConstraintKind, CurveKind};
    let (mut s, plane, _) = two_diameters_on_a_face_projected_whole();
    let before = listed(&mut s);
    // An edit of the plane saves what is on it as it is then. Whether k1 is on a whole circle there.
    let edit = |s: &mut Session, x: i32| {
        run(s, "sketch.line", json!({"sketch": plane, "points": [[x, -20], [x, 50]], "construction": true}));
        let sketch = &s.doc.annotations.planes[0].sketch;
        assert!(sketch.links.iter().all(|l| l.kept_from().is_none()), "{:?}", sketch.links);
        let k1 = sketch.constraints.iter().find(|c| c.id == "k1").unwrap();
        let ConstraintKind::Diameter { c, .. } = k1.kind else { panic!("{k1:?}") };
        match sketch.curves[c].kind {
            CurveKind::Circle { .. } => true,
            CurveKind::Arc { .. } => false,
            _ => panic!("{:?}", sketch.curves[c]),
        }
    };
    assert!(edit(&mut s, -20));
    let slot = json!({"corner": [18, -1, 15], "length": 4, "width": 42, "height": 16, "operation": "cut", "targets": ["Box"], "name": "Slot"});
    run(&mut s, "solid.box", slot);
    assert_eq!(listed(&mut s), before, "with the slot");
    assert!(!edit(&mut s, -30));
    assert_eq!(listed(&mut s), before, "with the slot, edited");
    run(&mut s, "timeline.suppress", json!({"features": ["Slot"], "suppressed": true}));
    assert_eq!(listed(&mut s), before, "without the slot");
    assert!(edit(&mut s, -40));
    assert_eq!(listed(&mut s), before, "without the slot, edited");
}

/// #36558: deleting one edge of the projected face breaks the rest of the projection off, and a
/// diameter that was lost by then stays all the same, lost, with its frame, until it is deleted.
#[test]
fn a_lost_diameter_stays_when_an_edge_of_its_projection_is_deleted() {
    let (mut s, plane, frames) = two_diameters_on_a_face_projected_whole();
    run(&mut s, "timeline.suppress", json!({"features": ["Left"], "suppressed": true}));
    run(&mut s, "sketch.line", json!({"sketch": plane, "points": [[-20, -20], [-20, 50]], "construction": true}));
    let curves = &s.doc.annotations.planes[0].sketch.curves;
    let edge = curves.iter().find(|c| c.link.is_some() && matches!(c.kind, solidcraft_sketch::CurveKind::Line { .. })).unwrap().id.clone();
    assert_eq!(run(&mut s, "sketch.delete", json!({"sketch": plane, "entities": [edge]}))["deleted"], 1);
    let is_lost = |s: &mut Session, id: &Value| listed(s).iter().any(|(other, _, status)| other == id && status != "ok");
    for id in [&json!("k1"), &frames[0]] {
        assert!(is_lost(&mut s, id), "{id}");
    }
    run(&mut s, "annotation.frame.delete", json!({"frame": frames[0]}));
    assert_eq!(run(&mut s, "sketch.delete", json!({"sketch": plane, "entities": ["k1"]}))["deleted"], 1);
    assert!(!listed(&mut s).iter().any(|(id, ..)| *id == "k1"));
}

/// #36558: a standard a rule isn't listed for gets "unchecked" from it where it would have answered,
/// for a frame that fits and one that doesn't, and no finding.
#[test]
fn a_rule_not_listed_for_a_standard_leaves_its_frames_unchecked() {
    use crate::cmd::annotation_rules::{Asked, RULES, datums_of, element, judge};
    let (mut s, plane, ..) = rules_fixture();
    for (at, characteristic) in [([60, 20, 30], "roundness"), ([46, 20, 15], "roundness")] {
        run(
            &mut s,
            "annotation.frame.add",
            json!({"plane": plane, "controls": {"face": at}, "at": [90, 10], "characteristic": characteristic, "tolerance_mm": 0.1}),
        );
    }
    let (iso, asme) = (Standard::Iso1101_2017Iso5459_2024, Standard::AsmeY14_5_2018);
    let mut iso_only = RULES.to_vec();
    iso_only.iter_mut().for_each(|rule| rule.standards = &[Standard::Iso1101_2017Iso5459_2024]);
    let on_plane = &s.doc.annotations.planes[0];
    let (known, now) = (datums_of(&s, 0), crate::cmd::annotation::plane_now(&s, on_plane));
    let found: Vec<(usize, usize)> = on_plane
        .frames
        .iter()
        .flat_map(|frame| [(frame, iso), (frame, asme)])
        .map(|(frame, standard)| {
            let on = element(&s, on_plane, &now, &frame.controls);
            let asked = Asked { characteristic: frame.characteristic, zone: frame.zone.shape, on: &on, datums: &known, named: true };
            let verdict = judge(&iso_only, standard, &asked);
            (verdict.mismatches.len(), verdict.unchecked.len())
        })
        .collect();
    assert_eq!(found, [(1, 0), (0, 1), (0, 0), (0, 1)]);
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

/// Without a zone there is no verdict on points either: `annotation.zone.check` (#36630) gives the
/// status and the reason that `annotation.zone` gives for the same `params`.
fn assert_no_zone_and_no_verdict(s: &mut Session, mut params: Value, status: &str, why: &str) {
    let zone = zone(s, params.clone());
    assert_no_zone(&zone, status, why);
    params["points"] = json!([[5, 5, 30], [25, 5, 30], [25, 35, 30], [5, 35, 30]]);
    let checked = read_only(s, "annotation.zone.check", params);
    assert_eq!((&checked["verdict"], &checked["reason"], &checked["why"]), (&json!("undecided"), &zone["status"], &zone["why"]), "{checked}");
    for key in ["held", "free", "width_mm", "middle", "coverage"] {
        assert!(checked.get(key).is_none(), "{key} is a guess: {checked}");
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

/// A name that finds one face, but not by its exact history, may have found another face, so it gives
/// no zone. A slot splits the box's top; a step then takes the piece right of it, and the piece on
/// the left is the only one still called the top. A strip's face is named from geometry once
/// Surface Extend has rebuilt the strip.
#[test]
fn a_tolerance_zone_is_not_described_on_a_face_that_may_be_another() {
    let mut s = model_fixture();
    let cut = |x: u32, length: u32, name: &str| json!({"corner": [x, -1, 20], "length": length, "width": 42, "height": 11, "operation": "cut", "name": name});
    run(&mut s, "solid.box", cut(30, 10, "Slot"));
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    datum_on(&mut s, plane, [60.0, 20.0, 30.0]); // A, the piece on the right
    let [left, right] = [15, 60].map(|x| tolerance_on(&mut s, plane, json!({"face": [x, 20, 30]}), "flatness", 0.1, &[]));
    let front = tolerance_on(&mut s, plane, json!({"face": [5, 0, 5]}), "perpendicularity", 0.1, &["A"]);
    // The pieces run from 0 to 30 and from 40 to 80 along X.
    assert_middle(&zone(&mut s, json!({"frame": left})), [15.0, 20.0, 30.0], [0.0, 0.0, 1.0]);
    assert_middle(&zone(&mut s, json!({"frame": right})), [60.0, 20.0, 30.0], [0.0, 0.0, 1.0]);
    assert_eq!(zone(&mut s, json!({"frame": front}))["status"], "ok");

    run(&mut s, "solid.box", cut(35, 46, "Step"));
    assert_no_zone_and_no_verdict(&mut s, json!({"frame": right}), "unmeasurable", "the frame's face");
    assert_no_zone_and_no_verdict(&mut s, json!({"frame": front}), "unmeasurable", "datum A");
    assert_middle(&zone(&mut s, json!({"frame": left})), [15.0, 20.0, 30.0], [0.0, 0.0, 1.0]);

    // A strip from z 0 to z 20 on a line along X, then 5 longer.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Line"}));
    let line = run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}))["created"]["curves"][0].clone();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Line", "curves": [line], "distance": 20, "body_name": "Strip"}));
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    let id = tolerance_on(&mut s, plane, json!({"face": [5, 0, 10]}), "flatness", 0.1, &[]);
    assert_eq!(zone(&mut s, json!({"frame": id}))["status"], "ok");
    run(&mut s, "surface.extend", json!({"body": "Strip", "edges": [[5, 0, 20]], "distance": "5 mm"}));
    assert_eq!(run(&mut s, "annotation.frame.inspect", json!({"frame": id}))["status"], "ok", "its name still finds one face");
    assert_no_zone_and_no_verdict(&mut s, json!({"frame": id}), "unmeasurable", "exact history");
}

/// A face of another component's body, picked without a placement of it, is one that
/// `annotation.check` lists as `other_component`, and gives no zone, whether a placement is asked for
/// or not. In a placement of that part it can be a datum.
#[test]
fn a_tolerance_zone_is_not_described_with_another_components_face() {
    let mut s = Session::default();
    let made = run(&mut s, "component.create", json!({"name": "Base"}));
    let (base, stands) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Base"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let made = run(&mut s, "component.create", json!({"name": "Plate"}));
    let (plate, placed) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
    run(&mut s, "solid.box", json!({"corner": [100, 0, 0], "length": 40, "width": 20, "height": 10, "body_name": "Plate", "name": "Block"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let plane = run(&mut s, "annotation.plane.add", json!({"component": base, "on": {"view": "front"}}))["plane"].as_u64().unwrap();
    let datum = datum_on(&mut s, plane, [120.0, 10.0, 0.0]); // A, the plate's bottom
    let on_datum = tolerance_on(&mut s, plane, json!({"face": [40, 20, 30]}), "parallelism", 0.1, &["A"]);
    let on_face = tolerance_on(&mut s, plane, json!({"face": [120, 10, 10]}), "flatness", 0.1, &[]);

    let checked = run(&mut s, "annotation.check", json!({}));
    let found: Vec<_> = checked["findings"].as_array().unwrap().iter().map(|f| (f["kind"].clone(), f["object"]["id"].clone())).collect();
    assert_eq!(found, [(json!("other_component"), json!(datum)), (json!("other_component"), json!(on_face))], "{checked}");
    let why = format!("body `Plate` belongs to component {plate}, and the frame to component {base}");
    for (id, what) in [(on_datum, "datum A"), (on_face, "the frame's face")] {
        for params in [json!({"frame": id}), json!({"frame": id, "occurrence": [stands]})] {
            assert_no_zone_and_no_verdict(&mut s, params, "invalid", &format!("{what}: {why}"));
        }
    }

    // The same bottom, picked in the plate's placement.
    let in_place = json!({"face": {"point": [120, 10, 0], "path": [placed]}});
    run(&mut s, "annotation.datum.edit", json!({"datum": datum, "set": {"controls": in_place}}));
    let reply = zone(&mut s, json!({"frame": on_datum}));
    assert_middle(&reply, [40.0, 20.0, 30.0], [0.0, 0.0, 1.0]);
    assert_no_zone_and_no_verdict(&mut s, json!({"frame": on_datum, "occurrence": [stands]}), "not_yet", "belongs to component");
    // A face whose body is gone is lost, not another component's.
    run(&mut s, "timeline.delete", json!({"feature": "Block"}));
    assert_no_zone_and_no_verdict(&mut s, json!({"frame": on_face}), "lost", "the frame's face");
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
        assert_undecided(&check_points(&mut s, id, &in_hole), "off_the_face", "farther than 1 mm from the face: 1 of 37 points, point 36");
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

/// A 90 by 90 plate whose middle part is cut out but for a tongue in one corner, 1 by 1 or 1 by
/// 0.5: smaller than the gaps between the places tried there.
#[test]
fn a_part_of_the_face_is_empty_only_where_the_face_is_shown_not_to_reach() {
    for (tongue, parts) in [([1.0, 1.0], 9), ([1.0, 0.5], 9), ([0.0, 0.0], 8)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 90, "width": 90, "height": 10, "body_name": "Plate"}));
        let [x, y] = tongue;
        for (corner, length, width) in [([30.0, 30.0 + y, -1.0], 30.0, 30.0 - y), ([30.0 + x, 30.0, -1.0], 30.0 - x, 10.0)] {
            run(&mut s, "solid.box", json!({"corner": corner, "length": length, "width": width, "height": 12, "operation": "cut"}));
        }
        let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
        let id = tolerance_on(&mut s, plane, json!({"face": [10, 10, 10]}), "flatness", 0.05, &[]);
        let cut = |c: f64| (30.0..60.0).contains(&c);
        let mut points: Vec<[f64; 3]> = grid(6, |s, t| [90.0 * s, 90.0 * t, 10.0]).into_iter().filter(|p| !(cut(p[0]) && cut(p[1]))).collect();
        let checked = check_points(&mut s, id, &points);
        assert_eq!((&checked["coverage"]["parts"], &checked["coverage"]["measured"]), (&json!(parts), &json!(8)), "{checked}");
        if parts == 8 {
            assert_width(&checked, "fits", 0.0);
            continue;
        }
        assert_width(&checked, "undecided", 0.0);
        assert_eq!(checked["reason"], "missing_sector");
        let place: [f64; 3] = serde_json::from_value(checked["coverage"]["empty"][0].clone()).unwrap();
        let on = |c: f64, size: f64| (30.0..=30.0 + size + 1e-9).contains(&c);
        assert!(on(place[0], x) && on(place[1], y) && (place[2] - 10.0).abs() < 1e-9, "on the tongue: {checked}");
        // 0.1 up there, it isn't flat to 0.05: that is what the part's missing point hid.
        points.push([place[0], place[1], 10.1]);
        let checked = check_points(&mut s, id, &points);
        assert_eq!((checked["verdict"].as_str(), &checked["coverage"]["measured"]), (Some("does_not_fit"), &json!(9)), "{checked}");
    }
}

/// The limit is the tolerance itself, however small it is: a width half as much again is over it,
/// and what rounding adds counts for no more than the numbers it is of.
#[test]
fn a_small_tolerance_is_compared_as_closely_as_a_large_one() {
    let mut s = model_fixture();
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    datum_on(&mut s, plane, [40.0, 20.0, 0.0]); // A, the bottom
    let top = json!({"face": [40, 20, 30]});
    // The bottom is at z 0, where a coordinate has digits to spare; the top is at 30, where it has
    // about 4e-15 between two.
    datum_on(&mut s, plane, [40.0, 20.0, 30.0]); // B, the top
    let bottom = json!({"face": [40, 20, 0]});
    for tolerance in [1e-9, 1e-6, 0.05] {
        let level = tolerance_on(&mut s, plane, bottom.clone(), "parallelism", tolerance, &["B"]);
        for (share, verdict) in [(1.0, "fits"), (1.5, "does_not_fit"), (1.001, "does_not_fit"), (0.999, "fits")] {
            let points = grid(5, |s, t| [80.0 * s, 40.0 * t, if s == t { share * tolerance } else { 0.0 }]);
            let checked = check_points(&mut s, level, &points);
            assert_eq!(checked["verdict"], verdict, "{share} of {tolerance}: {checked}");
        }
    }
    let flat = tolerance_on(&mut s, plane, top.clone(), "flatness", 0.05, &[]);
    let level = tolerance_on(&mut s, plane, top.clone(), "parallelism", 0.05, &["A"]);
    for (id, over) in [(flat, 1.000_001), (level, 1.000_001)] {
        for (share, verdict) in [(1.0, "fits"), (over, "does_not_fit")] {
            // Up and down in turn, so leaning takes nothing out.
            let points = grid(5, |s, t| [80.0 * s, 40.0 * t, 30.0 + if (s * 4.0 + t * 4.0) % 2.0 == 0.0 { share * 0.05 } else { 0.0 }]);
            assert_width(&check_points(&mut s, id, &points), verdict, share * 0.05);
        }
    }

    // On a plate 100 m long, a zone that may lean can't be told to 1e-9: the coordinates have about
    // 1e-11 between two. Held level, only the heights count, and they have digits to spare.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 1e5, "width": 4e4, "height": 30, "body_name": "Plate"}));
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    datum_on(&mut s, plane, [4e4, 2e4, 30.0]); // A, the top
    let bottom = json!({"face": [4e4, 2e4, 0]});
    let points = grid(5, |s, t| [1e5 * s, 4e4 * t, if (s * 4.0 + t * 4.0) % 2.0 == 0.0 { 1.5e-9 } else { 0.0 }]);
    let level = tolerance_on(&mut s, plane, bottom.clone(), "parallelism", 1e-9, &["A"]);
    assert_width(&check_points(&mut s, level, &points), "does_not_fit", 1.5e-9);
    let flat = tolerance_on(&mut s, plane, bottom, "flatness", 1e-9, &[]);
    let checked = check_points(&mut s, flat, &points);
    assert_width(&checked, "undecided", 1.5e-9);
    assert_eq!(checked["reason"], "not_settled");
    assert!(checked["why"].as_str().is_some_and(|w| w.contains("too few digits")), "{checked}");
}

/// The far side leans by 0.005 in 80 and the right side by 0.004 in 30, both under a hundredth of a
/// degree: parallel and square to A as a drawing has it. The zone is at exactly 0° or 90° to A, the
/// same for both commands. A flatness or an angularity goes by the face itself.
#[test]
fn a_tolerance_zone_faces_the_same_way_described_as_checked() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [80, 0], [80.004, 30.005], [0, 30]], "closed": true, "infer": false}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 40, "body_name": "Block"}));
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    datum_on(&mut s, plane, [40.0, 0.0, 20.0]); // A, the side at y 0
    // The two opposite and beside it, from corner to corner.
    let far = |s: f64, t: f64| [80.004 * s, 30.0 + 0.005 * s, 40.0 * t];
    let side = |s: f64, t: f64| [80.0 + 0.004 * s, 30.005 * s, 40.0 * t];
    let (long, high) = (0.005_f64.det_hypot(80.004), 0.004_f64.det_hypot(30.005));
    let cases: [(&dyn Fn(f64, f64) -> [f64; 3], &str, &[&str], [f64; 3], f64); 4] = [
        (&far, "parallelism", &["A"], [0.0, 1.0, 0.0], 0.005),
        (&far, "flatness", &[], [-0.005 / long, 80.004 / long, 0.0], 0.0),
        (&side, "perpendicularity", &["A"], [1.0, 0.0, 0.0], 0.004),
        (&side, "angularity", &["A"], [30.005 / high, -0.004 / high, 0.0], 0.0),
    ];
    for (face, characteristic, letters, normal, width) in cases {
        let id = tolerance_on(&mut s, plane, json!({"face": face(0.5, 0.5)}), characteristic, 0.05, letters);
        let described = zone(&mut s, json!({"frame": id}));
        let checked = check_points(&mut s, id, &grid(4, face));
        for (reply, what) in [(&described, "described"), (&checked, "checked")] {
            for (i, want) in normal.into_iter().enumerate() {
                let got = reply["middle"]["normal"][i].as_f64().unwrap();
                assert!((got - want).abs() < 1e-9, "{characteristic} {what}: {got}, not {want}: {reply}");
            }
        }
        assert_width(&checked, "fits", width);
    }
}

/// The schema a caller reads takes the points the command takes, as lists and as objects.
#[test]
fn the_schema_of_measured_points_says_which_coordinates_are_taken() {
    let mut s = model_fixture();
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    let id = tolerance_on(&mut s, plane, json!({"face": [40, 20, 30]}), "flatness", 0.05, &[]);
    let schema = crate::schema::input_schema_for::<crate::schema::annotation_zone_check::ZoneCheckParams>();
    let points = &schema.as_value()["properties"]["points"];
    assert_eq!(points["maxItems"], json!(100_000), "{points}");
    let [point, within] = points["items"]["allOf"].as_array().unwrap().as_slice() else { panic!("{points}") };
    assert_eq!(*point, json!({"$ref": "#/$defs/Point3"}), "{points}");
    let of = |key: &str| &within["properties"][key];
    for coordinate in [&within["items"], of("x"), of("y"), of("z")] {
        assert_eq!(*coordinate, json!({"minimum": -1e6, "maximum": 1e6}), "{points}");
    }
    for (x, taken) in [(1e6, true), (-1e6, true), (1_000_001.0, false), (-2e6, false), (5e8, false)] {
        for point in [json!([x, 0, 0]), json!([0, 0, x]), json!({"x": x, "y": 0, "z": 0}), json!({"x": 0, "y": x, "z": 0})] {
            let params = json!({"frame": id, "points": [point]});
            assert_eq!(s.execute("annotation.zone.check", &params).is_ok(), taken, "{point}");
        }
    }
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

/// #39134's plate, 80 x 50 x 12 from the sketch `Plate` on XY with a ⌀20 bore at (40, 25). In the
/// sketch the bottom is 80 ±0.1, the bore ⌀20 H7 and 40 exact from the left side, and the right side
/// 50 with no tolerance. The session and the ids of those four.
fn toleranced_plate() -> (Session, [String; 4]) {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plate"}));
    let outline = json!({"points": [[0, 0], [80, 0], [80, 50], [0, 50]], "closed": true, "infer": false, "ids": ["bottom", "right", "top", "left"]});
    run(&mut s, "sketch.line", outline);
    let bore = run(&mut s, "sketch.circle.center", json!({"center": [40, 25], "radius": 10}))["created"].clone();
    run(&mut s, "sketch.dimension", json!({"entities": ["bottom"], "value": 80, "tolerance": {"plus": 0.1, "minus": 0.1}}));
    run(&mut s, "sketch.dimension", json!({"entities": [bore["curves"][0]], "type": "diameter", "value": 20, "tolerance": {"fit": "H7"}}));
    run(&mut s, "sketch.dimension", json!({"entities": [bore["points"][0], "left"], "value": 40}));
    run(&mut s, "sketch.dimension", json!({"entities": ["right"], "value": 50}));
    let ids: [String; 4] = sketch_dimensions(&s, "Plate").try_into().unwrap();
    run(&mut s, "sketch.dimension_tolerance", json!({"dimension": ids[2], "role": "exact"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Plate", "distance": 12, "body_name": "Plate", "name": "Slab"}));
    (s, ids)
}

/// The ids of the dimensions of the sketch named `sketch`, in its order.
fn sketch_dimensions(s: &Session, sketch: &str) -> Vec<String> {
    let of = |f: &solidcraft_doc::Feature| match &f.kind {
        solidcraft_doc::FeatureKind::Sketch { sketch: drawn, .. } if f.name == sketch => Some(drawn.constraints.clone()),
        _ => None,
    };
    let constraints = s.doc.features.iter().find_map(of).unwrap();
    constraints.iter().filter(|c| c.kind.is_dimension()).map(|c| c.id.clone()).collect()
}

/// The PMI list: each item's id, text (with the diameter sign ⌀, whichever of it and U+00D8 the
/// program writes), status and why it needs attention, and the faces it names.
fn pmi_listed(s: &mut Session) -> Vec<(String, String, String, String, Vec<String>)> {
    let reply = run(s, "annotation.list", json!({}));
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    let read = |item: &Value| {
        let why = item["attention"].as_array().into_iter().flatten().map(text).collect::<Vec<_>>().join(" ");
        let faces = item["references"].as_array().unwrap().iter().map(|r| text(&r["name"])).collect();
        (text(&item["id"]), text(&item["text"]).replace('\u{d8}', "⌀"), text(&item["status"]), why, faces)
    };
    reply["items"].as_array().unwrap().iter().map(read).collect()
}

/// `file.export_step` with PMI: its reply's `pmi`, and what each dimension in the file is on, by its
/// name: `CYLINDRICAL_SURFACE 10` for a face of radius 10, `PLANE 0,0,0` for one through that point,
/// `AXIS1_PLACEMENT 40,25,0` for an axis.
fn pmi_written(s: &mut Session, params: Value) -> (Value, Vec<(String, Vec<String>)>, String) {
    use solidcraft_kernel::api::record::step::p21;
    let dir = std::env::temp_dir().join(format!("solidcraft-pmi-sketch-{}-{:?}", std::process::id(), std::thread::current().id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Part.step");
    let mut p = json!({"path": path.to_string_lossy(), "pmi": true});
    p.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
    let reply = run(s, "file.export_step", p)["pmi"].clone();
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let file = p21::parse(&text).unwrap();
    let get = |id: Option<u64>| file.get(id.unwrap()).unwrap();
    let at = |placement: u64| {
        let point = get(get(Some(placement)).params()[1].as_ref_id());
        point.params()[1].as_list().unwrap().iter().map(|x| format!("{}", x.as_f64().unwrap().round() + 0.0)).collect::<Vec<_>>().join(",")
    };
    let on = |aspect: Option<u64>| -> Vec<String> {
        let usages = file.entities.iter().filter(|(_, e)| e.name() == "GEOMETRIC_ITEM_SPECIFIC_USAGE" && e.params()[2].as_ref_id() == aspect);
        let item = |id: u64| {
            let item = get(Some(id));
            if item.name() != "ADVANCED_FACE" {
                return format!("{} {}", item.name(), at(id));
            }
            let surface = get(item.params()[2].as_ref_id());
            match surface.name() {
                "CYLINDRICAL_SURFACE" => format!("CYLINDRICAL_SURFACE {}", surface.params()[2].as_f64().unwrap()),
                name => format!("{name} {}", at(surface.params()[1].as_ref_id().unwrap())),
            }
        };
        usages.map(|(_, u)| item(u.params()[4].as_ref_id().unwrap())).collect()
    };
    let mut written = Vec::new();
    for e in file.entities.values() {
        match e.name() {
            "DIMENSIONAL_SIZE" => written.push((e.params()[1].as_str().unwrap().to_owned(), on(e.params()[0].as_ref_id()))),
            "DIMENSIONAL_LOCATION" | "ANGULAR_LOCATION" => {
                let ends = [on(e.params()[2].as_ref_id()), on(e.params()[3].as_ref_id())].concat();
                written.push((e.params()[0].as_str().unwrap().to_owned(), ends));
            }
            _ => {}
        }
    }
    (reply, written, text)
}

/// #39134: a sketch dimension with a tolerance, or an exact one, was in no PMI list and left out of a
/// STEP file without a word. It is listed and written on the faces its sketch made: ⌀20 H7 on the
/// bore's wall, 80 ±0.1 between the two sides at the bottom line's ends, and 40 exact from the bore's
/// axis to the left side. One with neither is in none. H7 changed to H8 in the sketch changes both,
/// undo brings H7 back, and a bore of 25 keeps it.
#[test]
fn a_sketch_dimensions_tolerance_is_in_the_pmi_list_and_in_step_on_the_parts_faces() {
    let (mut s, [width, bore, across, _]) = toleranced_plate();
    let extrude = s.doc.features.iter().find(|f| f.name == "Slab").unwrap().id;
    let face = |curve: &str| format!("F{extrude}:side:{curve}");
    let listed = pmi_listed(&mut s);
    let circle = listed[1].4[0].clone();
    let ok = |id: &String, text: &str, faces: Vec<String>| (id.clone(), text.to_owned(), "ok".to_owned(), String::new(), faces);
    let mut sides = listed.clone();
    sides.iter_mut().for_each(|item| item.4.sort());
    assert_eq!(
        sides,
        [
            ok(&width, "80 ±0.1", vec![face("left"), face("right")]),
            ok(&bore, "⌀20 H7", vec![circle.clone()]),
            ok(&across, "40", {
                let mut both = vec![circle.clone(), face("left")];
                both.sort();
                both
            }),
        ]
    );
    assert!(circle.starts_with(&face("")), "{circle}");
    let first = run(&mut s, "annotation.list", json!({"kind": "dimension"}))["items"][0].clone();
    let sketch = s.doc.features.iter().find(|f| f.name == "Plate").unwrap().id;
    assert_eq!((first["sketch"].as_u64(), first.get("plane"), first["component"].as_u64()), (Some(sketch), None, Some(0)), "{first}");
    assert_eq!(run(&mut s, "annotation.list", json!({"kind": "frame"}))["items"], json!([]));
    assert_eq!(run(&mut s, "annotation.list", json!({"component": 1}))["items"], json!([]));
    assert_eq!(run(&mut s, "annotation.check", json!({}))["findings"], json!([]));

    let (reply, written, text) = pmi_written(&mut s, json!({}));
    assert_eq!((reply["dimensions"].as_u64(), reply.get("not_written")), (Some(3), None), "{reply}");
    let on = |name: &str| written.iter().filter(|(n, _)| n == name).map(|(_, on)| on.clone()).collect::<Vec<_>>();
    assert_eq!(on("diameter"), [["CYLINDRICAL_SURFACE 10"]], "{text}");
    let lengths = on("linear distance");
    let x = |item: &String| item.split_once(' ').unwrap().1.split(',').next().unwrap().to_owned();
    let mut ends: Vec<String> = lengths[0].iter().map(x).collect();
    ends.sort();
    assert!(lengths[0].iter().all(|item| item.starts_with("PLANE ")) && ends == ["0", "80"], "{lengths:?}");
    assert!(lengths[1].iter().any(|item| item.starts_with("AXIS1_PLACEMENT 40,25,")), "{lengths:?}");
    assert!(lengths[1].iter().any(|item| item.starts_with("PLANE ") && x(item) == "0"), "{lengths:?}");
    assert!(text.contains("LIMITS_AND_FITS('H','hole','7','')") && text.contains("LENGTH_MEASURE(-0.1)"), "{text}");
    assert_eq!(text.matches("DESCRIPTIVE_REPRESENTATION_ITEM('dimensional note','theoretical')").count(), 1, "{text}");

    run(&mut s, "sketch.dimension_tolerance", json!({"sketch": "Plate", "dimension": bore, "tolerance": {"fit": "H8"}}));
    assert_eq!(pmi_listed(&mut s)[1].1, "⌀20 H8");
    assert!(pmi_written(&mut s, json!({})).2.contains("LIMITS_AND_FITS('H','hole','8','')"));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(pmi_listed(&mut s), listed);
    let param = run(&mut s, "annotation.list", json!({}))["items"][1]["record"]["param"].clone();
    run(&mut s, "parameters.change", json!({"name": param, "expression": "25"}));
    assert_eq!(pmi_listed(&mut s)[1].1, "⌀25 H7");
    assert_eq!(pmi_written(&mut s, json!({})).1.iter().find(|(n, _)| n == "diameter").unwrap().1, ["CYLINDRICAL_SURFACE 12.5"]);
}

/// A later cut that takes the bore's wall away loses its ⌀20 H7, which moves to no other round face:
/// the list and the check say so with what to do, the file names it, and the two others stay. A
/// suppressed extrude is no loss, and the dimensions come back with it.
#[test]
fn a_sketch_dimension_whose_faces_are_gone_is_reported_and_moves_to_no_other_face() {
    let (mut s, [width, bore, across, _]) = toleranced_plate();
    let states = |s: &mut Session| pmi_listed(s).into_iter().map(|(id, _, status, ..)| (id, status)).collect::<Vec<_>>();
    let all = |status: &str| [&width, &bore, &across].map(|id| (id.clone(), status.to_owned())).to_vec();
    run(&mut s, "timeline.suppress", json!({"feature": "Slab"}));
    assert_eq!(states(&mut s), all("suppressed"));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(states(&mut s), all("ok"));

    let wider = json!({"radius": 11, "height": 14, "base": [40, 25, -1], "operation": "cut", "targets": ["Plate"]});
    run(&mut s, "solid.cylinder", wider);
    let mut want = all("lost");
    want[0].1 = "ok".into();
    assert_eq!(states(&mut s), want);
    let checked = run(&mut s, "annotation.check", json!({}));
    let findings = checked["findings"].as_array().unwrap();
    assert_eq!(findings.iter().map(|f| f["object"]["id"].as_str().unwrap()).collect::<Vec<_>>(), [&bore, &across], "{checked}");
    for f in findings {
        assert_eq!((f["kind"].as_str(), f["object"]["kind"].as_str(), f.get("plane")), (Some("lost"), Some("dimension"), None), "{f}");
        assert!(f["why"].as_str().unwrap().contains("sketch `Plate`") && f["fix"].as_str().unwrap().contains("sketch.dimension_tolerance"), "{f}");
    }
    let (reply, written, _) = pmi_written(&mut s, json!({}));
    assert_eq!((reply["dimensions"].as_u64(), written.len()), (Some(1), 1), "{reply}");
    let left_out: Vec<&str> = reply["not_written"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    assert_eq!(left_out.len(), 2, "{reply}");
    assert!(left_out[0].starts_with(&format!("dimension {bore} of sketch Plate: ")) && left_out[0].contains("is on the part now"), "{reply}");
}

/// What a sketch dimension can't be put on for certain is listed with why, never on the nearest face:
/// a sketch no feature uses, a tapered wall, an end on construction geometry, two bodies that fit
/// alike, and a kind that isn't put on faces yet. A pattern's copies of the bore aren't the bore's wall.
#[test]
fn a_sketch_dimension_that_cant_be_placed_says_why_in_the_list_and_the_step_report() {
    let circle = |s: &mut Session, name: &str, at: [f64; 2]| {
        run(s, "sketch.create", json!({"plane": "XY", "name": name}));
        let c = run(s, "sketch.circle.center", json!({"center": at, "radius": 10}))["created"]["curves"][0].clone();
        run(s, "sketch.dimension", json!({"entities": [c], "type": "diameter", "value": 20, "tolerance": {"fit": "h6"}}));
    };
    let why = |s: &mut Session| {
        let item = pmi_listed(s).remove(0);
        let (reply, written, _) = pmi_written(s, json!({}));
        assert!(written.is_empty() && reply["not_written"].as_array().unwrap().len() == 1, "{reply}");
        assert_eq!(run(s, "annotation.check", json!({}))["findings"][0]["kind"], json!(item.2));
        assert!(item.4.is_empty(), "on no face: {item:?}");
        (item.2, item.3)
    };

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [100, 0, 0]}));
    circle(&mut s, "Unused", [0.0, 0.0]);
    run(&mut s, "sketch.finish", json!({}));
    let (status, said) = why(&mut s);
    assert!(status == "unmeasurable" && said.contains("no feature is made from its sketch"), "{status}: {said}");
    run(&mut s, "solid.extrude", json!({"sketch": "Unused", "distance": 12, "taper": 5}));
    let (status, said) = why(&mut s);
    assert!(status == "unmeasurable" && said.contains("not a cylinder"), "{status}: {said}");

    // The same circle makes the wall of two bodies: neither is chosen.
    let mut s = Session::default();
    circle(&mut s, "Pin", [0.0, 0.0]);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Pin", "distance": 12, "operation": "new"}));
    assert_eq!(pmi_listed(&mut s)[0].2, "ok");
    run(&mut s, "solid.extrude", json!({"sketch": "Pin", "distance": -12, "operation": "new"}));
    assert_eq!(why(&mut s).0, "ambiguous");

    // From the plate's corner to a construction point, which no face is at.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plate"}));
    let plate = run(&mut s, "sketch.line", json!({"points": [[0, 0], [80, 0], [80, 50], [0, 50]], "closed": true}))["created"].clone();
    let point = run(&mut s, "sketch.point", json!({"point": [30, 20]}))["created"]["points"][0].clone();
    run(
        &mut s,
        "sketch.dimension",
        json!({"entities": [plate["points"][0], point], "type": "horizontal", "value": 30, "tolerance": {"plus": 0.1, "minus": 0.1}}),
    );
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Plate", "distance": 12}));
    let (status, said) = why(&mut s);
    assert!(status == "unmeasurable" && said.contains("on no face"), "{status}: {said}");

    let (mut s, [_, bore, ..]) = toleranced_plate();
    let one = pmi_listed(&mut s)[1].4.clone();
    run(&mut s, "solid.mirror", json!({"bodies": ["Plate"], "plane": "YZ"}));
    let after = pmi_listed(&mut s);
    assert_eq!((&after[1].0, &after[1].2, &after[1].4), (&bore, &"ok".to_owned(), &one), "the mirrored bore isn't the sketch's");
}

/// An angle between two sketch lines is written between the flat faces they made, in radians.
#[test]
fn an_angle_of_a_sketch_is_written_between_the_faces_its_lines_made() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Wedge"}));
    let points = json!([[0, 0], [60, 0], [60, 60.0 * 30f64.to_radians().det_tan()]]);
    let lines = run(&mut s, "sketch.line", json!({"points": points, "closed": true}))["created"]["curves"].clone();
    run(
        &mut s,
        "sketch.dimension",
        json!({"entities": [lines[0], lines[2]], "type": "angle", "value": 30, "tolerance": {"plus": 0.5, "minus": 0.5}}),
    );
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Wedge", "distance": 10}));
    let listed = pmi_listed(&mut s);
    assert_eq!((listed[0].1.as_str(), listed[0].2.as_str(), listed[0].4.len()), ("30° ±0.5", "ok", 2), "{listed:?}");
    let (reply, written, text) = pmi_written(&mut s, json!({}));
    assert_eq!((reply["dimensions"].as_u64(), written.len()), (Some(1), 1), "{reply}");
    assert!(written[0].0 == "angular location" && written[0].1.iter().all(|on| on.starts_with("PLANE ")), "{written:?}");
    assert!(text.contains("PLANE_ANGLE_MEASURE(0.5235987755982"), "{text}");
}

/// The measure called `name` in a STEP file's PMI, the only one: `upper limit`, `nominal value`.
fn written_measure(text: &str, name: &str) -> f64 {
    let lines: Vec<&str> = text.lines().filter(|line| line.contains(&format!("'{name}'"))).collect();
    let [line] = lines.as_slice() else { panic!("{name}: {lines:?}") };
    line.split_once("_MEASURE(").unwrap().1.split(')').next().unwrap().parse().unwrap()
}

/// A sketch angle of -30° (30° the other way) is 30° in the file, which has no sign for the way an
/// angle runs. What was above -30° is below 30°: +1/-2 becomes +2/-1, and the limits -29 and -32
/// become 32 and 29, 2 above and 1 below. A positive one keeps its tolerance as it is.
#[test]
fn a_negative_sketch_angles_tolerance_is_mirrored_with_its_sign_in_step() {
    for (value, tolerance, [upper, lower]) in [
        ("30 deg", json!({"plus": 1, "minus": 2}), [1.0, -2.0]),
        ("-30 deg", json!({"plus": 1, "minus": 2}), [2.0, -1.0]),
        ("-30 deg", json!({"upper": -29, "lower": -32}), [2.0, -1.0]),
    ] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Wedge"}));
        let outline = json!({"points": [[0, 0], [60, 0], [60, 34.64101615137754]], "closed": true, "infer": false, "ids": ["base", "rise", "slope"]});
        run(&mut s, "sketch.line", outline);
        run(&mut s, "sketch.dimension", json!({"entities": ["base", "slope"], "type": "angle", "value": value, "tolerance": tolerance}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Wedge", "distance": 10}));
        let (reply, _, text) = pmi_written(&mut s, json!({}));
        assert_eq!((reply["dimensions"].as_u64(), reply.get("not_written")), (Some(1), None), "{value} {tolerance}: {reply}");
        for (name, want) in [("nominal value", 30.0), ("upper limit", upper), ("lower limit", lower)] {
            let got = written_measure(&text, name).to_degrees();
            assert!((got - want).abs() < 1e-6, "{value} {tolerance}: {name} {got}, not {want}");
        }
    }
}

/// A length of 0 (a bore in line with a step's wall) can't be a STEP dimension, whose length is above
/// 0: it is listed in `not_written`, and the file is written with the bore's own size. The rounding a
/// solve can leave of it is 0 too.
#[test]
fn a_sketch_length_of_zero_is_left_out_of_step_and_the_rest_is_written() {
    for offset in ["0 mm", "0.000000000001 mm"] {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "Offset", "expression": "0 mm"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Step"}));
        let points = json!([[0, 0], [80, 0], [80, 50], [40, 50], [40, 30], [0, 30]]);
        let ids = json!(["bottom", "right", "top", "step", "ledge", "left"]);
        run(&mut s, "sketch.line", json!({"points": points, "closed": true, "infer": false, "ids": ids}));
        run(&mut s, "sketch.circle.center", json!({"center": [40, 12], "radius": 5, "id": "bore"}));
        let across =
            json!({"entities": ["bore.center", "step.start"], "type": "horizontal", "value": "Offset", "tolerance": {"plus": 0.1, "minus": 0.1}});
        run(&mut s, "sketch.dimension", across);
        run(&mut s, "sketch.dimension", json!({"entities": ["bore"], "type": "diameter", "value": 10, "tolerance": {"fit": "H7"}}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "parameters.change", json!({"name": "Offset", "expression": offset}));
        run(&mut s, "solid.extrude", json!({"sketch": "Step", "distance": 12}));
        let listed = pmi_listed(&mut s);
        assert_eq!((listed[0].2.as_str(), listed[0].4.len(), listed[1].2.as_str()), ("ok", 2, "ok"), "{listed:?}");
        let (reply, written, _) = pmi_written(&mut s, json!({}));
        assert_eq!(written, [("diameter".to_owned(), vec!["CYLINDRICAL_SURFACE 5".to_owned()])], "{reply}");
        let left_out = reply["not_written"].as_array().unwrap();
        assert!(left_out.len() == 1 && left_out[0].as_str().unwrap().contains("its length is 0"), "{reply}");
    }
}

/// 100 m from the origin a wall 0.05 beside the dimensioned one is still another wall: from the
/// lower wall at 100000 to the right side it is on those two faces, not on the upper wall at
/// 100000.05 as well.
#[test]
fn a_sketch_dimension_far_from_the_origin_takes_no_wall_a_little_beside_its_own() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Far"}));
    let points = json!([[100000, 0], [100080, 0], [100080, 50], [100000.05, 50], [100000.05, 25], [100000, 25]]);
    let ids = json!(["bottom", "right", "top", "upper", "ledge", "lower"]);
    run(&mut s, "sketch.line", json!({"points": points, "closed": true, "infer": false, "ids": ids}));
    let width = json!({"entities": ["lower.start", "right.start"], "type": "horizontal", "value": 80, "tolerance": {"plus": 0.02, "minus": 0.02}});
    run(&mut s, "sketch.dimension", width);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Far", "distance": 12, "name": "Slab"}));
    let extrude = s.doc.features.iter().find(|f| f.name == "Slab").unwrap().id;
    let (_, _, status, why, mut faces) = pmi_listed(&mut s).remove(0);
    faces.sort();
    assert_eq!((status.as_str(), faces), ("ok", vec![format!("F{extrude}:side:lower"), format!("F{extrude}:side:right")]), "{why}");
}

/// A plate 80 x 50 x 12 whose bottom side is drawn in two collinear lines, `first` as far as (30, 0)
/// and `second` from there on, with 50 ±0.1 between `entities` of its sketch.
fn plate_with_a_side_in_two_lines(entities: [&str; 2]) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plate"}));
    let points = json!([[0, 0], [30, 0], [80, 0], [80, 50], [0, 50]]);
    let ids = json!(["first", "second", "right", "top", "left"]);
    run(&mut s, "sketch.line", json!({"points": points, "closed": true, "infer": false, "ids": ids}));
    run(&mut s, "sketch.dimension", json!({"entities": entities, "value": 50, "tolerance": {"plus": 0.1, "minus": 0.1}}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Plate", "distance": 12, "body_name": "Plate"}));
    s
}

/// A side drawn in two collinear lines is one face, named after the first of them. The distance from
/// the top's corner to either line is on that one face, in the list and in STEP, where the second
/// line's was lost. So is the distance from the point the two lines share to the top: both lines made
/// the face, and it is named once.
#[test]
fn a_sketch_dimension_to_either_of_two_collinear_lines_is_on_the_one_face_they_made() {
    let mut on = Vec::new();
    for entities in [["top.start", "first"], ["top.start", "second"], ["first.end", "top"]] {
        let mut s = plate_with_a_side_in_two_lines(entities);
        let (_, _, status, why, mut faces) = pmi_listed(&mut s).remove(0);
        faces.sort();
        assert_eq!((status.as_str(), faces.len()), ("ok", 2), "{entities:?}: {why}");
        let (reply, written, _) = pmi_written(&mut s, json!({}));
        assert_eq!((reply["dimensions"].as_u64(), reply.get("not_written"), written.len()), (Some(1), None, 1), "{entities:?}: {reply}");
        // The bottom side is the plane y = 0, the top y = 50.
        let mut ends: Vec<&str> = written[0].1.iter().map(|item| item.split(',').nth(1).unwrap()).collect();
        ends.sort();
        assert!(written[0].1.iter().all(|item| item.starts_with("PLANE ")) && ends == ["0", "50"], "{entities:?}: {written:?}");
        on.push(faces);
    }
    assert!(on.iter().all(|faces| *faces == on[0]), "one and the same two faces: {on:?}");
}

/// The bottom side of such a plate pushed out by 10 is the cap of the push, which also answers to the
/// names of the side it moved. Neither line made that cap, so a distance to either is lost, not on it.
#[test]
fn a_sketch_dimension_to_a_side_that_was_pushed_is_not_on_the_cap_the_push_left() {
    for line in ["first", "second"] {
        let mut s = plate_with_a_side_in_two_lines(["top.start", line]);
        assert_eq!(pmi_listed(&mut s)[0].2, "ok", "{line}");
        run(&mut s, "solid.press_pull", json!({"face": [40, 0, 6], "face_body": "Plate", "distance": 10}));
        let (_, _, status, why, faces) = pmi_listed(&mut s).remove(0);
        assert!(status == "lost" && why.contains(&format!("`{line}`")) && faces.is_empty(), "{line}: {status}: {why}");
    }
}

/// Curves of two sketches can have the same ids: the sketch of a sweep's path has a rectangle with the
/// ids and the x of the profile's sides, but the sweep's walls are the profile's alone. A loft's side
/// is made by a curve of each section, whichever it is named after.
#[test]
fn a_sketch_dimension_is_on_the_faces_of_its_own_sketchs_curves_only() {
    let rectangle = |s: &mut Session, y: [f64; 2], ids: [&str; 4]| {
        let points = json!([[0, y[0]], [80, y[0]], [80, y[1]], [0, y[1]]]);
        run(s, "sketch.line", json!({"points": points, "closed": true, "infer": false, "ids": ids}));
        run(s, "sketch.dimension", json!({"entities": [ids[0]], "type": "length", "value": 80, "tolerance": {"plus": 0.1, "minus": 0.1}}));
    };
    let on = |s: &mut Session| pmi_listed(s).into_iter().map(|(_, _, status, why, faces)| (status, why, faces.len())).collect::<Vec<_>>();
    let sides = ["bottom", "right", "top", "left"];

    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
    rectangle(&mut s, [0.0, 50.0], sides);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Path"}));
    run(&mut s, "sketch.line", json!({"points": [[40, 0], [40, 30]], "infer": false, "ids": ["way"]}));
    rectangle(&mut s, [-20.0, -5.0], sides);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.sweep", json!({"sketch": "Profile", "path_sketch": "Path", "path": ["way"], "operation": "new"}));
    let listed = on(&mut s);
    assert_eq!((listed.len(), listed[0].0.as_str(), listed[0].2), (2, "ok", 2), "{listed:?}");
    assert!(listed[1].0 == "unmeasurable" && listed[1].1.contains("a sweep's path") && listed[1].2 == 0, "{listed:?}");

    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Lower"}));
    rectangle(&mut s, [0.0, 50.0], sides);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 30], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Upper"}));
    rectangle(&mut s, [0.0, 50.0], ["front", "east", "back", "west"]);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Lower"}, {"sketch": "Upper"}], "operation": "new"}));
    let listed = on(&mut s);
    assert!(listed.len() == 2 && listed.iter().all(|(status, _, faces)| status == "ok" && *faces == 2), "{listed:?}");
}

/// A sketch dimension isn't put on the faces of a body a Move or an Align took away from its sketch
/// yet, and says that and which features moved it, not that the bore is no cylinder. Moved along the
/// bore's axis alone the faces are still where the sketch has them.
#[test]
fn a_sketch_dimension_of_a_body_moved_away_says_which_features_moved_it() {
    let states = |s: &mut Session| pmi_listed(s).into_iter().map(|(_, _, status, why, _)| (status, why)).collect::<Vec<_>>();
    let (mut s, _) = toleranced_plate();
    run(&mut s, "solid.move", json!({"bodies": ["Plate"], "translate": [0, 0, 5], "name": "Lift"}));
    assert_eq!(states(&mut s), vec![("ok".to_owned(), String::new()); 3]);
    for (command, params) in [
        ("solid.move", json!({"bodies": ["Plate"], "translate": [5, 0, 0], "name": "Shift"})),
        ("solid.align", json!({"bodies": ["Plate"], "from": [0, 0, 0], "to": [5, 0, 0], "name": "Shift"})),
    ] {
        run(&mut s, command, params);
        for (status, why) in states(&mut s) {
            let said = why.contains("moved away from sketch `Plate` by `Lift`, `Shift`");
            assert!(status == "unmeasurable" && said, "{command}: {status}: {why}");
        }
        let (reply, written, _) = pmi_written(&mut s, json!({}));
        assert!(written.is_empty() && reply["not_written"].as_array().unwrap().len() == 3, "{command}: {reply}");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(states(&mut s)[0].0, "ok", "{command} undone");
    }
}

/// A construction point only helps to place other things: a length to one that lies on the right side
/// isn't on that side's face. The centre of the bore is its axis, a construction point or not.
#[test]
fn a_sketch_dimension_to_a_construction_point_is_on_no_face_but_a_bores_centre_is_its_axis() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plate"}));
    let outline = json!({"points": [[0, 0], [80, 0], [80, 50], [0, 50]], "closed": true, "infer": false, "ids": ["bottom", "right", "top", "left"]});
    run(&mut s, "sketch.line", outline);
    run(&mut s, "sketch.point", json!({"point": [80, 20], "id": "mark", "connect": false}));
    run(&mut s, "sketch.point", json!({"point": [40, 25], "id": "middle", "connect": false}));
    run(&mut s, "sketch.construction", json!({"points": ["mark", "middle"], "value": true}));
    run(&mut s, "sketch.circle.center", json!({"center": "middle", "radius": 10}));
    for (to, value) in [("mark", 80), ("middle", 40)] {
        let across = json!({"entities": ["bottom.start", to], "type": "horizontal", "value": value, "tolerance": {"plus": 0.1, "minus": 0.1}});
        run(&mut s, "sketch.dimension", across);
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Plate", "distance": 12}));
    let listed = pmi_listed(&mut s);
    assert!(listed[0].2 == "unmeasurable" && listed[0].3.contains("on no face"), "{listed:?}");
    assert_eq!((listed[1].2.as_str(), listed[1].4.len()), ("ok", 2), "{listed:?}");
}

/// A suppressed feature that never had the bore doesn't make a bore a later cut took away look
/// suppressed: the plate and the pin beside it are extruded from one sketch, each from its own
/// profile, and the pin is suppressed. The plate's own extrude suppressed does.
#[test]
fn a_suppressed_feature_of_another_profile_doesnt_hide_a_lost_sketch_dimension() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Both"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [80, 0], [80, 50], [0, 50]], "closed": true, "infer": false}));
    run(&mut s, "sketch.circle.center", json!({"center": [40, 25], "radius": 10, "id": "bore"}));
    run(&mut s, "sketch.circle.center", json!({"center": [120, 25], "radius": 5}));
    run(&mut s, "sketch.dimension", json!({"entities": ["bore"], "type": "diameter", "value": 20, "tolerance": {"fit": "H7"}}));
    run(&mut s, "sketch.finish", json!({}));
    for (name, at) in [("Slab", [5, 5]), ("Pin", [120, 25])] {
        let profile = json!({"sketch": "Both", "profiles": [{"point": at}], "distance": 12, "operation": "new", "body_name": name, "name": name});
        run(&mut s, "solid.extrude", profile);
    }
    let status = |s: &mut Session| pmi_listed(s).remove(0).2;
    run(&mut s, "timeline.suppress", json!({"feature": "Slab"}));
    assert_eq!(status(&mut s), "suppressed");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "timeline.suppress", json!({"feature": "Pin"}));
    assert_eq!(status(&mut s), "ok");
    run(&mut s, "solid.cylinder", json!({"radius": 11, "height": 14, "base": [40, 25, -1], "operation": "cut", "targets": ["Slab"]}));
    assert_eq!(status(&mut s), "lost");
}

/// A sheet of three walls, 10 between the outer two, whose left wall is extended 5: the sheet is
/// built again without its faces' history, so their names are worked out from geometry, and the
/// dimension is on no face for certain. Before, it is on the two.
#[test]
fn a_sketch_dimension_isnt_put_on_faces_named_from_geometry() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Channel"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 20], [0, 0], [10, 0], [10, 20]], "infer": false, "ids": ["left", "base", "right"]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["base"], "type": "length", "value": 10, "tolerance": {"plus": 0.1, "minus": 0.1}}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Channel", "curves": ["left", "base", "right"], "distance": 10, "body_name": "Channel"}));
    let before = pmi_listed(&mut s).remove(0);
    assert_eq!((before.2.as_str(), before.4.len()), ("ok", 2), "{before:?}");
    run(&mut s, "surface.extend", json!({"body": "Channel", "edges": [[0, 20, 5]], "distance": "5 mm"}));
    let after = pmi_listed(&mut s).remove(0);
    assert!(after.2 == "unmeasurable" && after.3.contains("worked out from geometry") && after.4.is_empty(), "{after:?}");
}

/// The design of `s` opened again from its file, where every curve of the sketch named `sketch` is
/// fixed as drawn and the parameter `param` of one of its dimensions is `value`, which the fixed
/// curves don't allow. A command refuses such a value; a saved design can hold it.
fn opened_unsolved(s: &Session, sketch: &str, param: &str, value: &str) -> Session {
    let mut doc = (*s.doc).clone();
    let id = doc.features.iter().find(|f| f.name == sketch).unwrap().id;
    for curve in &mut doc.sketch_mut(id).unwrap().curves {
        curve.fixed = true;
    }
    doc.change_param(param, value, None, None).unwrap();
    let opened = Session::new(solidcraft_doc::Document::from_json(&doc.to_json()).unwrap());
    assert!(!opened.model.state().sketch(id).unwrap().report.ok(), "{param} = {value} is not solved");
    opened
}

/// A sketch that can't be solved keeps the geometry it had, and the part is made from that: 90 ±0.1
/// on a side fixed at 80 isn't the part's, nor is ⌀25 H7 on a bore of 20, nor 40° between sides at
/// 30°. The list, the check and the export say so and write no such size. The dimensions that still
/// hold are written, a driven one with what it measures, and so is each again at the size drawn.
#[test]
fn a_sketch_dimension_its_sketch_isnt_solved_to_is_reported_and_not_written() {
    let mut plate = Session::default();
    run(&mut plate, "sketch.create", json!({"plane": "XY", "name": "Drawn"}));
    let outline = json!({"points": [[0, 0], [80, 0], [80, 50], [0, 50]], "closed": true, "infer": false, "ids": ["bottom", "right", "top", "left"]});
    run(&mut plate, "sketch.line", outline);
    run(&mut plate, "sketch.circle.center", json!({"center": [40, 25], "radius": 10, "id": "bore"}));
    run(&mut plate, "sketch.dimension", json!({"entities": ["bottom"], "value": 80, "tolerance": {"plus": 0.1, "minus": 0.1}}));
    run(&mut plate, "sketch.dimension", json!({"entities": ["bore"], "type": "diameter", "value": 20, "tolerance": {"fit": "H7"}}));
    run(&mut plate, "sketch.dimension", json!({"entities": ["left"], "driven": true, "tolerance": {"plus": 0.2, "minus": 0.2}}));
    let mut wedge = Session::default();
    run(&mut wedge, "sketch.create", json!({"plane": "XY", "name": "Drawn"}));
    let outline = json!({"points": [[0, 0], [60, 0], [60, 34.64101615137754]], "closed": true, "infer": false, "ids": ["base", "rise", "slope"]});
    run(&mut wedge, "sketch.line", outline);
    let slope = json!({"entities": ["base", "slope"], "type": "angle", "value": 30, "tolerance": {"plus": 0.5, "minus": 0.5}});
    run(&mut wedge, "sketch.dimension", slope);
    for s in [&mut plate, &mut wedge] {
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch": "Drawn", "distance": 12}));
    }
    let states = |s: &mut Session| pmi_listed(s).into_iter().map(|(id, _, status, ..)| (id, status)).collect::<Vec<_>>();
    for (drawn, which, unsolved, solved) in [(&plate, 0, "90 mm", "80 mm"), (&plate, 1, "25 mm", "20 mm"), (&wedge, 0, "40 deg", "30 deg")] {
        let ids = sketch_dimensions(drawn, "Drawn");
        let id = &ids[which];
        let sketch = drawn.doc.features.iter().find(|f| f.name == "Drawn").unwrap().id;
        let param = drawn.doc.sketch(sketch).unwrap().constraints.iter().find(|c| c.id == *id).unwrap().param.clone().unwrap();
        let mut s = opened_unsolved(drawn, "Drawn", &param, unsolved);
        let listed = pmi_listed(&mut s);
        for (item, of) in listed.iter().zip(&ids) {
            assert_eq!((&item.0, item.2.as_str()), (of, if of == id { "failed" } else { "ok" }), "{unsolved}: {listed:?}");
        }
        let (why, faces) = (&listed[which].3, &listed[which].4);
        assert!(why.contains("sketch `Drawn` isn't solved to this dimension") && why.contains(id.as_str()) && faces.is_empty(), "{unsolved}: {why}");
        let checked = run(&mut s, "annotation.check", json!({}));
        let findings = checked["findings"].as_array().unwrap();
        assert!(findings.len() == 1 && findings[0]["kind"] == "failed" && findings[0]["object"]["id"] == json!(id), "{unsolved}: {checked}");
        let (reply, written, _) = pmi_written(&mut s, json!({}));
        assert_eq!((listed.len(), written.len()), (ids.len(), ids.len() - 1), "{unsolved}: {reply}");
        let left_out = reply["not_written"].as_array().unwrap();
        assert_eq!(left_out.len(), 1, "{unsolved}: {reply}");
        let line = left_out[0].as_str().unwrap();
        assert!(line.starts_with(&format!("dimension {id} of sketch Drawn: ")) && line.contains("isn't solved to this dimension"), "{line}");

        run(&mut s, "parameters.change", json!({"name": param, "expression": solved}));
        assert_eq!(states(&mut s), ids.iter().map(|id| (id.clone(), "ok".to_owned())).collect::<Vec<_>>(), "{solved}");
        assert_eq!(pmi_written(&mut s, json!({})).1.len(), ids.len(), "{solved}");
    }
}

/// Flat faces are compared with the dimension as far as the part reaches, not only where the sketch
/// has their lines. Drafted by 0.00005°, the walls of a part 1000 tall each run 1000 tan 0.00005° =
/// 0.00087 off, and a side drawn 0.0005 off square over 1000 runs that far: an 80 ±0.001 between
/// them is on no face. Straight walls that tall take it, 100 m from the origin and turned by 30° too.
#[test]
fn a_sketch_dimension_is_on_no_wall_that_leans_a_little_over_a_long_part() {
    let turned = |x: f64, y: f64| {
        let (sin, cos) = 30f64.to_radians().det_sin_cos();
        [100_000.0 + x * cos - y * sin, 50_000.0 + x * sin + y * cos]
    };
    let plate = [[0.0, 0.0], [80.0, 0.0], [80.0, 50.0], [0.0, 50.0]];
    let far = [turned(0.0, 0.0), turned(80.0, 0.0), turned(80.0, 50.0), turned(0.0, 50.0)];
    let skewed = [[0.0, 0.0], [80.0, 0.0], [80.0005, 1000.0], [0.0, 1000.0]];
    for (what, corners, taper, fits) in [
        ("straight", plate, None, true),
        ("far and turned", far, None, true),
        ("drafted", plate, Some("0.00005 deg"), false),
        ("a side off square", skewed, None, false),
    ] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Tall"}));
        run(&mut s, "sketch.line", json!({"points": corners, "closed": true, "infer": false, "ids": ["bottom", "right", "top", "left"]}));
        run(&mut s, "sketch.dimension", json!({"entities": ["bottom"], "value": 80, "tolerance": {"plus": 0.001, "minus": 0.001}}));
        run(&mut s, "sketch.finish", json!({}));
        let mut extrude = json!({"sketch": "Tall", "distance": 1000});
        if let Some(taper) = taper {
            extrude["taper"] = json!(taper);
        }
        run(&mut s, "solid.extrude", extrude);
        let (_, _, status, why, faces) = pmi_listed(&mut s).remove(0);
        let (reply, written, _) = pmi_written(&mut s, json!({}));
        if fits {
            assert_eq!((status.as_str(), faces.len(), written.len()), ("ok", 2, 1), "{what}: {why} {reply}");
        } else {
            assert!(status == "unmeasurable" && why.contains("not flat and square to it") && faces.is_empty(), "{what}: {status}: {why}");
            assert!(written.is_empty() && reply["not_written"].as_array().unwrap().len() == 1, "{what}: {reply}");
        }
    }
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

/// The items `annotation.list` gives of component `component`, of kind `kind`.
fn listed_on(s: &mut Session, component: &Value, kind: &str) -> Vec<Value> {
    run(s, "annotation.list", json!({"component": component, "kind": kind}))["items"].as_array().unwrap().clone()
}

/// The point a datum or frame's leader ends at on its face.
fn leader_end(item: &Value) -> [f64; 3] {
    serde_json::from_value(item["record"]["controls"]["face"]["at"].clone()).unwrap()
}

fn assert_near<const N: usize>(got: [f64; N], want: [f64; N], what: &Value) {
    assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-9), "{got:?}, not {want:?}: {what}");
}

/// What `annotation.check` finds beside `no_datum_axis`. The sample's runout F4 names datum A, a flat
/// face, so it has that finding wherever it comes in.
fn findings_but_no_axis(s: &mut Session) -> Vec<Value> {
    let found = run(s, "annotation.check", json!({}))["findings"].as_array().unwrap().clone();
    found.into_iter().filter(|f| f["kind"] != "no_datum_axis").collect()
}

/// #38933: the PMI of a STEP file is on the component its import makes, so where it is is no
/// finding, and the same file inserted again has datums A and B of its own that its own frames
/// name. Before the fix all of it was on component 0 (8 `other_component` findings for the two),
/// the second file had no datums, and its two frames named the first part's A.
#[test]
fn each_inserted_step_file_has_its_own_datums_on_its_own_component() {
    let sample = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/formats/samples/pmi-block.step");
    let mut s = Session::default();
    let first = run(&mut s, "file.insert_step", json!({"path": sample, "pmi": true, "name": "First"}));
    let moved = run(&mut s, "file.insert_step", json!({"path": sample, "pmi": true, "name": "Second", "translate": [60, 0, 0]}));
    let turned = run(&mut s, "file.insert_step", json!({"path": sample, "pmi": true, "name": "Third", "up": "y", "translate": [0, 0, 80]}));
    assert_eq!(findings_but_no_axis(&mut s), Vec::<Value>::new());
    assert_eq!(run(&mut s, "annotation.list", json!({"component": 0}))["items"], json!([]));
    let of_first = [listed_on(&mut s, &first["component"], "datum"), listed_on(&mut s, &first["component"], "frame")].concat();
    for reply in [&first, &moved, &turned] {
        // The sample's A and B, its flatness, perpendicularity and runout; its position is on a size.
        assert_eq!((reply["pmi"]["datums"].as_u64(), reply["pmi"]["tolerances"].as_u64()), (Some(2), Some(3)), "{reply}");
        assert_eq!(reply["pmi"]["not_read"].as_array().map(Vec::len), Some(1), "only the position is listed: {reply}");
        assert!(reply["pmi"].get("planes").is_none(), "one component, one plane: {reply}");
        let datums = listed_on(&mut s, &reply["component"], "datum");
        let frames = listed_on(&mut s, &reply["component"], "frame");
        assert_eq!(datums.iter().filter_map(|d| d["text"].as_str()).collect::<Vec<_>>(), ["A", "B"], "{datums:?}");
        // A is named by the perpendicularity and the runout, the last two of the file's frames.
        assert_eq!(datums[0]["frames"], json!([frames[1]["id"], frames[2]["id"]]), "{datums:?}");
        let all = [datums, frames].concat();
        assert_eq!(all.len(), of_first.len());
        for (item, same) in all.iter().zip(&of_first) {
            assert_eq!(item["plane"], reply["pmi"]["plane"]);
            assert_eq!(item["references"][0]["body"], reply["bodies"][0], "{item}");
            // On its plane, which is the component's, each box is where the first file's is. Its
            // leader ends on its own part: 60 mm along X, or turned (Y becomes Z, Z becomes -Y)
            // and raised 80 mm.
            assert_eq!(item["record"]["at"], same["record"]["at"], "{item}");
            let [x, y, z] = leader_end(same);
            let want = match reply["component_name"].as_str() {
                Some("First") => [x, y, z],
                Some("Second") => [x + 60.0, y, z],
                _ => [x, -z, y + 80.0],
            };
            assert_near(leader_end(item), want, item);
        }
    }
    // Each insert and its annotations are one undo step.
    for left in [2, 1, 0] {
        run(&mut s, "edit.undo", json!({}));
        assert_eq!((s.doc.annotations.planes.len(), s.doc.components.len()), (left, left));
    }
}

/// A file that doesn't tie its datum features to its `DATUM`s, or whose tolerances name another
/// `DATUM` of the same letter that no feature is tied to, says which is which by their letters
/// alone: its tolerances still name the datums of their own part, for each insert of the file.
#[test]
fn a_step_files_datums_without_a_relationship_go_by_their_letters() {
    let sample = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/formats/samples/pmi-block.step");
    let text = std::fs::read_to_string(sample).unwrap();
    let untied: String = text.split_inclusive('\n').filter(|l| !l.contains("=SHAPE_ASPECT_RELATIONSHIP(")).collect();
    // The tolerances name a second A, #9216, in place of the feature's #216.
    let own = "#216=DATUM('A','',#17,.F.,'A');";
    assert!(text.contains(own) && !text.contains("#9216"));
    let second = text.replace(".F.,#216,", ".F.,#9216,").replace(own, &format!("{own}\n#9216=DATUM('A','',#17,.F.,'A');"));
    let path = std::env::temp_dir().join(format!("solidcraft-pmi-letters-{}.step", std::process::id()));
    let mut s = Session::default();
    let replies = [&untied, &untied, &second, &second].map(|text| {
        std::fs::write(&path, text).unwrap();
        run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy(), "pmi": true}))
    });
    std::fs::remove_file(&path).unwrap();
    assert_eq!(findings_but_no_axis(&mut s), Vec::<Value>::new());
    for reply in &replies {
        assert_eq!((reply["pmi"]["datums"].as_u64(), reply["pmi"]["tolerances"].as_u64()), (Some(2), Some(3)), "{reply}");
        let (datums, frames) = (listed_on(&mut s, &reply["component"], "datum"), listed_on(&mut s, &reply["component"], "frame"));
        assert_eq!(datums[0]["frames"], json!([frames[1]["id"], frames[2]["id"]]), "{datums:?}");
    }
}

/// The sample block with a second `DATUM` A, #9216, that its tolerances F2, F3 and F4 name in place
/// of the sample's own #216, and with `records`.
fn sample_with_a_second_datum_a(records: &[&str]) -> String {
    let sample = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/formats/samples/pmi-block.step");
    let text = std::fs::read_to_string(sample).unwrap();
    let own = "#216=DATUM('A','',#17,.F.,'A');";
    assert!(text.contains(own) && !text.contains("#921"));
    let second = format!("{own}\n#9216=DATUM('A','',#17,.F.,'A');\n{}", records.join("\n"));
    text.replace(".F.,#216,", ".F.,#9216,").replace(own, &second)
}

/// `text` inserted with its PMI as component `Block` of a new design, whose annotations have no
/// findings ([`findings_but_no_axis`]); and the reply's `pmi`.
fn pmi_of(text: &str, file: &str) -> (Session, Value) {
    let path = std::env::temp_dir().join(format!("solidcraft-pmi-{file}-{}.step", std::process::id()));
    std::fs::write(&path, text).unwrap();
    let mut s = Session::default();
    let reply = run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy(), "pmi": true, "name": "Block"}));
    std::fs::remove_file(&path).unwrap();
    assert_eq!(findings_but_no_axis(&mut s), Vec::<Value>::new());
    (s, reply["pmi"].clone())
}

/// A tolerance whose datum's feature can't be read is listed, not put on another datum that has the
/// same letter on its component, and so is the datum. The feature #9214 of the second A names no
/// face, as a plain or a complex instance and tied to its datum either way round, or is a datum
/// target or a plain shape aspect; the sample's own A comes in. Without the fix F2 and F4 named that one.
#[test]
fn a_tolerance_whose_datum_was_not_read_does_not_take_another_of_its_letter() {
    let plain = "#9214=DATUM_FEATURE('A','',#17,.T.);";
    let complex = "#9214=(COMPOSITE_GROUP_SHAPE_ASPECT()COMPOSITE_SHAPE_ASPECT()DATUM_FEATURE()SHAPE_ASPECT('A','',#17,.T.));";
    let target = "#9214=PLACED_DATUM_TARGET_FEATURE('','',#17,.T.,'1');";
    let aspect = "#9214=SHAPE_ASPECT('','',#17,.T.);";
    let tied = "#9217=SHAPE_ASPECT_RELATIONSHIP('','',#9214,#9216);";
    let other_way = "#9217=SHAPE_ASPECT_RELATIONSHIP('','',#9216,#9214);";
    let no_face = "datum A: #9214 names no face, edge or vertex";
    let a_target = "datum target A1 (#9214): datum targets are not brought in yet";
    let not_a_feature = "datum A: #9214, a SHAPE_ASPECT, is not read as its feature";
    for (feature, tie, why) in [
        (plain, tied, no_face),
        (plain, other_way, no_face),
        (complex, tied, no_face),
        (target, tied, a_target),
        (target, other_way, a_target),
        (aspect, tied, not_a_feature),
    ] {
        let (_, pmi) = pmi_of(&sample_with_a_second_datum_a(&[feature, tie]), "unread-datum");
        // Datums A and B and the flatness F1, which names no datum.
        assert_eq!((pmi["datums"].as_u64(), pmi["tolerances"].as_u64()), (Some(2), Some(1)), "{feature}: {pmi}");
        let not_read = [
            why,
            "tolerance `F2`: its datum A did not come in",
            "tolerance `F3`: its datum A did not come in",
            "tolerance `F4`: its datum A did not come in",
        ];
        assert_eq!(pmi["not_read"], json!(not_read), "{feature}");
    }
}

/// A file may write datum A twice on one face, as two datum features or as two `DATUM`s of one: it
/// is one datum, and tolerances that name either name it. The same letter on another face is
/// another datum, which is left out with the tolerances that name it.
#[test]
fn a_datum_a_step_file_writes_twice_on_one_face_is_one_datum() {
    let feature = "#9214=DATUM_FEATURE('A','',#17,.T.);";
    let tied = "#9217=SHAPE_ASPECT_RELATIONSHIP('','',#9214,#9216);";
    // The sample's own A is on face #208, and #201 is the face of its F2.
    let twice = sample_with_a_second_datum_a(&[feature, "#9215=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#9214,#211,#208);", tied]);
    let elsewhere = sample_with_a_second_datum_a(&[feature, "#9215=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#9214,#211,#201);", tied]);
    let two_of_one = sample_with_a_second_datum_a(&["#9217=SHAPE_ASPECT_RELATIONSHIP('','',#214,#9216);"]);
    // One A, tied to its feature the other way round.
    let sample = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/formats/samples/pmi-block.step");
    let text = std::fs::read_to_string(sample).unwrap();
    let other_way = text.replace("'',#214,#216)", "'',#216,#214)");
    assert_ne!(other_way, text);
    let already = "datum A: component `Block` has a datum A already";
    let missing = ["F2", "F3", "F4"].map(|name| format!("tolerance `{name}`: its datum A did not come in"));
    for (text, listed_datum) in [(&twice, true), (&two_of_one, true), (&other_way, false)] {
        let (mut s, pmi) = pmi_of(text, "datum-twice");
        // As the sample itself: A and B, and F1, F2 and F4; F3 is on a size.
        assert_eq!((pmi["datums"].as_u64(), pmi["tolerances"].as_u64()), (Some(2), Some(3)), "{pmi}");
        let not_read = pmi["not_read"].as_array().unwrap();
        assert_eq!((not_read.len(), not_read.contains(&json!(already))), (1 + usize::from(listed_datum), listed_datum), "{pmi}");
        let items = run(&mut s, "annotation.list", json!({}))["items"].as_array().unwrap().clone();
        let of_kind = |kind: &str| items.iter().filter(|i| i["kind"] == kind).collect::<Vec<_>>();
        let (datums, frames) = (of_kind("datum"), of_kind("frame"));
        assert_eq!(datums[0]["frames"], json!([frames[1]["id"], frames[2]["id"]]), "{datums:?}");
    }
    let (_, pmi) = pmi_of(&elsewhere, "datum-elsewhere");
    assert_eq!((pmi["datums"].as_u64(), pmi["tolerances"].as_u64()), (Some(2), Some(1)), "{pmi}");
    let not_read = pmi["not_read"].as_array().unwrap();
    assert!(not_read.len() == 4 && not_read.contains(&json!(already)) && missing.iter().all(|m| not_read.contains(&json!(m))), "{pmi}");
}

/// `text`, a STEP assembly of a part `Base` and a part `Lid`, with semantic PMI on both, which the
/// flat export can't write: Base has datums A and B and Lid a datum A, and four perpendicularity
/// tolerances name one each: `on base` Base's A, `on lid` Lid's A, and on Lid `lid to base A` and
/// `lid to base B` Base's A and B.
fn with_pmi_on_two_parts(text: &str) -> String {
    struct Part {
        shape: u64,
        rep: u64,
        faces: Vec<u64>,
    }
    let id = |line: &str| line[1..line.find('=').unwrap()].parse::<u64>().unwrap();
    let part = |name: &str| {
        let own = format!("=PRODUCT('','{name}',");
        let lines: Vec<&str> = text
            .lines()
            .skip_while(|l| !l.contains(&own))
            .enumerate()
            .take_while(|(i, l)| *i == 0 || !l.contains("=PRODUCT("))
            .map(|(_, l)| l)
            .collect();
        let first = |entity: &str| id(lines.iter().find(|l| l.contains(entity)).unwrap());
        Part {
            shape: first("=PRODUCT_DEFINITION_SHAPE("),
            rep: first("=ADVANCED_BREP_SHAPE_REPRESENTATION("),
            faces: lines.iter().filter(|l| l.contains("=ADVANCED_FACE(")).map(|l| id(l)).collect(),
        }
    };
    let (base, lid) = (part("Base"), part("Lid"));
    assert_eq!((base.faces.len(), lid.faces.len()), (6, 6));
    let mm = id(text.lines().find(|l| l.contains("LENGTH_UNIT()")).unwrap());
    let end = text.rfind("ENDSEC;").unwrap();
    fn add(out: &mut Vec<String>, entity: String) -> u64 {
        let id = 90_000 + out.len() as u64;
        out.push(format!("#{id}={entity};\n"));
        id
    }
    // A shape aspect or datum feature of `part` on its face `face`.
    fn aspect(out: &mut Vec<String>, entity: &str, part: &Part, face: usize) -> u64 {
        let id = add(out, format!("{entity},'',#{},.T.)", part.shape));
        add(out, format!("GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#{id},#{},#{})", part.rep, part.faces[face]));
        id
    }
    fn datum(out: &mut Vec<String>, letters: &str, part: &Part, face: usize) -> u64 {
        let feature = aspect(out, &format!("DATUM_FEATURE('{letters}'"), part, face);
        let id = add(out, format!("DATUM('{letters}','',#{},.F.,'{letters}')", part.shape));
        add(out, format!("SHAPE_ASPECT_RELATIONSHIP('','',#{feature},#{id})"));
        id
    }
    let out = &mut Vec::new();
    let (base_a, lid_a, base_b) = (datum(out, "A", &base, 0), datum(out, "A", &lid, 0), datum(out, "B", &base, 1));
    let length = add(out, format!("LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.1),#{mm})"));
    for (name, part, face, datum) in
        [("on base", &base, 2, base_a), ("on lid", &lid, 2, lid_a), ("lid to base A", &lid, 3, base_a), ("lid to base B", &lid, 2, base_b)]
    {
        let on = aspect(out, "SHAPE_ASPECT(''", part, face);
        let compartment = add(out, format!("DATUM_REFERENCE_COMPARTMENT('','',#{},.F.,#{datum},$)", part.shape));
        let system = add(out, format!("DATUM_SYSTEM('','',#{},.F.,(#{compartment}))", part.shape));
        add(out, format!("PERPENDICULARITY_TOLERANCE('{name}','',#{length},#{on},(#{system}))"));
    }
    format!("{}{}{}", &text[..end], out.concat(), &text[end..])
}

/// #38933: a STEP assembly's datums and tolerances are each on the component of their body, and a
/// tolerance that names another part's datum is listed, also when its own part has a datum of the
/// same letter. Lid is placed twice, so it is one component and its annotations are read once.
/// Before the fix all was on component 0, Lid's datum A was left out and `on lid` named Base's A;
/// inserted again, nothing was read at all (`body Base is not in the model`).
#[test]
fn a_step_assemblys_pmi_is_on_the_component_of_each_body() {
    let dir = std::env::temp_dir().join(format!("solidcraft-pmi-assembly-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Case.step");
    // Lid's 20 × 30 × 5 box stands on Base's 40 × 30 × 10 one, 10 mm up, and once more above it.
    let mut a = Session::default();
    for (part, length, height) in [("Base", 40, 10), ("Lid", 20, 5)] {
        run(&mut a, "component.create", json!({"name": part}));
        run(&mut a, "component.activate", json!({"component": part}));
        run(&mut a, "solid.box", json!({"length": length, "width": 30, "height": height, "body_name": part}));
        run(&mut a, "component.activate", json!({"component": 0}));
    }
    run(&mut a, "occurrence.move", json!({"occurrence": "Lid:1", "translate": [0, 0, 10]}));
    run(&mut a, "occurrence.copy", json!({"component": "Lid", "translate": [0, 0, 30]}));
    run(&mut a, "file.export_step", json!({"path": path.to_string_lossy()}));
    let text = with_pmi_on_two_parts(&std::fs::read_to_string(&path).unwrap());
    std::fs::write(&path, text).unwrap();

    let mut s = Session::default();
    let replies = [(); 2].map(|()| run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy(), "pmi": true})));
    assert_eq!(run(&mut s, "annotation.check", json!({}))["findings"], json!([]));
    for reply in &replies {
        let pmi = &reply["pmi"];
        assert_eq!((pmi["datums"].as_u64(), pmi["tolerances"].as_u64()), (Some(3), Some(2)), "{reply}");
        let component = |s: &Session, body: &Value| s.doc.body_component(body.as_str().unwrap(), reply["feature"].as_u64().unwrap());
        let (base, lid) = (component(&s, &reply["bodies"][0]), component(&s, &reply["bodies"][1]));
        let name = |id: u64| s.doc.components.iter().find(|c| c.id == id).unwrap().name.clone();
        let (base_name, lid_name) = (name(base), name(lid));
        assert!(base != lid && base_name.starts_with("Base") && lid_name.starts_with("Lid"), "{base_name}, {lid_name}");
        let across = ["A", "B"].map(|letter| {
            format!(
                "tolerance `lid to base {letter}`: its datum {letter} is on component `{base_name}` and it is on component `{lid_name}`: a tolerance names datums of its own component"
            )
        });
        assert_eq!(pmi["not_read"], json!(across), "{reply}");
        assert_eq!(pmi["planes"].as_array().map(Vec::len), Some(2), "{reply}");
        assert_eq!(pmi["plane"], pmi["planes"][0]);
        // Lid's plane is in Lid's frame, 10 mm up: its boxes are that much lower on it.
        for (component, body, letters, up) in [(base, 0_usize, vec!["A", "B"], 0.0), (lid, 1, vec!["A"], 10.0)] {
            let (datums, frames) = (listed_on(&mut s, &json!(component), "datum"), listed_on(&mut s, &json!(component), "frame"));
            assert_eq!(datums.iter().filter_map(|d| d["text"].as_str()).collect::<Vec<_>>(), letters, "{datums:?}");
            assert_eq!(frames.len(), 1, "{frames:?}");
            assert_eq!(datums[0]["frames"], json!([frames[0]["id"]]), "{datums:?}");
            assert!(datums.iter().chain(&frames).all(|i| i["references"][0]["body"] == reply["bodies"][body]), "{datums:?} {frames:?}");
            // The first box is 12 mm right of and above its leader's end on the front view.
            let [x, _, z] = leader_end(&datums[0]);
            assert!((up - 1e-9..=10.0 + up / 2.0 + 1e-9).contains(&z), "on its own part's height: {datums:?}");
            let at: [f64; 2] = serde_json::from_value(datums[0]["record"]["at"].clone()).unwrap();
            assert_near(at, [x + 12.0, z - up + 12.0], &datums[0]);
        }
    }
    // Flattened, every body is on one component, which has one datum A: Base's, the file's first.
    // Lid's is listed, and so is `on lid`, which must not name Base's; the two on Base's datums come in.
    let flat = run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy(), "pmi": true, "flatten": true, "name": "Flat"}));
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!((flat["pmi"]["datums"].as_u64(), flat["pmi"]["tolerances"].as_u64()), (Some(2), Some(3)), "{flat}");
    let not_read = flat["pmi"]["not_read"].as_array().unwrap();
    for line in ["datum A: component `Flat` has a datum A already", "tolerance `on lid`: its datum A did not come in"] {
        assert!(not_read.contains(&json!(line)), "{line}: {not_read:?}");
    }
    assert_eq!(run(&mut s, "annotation.check", json!({}))["findings"], json!([]));
    for _ in 0..3 {
        run(&mut s, "edit.undo", json!({}));
    }
    assert!(s.doc.annotations.planes.is_empty() && s.doc.components.is_empty());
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
