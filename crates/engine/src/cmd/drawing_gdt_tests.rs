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
